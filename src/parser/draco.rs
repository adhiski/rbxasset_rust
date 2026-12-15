//! Minimal Draco bitstream decoder, enough for Roblox `COREMESH` v2 chunks.
//!
//! Supports triangular meshes with sequential encoding and uncompressed indices.
//! Edgebreaker and mesh-based prediction schemes are not implemented.

use anyhow::{Result, anyhow, bail, ensure};

use super::byte_reader::ByteReader;

const METADATA_FLAG_MASK: u16 = 0x8000;

// encoderType
const TRIANGULAR_MESH: u8 = 1;

// encoderMethod
const MESH_SEQUENTIAL_ENCODING: u8 = 0;
const MESH_EDGEBREAKER_ENCODING: u8 = 1;

// connectivityMethod
const SEQUENTIAL_COMPRESSED_INDICES: u8 = 0;
const SEQUENTIAL_UNCOMPRESSED_INDICES: u8 = 1;

// attribute decoderType
const SEQUENTIAL_ATTRIBUTE_ENCODER_GENERIC: u8 = 0;
const SEQUENTIAL_ATTRIBUTE_ENCODER_QUANTIZATION: u8 = 2;
const SEQUENTIAL_ATTRIBUTE_ENCODER_NORMALS: u8 = 3;

// predictionScheme
const PREDICTION_NONE: i8 = -2;
const PREDICTION_DIFFERENCE: i8 = 0;
const MESH_PREDICTION_PARALLELOGRAM: i8 = 1;
const MESH_PREDICTION_CONSTRAINED_MULTI_PARALLELOGRAM: i8 = 4;
const MESH_PREDICTION_TEX_COORDS_PORTABLE: i8 = 5;
const MESH_PREDICTION_GEOMETRIC_NORMAL: i8 = 6;

// predictionTransformType
const PREDICTION_TRANSFORM_NONE: i8 = -1;
const PREDICTION_TRANSFORM_WRAP: i8 = 1;
const PREDICTION_TRANSFORM_NORMAL_OCTAHEDRON_CANONICALIZED: i8 = 3;

// dataType
const DT_FLOAT32: u8 = 9;
const DT_FLOAT64: u8 = 10;
const DT_BOOL: u8 = 11;

/// Byte size of each Draco data type, indexed by `dataType`.
const DATA_TYPE_SIZES: [usize; 12] = [0, 1, 1, 2, 2, 4, 4, 8, 8, 4, 8, 1];

pub struct DracoMesh {
    pub faces: Vec<u32>,
    pub attributes: Vec<DracoAttribute>,
}

#[allow(dead_code)] // descriptive fields kept for debugging
pub struct DracoAttribute {
    pub attribute_type: u8,
    pub data_type: u8,
    pub num_components: usize,
    pub normalized: u8,
    pub unique_id: u32,
    decoder_type: u8,

    wrap_min: i32,
    wrap_max: i32,
    octa_max_quantized: i32,

    /// Values after the first pass (raw or prediction-decoded integers).
    values: Values,
    /// Final decoded values.
    pub output: Vec<f64>,
}

enum Values {
    /// Raw unsigned values read by the generic decoder.
    Raw(Vec<u64>),
    /// Signed integers from the compressed (integer) decoder.
    Int(Vec<i64>),
}

impl Values {
    fn as_f64(&self) -> Vec<f64> {
        match self {
            Values::Raw(v) => v.iter().map(|&x| x as f64).collect(),
            Values::Int(v) => v.iter().map(|&x| x as f64).collect(),
        }
    }
}

pub fn parse(stream: &mut ByteReader) -> Result<DracoMesh> {
    ensure!(stream.array(5)? == b"DRACO", "invalid draco bitstream");

    let _major_version = stream.u8()?;
    let _minor_version = stream.u8()?;
    let encoder_type = stream.u8()?;
    let encoder_method = stream.u8()?;
    let flags = stream.u16_le()?;

    if encoder_type != TRIANGULAR_MESH {
        bail!("draco encoderType not implemented");
    }
    if flags & METADATA_FLAG_MASK != 0 {
        bail!("draco flags not implemented");
    }
    match encoder_method {
        MESH_SEQUENTIAL_ENCODING => {}
        MESH_EDGEBREAKER_ENCODING => bail!("draco edgebreaker not implemented"),
        _ => bail!("draco encoderMethod not implemented"),
    }

    let (faces, num_points) = decode_connectivity_data(stream)?;
    let mut decoders = decode_attribute_data(stream)?;

    // Sequential encoding: every decoder covers point ids 0..num_points.
    decode_attributes(stream, &mut decoders, num_points)?;

    Ok(DracoMesh {
        faces,
        attributes: decoders.pop().unwrap_or_default(),
    })
}

fn decode_connectivity_data(stream: &mut ByteReader) -> Result<(Vec<u32>, usize)> {
    let num_faces = leb128(stream)? as usize;
    let num_points = leb128(stream)? as usize;
    let connectivity_method = stream.u8()?;

    match connectivity_method {
        SEQUENTIAL_UNCOMPRESSED_INDICES => {}
        SEQUENTIAL_COMPRESSED_INDICES => bail!("draco compressed indices not implemented"),
        _ => bail!("draco connectivity method not implemented"),
    }

    // Each index takes at least one byte.
    ensure!(
        num_faces.saturating_mul(3) <= stream.remaining(),
        "draco face count exceeds bitstream size"
    );

    let mut faces = vec![0u32; num_faces * 3];
    for f in &mut faces {
        *f = if num_points < 1 << 8 {
            stream.u8()? as u32
        } else if num_points < 1 << 16 {
            stream.u16_le()? as u32
        } else if num_points < 1 << 21 {
            leb128(stream)?
        } else {
            stream.u32_le()?
        };
    }

    Ok((faces, num_points))
}

fn decode_attribute_data(stream: &mut ByteReader) -> Result<Vec<Vec<DracoAttribute>>> {
    let num_decoders = stream.u8()?;
    let mut decoders = Vec::with_capacity(num_decoders as usize);

    for _ in 0..num_decoders {
        let num_attributes = leb128(stream)? as usize;
        ensure!(
            num_attributes <= stream.remaining(),
            "draco attribute count exceeds bitstream size"
        );

        let mut attributes = Vec::with_capacity(num_attributes);
        for _ in 0..num_attributes {
            let attribute_type = stream.u8()?;
            let data_type = stream.u8()?;
            let num_components = stream.u8()? as usize;
            let normalized = stream.u8()?;
            let unique_id = leb128(stream)?;

            ensure!(num_components > 0, "draco attribute has no components");

            attributes.push(DracoAttribute {
                attribute_type,
                data_type,
                num_components,
                normalized,
                unique_id,
                decoder_type: 0,
                wrap_min: 0,
                wrap_max: 0,
                octa_max_quantized: 0,
                values: Values::Raw(Vec::new()),
                output: Vec::new(),
            });
        }

        for attribute in &mut attributes {
            attribute.decoder_type = stream.u8()?;
        }

        decoders.push(attributes);
    }

    Ok(decoders)
}

/// State shared across attributes while decoding symbols.
#[derive(Default)]
struct SymbolState {
    rans: Rans,
    bits_value: u64,
    bits_length: u32,
}

fn decode_attributes(
    stream: &mut ByteReader,
    decoders: &mut [Vec<DracoAttribute>],
    num_points: usize,
) -> Result<()> {
    let mut state = SymbolState::default();

    for attributes in decoders.iter_mut() {
        // DecodePortableAttributes
        for attribute in attributes.iter_mut() {
            if attribute.decoder_type == SEQUENTIAL_ATTRIBUTE_ENCODER_GENERIC {
                decode_attribute_generic(stream, attribute, num_points)?;
            } else {
                decode_attribute_compressed(stream, &mut state, attribute, num_points)?;
            }
        }

        // DecodeDataNeededByPortableTransforms + TransformAttributesToOriginalFormat
        for attribute in attributes.iter_mut() {
            match attribute.decoder_type {
                SEQUENTIAL_ATTRIBUTE_ENCODER_QUANTIZATION => {
                    decode_and_transform_quantized(stream, attribute, num_points)?
                }
                SEQUENTIAL_ATTRIBUTE_ENCODER_NORMALS => {
                    decode_and_transform_normals(stream, attribute, num_points)?
                }
                _ => transform_generic(attribute),
            }
        }
    }

    Ok(())
}

fn read_values(stream: &mut ByteReader, size: usize, count: usize) -> Result<Vec<u64>> {
    ensure!(
        count.saturating_mul(size) <= stream.remaining(),
        "draco attribute data exceeds bitstream size"
    );

    (0..count)
        .map(|_| {
            Ok(match size {
                1 => stream.u8()? as u64,
                2 => stream.u16_le()? as u64,
                4 => stream.u32_le()? as u64,
                8 => stream.u64_le()?,
                _ => bail!("invalid draco data type size"),
            })
        })
        .collect()
}

fn decode_attribute_generic(
    stream: &mut ByteReader,
    attribute: &mut DracoAttribute,
    num_points: usize,
) -> Result<()> {
    let size = DATA_TYPE_SIZES
        .get(attribute.data_type as usize)
        .copied()
        .unwrap_or(0);
    let num_values = num_points.saturating_mul(attribute.num_components);

    attribute.values = Values::Raw(read_values(stream, size, num_values)?);
    Ok(())
}

fn decode_attribute_compressed(
    stream: &mut ByteReader,
    state: &mut SymbolState,
    attribute: &mut DracoAttribute,
    num_points: usize,
) -> Result<()> {
    // SequentialIntegerAttributeDecoder::DecodeValues
    let prediction_scheme = stream.i8()?;
    let transform_type = if prediction_scheme != PREDICTION_NONE {
        stream.i8()?
    } else {
        PREDICTION_TRANSFORM_NONE
    };

    // SequentialIntegerAttributeDecoder::DecodeIntegerValues
    let compressed = stream.u8()?;

    let mut num_components = attribute.num_components;
    if attribute.decoder_type == SEQUENTIAL_ATTRIBUTE_ENCODER_NORMALS
        && prediction_scheme == PREDICTION_DIFFERENCE
    {
        num_components = 2;
    }
    let num_values = num_points.saturating_mul(num_components);

    let raw = if compressed > 0 {
        decode_symbols(stream, state, num_values, num_components)?
    } else {
        let size = stream.u8()? as usize;
        ensure!(
            matches!(size, 1 | 2 | 4 | 8),
            "draco invalid uncompressed size"
        );
        read_values(stream, size, num_values)?
    };

    // Convert symbols back to signed values (zig-zag), except for octahedron
    // corrections, which are always positive.
    let mut values: Vec<i64> =
        if transform_type != PREDICTION_TRANSFORM_NORMAL_OCTAHEDRON_CANONICALIZED {
            raw.into_iter()
                .map(|v| {
                    if v & 1 != 0 {
                        -((v >> 1) as i64) - 1
                    } else {
                        (v >> 1) as i64
                    }
                })
                .collect()
        } else {
            raw.into_iter().map(|v| v as i64).collect()
        };

    if prediction_scheme != PREDICTION_NONE {
        decode_prediction_data(stream, attribute, prediction_scheme, transform_type)?;

        if num_values > 0 {
            compute_original_values(
                attribute,
                num_components,
                prediction_scheme,
                transform_type,
                &mut values,
            )?;
        }
    }

    attribute.values = Values::Int(values);
    Ok(())
}

fn decode_symbols(
    stream: &mut ByteReader,
    state: &mut SymbolState,
    num_values: usize,
    num_components: usize,
) -> Result<Vec<u64>> {
    const TAGGED_SYMBOLS: u8 = 0;
    const RAW_SYMBOLS: u8 = 1;

    let mut output = vec![0u64; num_values];

    match stream.u8()? {
        TAGGED_SYMBOLS => {
            state.rans.init_symbols(stream, 5)?;

            for chunk in output.chunks_mut(num_components) {
                let num_bits = state.rans.read_symbol()?;
                for value in chunk {
                    *value = read_bits(stream, state, num_bits)?;
                }
            }

            state.bits_value = 0;
            state.bits_length = 0;
        }
        RAW_SYMBOLS => {
            let max_bit_length = stream.u8()? as u32;
            state.rans.init_symbols(stream, max_bit_length)?;

            for value in &mut output {
                *value = state.rans.read_symbol()? as u64;
            }
        }
        _ => bail!("draco invalid symbol scheme"),
    }

    Ok(output)
}

fn decode_prediction_data(
    stream: &mut ByteReader,
    attribute: &mut DracoAttribute,
    prediction_scheme: i8,
    transform_type: i8,
) -> Result<()> {
    if matches!(
        prediction_scheme,
        MESH_PREDICTION_CONSTRAINED_MULTI_PARALLELOGRAM | MESH_PREDICTION_TEX_COORDS_PORTABLE
    ) {
        bail!("draco edgebreaker not implemented");
    }

    // DecodeTransformData
    match transform_type {
        PREDICTION_TRANSFORM_WRAP => {
            attribute.wrap_min = stream.i32_le()?;
            attribute.wrap_max = stream.i32_le()?;
        }
        PREDICTION_TRANSFORM_NORMAL_OCTAHEDRON_CANONICALIZED => {
            attribute.octa_max_quantized = stream.i32_le()?;
            let _center_value = stream.i32_le()?;
        }
        _ => {}
    }

    if prediction_scheme == MESH_PREDICTION_GEOMETRIC_NORMAL {
        bail!("draco edgebreaker not implemented");
    }

    Ok(())
}

fn compute_original_values(
    attribute: &DracoAttribute,
    num_components: usize,
    prediction_scheme: i8,
    transform_type: i8,
    values: &mut [i64],
) -> Result<()> {
    match prediction_scheme {
        PREDICTION_DIFFERENCE => {}
        MESH_PREDICTION_PARALLELOGRAM
        | MESH_PREDICTION_CONSTRAINED_MULTI_PARALLELOGRAM
        | MESH_PREDICTION_TEX_COORDS_PORTABLE
        | MESH_PREDICTION_GEOMETRIC_NORMAL => bail!("draco edgebreaker not implemented"),
        _ => return Ok(()),
    }

    // Difference prediction: D(0) = T(0, C(0)), D(i) = T(D(i - 1), C(i)).
    let zeros = vec![0i64; num_components];

    match transform_type {
        PREDICTION_TRANSFORM_WRAP => {
            let min = attribute.wrap_min as i64;
            let max = attribute.wrap_max as i64;
            let max_dif = 1 + max - min;

            let apply = |pred: &[i64], out: &mut [i64]| {
                for (o, &p) in out.iter_mut().zip(pred) {
                    let mut value = p.min(max).max(min) + *o;
                    if value > max {
                        value -= max_dif;
                    } else if value < min {
                        value += max_dif;
                    }
                    *o = value;
                }
            };
            run_difference(values, num_components, &zeros, apply);
        }
        PREDICTION_TRANSFORM_NORMAL_OCTAHEDRON_CANONICALIZED => {
            ensure!(
                num_components == 2,
                "draco octahedron transform needs 2 components"
            );
            let octa = Octahedron::new(attribute.octa_max_quantized)?;

            let apply = |pred: &[i64], out: &mut [i64]| {
                let orig = octa.compute_original([pred[0], pred[1]], [out[0], out[1]]);
                out[0] = orig[0];
                out[1] = orig[1];
            };
            run_difference(values, num_components, &zeros, apply);
        }
        _ => {
            let apply = |pred: &[i64], out: &mut [i64]| {
                for (o, &p) in out.iter_mut().zip(pred) {
                    *o = o.wrapping_add(p);
                }
            };
            run_difference(values, num_components, &zeros, apply);
        }
    }

    Ok(())
}

/// Applies `apply(prediction, correction_in_out)` front to back, where each
/// entry is predicted from the previous decoded entry (zeros for the first).
fn run_difference(
    values: &mut [i64],
    num_components: usize,
    zeros: &[i64],
    apply: impl Fn(&[i64], &mut [i64]),
) {
    if values.len() < num_components {
        return;
    }

    apply(zeros, &mut values[..num_components]);

    let mut i = num_components;
    while i + num_components <= values.len() {
        let (decoded, rest) = values.split_at_mut(i);
        apply(&decoded[i - num_components..], &mut rest[..num_components]);
        i += num_components;
    }
}

/// Octahedral normal prediction transform (canonicalized variant).
struct Octahedron {
    max_quantized_value: i64,
    center_value: i64,
}

impl Octahedron {
    fn new(max_quantized_value: i32) -> Result<Self> {
        ensure!(
            max_quantized_value > 0 && max_quantized_value % 2 == 1,
            "draco invalid octahedron max quantized value {max_quantized_value}"
        );
        let bits = 32 - (max_quantized_value as u32).leading_zeros();
        ensure!(
            (2..=30).contains(&bits),
            "draco invalid octahedron quantization bits {bits}"
        );

        let max_quantized_value = (1i64 << bits) - 1;
        let max_value = max_quantized_value - 1;
        Ok(Self {
            max_quantized_value,
            center_value: max_value / 2,
        })
    }

    fn invert_diamond(&self, [s, t]: [i64; 2]) -> [i64; 2] {
        let (sign_s, sign_t) = if s >= 0 && t >= 0 {
            (1, 1)
        } else if s <= 0 && t <= 0 {
            (-1, -1)
        } else {
            (if s > 0 { 1 } else { -1 }, if t > 0 { 1 } else { -1 })
        };

        let corner_s = sign_s * self.center_value;
        let corner_t = sign_t * self.center_value;

        let mut us = t + t - corner_t;
        let mut ut = s + s - corner_s;
        if sign_s * sign_t >= 0 {
            us = -us;
            ut = -ut;
        }

        [(us + corner_s) / 2, (ut + corner_t) / 2]
    }

    fn rotation_count([x, y]: [i64; 2]) -> u8 {
        if x == 0 {
            match y {
                0 => 0,
                y if y > 0 => 3,
                _ => 1,
            }
        } else if x > 0 {
            if y >= 0 { 2 } else { 1 }
        } else if y <= 0 {
            0
        } else {
            3
        }
    }

    fn rotate([x, y]: [i64; 2], count: u8) -> [i64; 2] {
        match count {
            1 => [y, -x],
            2 => [-x, -y],
            3 => [-y, x],
            _ => [x, y],
        }
    }

    fn mod_max(&self, x: i64) -> i64 {
        if x > self.center_value {
            x - self.max_quantized_value
        } else if x < -self.center_value {
            x + self.max_quantized_value
        } else {
            x
        }
    }

    fn compute_original(&self, pred: [i64; 2], corr: [i64; 2]) -> [i64; 2] {
        let c = self.center_value;
        let mut pred = [pred[0] - c, pred[1] - c];

        let in_diamond = pred[0].abs() + pred[1].abs() <= c;
        if !in_diamond {
            pred = self.invert_diamond(pred);
        }

        let in_bottom_left = (pred[0] == 0 && pred[1] == 0) || (pred[0] < 0 && pred[1] <= 0);
        let rotation = Self::rotation_count(pred);
        if !in_bottom_left {
            pred = Self::rotate(pred, rotation);
        }

        // Draco adds these as 32-bit integers that wrap around.
        let add = |a: i64, b: i64| (a as i32).wrapping_add(b as i32) as i64;
        let mut orig = [
            self.mod_max(add(pred[0], corr[0])),
            self.mod_max(add(pred[1], corr[1])),
        ];

        if !in_bottom_left {
            orig = Self::rotate(orig, (4 - rotation) % 4);
        }
        if !in_diamond {
            orig = self.invert_diamond(orig);
        }

        [orig[0] + c, orig[1] + c]
    }
}

fn decode_and_transform_quantized(
    stream: &mut ByteReader,
    attribute: &mut DracoAttribute,
    num_points: usize,
) -> Result<()> {
    let num_components = attribute.num_components;
    let num_values = num_points.saturating_mul(num_components);
    let input = attribute.values.as_f64();
    ensure!(
        input.len() >= num_values,
        "draco quantized attribute is too short"
    );

    let min_values = (0..num_components)
        .map(|_| Ok(stream.f32_le()? as f64))
        .collect::<Result<Vec<_>>>()?;
    let range = stream.f32_le()? as f64;
    let quantization_bits = stream.u8()? as u32;
    ensure!(
        (1..=32).contains(&quantization_bits),
        "draco invalid quantization bits {quantization_bits}"
    );

    let max_quantized_value = ((1u64 << quantization_bits) - 1) as f64;
    let delta = range / max_quantized_value;

    attribute.output = input[..num_values]
        .iter()
        .enumerate()
        .map(|(i, &v)| min_values[i % num_components] + v * delta)
        .collect();
    Ok(())
}

fn decode_and_transform_normals(
    stream: &mut ByteReader,
    attribute: &mut DracoAttribute,
    num_points: usize,
) -> Result<()> {
    let num_values = num_points.saturating_mul(2);
    let input = attribute.values.as_f64();
    ensure!(
        input.len() >= num_values,
        "draco normal attribute is too short"
    );

    let quantization_bits = stream.u8()? as u32;
    ensure!(
        (2..=32).contains(&quantization_bits),
        "draco invalid normal quantization bits {quantization_bits}"
    );

    let max_value = ((1u64 << quantization_bits) - 2) as f64;
    let scale = 2.0 / max_value;

    let mut output = Vec::with_capacity(num_points * 3);
    for st in input[..num_values].as_chunks::<2>().0 {
        let mut y = st[0] * scale - 1.0;
        let mut z = st[1] * scale - 1.0;
        let x = 1.0 - y.abs() - z.abs();

        let x_offset = (-x).max(0.0);
        y += if y < 0.0 { x_offset } else { -x_offset };
        z += if z < 0.0 { x_offset } else { -x_offset };

        let norm_squared = x * x + y * y + z * z;
        if norm_squared < 1e-6 {
            output.extend([0.0, 0.0, 0.0]);
        } else {
            let d = 1.0 / norm_squared.sqrt();
            output.extend([x * d, y * d, z * d]);
        }
    }

    attribute.output = output;
    Ok(())
}

fn transform_generic(attribute: &mut DracoAttribute) {
    let bits: Vec<u64> = match &attribute.values {
        Values::Raw(v) => v.clone(),
        Values::Int(v) => v.iter().map(|&x| x as u64).collect(),
    };

    attribute.output = match attribute.data_type {
        DT_FLOAT32 => bits
            .iter()
            .map(|&b| f32::from_bits(b as u32) as f64)
            .collect(),
        DT_FLOAT64 => bits.iter().map(|&b| f64::from_bits(b)).collect(),
        DT_BOOL => bits.iter().map(|&b| (b != 0) as u8 as f64).collect(),
        _ => attribute.values.as_f64(),
    };
}

pub fn leb128(stream: &mut ByteReader) -> Result<u32> {
    let mut result: u64 = 0;
    let mut shift = 0;

    loop {
        let byte = stream.u8()?;
        ensure!(shift < 35, "invalid LEB128");
        result |= ((byte & 0x7F) as u64) << shift;
        if byte & 0x80 == 0 {
            return u32::try_from(result).map_err(|_| anyhow!("LEB128 value too large"));
        }
        shift += 7;
    }
}

fn read_bits(stream: &mut ByteReader, state: &mut SymbolState, n: u32) -> Result<u64> {
    ensure!(n <= 32, "draco invalid bit count {n}");

    while state.bits_length < n {
        let byte = stream.u8()?;
        for i in 0..8 {
            state.bits_value = (state.bits_value << 1) | ((byte >> i) & 1) as u64;
        }
        state.bits_length += 8;
    }

    let mut value = 0u64;
    for bit in 0..n {
        state.bits_length -= 1;
        value |= ((state.bits_value >> state.bits_length) & 1) << bit;
    }

    Ok(value)
}

/// rANS symbol decoder.
#[derive(Default)]
struct Rans {
    /// (probability, cumulative probability) per symbol.
    probability_table: Vec<(u32, u32)>,
    lookup_table: Vec<u32>,
    buffer: Vec<u8>,
    offset: usize,
    state: u32,
    base: u32,
    precision: u32,
}

impl Rans {
    fn decode_tables(&mut self, stream: &mut ByteReader, expected_cum_prob: u32) -> Result<()> {
        let num_symbols = leb128(stream)? as usize;
        // One byte can describe at most 64 zero-probability symbols.
        ensure!(
            num_symbols <= stream.remaining().saturating_mul(64),
            "draco symbol count exceeds bitstream size"
        );

        let mut probability_table = vec![(0u32, 0u32); num_symbols];
        let mut lookup_table = vec![0u32; expected_cum_prob as usize];

        let mut cum_prob: u32 = 0;
        let mut act_prob: u32 = 0;

        let mut i = 0;
        while i < num_symbols {
            let data = stream.u8()?;
            let token = data & 3;

            if token == 3 {
                let offset = (data >> 2) as usize;
                ensure!(i + offset < num_symbols, "draco invalid symbol table");
                for entry in &mut probability_table[i..=i + offset] {
                    *entry = (0, cum_prob);
                }
                i += offset;
            } else {
                let mut prob = (data >> 2) as u32;
                for j in 0..token as u32 {
                    let extra = stream.u8()? as u32;
                    prob |= extra << (8 * (j + 1) - 2);
                }

                probability_table[i] = (prob, cum_prob);
                cum_prob = cum_prob
                    .checked_add(prob)
                    .filter(|&c| c <= expected_cum_prob)
                    .ok_or_else(|| anyhow!("draco symbol probabilities exceed precision"))?;

                for slot in &mut lookup_table[act_prob as usize..cum_prob as usize] {
                    *slot = i as u32;
                }
                act_prob = cum_prob;
            }

            i += 1;
        }

        ensure!(
            cum_prob == expected_cum_prob,
            "something went wrong in symbols: {cum_prob}, expected {expected_cum_prob}"
        );

        self.probability_table = probability_table;
        self.lookup_table = lookup_table;
        Ok(())
    }

    fn start(&mut self, buffer: Vec<u8>, base: u32, precision: u32) -> Result<()> {
        let offset = buffer.len();
        ensure!(offset > 0, "draco empty rANS data");

        let last = buffer[offset - 1];
        let header_len = (last >> 6) as usize + 1;
        ensure!(offset >= header_len, "draco invalid rANS data");

        let mut state = 0u32;
        for k in 0..header_len {
            state = (state << 8) | buffer[offset - 1 - k] as u32;
        }
        let mask = (1u32 << (header_len * 8 - 2)) - 1;

        self.offset = offset - header_len;
        self.state = (state & mask) + base;
        self.buffer = buffer;
        self.base = base;
        self.precision = precision;
        Ok(())
    }

    fn read_symbol(&mut self) -> Result<u32> {
        while self.state < self.base && self.offset > 0 {
            self.offset -= 1;
            self.state = (self.state << 8) | self.buffer[self.offset] as u32;
        }

        let quo = self.state / self.precision;
        let rem = self.state % self.precision;

        let symbol = *self
            .lookup_table
            .get(rem as usize)
            .ok_or_else(|| anyhow!("draco rANS lookup out of range"))?;
        let (prob, cum_prob) = self.probability_table[symbol as usize];

        self.state = quo
            .wrapping_mul(prob)
            .wrapping_add(rem)
            .wrapping_sub(cum_prob);
        Ok(symbol)
    }

    fn init_symbols(&mut self, stream: &mut ByteReader, bit_length: u32) -> Result<()> {
        let precision_bits = ((3 * bit_length) / 2).clamp(12, 20);
        let precision = 1u32 << precision_bits;
        let base = precision * 4;

        self.decode_tables(stream, precision)?;

        let data_size = leb128(stream)? as usize;
        let data = stream.array(data_size)?.to_vec();
        self.start(data, base, precision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leb128_decodes() {
        let data = [0xE5, 0x8E, 0x26];
        assert_eq!(leb128(&mut ByteReader::new(&data)).unwrap(), 624_485);
    }

    #[test]
    fn rans_start_reads_state_header() {
        // last byte 0b01_000001 -> two header bytes, state = 0x0102 & 0x3FFF
        let mut rans = Rans::default();
        rans.start(vec![0xAA, 0x02, 0x41], 16, 4).unwrap();
        assert_eq!(rans.offset, 1);
        assert_eq!(rans.state, (0x4102 & 0x3FFF) + 16);
    }

    #[test]
    fn difference_prediction_accumulates() {
        let mut values = vec![1, 2, 1, 1, -1, 0];
        let apply = |pred: &[i64], out: &mut [i64]| {
            for (o, &p) in out.iter_mut().zip(pred) {
                *o += p;
            }
        };
        run_difference(&mut values, 2, &[0, 0], apply);
        assert_eq!(values, vec![1, 2, 2, 3, 1, 3]);
    }

    #[test]
    fn octahedron_zero_correction_preserves_normal() {
        // Same dequantization as decode_and_transform_normals with 8 bits.
        fn to_normal([s, t]: [i64; 2]) -> [f64; 3] {
            let scale = 2.0 / 254.0;
            let mut y = s as f64 * scale - 1.0;
            let mut z = t as f64 * scale - 1.0;
            let x = 1.0 - y.abs() - z.abs();
            let off = (-x).max(0.0);
            y += if y < 0.0 { off } else { -off };
            z += if z < 0.0 { off } else { -off };
            let d = (x * x + y * y + z * z).sqrt();
            [x / d, y / d, z / d]
        }

        // Points on the octahedron's folded edges have several encodings, so
        // compare the normals they decode to rather than the raw coordinates.
        let octa = Octahedron::new(255).unwrap();
        for s in (0..=254).step_by(3) {
            for t in (0..=254).step_by(3) {
                let out = octa.compute_original([s, t], [0, 0]);
                let (a, b) = (to_normal([s, t]), to_normal(out));
                let close = a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9);
                assert!(close, "pred [{s}, {t}] -> {out:?}: {a:?} vs {b:?}");
            }
        }
    }

    /// Uncompressed generic float32 positions + uncompressed indices.
    #[test]
    fn parses_minimal_bitstream() {
        let mut buf = b"DRACO".to_vec();
        buf.extend_from_slice(&[2, 2, TRIANGULAR_MESH, MESH_SEQUENTIAL_ENCODING, 0, 0]);
        buf.extend_from_slice(&[1, 3, SEQUENTIAL_UNCOMPRESSED_INDICES]); // 1 face, 3 points
        buf.extend_from_slice(&[0, 1, 2]); // face
        buf.push(1); // 1 attribute decoder
        buf.push(1); // 1 attribute
        buf.extend_from_slice(&[0, DT_FLOAT32, 3, 0, 0]); // POSITION, f32 x3, id 0
        buf.push(SEQUENTIAL_ATTRIBUTE_ENCODER_GENERIC);
        for v in [0.0f32, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.5] {
            buf.extend_from_slice(&v.to_le_bytes());
        }

        let mut reader = ByteReader::new(&buf);
        let mesh = parse(&mut reader).unwrap();
        assert_eq!(reader.remaining(), 0);
        assert_eq!(mesh.faces, vec![0, 1, 2]);
        assert_eq!(mesh.attributes.len(), 1);
        assert_eq!(mesh.attributes[0].unique_id, 0);
        assert_eq!(
            mesh.attributes[0].output,
            vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.5]
        );
    }
}
