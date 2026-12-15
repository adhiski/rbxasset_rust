mod header;
mod key;
mod parser;
mod roblox;

use std::process::ExitCode;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};

use key::ApiKey;
use roblox::{RobloxAssetApi, RobloxModelApi};

#[derive(Parser)]
#[command(name = "rbxasset-cli", version, about = header::main_head(false))]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct KeyArg {
    /// Your Roblox API Key or Auth Key (e.g. XXXXX::<auth/api>)
    #[arg(long = "key")]
    key: String,
}

#[derive(Subcommand)]
enum Command {
    /// Download roblox bundle on your shell
    Bundle {
        #[command(flatten)]
        key: KeyArg,
        /// Bundle ID
        #[arg(long, default_value_t = 0)]
        bundle_id: i64,
    },
    /// Download roblox character on your shell
    Character {
        #[command(flatten)]
        key: KeyArg,
        /// User ID
        #[arg(long, default_value_t = 0)]
        user_id: i64,
        /// Username
        #[arg(long, default_value = "")]
        username: String,
    },
    /// Download roblox image on your shell
    Image {
        #[command(flatten)]
        key: KeyArg,
        /// Image ID
        #[arg(long, default_value_t = 0)]
        image_id: i64,
    },
    /// Download roblox item on your shell
    Item {
        #[command(flatten)]
        key: KeyArg,
        /// Item ID
        #[arg(long, default_value_t = 0)]
        item_id: i64,
    },
    /// Download roblox mesh on your shell
    Mesh {
        #[command(flatten)]
        key: KeyArg,
        /// Mesh ID
        #[arg(long, default_value_t = 0)]
        mesh_id: i64,
    },
    /// Download roblox model on your shell
    Model {
        #[command(flatten)]
        key: KeyArg,
        /// Model ID
        #[arg(long, default_value_t = 0)]
        model_id: i64,
    },
    /// Parse roblox assetid on your shell
    RbxAsset {
        #[command(flatten)]
        key: KeyArg,
        /// RbxAsset Url (e.g. rbxassetid://xxxxx)
        #[arg(long, default_value = "")]
        asset_url: String,
    },
}

async fn run(command: Command) -> Result<String> {
    match command {
        Command::Bundle { key, bundle_id } => {
            RobloxAssetApi::new(&ApiKey::parse(&key.key)?)?
                .zip_bundle(bundle_id)
                .await
        }
        Command::Character {
            key,
            user_id,
            username,
        } => {
            let api = RobloxAssetApi::new(&ApiKey::parse(&key.key)?)?;
            if user_id > 0 {
                api.zip_user_by_id(user_id).await
            } else {
                api.zip_user_by_username(&username).await
            }
        }
        Command::Image { key, image_id } => {
            RobloxModelApi::new(&ApiKey::parse(&key.key)?)?
                .image_file(image_id)
                .await
        }
        Command::Item { key, item_id } => {
            RobloxAssetApi::new(&ApiKey::parse(&key.key)?)?
                .zip_item(item_id)
                .await
        }
        Command::Mesh { key, mesh_id } => {
            RobloxModelApi::new(&ApiKey::parse(&key.key)?)?
                .mesh_file(mesh_id)
                .await
        }
        Command::Model { key, model_id } => {
            RobloxModelApi::new(&ApiKey::parse(&key.key)?)?
                .rbxm_file(model_id)
                .await
        }
        Command::RbxAsset { key, asset_url } => {
            RobloxModelApi::new(&ApiKey::parse(&key.key)?)?
                .parse_rbx_asset_id(&asset_url)
                .await
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().collect();

    // No arguments: show help.
    if args.len() < 2 {
        args.push("--help".to_string());
    }

    // Show the logo on help.
    if args.iter().skip(1).any(|a| a == "--help") {
        println!("{}", header::main_head(true));
    }

    let cli = Cli::parse_from(args);

    match run(cli.command).await {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err:#}");
            ExitCode::FAILURE
        }
    }
}
