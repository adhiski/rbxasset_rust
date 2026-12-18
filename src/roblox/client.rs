use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Response, StatusCode};
use serde_json::Value;

use super::super::key::ApiKey;

/// Shared HTTP client. The user's key is sent only to Roblox's own API hosts
/// (`roblox.com` over HTTPS), never to the CDN (`rbxcdn.com`) or anywhere
/// else: the CDN is S3, which answers 403 "AWS authentication requires a
/// valid Date or x-amz-date header" to any `Authorization` header, and the
/// key must not leak to other hosts.
pub struct RobloxClient {
    http: Client,
    key_header: HeaderName,
    key_value: HeaderValue,
    /// Sent instead of the key to `catalog.roblox.com`, when set (see
    /// [`Self::with_catalog_key`]).
    catalog_key: Option<(HeaderName, HeaderValue)>,
}

/// The catalog read API. A signed-in user's OAuth token gets 403 "Scope not
/// authorized" there, so callers can give it its own key.
const CATALOG_HOST: &str = "catalog.roblox.com";

fn key_header(key: &ApiKey) -> Result<(HeaderName, HeaderValue)> {
    let mut value =
        HeaderValue::from_str(&key.value).context("API key contains invalid characters")?;
    value.set_sensitive(true);
    Ok((HeaderName::from_static(key.header_name()), value))
}

/// True for `https://roblox.com/...` and `https://<anything>.roblox.com/...`.
fn wants_key(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host == "roblox.com" || host.ends_with(".roblox.com"))
}

impl RobloxClient {
    pub fn new(key: &ApiKey) -> Result<Self> {
        let (key_header, key_value) = key_header(key)?;

        let http = Client::builder()
            .build()
            .context("failed to build HTTP client")?;

        Ok(Self {
            http,
            key_header,
            key_value,
            catalog_key: None,
        })
    }

    /// Uses `key` for `catalog.roblox.com` requests instead of the main key.
    pub fn with_catalog_key(mut self, key: &ApiKey) -> Result<Self> {
        self.catalog_key = Some(key_header(key)?);
        Ok(self)
    }

    /// The headers for a request to `url`: the key, or nothing.
    fn headers_for(&self, url: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if !wants_key(url) {
            return headers;
        }
        let catalog = reqwest::Url::parse(url)
            .ok()
            .is_some_and(|u| u.host_str() == Some(CATALOG_HOST));
        match (&self.catalog_key, catalog) {
            (Some((name, value)), true) => headers.insert(name.clone(), value.clone()),
            _ => headers.insert(self.key_header.clone(), self.key_value.clone()),
        };
        headers
    }

    pub async fn get(&self, url: &str) -> Result<Response> {
        self.http
            .get(url)
            .headers(self.headers_for(url))
            .send()
            .await
            .context("network request failed")
    }

    /// GET `url` with the key and one more header.
    pub async fn get_with_header(&self, url: &str, name: &'static str, value: &str) -> Result<Response> {
        let mut headers = self.headers_for(url);
        headers.insert(HeaderName::from_static(name), HeaderValue::from_str(value).context("invalid header value")?);
        self.http
            .get(url)
            .headers(headers)
            .send()
            .await
            .context("network request failed")
    }

    pub async fn post_json(&self, url: &str, body: &Value) -> Result<Response> {
        self.http
            .post(url)
            .headers(self.headers_for(url))
            .json(body)
            .send()
            .await
            .context("network request failed")
    }

    /// GET a URL and parse the body as JSON (status is not checked).
    pub async fn get_json(&self, url: &str) -> Result<Value> {
        read_json(self.get(url).await?).await
    }

    /// GET a public endpoint without the key and parse it as JSON, failing on
    /// non-success status. For APIs that need no key and may refuse one.
    pub async fn get_public_json(&self, url: &str) -> Result<Value> {
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .context("network request failed")?;
        read_json(ensure_success(resp).await?).await
    }

    /// GET a URL and return its body as text, failing on non-success status.
    pub async fn get_text(&self, url: &str) -> Result<String> {
        let resp = ensure_success(self.get(url).await?).await?;
        Ok(resp.text().await?)
    }

    /// GET a URL and return its body as bytes, failing on non-success status.
    pub async fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let resp = ensure_success(self.get(url).await?).await?;
        Ok(resp.bytes().await?.to_vec())
    }
}

pub async fn read_json(resp: Response) -> Result<Value> {
    let status = resp.status();
    let url = resp.url().to_string();
    let body = resp.bytes().await?;
    let data: Value = serde_json::from_slice(&body).map_err(|err| {
        anyhow!(
            "invalid JSON from {url} (HTTP {status}): {err}; response: {}",
            body_preview(&body)
        )
    })?;

    // Surface Roblox's own error message, e.g. {"errors":[{"message":"Invalid API Key"}]}
    if !status.is_success()
        && let Some(message) = roblox_error(&data)
    {
        bail!("{message} (HTTP {status})");
    }

    Ok(data)
}

/// Returns the response if its status is 2xx; otherwise fails with the URL,
/// the HTTP status and the start of the body (unlike reqwest's
/// `error_for_status`, which drops the body).
pub async fn ensure_success(resp: Response) -> Result<Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let url = resp.url().to_string();
    let body = resp.bytes().await.unwrap_or_default();
    bail!("request failed for {url} (HTTP {status}): response: {}", body_preview(&body))
}

/// Longest part of a response body put in an error message.
const MAX_PREVIEW: usize = 500;

/// The start of a response body for error messages: one line, at most
/// [`MAX_PREVIEW`] characters, or "(empty)".
fn body_preview(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let text = text.trim();
    if text.is_empty() {
        return "(empty)".into();
    }
    let mut preview: String = text
        .chars()
        .take(MAX_PREVIEW)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if text.chars().count() > MAX_PREVIEW {
        preview.push_str("...");
    }
    preview
}

fn roblox_error(data: &Value) -> Option<String> {
    let messages: Vec<&str> = data
        .get("errors")?
        .as_array()?
        .iter()
        .filter_map(|e| e.get("message").and_then(Value::as_str))
        .collect();
    (!messages.is_empty()).then(|| messages.join("; "))
}

pub fn is_ok(resp: &Response) -> bool {
    resp.status() == StatusCode::OK
}

/// Returns the response if it is 200 OK; otherwise fails with `what`, the
/// HTTP status and why (Roblox's error message, or the raw body).
pub async fn ensure_ok(resp: Response, what: &str) -> Result<Response> {
    if is_ok(&resp) {
        return Ok(resp);
    }

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    let reason = match serde_json::from_str::<Value>(&body) {
        Ok(data) => roblox_error(&data).unwrap_or_else(|| data.to_string()),
        Err(_) => body.trim().to_string(),
    };

    if reason.is_empty() {
        bail!("{what} (HTTP {status})");
    }
    bail!("{what} (HTTP {status}): {reason}");
}

/// Turns a Roblox CDN hash into its `tN.rbxcdn.com` URL.
pub fn hash_url(hash: &str) -> String {
    let st = hash.chars().fold(31u32, |st, c| st ^ c as u32);
    format!("https://t{}.rbxcdn.com/{hash}", st % 8)
}

pub fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", BASE64.encode(bytes))
}

// ---- JSON field helpers -------------------------------------------------

pub fn json_str<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("unexpected response: missing string field '{key}'"))
}

pub fn json_i64(v: &Value, key: &str) -> Result<i64> {
    v.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow!("unexpected response: missing integer field '{key}'"))
}

pub fn json_f32(v: &Value, key: &str) -> Result<f32> {
    v.get(key)
        .and_then(Value::as_f64)
        .map(|n| n as f32)
        .ok_or_else(|| anyhow!("unexpected response: missing number field '{key}'"))
}

pub fn json_array<'a>(v: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    v.get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("unexpected response: missing array field '{key}'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_url_matches_original_algorithm() {
        // st = 31 ^ 'a' ^ 'b' = 31 ^ 97 ^ 98 = 28 -> 28 % 8 = 4
        assert_eq!(hash_url("ab"), "https://t4.rbxcdn.com/ab");
        assert_eq!(hash_url(""), "https://t7.rbxcdn.com/");
    }
}

#[cfg(test)]
mod key_tests {
    use super::{RobloxClient, wants_key};
    use crate::key::ApiKey;

    #[test]
    fn key_only_goes_to_roblox_api_hosts() {
        assert!(wants_key("https://apis.roblox.com/assets/v1/assets/1"));
        assert!(wants_key("https://thumbnails.roblox.com/v1/users/avatar-3d?userId=1"));
        assert!(wants_key("https://roblox.com/"));
        assert!(!wants_key("https://t4.rbxcdn.com/30DAY-Avatar-AD88-Obj"));
        assert!(!wants_key("https://c0.rbxcdn.com/abc"));
        assert!(!wants_key("https://evilroblox.com/"));
        assert!(!wants_key("https://roblox.com.evil.net/"));
        assert!(!wants_key("http://apis.roblox.com/"));
        assert!(!wants_key("not a url"));
    }

    #[test]
    fn cdn_requests_have_no_authorization_header() {
        let client = RobloxClient::new(&ApiKey::parse("token::auth").unwrap()).unwrap();
        assert!(client.headers_for("https://t4.rbxcdn.com/x").is_empty());
        assert_eq!(client.headers_for("https://apis.roblox.com/x")["authorization"], "token");
        assert_eq!(client.headers_for("https://catalog.roblox.com/x")["authorization"], "token");

        let client = RobloxClient::new(&ApiKey::parse("token::auth").unwrap())
            .unwrap()
            .with_catalog_key(&ApiKey::parse("k::api").unwrap())
            .unwrap();
        let catalog = client.headers_for("https://catalog.roblox.com/v1/bundles/details");
        assert_eq!(catalog["x-api-key"], "k");
        assert!(catalog.get("authorization").is_none());
        assert_eq!(client.headers_for("https://thumbnails.roblox.com/x")["authorization"], "token");
        assert!(client.headers_for("https://t4.rbxcdn.com/x").is_empty());
    }
}

#[cfg(test)]
mod preview_tests {
    use super::{MAX_PREVIEW, body_preview};

    #[test]
    fn previews_are_short_single_lines() {
        assert_eq!(body_preview(b""), "(empty)");
        assert_eq!(body_preview(b"  <Error>\n<Code>AccessDenied</Code></Error> "), "<Error> <Code>AccessDenied</Code></Error>");
        let long = "x".repeat(MAX_PREVIEW + 10);
        assert_eq!(body_preview(long.as_bytes()).chars().count(), MAX_PREVIEW + 3);
    }
}
