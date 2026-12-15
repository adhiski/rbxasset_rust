use anyhow::{Result, bail};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyType {
    /// Sent as the `x-api-key` header.
    ApiKey,
    /// Sent as the `Authorization` header.
    AuthKey,
}

#[derive(Debug, Clone)]
pub struct ApiKey {
    pub value: String,
    pub kind: KeyType,
}

impl ApiKey {
    /// Parses `<KEY>::<api|auth>`. Anything other than `auth` is treated as an API key.
    pub fn parse(key: &str) -> Result<Self> {
        let parts: Vec<&str> = key.split("::").collect();
        if parts.len() < 2 {
            bail!("Invalid API Key or Auth Key");
        }

        Ok(Self {
            value: parts[0].to_string(),
            kind: if parts[1] == "auth" {
                KeyType::AuthKey
            } else {
                KeyType::ApiKey
            },
        })
    }

    /// HTTP header the key is sent in (header names are case-insensitive).
    pub fn header_name(&self) -> &'static str {
        match self.kind {
            KeyType::AuthKey => "authorization",
            KeyType::ApiKey => "x-api-key",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_key_types() {
        let k = ApiKey::parse("abc::auth").unwrap();
        assert_eq!(k.value, "abc");
        assert_eq!(k.kind, KeyType::AuthKey);
        assert_eq!(k.header_name(), "authorization");

        let k = ApiKey::parse("abc::api").unwrap();
        assert_eq!(k.kind, KeyType::ApiKey);
        assert_eq!(k.header_name(), "x-api-key");

        assert!(ApiKey::parse("abc").is_err());
    }
}
