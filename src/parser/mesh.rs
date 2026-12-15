//! Roblox `.mesh` parser (versions 1.00 through 7.00).

use anyhow::{Context, Result, anyhow, bail, ensure};

use super::byte_reader::ByteReader;
use super::draco;

#[allow(dead_code)] // kept for completeness; the OBJ export doesn't use bones
#[derive(Debug, Clone, Default)]
pub struct Bone {
    pub name: String,
    /// Index into `MeshData::bones`.
    pub parent: Option<usize>,
    /// Index into `MeshData::bones`.
    pub lod_parent: Option<usize>,
    pub culling: f32,
    /// Position (0..3) followed by the 3x3 rotation matrix (3..12).
    pub cframe: [f32; 12],
}

#[allow(dead_code)] // tangents, colors and skinning are parsed but not exported to OBJ
#[derive(Debug, Clone, Default)]
pub struct MeshData {
    pub vertices: Vec<f32>,
    pub normals: Vec<f32>,
    pub uvs: Vec<f32>,
    pub faces: Vec<u32>,
    pub tangents: Vec<f32>,
    pub vertex_colors: Option<Vec<u8>>,
    pub skin_indices: Option<Vec<u16>>,
    pub skin_weights: Option<Vec<f32>>,
    /// Face offsets of each LOD level; `lods[0]..lods[1]` is the highest detail.
    pub lods: Vec<u32>,
    pub bones: Vec<Bone>,
}

pub fn parse(buffer: &[u8]) -> Result<MeshData> {
    let mut reader = ByteReader::new(buffer);
    ensure!(reader.string(8)? == "version ", "Invalid mesh file");

    let version = reader.string(4)?;
    match version.as_str() {
        "1.00" | "1.01" => parse_text(&String::from_utf8_lossy(buffer)),
        "2.00" | "3.00" | "3.01" | "4.00" | "4.01" | "5.00" => parse_bin(buffer, &version),
        "6.00" | "7.00" => parse_chunked(buffer, &version),
        _ => bail!("Unsupported mesh version '{version}'"),
    }
}

fn warn(msg: &str) {
    eprintln!("[RBXMeshParser] {msg}");
}

fn read_header(reader: &mut ByteReader, version: &str) -> Result<()> {
    ensure!(
        reader.string(12)? == format!("version {version}"),
        "Bad header"
    );

    let newline = reader.u8()?;
    let ok = newline == 0x0A || (newline == 0x0D && reader.u8()? == 0x0A);
    ensure!(ok, "Bad newline");
    Ok(())
}

fn parse_f32(s: &str) -> Result<f32> {
    s.trim()
        .parse()
        .with_context(|| format!("Invalid number '{s}' in mesh"))
}

// ---- version 1 (text) ---------------------------------------------------

fn parse_text(text: &str) -> Result<MeshData> {
    let mut lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    if lines.len() == 4 && lines[3].is_empty() {
        lines.pop(); // tolerate a trailing newline
    }
    ensure!(
        lines.len() == 3,
        "Invalid mesh version 1 file (Wrong amount of lines)"
    );

    let version = lines[0];
    let face_count: usize = lines[1]
        .trim()
        .parse()
        .context("Invalid mesh version 1 file (bad face count)")?;

    let data: String = lines[2].chars().filter(|c| !c.is_whitespace()).collect();
    ensure!(data.len() >= 2, "Length mismatch");
    let vectors: Vec<&str> = data[1..data.len() - 1].split("][").collect();
    ensure!(vectors.len() == face_count * 9, "Length mismatch");

    let scale = if version == "version 1.00" { 0.5 } else { 1.0 };
    let vertex_count = face_count * 3;

    let mut mesh = MeshData {
        vertices: vec![0.0; vertex_count * 3],
        normals: vec![0.0; vertex_count * 3],
        uvs: vec![0.0; vertex_count * 2],
        faces: (0..vertex_count as u32).collect(),
        lods: vec![0, face_count as u32],
        ..Default::default()
    };

    for i in 0..vertex_count {
        let n = i * 3;
        let vertex: Vec<&str> = vectors[n].split(',').collect();
        let normal: Vec<&str> = vectors[n + 1].split(',').collect();
        let uv: Vec<&str> = vectors[n + 2].split(',').collect();
        ensure!(
            vertex.len() >= 3 && normal.len() >= 3 && uv.len() >= 2,
            "Invalid mesh version 1 file (bad vector)"
        );

        for k in 0..3 {
            mesh.vertices[n + k] = parse_f32(vertex[k])? * scale;
            mesh.normals[n + k] = parse_f32(normal[k])?;
        }
        mesh.uvs[i * 2] = parse_f32(uv[0])?;
        mesh.uvs[i * 2 + 1] = parse_f32(uv[1])?;
    }

    Ok(mesh)
}

// ---- versions 2 to 5 (binary) -------------------------------------------

fn parse_bin(buffer: &[u8], version: &str) -> Result<MeshData> {
    let mut reader = ByteReader::new(buffer);
    read_header(&mut reader, version)?;

    let begin = reader.index();

    let header_size: usize;
    let vertex_size: usize;
    let mut face_size = 12usize;
    let mut lod_size = 4usize;
    let mut name_table_size = 0usize;
    let mut facs_data_size = 0usize;

    let mut lod_count = 0usize;
    let vertex_count: usize;
    let face_count: usize;
    let mut bone_count = 0usize;
    let mut subset_count = 0usize;

    if version == "2.00" {
        header_size = reader.u16_le()? as usize;
        ensure!(header_size >= 12, "Invalid header size {header_size}");

        vertex_size = reader.u8()? as usize;
        face_size = reader.u8()? as usize;
        vertex_count = reader.u32_le()? as usize;
        face_count = reader.u32_le()? as usize;
    } else if version.starts_with("3.") {
        header_size = reader.u16_le()? as usize;
        ensure!(header_size >= 16, "Invalid header size {header_size}");

        vertex_size = reader.u8()? as usize;
        face_size = reader.u8()? as usize;
        lod_size = reader.u16_le()? as usize;
        lod_count = reader.u16_le()? as usize;
        vertex_count = reader.u32_le()? as usize;
        face_count = reader.u32_le()? as usize;
    } else if version.starts_with("4.") || version.starts_with("5.") {
        let is_v5 = version.starts_with("5.");
        header_size = reader.u16_le()? as usize;
        let min_header = if is_v5 { 32 } else { 24 };
        ensure!(
            header_size >= min_header,
            "Invalid header size {header_size}"
        );

        reader.jump(2); // v4: uint16 lodType / v5: uint16 meshCount
        vertex_count = reader.u32_le()? as usize;
        face_count = reader.u32_le()? as usize;
        lod_count = reader.u16_le()? as usize;
        bone_count = reader.u16_le()? as usize;
        name_table_size = reader.u32_le()? as usize;
        subset_count = reader.u16_le()? as usize;
        reader.jump(2); // byte numHighQualityLODs, unused

        if is_v5 {
            reader.jump(4); // uint32 facsDataFormat
            facs_data_size = reader.u32_le()? as usize;
        }

        vertex_size = 40;
    } else {
        bail!("Unsupported mesh version '{version}'");
    }

    reader.set_index(begin + header_size);

    ensure!(vertex_size >= 36, "Invalid vertex size {vertex_size}");
    ensure!(face_size >= 12, "Invalid face size {face_size}");
    ensure!(lod_size >= 4, "Invalid lod size {lod_size}");

    // All counts come from u16/u32 fields, so these products fit in u64.
    let (vc, fc, bc) = (vertex_count as u64, face_count as u64, bone_count as u64);
    let file_end = reader.index() as u64
        + vc * vertex_size as u64
        + if bc > 0 { vc * 8 } else { 0 }
        + fc * face_size as u64
        + (lod_count * lod_size) as u64
        + bc * 60
        + name_table_size as u64
        + (subset_count * 72) as u64
        + facs_data_size as u64;
    ensure!(
        file_end == reader.len() as u64,
        "Invalid file size (expected {}, got {file_end})",
        reader.len()
    );

    let mut mesh = MeshData {
        vertices: vec![0.0; vertex_count * 3],
        normals: vec![0.0; vertex_count * 3],
        uvs: vec![0.0; vertex_count * 2],
        tangents: vec![0.0; vertex_count * 4],
        faces: vec![0; face_count * 3],
        vertex_colors: (vertex_size >= 40).then(|| vec![0; vertex_count * 4]),
        ..Default::default()
    };

    // Vertex[vertexCount]
    for i in 0..vertex_count {
        for k in 0..3 {
            mesh.vertices[i * 3 + k] = reader.f32_le()?;
        }
        for k in 0..3 {
            mesh.normals[i * 3 + k] = reader.f32_le()?;
        }
        mesh.uvs[i * 2] = reader.f32_le()?;
        mesh.uvs[i * 2 + 1] = 1.0 - reader.f32_le()?;

        // tangents are mapped from [0, 254] to [-1, 1]
        for k in 0..4 {
            mesh.tangents[i * 4 + k] = reader.u8()? as f32 / 127.0 - 1.0;
        }

        if let Some(colors) = &mut mesh.vertex_colors {
            for k in 0..4 {
                colors[i * 4 + k] = reader.u8()?;
            }
            reader.jump(vertex_size - 40);
        } else {
            reader.jump(vertex_size - 36);
        }
    }

    // Envelope[vertexCount]
    if bone_count > 0 {
        let (indices, weights) = read_envelopes(&mut reader, vertex_count)?;
        mesh.skin_indices = Some(indices);
        mesh.skin_weights = Some(weights);
    }

    // Face[faceCount]
    for i in 0..face_count {
        for k in 0..3 {
            mesh.faces[i * 3 + k] = reader.u32_le()?;
        }
        reader.jump(face_size - 12);
    }

    // LodLevel[lodCount]
    if lod_count <= 2 {
        // LOD levels are ignored unless there are at least 3 of them.
        mesh.lods = vec![0, face_count as u32];
        reader.jump(lod_count * lod_size);
    } else {
        for _ in 0..lod_count {
            mesh.lods.push(reader.u32_le()?);
            reader.jump(lod_size - 4);
        }
    }

    // Bone[boneCount]
    if bone_count > 0 {
        let name_table_start = reader.index() + bone_count * 60;
        mesh.bones = read_bones(&mut reader, bone_count, name_table_start)?;
    }

    // byte[nameTableSize]
    reader.jump(name_table_size);

    // MeshSubset[subsetCount]
    if let Some(indices) = &mut mesh.skin_indices {
        for _ in 0..subset_count {
            read_subset(&mut reader, indices)?;
        }
    }

    // byte[facsDataSize]
    reader.jump(facs_data_size);

    Ok(mesh)
}

fn read_envelopes(reader: &mut ByteReader, vertex_count: usize) -> Result<(Vec<u16>, Vec<f32>)> {
    let mut indices = vec![0u16; vertex_count * 4];
    let mut weights = vec![0f32; vertex_count * 4];

    for i in 0..vertex_count {
        for k in 0..4 {
            indices[i * 4 + k] = reader.u8()? as u16;
        }
        for k in 0..4 {
            weights[i * 4 + k] = reader.u8()? as f32 / 255.0;
        }
    }

    Ok((indices, weights))
}

fn read_bones(
    reader: &mut ByteReader,
    bone_count: usize,
    name_table_start: usize,
) -> Result<Vec<Bone>> {
    let mut bones = Vec::with_capacity(bone_count);

    for i in 0..bone_count {
        let name_start = name_table_start + reader.u32_le()? as usize;
        let name_end = reader
            .index_of(0, name_start)
            .ok_or_else(|| anyhow!("Bone name is not null terminated"))?;
        let name = String::from_utf8_lossy(reader.subarray(name_start, name_end)?).into_owned();

        // Only bones that were already read can be referenced as parents.
        let parent = reader.u16_le()? as usize;
        let lod_parent = reader.u16_le()? as usize;

        let mut bone = Bone {
            name,
            parent: (parent < i).then_some(parent),
            lod_parent: (lod_parent < i).then_some(lod_parent),
            culling: reader.f32_le()?,
            cframe: [0.0; 12],
        };

        // Stored as rotation (9 floats) then position (3); kept position-first.
        let (position, rotation) = bone.cframe.split_at_mut(3);
        for slot in rotation.iter_mut().chain(position) {
            *slot = reader.f32_le()?;
        }

        bones.push(bone);
    }

    Ok(bones)
}

/// Reads one MeshSubset and remaps its vertices' skin indices to global bone indices.
fn read_subset(reader: &mut ByteReader, skin_indices: &mut [u16]) -> Result<()> {
    reader.u32_le()?; // facesBegin
    reader.u32_le()?; // facesLength
    let verts_begin = reader.u32_le()? as usize;
    let verts_length = reader.u32_le()? as usize;
    reader.u32_le()?; // numBoneIndices

    let mut bone_indices = [0u16; 26];
    for b in &mut bone_indices {
        *b = reader.u16_le()?;
    }

    let start = verts_begin.saturating_mul(4).min(skin_indices.len());
    let end = verts_begin
        .saturating_add(verts_length)
        .saturating_mul(4)
        .min(skin_indices.len());

    for idx in &mut skin_indices[start..end] {
        *idx = bone_indices.get(*idx as usize).copied().unwrap_or(0);
    }

    Ok(())
}

// ---- versions 6 and 7 (chunked) -----------------------------------------

fn parse_chunked(buffer: &[u8], version: &str) -> Result<MeshData> {
    let mut reader = ByteReader::new(buffer);
    read_header(&mut reader, version)?;

    let mut mesh = MeshData::default();
    let mut lods: Option<Vec<u32>> = None;

    while reader.remaining() >= 16 {
        let chunk_type = reader.array(8)?;
        let chunk_version = reader.u32_le()?;
        let chunk_size = reader.u32_le()? as usize;
        let chunk_data = reader.array(chunk_size)?;
        let mut chunk = ByteReader::new(chunk_data);

        match chunk_type {
            b"COREMESH" => {
                match chunk_version {
                    1 => read_coremesh_v1(&mut chunk, &mut mesh, &mut lods)?,
                    2 => read_coremesh_v2(&mut chunk, &mut mesh, &mut lods)?,
                    _ => warn(&format!("Unknown COREMESH version {chunk_version}")),
                }
                if chunk.remaining() != 0 {
                    warn("COREMESH chunk has extra data");
                }
            }
            b"LODS\0\0\0\0" => {
                match chunk_version {
                    1 => {
                        chunk.u16_le()?; // lodType
                        chunk.u8()?; // numHighQualityLODs
                        let num_lods = chunk.u32_le()? as usize;

                        if num_lods <= 2 {
                            // LOD levels are ignored unless there are at least 3 of them.
                            chunk.jump(num_lods.saturating_mul(4));
                        } else {
                            let mut levels =
                                Vec::with_capacity(num_lods.min(chunk.remaining() / 4));
                            for _ in 0..num_lods {
                                levels.push(chunk.u32_le()?);
                            }
                            lods = Some(levels);
                        }
                    }
                    _ => warn(&format!("Unknown LODS version {chunk_version}")),
                }
                if chunk.remaining() != 0 {
                    warn("LODS chunk has extra data");
                }
            }
            b"SKINNING" => {
                match chunk_version {
                    1 => read_skinning_v1(&mut chunk, &mut mesh)?,
                    _ => warn(&format!("Unknown SKINNING version {chunk_version}")),
                }
                if chunk.remaining() != 0 {
                    warn("SKINNING chunk has extra data");
                }
            }
            b"FACS\0\0\0\0" => {} // face data not supported
            b"HSRAVIS\0" => {}    // HSR not supported
            _ => warn(&format!(
                "Unknown chunkType {}",
                String::from_utf8_lossy(chunk_type)
            )),
        }
    }

    if reader.remaining() != 0 {
        warn("Chunked mesh has extra data");
    }

    mesh.lods = lods.unwrap_or_default();
    Ok(mesh)
}

fn read_coremesh_v1(
    chunk: &mut ByteReader,
    mesh: &mut MeshData,
    lods: &mut Option<Vec<u32>>,
) -> Result<()> {
    let num_verts = chunk.u32_le()? as usize;
    // 40 bytes per vertex; reject impossible counts before allocating.
    ensure!(
        num_verts.saturating_mul(40) <= chunk.remaining(),
        "COREMESH vertex count exceeds chunk size"
    );

    mesh.vertices = vec![0.0; num_verts * 3];
    mesh.normals = vec![0.0; num_verts * 3];
    mesh.uvs = vec![0.0; num_verts * 2];
    mesh.tangents = vec![0.0; num_verts * 4];
    let mut colors = vec![0u8; num_verts * 4];

    for i in 0..num_verts {
        for k in 0..3 {
            mesh.vertices[i * 3 + k] = chunk.f32_le()?;
        }
        for k in 0..3 {
            mesh.normals[i * 3 + k] = chunk.f32_le()?;
        }
        mesh.uvs[i * 2] = chunk.f32_le()?;
        mesh.uvs[i * 2 + 1] = 1.0 - chunk.f32_le()?;

        // tangents are mapped from [0, 254] to [-1, 1]
        for k in 0..4 {
            mesh.tangents[i * 4 + k] = chunk.u8()? as f32 / 127.0 - 1.0;
        }
        for k in 0..4 {
            colors[i * 4 + k] = chunk.u8()?;
        }
    }
    mesh.vertex_colors = Some(colors);

    let num_faces = chunk.u32_le()? as usize;
    ensure!(
        num_faces.saturating_mul(12) <= chunk.remaining(),
        "COREMESH face count exceeds chunk size"
    );

    mesh.faces = vec![0; num_faces * 3];
    for f in &mut mesh.faces {
        *f = chunk.u32_le()?;
    }

    lods.get_or_insert_with(|| vec![0, num_faces as u32]);
    Ok(())
}

fn read_coremesh_v2(
    chunk: &mut ByteReader,
    mesh: &mut MeshData,
    lods: &mut Option<Vec<u32>>,
) -> Result<()> {
    let bitstream_size = chunk.u32_le()? as usize;
    let mut stream = ByteReader::new(chunk.array(bitstream_size)?);

    let data = draco::parse(&mut stream)?;

    if stream.remaining() != 0 {
        warn("Draco bitstream has extra data");
    }

    for attribute in &data.attributes {
        let values = || attribute.output.iter().map(|&v| v as f32);

        match attribute.unique_id {
            0 => mesh.vertices = values().collect(),
            1 => mesh.normals = values().collect(),
            2 => {
                mesh.uvs = values().collect();
                for v in mesh.uvs.iter_mut().skip(1).step_by(2) {
                    *v = 1.0 - *v;
                }
            }
            3 => mesh.tangents = values().map(|v| v / 127.0 - 1.0).collect(),
            // Uint8Array.from semantics: truncate and wrap modulo 256.
            4 => {
                mesh.vertex_colors =
                    Some(attribute.output.iter().map(|&v| v as i64 as u8).collect())
            }
            id => warn(&format!("Unknown draco attribute {id}")),
        }
    }

    mesh.faces = data.faces;
    lods.get_or_insert_with(|| vec![0, (mesh.faces.len() / 3) as u32]);
    Ok(())
}

fn read_skinning_v1(chunk: &mut ByteReader, mesh: &mut MeshData) -> Result<()> {
    let num_verts = chunk.u32_le()? as usize;
    ensure!(
        num_verts.saturating_mul(8) <= chunk.remaining(),
        "SKINNING vertex count exceeds chunk size"
    );
    let (mut indices, weights) = read_envelopes(chunk, num_verts)?;

    let num_bones = chunk.u32_le()? as usize;
    ensure!(
        num_bones.saturating_mul(60) <= chunk.remaining(),
        "SKINNING bone count exceeds chunk size"
    );
    // The name table follows the bones and its own u32 size field.
    let name_table_start = chunk.index() + num_bones * 60 + 4;
    mesh.bones = read_bones(chunk, num_bones, name_table_start)?;

    let name_table_size = chunk.u32_le()? as usize;
    chunk.jump(name_table_size);

    let num_subsets = chunk.u32_le()?;
    for _ in 0..num_subsets {
        read_subset(chunk, &mut indices)?;
    }

    mesh.skin_indices = Some(indices);
    mesh.skin_weights = Some(weights);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v1_text_mesh() {
        let src = "version 1.00\n1\n[2,4,6][0,1,0][0.5,0.25,0] [0,0,0][0,1,0][0,0,0] [2,0,0][0,1,0][1,0,0]";
        let mesh = parse(src.as_bytes()).unwrap();
        // version 1.00 meshes are scaled by half
        assert_eq!(&mesh.vertices[0..3], &[1.0, 2.0, 3.0]);
        assert_eq!(mesh.normals.len(), 9);
        assert_eq!(&mesh.uvs[0..2], &[0.5, 0.25]);
        assert_eq!(mesh.faces, vec![0, 1, 2]);
        assert_eq!(mesh.lods, vec![0, 1]);
    }

    #[test]
    fn parses_v2_binary_mesh() {
        let mut buf = b"version 2.00\n".to_vec();
        buf.extend_from_slice(&12u16.to_le_bytes()); // header size
        buf.push(36); // vertex size
        buf.push(12); // face size
        buf.extend_from_slice(&3u32.to_le_bytes()); // vertex count
        buf.extend_from_slice(&1u32.to_le_bytes()); // face count
        for i in 0..3 {
            let f = i as f32;
            for v in [f, f + 1.0, f + 2.0, 0.0, 1.0, 0.0, 0.5, 0.25] {
                buf.extend_from_slice(&v.to_le_bytes());
            }
            buf.extend_from_slice(&[127, 127, 127, 254]); // tangent
        }
        for idx in [0u32, 1, 2] {
            buf.extend_from_slice(&idx.to_le_bytes());
        }

        let mesh = parse(&buf).unwrap();
        assert_eq!(&mesh.vertices[3..6], &[1.0, 2.0, 3.0]);
        assert_eq!(&mesh.uvs[0..2], &[0.5, 0.75]); // v is flipped
        assert_eq!(&mesh.tangents[0..4], &[0.0, 0.0, 0.0, 1.0]);
        assert!(mesh.vertex_colors.is_none());
        assert_eq!(mesh.faces, vec![0, 1, 2]);
        assert_eq!(mesh.lods, vec![0, 1]);
    }

    #[test]
    fn rejects_bad_files() {
        assert!(parse(b"hello world!").is_err());
        assert!(parse(b"version 9.00\n").is_err());
        // wrong size for a v2 mesh
        assert!(parse(b"version 2.00\n\x0c\x00\x24\x0c\x01\x00\x00\x00\x01\x00\x00\x00").is_err());
    }
}
