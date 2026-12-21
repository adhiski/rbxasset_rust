use std::io::{Cursor, Write};

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::client::{
    RobloxClient, data_url, ensure_ok, hash_url, json_array, json_f32, json_i64, json_str, read_json,
};
use super::super::key::ApiKey;
use super::model_api::RobloxModelApi;

/// A texture referenced by a 3D thumbnail: its CDN hash and download URL.
struct Texture {
    hash: String,
    url: String,
}

/// URLs of the OBJ/MTL/textures that make up a 3D thumbnail.
struct MeshRefs {
    obj: String,
    mtl: String,
    textures: Vec<Texture>,
    /// Negated AABB max, written to `pos.txt` for items and bundles.
    pos: Option<[f32; 3]>,
}

/// Files added to a character zip under `rig/`, for placing bones at the
/// avatar's real joints: the avatar's config, the character rig model and
/// the body parts it wears.
struct RigFiles {
    files: Vec<(String, Vec<u8>)>,
}

const ASSET_TYPE_DYNAMIC_HEAD: i64 = 79;

/// Roblox's R6 and R15 character rigs (the Motor6Ds and RigAttachments), the
/// model the avatar editor reads its rigs from.
const RIG_MODEL_ID: i64 = 11829118051;

/// Head 17, Torso 27, Right Arm 28, Left Arm 29, Left Leg 30, Right Leg 31,
/// DynamicHead 79: the body parts, which move the rig's joints to fit them.
const BODY_PART_TYPES: &[i64] = &[17, 27, 28, 29, 30, 31, ASSET_TYPE_DYNAMIC_HEAD];

/// Hat 8, gear 19, accessories 41-47 (hair, face, neck, shoulder, front, back, waist),
/// 57-58 (ear, eye), layered clothing 64-72 and eyebrows/eyelashes 76-77:
/// their attachments say which part each one is on, so it follows that
/// part's bone.
const ACCESSORY_TYPES: &[i64] = &[8, 19, 41, 42, 43, 44, 45, 46, 47, 57, 58, 64, 65, 66, 67, 68, 69, 70, 71, 72, 76, 77];

/// Downloads avatars, catalog items and bundles as zipped OBJ models.
pub struct RobloxAssetApi {
    client: RobloxClient,
    /// For the .rbxm files of a character's rig.
    model: RobloxModelApi,
}

impl RobloxAssetApi {
    pub fn new(key: &ApiKey) -> Result<Self> {
        Ok(Self {
            client: RobloxClient::new(key)?,
            model: RobloxModelApi::new(key)?,
        })
    }

    /// Like [`Self::new`], but `catalog.roblox.com` requests use `catalog_key`.
    pub fn with_catalog_key(key: &ApiKey, catalog_key: &ApiKey) -> Result<Self> {
        Ok(Self {
            client: RobloxClient::new(key)?.with_catalog_key(catalog_key)?,
            model: RobloxModelApi::new(key)?,
        })
    }

    // ---- user -----------------------------------------------------------

    pub async fn user_id_by_username(&self, username: &str) -> Result<i64> {
        let payload = json!({
            "usernames": [username],
            "excludeBannedUsers": false,
        });

        let resp = self
            .client
            .post_json("https://users.roblox.com/v1/usernames/users", &payload)
            .await?;
        let data = read_json(resp).await?;

        let users = json_array(&data, "data")?;
        let first = users.first().ok_or_else(|| anyhow!("User not found!"))?;
        json_i64(first, "id")
    }

    /// Fetches the user's profile (fails if the user doesn't exist).
    pub async fn user_detail(&self, user_id: i64) -> Result<Value> {
        let resp = self
            .client
            .get(&format!("https://users.roblox.com/v1/users/{user_id}"))
            .await?;
        let resp = ensure_ok(resp, "User not found!").await?;
        let mut data = read_json(resp).await?;

        // The thumbnail is informational only; don't fail the download over it.
        let shot = self.user_shot(user_id).await.ok();
        if let Value::Object(map) = &mut data {
            map.insert("imageUrl".into(), shot.map_or(Value::Null, Value::String));
        }

        Ok(data)
    }

    pub async fn user_shot(&self, user_id: i64) -> Result<String> {
        let payload = json!([{
            "requestId": format!("{user_id}::Avatar:352x352:webp:regular"),
            "type": "Avatar",
            "targetId": user_id,
            "token": "",
            "format": "webp",
            "size": "352x352",
        }]);

        let resp = self
            .client
            .post_json("https://thumbnails.roblox.com/v1/batch", &payload)
            .await?;
        let data = read_json(resp).await?;

        let first = json_array(&data, "data")?
            .first()
            .ok_or_else(|| anyhow!("unexpected response: empty thumbnail batch"))?;
        Ok(json_str(first, "imageUrl")?.to_string())
    }

    pub async fn zip_user_by_username(&self, username: &str) -> Result<String> {
        let user_id = self.user_id_by_username(username).await?;
        self.user_detail(user_id).await?;

        let refs = self
            .mesh_refs(
                &format!("https://thumbnails.roblox.com/v1/users/avatar-3d?userId={user_id}"),
                false,
            )
            .await?;
        let rig = self.rig_files(user_id).await;
        self.zip_mesh(username, &refs, rig.as_ref()).await
    }

    pub async fn zip_user_by_id(&self, user_id: i64) -> Result<String> {
        self.user_detail(user_id).await?;

        let refs = self
            .mesh_refs(
                &format!("https://thumbnails.roblox.com/v1/users/avatar-3d?userId={user_id}"),
                false,
            )
            .await?;
        let rig = self.rig_files(user_id).await;
        self.zip_mesh(&user_id.to_string(), &refs, rig.as_ref()).await
    }

    /// The `rig/` files of a character zip: `avatar.json` (Roblox's avatar:
    /// body type, scales, assets), `rig.rbxm` (the R6/R15 rigs) and
    /// `<asset id>.rbxm` for each body part and accessory worn. None when the
    /// avatar, the rig or a body part cannot be had: the zip is still made, and
    /// bones are then guessed from the shape of the body. An accessory that
    /// cannot be had is left out (it then follows the part nearest to it).
    async fn rig_files(&self, user_id: i64) -> Option<RigFiles> {
        let avatar = self
            .client
            .get_public_json(&format!("https://avatar.roblox.com/v2/avatar/users/{user_id}/avatar"))
            .await
            .ok()?;
        self.rig_files_from(avatar).await
    }

    /// The `rig/` files of a bundle's outfit zip, from Roblox's outfit details.
    async fn outfit_rig_files(&self, outfit_id: i64) -> Option<RigFiles> {
        let outfit = self
            .client
            .get_public_json(&format!("https://avatar.roblox.com/v3/outfits/{outfit_id}/details"))
            .await
            .ok()?;
        self.rig_files_from(outfit).await
    }

    async fn rig_files_from(&self, mut avatar: Value) -> Option<RigFiles> {
        // Outfit details use `scale` (singular) while user avatars use `scales`.
        if let Value::Object(map) = &mut avatar {
            if !map.contains_key("scales") {
                if let Some(scale) = map.get("scale").cloned() {
                    map.insert("scales".to_string(), scale);
                }
            }
        }

        let assets = avatar.get("assets").and_then(Value::as_array)?;
        let of_types = |types: &[i64]| -> Vec<i64> {
            assets
                .iter()
                .filter(|a| {
                    a.get("assetType")
                        .and_then(|t| t.get("id"))
                        .and_then(Value::as_i64)
                        .is_some_and(|t| types.contains(&t))
                })
                .filter_map(|a| a.get("id").and_then(Value::as_i64))
                .collect()
        };
        let body_parts = of_types(BODY_PART_TYPES);
        let accessories = of_types(ACCESSORY_TYPES);

        let mut files = vec![("rig/avatar.json".to_string(), serde_json::to_vec(&avatar).ok()?)];
        let (rig, _) = self.model.avatar_item_bytes(RIG_MODEL_ID).await.ok()?;
        files.push(("rig/rig.rbxm".to_string(), rig));
        for id in body_parts {
            let (file, _) = self.model.avatar_item_bytes(id).await.ok()?;
            files.push((format!("rig/{id}.rbxm"), file));
        }
        for id in accessories {
            if let Ok((file, _)) = self.model.avatar_item_bytes(id).await {
                files.push((format!("rig/{id}.rbxm"), file));
            }
        }
        Some(RigFiles { files })
    }

    // ---- item -----------------------------------------------------------

    pub async fn item_detail(&self, item_id: i64) -> Result<Value> {
        let resp = self
            .client
            .get(&format!(
                "https://catalog.roblox.com/v1/catalog/items/{item_id}/details?itemType=Asset"
            ))
            .await?;
        let resp = ensure_ok(resp, "Item not found!").await?;
        read_json(resp).await
    }

    pub async fn zip_item(&self, item_id: i64) -> Result<String> {
        self.item_detail(item_id).await?;

        let refs = self
            .mesh_refs(
                &format!("https://thumbnails.roblox.com/v1/assets-thumbnail-3d?assetId={item_id}"),
                true,
            )
            .await?;
        self.zip_mesh(&item_id.to_string(), &refs, None).await
    }

    // ---- bundle ---------------------------------------------------------

    pub async fn bundle_detail(&self, bundle_id: i64) -> Result<Value> {
        let data = self
            .client
            .get_json(&format!(
                "https://catalog.roblox.com/v1/bundles/details?bundleIds[]={bundle_id}"
            ))
            .await?;

        data.as_array()
            .and_then(|arr| arr.first())
            .cloned()
            .ok_or_else(|| anyhow!("Bundle not found!"))
    }

    /// The ID of the bundle's `UserOutfit` item, which is what gets rendered in 3D.
    pub async fn bundle_outfit_id(&self, bundle_id: i64) -> Result<i64> {
        let bundle = self.bundle_detail(bundle_id).await?;

        let outfit = json_array(&bundle, "items")?
            .iter()
            .find(|item| item.get("type").and_then(Value::as_str) == Some("UserOutfit"))
            .ok_or_else(|| anyhow!("Bundle has no outfit!"))?;
        json_i64(outfit, "id")
    }

    pub async fn zip_bundle(&self, bundle_id: i64) -> Result<String> {
        let bundle = self.bundle_detail(bundle_id).await?;

        // Roblox's 3D render of a dynamic head bundle's outfit points at a file
        // its CDN refuses (403), so such a bundle is its head: the head's own
        // 3D thumbnail has the face on it.
        if bundle.get("bundleType").and_then(Value::as_str) == Some("DynamicHead") {
            let head = json_array(&bundle, "items")?
                .iter()
                .find(|item| item.get("assetType").and_then(Value::as_i64) == Some(ASSET_TYPE_DYNAMIC_HEAD))
                .ok_or_else(|| anyhow!("Bundle has no head!"))?;
            let head_id = json_i64(head, "id")?;
            let refs = self
                .mesh_refs(
                    &format!("https://thumbnails.roblox.com/v1/assets-thumbnail-3d?assetId={head_id}"),
                    true,
                )
                .await?;
            return self.zip_mesh(&bundle_id.to_string(), &refs, None).await;
        }

        let outfit_id = self.bundle_outfit_id(bundle_id).await?;

        let refs = self
            .mesh_refs(
                &format!("https://thumbnails.roblox.com/v1/users/outfit-3d?outfitId={outfit_id}"),
                true,
            )
            .await?;
        let rig = self.outfit_rig_files(outfit_id).await;
        self.zip_mesh(&bundle_id.to_string(), &refs, rig.as_ref()).await
    }

    // ---- shared ---------------------------------------------------------

    /// Resolves a 3D-thumbnail endpoint to the CDN URLs of its OBJ, MTL and textures.
    async fn mesh_refs(&self, thumbnail_api: &str, with_pos: bool) -> Result<MeshRefs> {
        let batch = self.client.get_json(thumbnail_api).await?;

        let Some(mesh_url) = batch
            .get("imageUrl")
            .and_then(Value::as_str)
            .filter(|u| !u.trim().is_empty())
        else {
            let state = batch
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("Unknown");
            bail!("3D thumbnail is not available (state: {state}), try again later");
        };

        let mesh = self.client.get_json(mesh_url).await?;

        let textures = json_array(&mesh, "textures")?
            .iter()
            .map(|t| {
                let hash = t
                    .as_str()
                    .ok_or_else(|| anyhow!("unexpected response: texture is not a string"))?;
                Ok(Texture {
                    hash: hash.to_string(),
                    url: hash_url(hash),
                })
            })
            .collect::<Result<Vec<_>>>()?;

        let pos = if with_pos {
            let max = mesh
                .get("aabb")
                .and_then(|a| a.get("max"))
                .ok_or_else(|| anyhow!("unexpected response: missing field 'aabb.max'"))?;
            Some([
                -json_f32(max, "x")?,
                -json_f32(max, "z")?,
                -json_f32(max, "y")?,
            ])
        } else {
            None
        };

        Ok(MeshRefs {
            obj: hash_url(json_str(&mesh, "obj")?),
            mtl: hash_url(json_str(&mesh, "mtl")?),
            textures,
            pos,
        })
    }

    /// Downloads the OBJ, MTL and textures and packs them into a base64 zip data URL.
    ///
    /// Texture hashes in the MTL are rewritten to `<name>_Tex<N>.png`.
    async fn zip_mesh(&self, name: &str, refs: &MeshRefs, rig: Option<&RigFiles>) -> Result<String> {
        let obj = self.client.get_text(&refs.obj).await?;
        let mut mtl = self.client.get_text(&refs.mtl).await?;

        let tex_names: Vec<String> = (1..=refs.textures.len())
            .map(|i| format!("{name}_Tex{i}.png"))
            .collect();

        for (tex, tex_name) in refs.textures.iter().zip(&tex_names) {
            mtl = mtl.replace(&tex.hash, tex_name);
        }

        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();

        for (tex, tex_name) in refs.textures.iter().zip(&tex_names) {
            let data = self.client.get_bytes(&tex.url).await?;
            zip.start_file(tex_name.as_str(), options)?;
            zip.write_all(&data)?;
        }

        zip.start_file(format!("{name}.obj"), options)?;
        zip.write_all(obj.as_bytes())?;

        zip.start_file(format!("{name}.mtl"), options)?;
        zip.write_all(mtl.as_bytes())?;

        if let Some([x, y, z]) = refs.pos {
            zip.start_file("pos.txt", options)?;
            zip.write_all(format!("{x}\n{y}\n{z}").as_bytes())?;
        }

        for (path, data) in rig.map_or(&[][..], |r| &r.files[..]) {
            zip.start_file(path.as_str(), options)?;
            zip.write_all(data)?;
        }

        let bytes = zip.finish()?.into_inner();
        Ok(data_url("application/zip", &bytes))
    }
}
