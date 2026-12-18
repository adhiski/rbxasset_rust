# Roblox Asset Downloader
RbxAsset CLI is an open-source command-line tool for downloading and working with Roblox assets. Built with developers and creators in mind, RbxAsset CLI provides a simple and efficient way to fetch Roblox assets directly from the command line, making it useful for character downloader or maybe asset downloader like mesh or rbxm.

This is the Rust rewrite of the original C# tool. The commands, flags and output format are the same.

## Building
Requires a recent stable Rust toolchain (edition 2024).
```sh
cargo build --release
# binary: target/release/rbxasset-cli(.exe)
```
`build.sh` builds release binaries for Windows x64, Linux x64 and Linux arm64 (cross-compiling needs the matching Rust targets and linkers installed).

Run the tests with:
```sh
cargo test
```

## Output
Results are written to stdout as a base64 `data:` URL. Errors go to stderr and the process exits with code 1.

## Example Usage
- Help:
```sh
rbxasset-cli --help
```
- Getting Character by Username .zip (Base64 -> `data:application/zip;base64,<data>`):
```sh
rbxasset-cli character --key <KEY>::<api/auth> --username <username>
```
- Getting Character by UserId .zip (Base64 -> `data:application/zip;base64,<data>`):
```sh
rbxasset-cli character --key <KEY>::<api/auth> --user-id <user_id>
```

A character .zip also has a `rig/` folder, for putting bones at the avatar's real joints: `avatar.json` (Roblox's avatar: body type, scales, assets), `rig.rbxm` (Roblox's R6 and R15 character rigs) and `<asset_id>.rbxm` for each body part and accessory the avatar wears. The folder is left out when the avatar, the rig or a body part cannot be downloaded; an accessory that cannot be downloaded is just missing from it.
- Getting Item .zip (Base64 -> `data:application/zip;base64,<data>`):
```sh
rbxasset-cli item --key <KEY>::<api/auth> --item-id <item_id>
```
- Getting Bundle .zip (Base64 -> `data:application/zip;base64,<data>`):
```sh
rbxasset-cli bundle --key <KEY>::<api/auth> --bundle-id <bundle_id>
```
- Getting Rbxm File .rbxm (Base64 -> `data:binary/octet-stream;base64,<data>`):
```sh
rbxasset-cli model --key <KEY>::<api/auth> --model-id <model_id>
```
- Parse RbxAssetUrl to AssetType and the AssetId (string -> `<mesh/image>/<asset_id>`):
```sh
rbxasset-cli rbx-asset --key <KEY>::<api/auth> --asset-url rbxassetid://<asset_id>
```
- Getting Image Asset .png (Base64 -> `data:image/png;base64,<data>`):
```sh
rbxasset-cli image --key <KEY>::<api/auth> --image-id <asset_id>
```
- Getting Mesh Asset .obj (Base64 -> `data:text/plain;base64,<data>`):
```sh
rbxasset-cli mesh --key <KEY>::<api/auth> --mesh-id <mesh_id>
```

## Contributors
<a href="https://github.com/adhiski/rbxasset_rust/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=adhiski/rbxasset_rust" />
</a>

Made with [contrib.rocks](https://contrib.rocks).

## Donate Us
If RbxAsset CLI is useful to you, consider supporting its development! Your support helps us maintain the project, improve existing features, fix bugs, and continue building useful open-source tools for the community. Every contribution, whether it's a sponsorship, donation, or simply sharing the project, is greatly appreciated.

[![Patreon](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fwww.patreon.com%2Fapi%2Fcampaigns%2F15749420&query=data.attributes.patron_count&suffix=%20Patrons&color=FF5441&label=Patreon&logo=Patreon&logoColor=FF5441&style=for-the-badge)](https://patreon.com/Faizdzn)