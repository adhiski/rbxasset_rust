//! rbxasset_rust as a library / drop-in module.
//!
//! Use it from another Rust project in one of two ways:
//!
//! 1. As a `mod` (no extra crate), pointing at this file:
//!    ```ignore
//!    #[path = "D:/from_documentsfoldwin/codes_folder/rbxasset_rust/src/lib.rs"]
//!    mod rbxasset;
//!    ```
//!    or copy the `src` folder into your project as `src/rbxasset/`, rename
//!    this file to `mod.rs`, and write `mod rbxasset;`.
//!    Your Cargo.toml then needs: anyhow, base64, reqwest (json, gzip, brotli,
//!    deflate), serde_json and zip (deflate).
//!
//! 2. As a crate dependency:
//!    ```toml
//!    rbxasset_rust = { path = "D:/from_documentsfoldwin/codes_folder/rbxasset_rust" }
//!    ```
//!
//! Every function returns the same output the CLI prints: a base64 `data:` URL
//! (or `<mesh/image>/<asset_id>` for [`rbx_asset`]).
//! `key` uses the CLI format: `<KEY>::api` or `<KEY>::auth`.
#![allow(dead_code, unused_imports)]

pub mod key;
pub mod parser;
pub mod roblox;

use anyhow::Result;

pub use key::{ApiKey, KeyType};
pub use roblox::{RobloxAssetApi, RobloxModelApi};

fn asset_api(key: &str) -> Result<RobloxAssetApi> {
    RobloxAssetApi::new(&ApiKey::parse(key)?)
}

fn model_api(key: &str) -> Result<RobloxModelApi> {
    RobloxModelApi::new(&ApiKey::parse(key)?)
}

/// Bundle .zip as `data:application/zip;base64,...`.
pub async fn bundle(key: &str, bundle_id: i64) -> Result<String> {
    asset_api(key)?.zip_bundle(bundle_id).await
}

/// Character .zip by user ID as `data:application/zip;base64,...`.
pub async fn character_by_id(key: &str, user_id: i64) -> Result<String> {
    asset_api(key)?.zip_user_by_id(user_id).await
}

/// Character .zip by username as `data:application/zip;base64,...`.
pub async fn character_by_username(key: &str, username: &str) -> Result<String> {
    asset_api(key)?.zip_user_by_username(username).await
}

/// [`bundle`], with `catalog_key` (same format as `key`) used for the
/// catalog.roblox.com lookup instead of `key`.
pub async fn bundle_with_catalog_key(key: &str, catalog_key: &str, bundle_id: i64) -> Result<String> {
    RobloxAssetApi::with_catalog_key(&ApiKey::parse(key)?, &ApiKey::parse(catalog_key)?)?
        .zip_bundle(bundle_id)
        .await
}

/// [`item`], with `catalog_key` (same format as `key`) used for the
/// catalog.roblox.com lookup instead of `key`.
pub async fn item_with_catalog_key(key: &str, catalog_key: &str, item_id: i64) -> Result<String> {
    RobloxAssetApi::with_catalog_key(&ApiKey::parse(key)?, &ApiKey::parse(catalog_key)?)?
        .zip_item(item_id)
        .await
}

/// Item .zip as `data:application/zip;base64,...`.
pub async fn item(key: &str, item_id: i64) -> Result<String> {
    asset_api(key)?.zip_item(item_id).await
}

/// Image .png as `data:image/png;base64,...`.
pub async fn image(key: &str, image_id: i64) -> Result<String> {
    model_api(key)?.image_file(image_id).await
}

/// Mesh .obj as `data:text/plain;base64,...`.
pub async fn mesh(key: &str, mesh_id: i64) -> Result<String> {
    model_api(key)?.mesh_file(mesh_id).await
}

/// Model .rbxm as `data:binary/octet-stream;base64,...`.
pub async fn model(key: &str, model_id: i64) -> Result<String> {
    model_api(key)?.rbxm_file(model_id).await
}

/// Avatar item .rbxm as `data:binary/octet-stream;base64,...`, with its asset type id.
pub async fn avatar_item(key: &str, asset_id: i64) -> Result<(String, i64)> {
    model_api(key)?.avatar_item_file(asset_id).await
}

/// Parses `rbxassetid://<id>` into `<mesh/image>/<asset_id>`.
pub async fn rbx_asset(key: &str, asset_url: &str) -> Result<String> {
    model_api(key)?.parse_rbx_asset_id(asset_url).await
}
