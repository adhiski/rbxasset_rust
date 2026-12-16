use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Response, StatusCode};
use serde_json::Value;

use super::super::key::ApiKey;

/// Shared HTTP client that sends the user's key on every request.
pub struct RobloxClient {
    http: Client,
}

impl RobloxClient {
    pub fn new(key: &ApiKey) -> Result<Self> {
        let mut value =
            HeaderValue::from_str(&key.value).context("API key contains invalid characters")?;
        value.set_sensitive(true);

        let mut headers = HeaderMap::new();
        headers.insert(HeaderName::from_static(key.header_name()), value);

        let http = Client::builder()
            .default_headers(headers)
            .build()
            .context("failed to build HTTP client")?;

        Ok(Self { http })
    }

    pub async fn get(&self, url: &str) -> Result<Response> {
        self.http
            .get(url)
            .send()
            .await
            .context("network request failed")
    }

    pub async fn post_json(&self, url: &str, body: &Value) -> Result<Response> {
        self.http
            .post(url)
            .json(body)
            .send()
            .await
            .context("network request failed")
    }

    /// GET a URL and parse the body as JSON (status is not checked).
    pub async fn get_json(&self, url: &str) -> Result<Value> {
        read_json(self.get(url).await?).await
    }

    /// GET a URL and return its body as text, failing on non-success status.
    pub async fn get_text(&self, url: &str) -> Result<String> {
        let resp = self.get(url).await?.error_for_status()?;
        Ok(resp.text().await?)
    }

    /// GET a URL and return its body as bytes, failing on non-success status.
    pub async fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let resp = self.get(url).await?.error_for_status()?;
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
