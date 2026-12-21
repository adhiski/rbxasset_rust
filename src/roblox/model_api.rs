use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use super::client::{RobloxClient, data_url, ensure_ok, json_i64, json_str, read_json};
use super::super::key::ApiKey;
use super::super::parser::mesh::{self, MeshData};

const ASSET_TYPE_IMAGE: i64 = 1;
const ASSET_TYPE_MESH: i64 = 4;
const ASSET_TYPE_MODEL: i64 = 10;
const ASSET_TYPE_PACKAGE: i64 = 40;

/// Asset types an avatar can wear, plus Model (10) for the character rigs.
/// T-Shirt 2, Hat 8, Shirt 11, Pants 12, Head 17, Face 18, Gear 19, Torso and limbs
/// 27-31, accessories 41-47, layered clothing 64-72, eyebrows and eyelashes
/// 76-77, DynamicHead 79.
/// Wearables and body parts, plus animations for the avatar editor's preview:
/// Animation (24), the avatar animation packs (48-56), emotes (61) and moods (78).
const AVATAR_ITEM_TYPES: &[i64] = &[
    2, 8, 10, 11, 12, 17, 18, 19, 24, 27, 28, 29, 30, 31, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50,
    51, 52, 53, 54, 55, 56, 61, 64, 65, 66, 67, 68, 69, 70, 71, 72, 76, 77, 78, 79,
];

const ASSET_TYPE_HEAD: i64 = 17;
const ASSET_TYPE_DYNAMIC_HEAD: i64 = 79;

/// Downloads single assets (images, meshes, models) via the asset delivery API.
pub struct RobloxModelApi {
    client: RobloxClient,
}

impl RobloxModelApi {
    pub fn new(key: &ApiKey) -> Result<Self> {
        Ok(Self {
            client: RobloxClient::new(key)?,
        })
    }

    /// The asset's download info in a given `Roblox-AssetFormat` (e.g.
    /// `avatar_meshpart_head`), as Roblox's own avatar code asks for it.
    async fn request_asset_format(&self, asset_id: i64, format: &str) -> Result<Value> {
        let resp = self
            .client
            .get_with_header(
                &format!("https://apis.roblox.com/asset-delivery-api/v1/assetId/{asset_id}"),
                "roblox-assetformat",
                format,
            )
            .await?;
        let resp = ensure_ok(resp, "Asset not found!").await?;
        read_json(resp).await
    }

    pub async fn request_asset(&self, asset_id: i64) -> Result<Value> {
        let resp = self
            .client
            .get(&format!(
                "https://apis.roblox.com/asset-delivery-api/v1/assetId/{asset_id}"
            ))
            .await?;
        let resp = ensure_ok(resp, "Asset not found!").await?;
        read_json(resp).await
    }

    /// Looks up the asset, checks its type, and downloads its file.
    async fn download_asset(&self, asset_id: i64, allowed: &[i64], err: &str) -> Result<Vec<u8>> {
        let asset = self.request_asset(asset_id).await?;
        if !allowed.contains(&json_i64(&asset, "assetTypeId")?) {
            bail!("{err}");
        }
        let location = json_str(&asset, "location")?;
        if location.trim().is_empty() {
            bail!("Asset download URL is not available! Please try again later...");
        }
        self.client.get_bytes(location).await
    }

    pub async fn rbxm_file(&self, model_id: i64) -> Result<String> {
        let file = self
            .download_asset(
                model_id,
                &[ASSET_TYPE_PACKAGE, ASSET_TYPE_MODEL],
                "Asset cant be downloaded!",
            )
            .await?;
        Ok(data_url("binary/octet-stream", &file))
    }

    /// An avatar item's .rbxm (accessory, clothing, face, body part, head)
    /// and its asset type id.
    pub async fn avatar_item_file(&self, asset_id: i64) -> Result<(String, i64)> {
        let (file, asset_type) = self.avatar_item_bytes(asset_id).await?;
        Ok((data_url("binary/octet-stream", &file), asset_type))
    }

    /// [`Self::avatar_item_file`] as raw .rbxm bytes.
    pub async fn avatar_item_bytes(&self, asset_id: i64) -> Result<(Vec<u8>, i64)> {
        let asset = self.request_asset(asset_id).await?;
        let asset_type = json_i64(&asset, "assetTypeId")?;
        if !AVATAR_ITEM_TYPES.contains(&asset_type) {
            bail!("This asset is not an avatar item!");
        }
        // Heads come as a legacy SpecialMesh by default. Dynamic heads then
        // lose their real mesh, face texture and cage; the MeshPart format has
        // them (it is what Roblox's avatar code asks for).
        let asset = if asset_type == ASSET_TYPE_HEAD || asset_type == ASSET_TYPE_DYNAMIC_HEAD {
            self.request_asset_format(asset_id, "avatar_meshpart_head").await.unwrap_or(asset)
        } else {
            asset
        };
        let location = json_str(&asset, "location")?;
        if location.trim().is_empty() {
            bail!("Asset download URL is not available! Please try again later...");
        }
        let file = self.client.get_bytes(location).await?;
        Ok((file, asset_type))
    }

    pub async fn mesh_file(&self, mesh_id: i64) -> Result<String> {
        let file = self
            .download_asset(mesh_id, &[ASSET_TYPE_MESH], "Mesh cant be downloaded!")
            .await?;
        let mesh = mesh::parse(&file)?;
        Ok(data_url("text/plain", mesh_to_obj(&mesh)?.as_bytes()))
    }

    /// Does not check the asset's type: textures come as more than just Image
    /// assets (the Korblox legs, for one), so what counts is that the file is
    /// a picture.
    pub async fn image_file(&self, image_id: i64) -> Result<String> {
        let asset = self.request_asset(image_id).await?;
        let location = json_str(&asset, "location")?;
        if location.trim().is_empty() {
            bail!("Image download URL is not available! Please try again later...");
        }
        let file = self.client.get_bytes(location).await?;
        let Some(mime) = image_mime(&file) else {
            bail!("Image cant be downloaded!");
        };
        Ok(data_url(mime, &file))
    }

    /// Turns `rbxassetid://<id>` into `mesh/<id>` or `image/<id>` (empty for other types).
    pub async fn parse_rbx_asset_id(&self, url: &str) -> Result<String> {
        let id = url
            .split("rbxassetid://")
            .nth(1)
            .ok_or_else(|| anyhow!("Bad Request"))?;
        let asset_id: i64 = id.trim().parse().map_err(|_| anyhow!("Bad Request"))?;

        let asset_type = json_i64(&self.request_asset(asset_id).await?, "assetTypeId")?;
        Ok(match asset_type {
            ASSET_TYPE_MESH => format!("mesh/{id}"),
            ASSET_TYPE_IMAGE => format!("image/{id}"),
            _ => String::new(),
        })
    }
}

/// The image type of a file by its first bytes, or None when it is no picture.
fn image_mime(file: &[u8]) -> Option<&'static str> {
    if file.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if file.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if file.len() > 12 && &file[..4] == b"RIFF" && &file[8..12] == b"WEBP" {
        Some("image/webp")
    } else if file.starts_with(b"GIF8") {
        Some("image/gif")
    } else if file.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

/// Writes the highest-detail LOD of a mesh as a Wavefront OBJ.
fn mesh_to_obj(mesh: &MeshData) -> Result<String> {
    let mut lines = vec!["o Mesh".to_string()];

    for v in mesh.vertices.as_chunks::<3>().0 {
        lines.push(format!("v {} {} {}", v[0], v[1], v[2]));
    }
    lines.push(String::new());

    for n in mesh.normals.as_chunks::<3>().0 {
        lines.push(format!("vn {} {} {}", n[0], n[1], n[2]));
    }
    lines.push(String::new());

    for uv in mesh.uvs.as_chunks::<2>().0 {
        lines.push(format!("vt {} {}", uv[0], uv[1]));
    }
    lines.push(String::new());

    let lod_start = *mesh.lods.first().unwrap_or(&0) as usize * 3;
    let lod_end = *mesh.lods.get(1).unwrap_or(&0) as usize * 3;
    let faces = mesh
        .faces
        .get(lod_start..lod_end)
        .ok_or_else(|| anyhow!("Invalid mesh: LOD range is outside the face list"))?;

    for f in faces.as_chunks::<3>().0 {
        let (a, b, c) = (f[0] + 1, f[1] + 1, f[2] + 1);
        lines.push(format!("f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}"));
    }

    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_pictures_by_their_first_bytes() {
        assert_eq!(image_mime(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(image_mime(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(image_mime(b"<roblox xml"), None);
    }

    #[test]
    fn writes_obj_using_first_lod() {
        let mesh = MeshData {
            vertices: vec![0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
            normals: vec![0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0],
            uvs: vec![0.0, 1.0, 0.25, 0.75, 1.0, 0.0],
            faces: vec![0, 1, 2, 2, 1, 0],
            lods: vec![0, 1],
            ..Default::default()
        };

        let obj = mesh_to_obj(&mesh).unwrap();
        assert_eq!(
            obj,
            "o Mesh\n\
             v 0 0.5 1\nv 2 3 4\nv 5 6 7\n\n\
             vn 0 1 0\nvn 0 1 0\nvn 0 1 0\n\n\
             vt 0 1\nvt 0.25 0.75\nvt 1 0\n\n\
             f 1/1/1 2/2/2 3/3/3"
        );
    }
}
