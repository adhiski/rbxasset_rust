use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use super::client::{RobloxClient, data_url, ensure_ok, json_i64, json_str, read_json};
use super::super::key::ApiKey;
use super::super::parser::mesh::{self, MeshData};

const ASSET_TYPE_IMAGE: i64 = 1;
const ASSET_TYPE_MESH: i64 = 4;
const ASSET_TYPE_MODEL: i64 = 10;
const ASSET_TYPE_PACKAGE: i64 = 40;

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
        self.client.get_bytes(json_str(&asset, "location")?).await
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

    pub async fn mesh_file(&self, mesh_id: i64) -> Result<String> {
        let file = self
            .download_asset(mesh_id, &[ASSET_TYPE_MESH], "Mesh cant be downloaded!")
            .await?;
        let mesh = mesh::parse(&file)?;
        Ok(data_url("text/plain", mesh_to_obj(&mesh)?.as_bytes()))
    }

    pub async fn image_file(&self, image_id: i64) -> Result<String> {
        let file = self
            .download_asset(image_id, &[ASSET_TYPE_IMAGE], "Image cant be downloaded!")
            .await?;
        Ok(data_url("image/png", &file))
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
