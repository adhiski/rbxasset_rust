//! Sample use of the rbxasset_rust library.
//!
//! Run it with your key in an environment variable (PowerShell):
//!   $env:RBX_KEY = "YOUR_KEY::api"     # or "YOUR_KEY::auth"
//!   cargo run --example sample
//!
//! Every library call returns a base64 `data:` URL. This sample decodes each
//! one and writes it to `out/`. Change the IDs below to the assets you want.

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;

/// Turns `data:<mime>;base64,<payload>` into raw bytes.
fn decode_data_url(data_url: &str) -> Result<Vec<u8>> {
    let (_, payload) = data_url
        .split_once(";base64,")
        .ok_or_else(|| anyhow!("not a base64 data URL"))?;
    Ok(BASE64.decode(payload)?)
}

fn save(name: &str, data_url: &str) -> Result<()> {
    std::fs::create_dir_all("out")?;
    let bytes = decode_data_url(data_url)?;
    let path = format!("out/{name}");
    std::fs::write(&path, &bytes)?;
    println!("saved {path} ({} bytes)", bytes.len());
    Ok(())
}

/// Runs one download and reports a failure without stopping the others.
async fn try_save(name: &str, result: Result<String>) {
    match result.and_then(|url| save(name, &url)) {
        Ok(()) => {}
        Err(err) => eprintln!("{name} failed: {err:#}"),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let key = std::env::var("RBX_KEY").context("set RBX_KEY to <KEY>::api or <KEY>::auth")?;

    // Example IDs: replace them with real asset IDs.
    let image_id = 1818;
    let mesh_id = 1818;
    let model_id = 1818;
    let item_id = 1818;
    let bundle_id = 192;
    let user_id = 1;

    // 1. Image -> .png
    try_save("image.png", rbxasset_rust::image(&key, image_id).await).await;

    // 2. Mesh -> .obj
    try_save("mesh.obj", rbxasset_rust::mesh(&key, mesh_id).await).await;

    // 3. Model -> .rbxm
    try_save("model.rbxm", rbxasset_rust::model(&key, model_id).await).await;

    // 4. Item, bundle and character -> .zip
    try_save("item.zip", rbxasset_rust::item(&key, item_id).await).await;
    try_save("bundle.zip", rbxasset_rust::bundle(&key, bundle_id).await).await;
    try_save("character_by_id.zip", rbxasset_rust::character_by_id(&key, user_id).await).await;
    try_save(
        "character_by_name.zip",
        rbxasset_rust::character_by_username(&key, "Roblox").await,
    )
    .await;

    // 5. rbxassetid:// -> "<mesh/image>/<asset_id>" (plain text, not a data URL)
    match rbxasset_rust::rbx_asset(&key, "rbxassetid://1818").await {
        Ok(kind) => println!("rbxassetid://1818 resolves to {kind}"),
        Err(err) => eprintln!("rbx_asset failed: {err:#}"),
    }

    // 6. Lower level: build the API client once and reuse it.
    let api_key = rbxasset_rust::ApiKey::parse(&key)?;
    let model_api = rbxasset_rust::RobloxModelApi::new(&api_key)?;
    try_save("image_again.png", model_api.image_file(image_id).await).await;

    Ok(())
}
