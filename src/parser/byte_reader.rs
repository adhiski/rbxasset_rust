use anyhow::{Result, anyhow};

/// Little-endian cursor over a byte slice. Every read is bounds-checked.
pub struct ByteReader<'a> {
    buf: &'a [u8],
    index: usize,
}

impl<'a> ByteReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, index: 0 }
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn set_index(&mut self, index: usize) {
        self.index = index;
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.index)
    }

    pub fn jump(&mut self, n: usize) {
        self.index = self.index.saturating_add(n);
    }

    /// Reads `n` bytes and advances.
    pub fn array(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .index
            .checked_add(n)
            .filter(|&end| end <= self.buf.len())
            .ok_or_else(|| anyhow!("unexpected end of data"))?;
        let slice = &self.buf[self.index..end];
        self.index = end;
        Ok(slice)
    }

    fn fixed<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.array(N)?.try_into().expect("slice has length N"))
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.fixed::<1>()?[0])
    }

    pub fn i8(&mut self) -> Result<i8> {
        Ok(self.u8()? as i8)
    }

    pub fn u16_le(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.fixed()?))
    }

    pub fn u32_le(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.fixed()?))
    }

    pub fn i32_le(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.fixed()?))
    }

    pub fn u64_le(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.fixed()?))
    }

    pub fn f32_le(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.fixed()?))
    }

    /// Reads `n` bytes as (lossy) UTF-8.
    pub fn string(&mut self, n: usize) -> Result<String> {
        Ok(String::from_utf8_lossy(self.array(n)?).into_owned())
    }

    /// Absolute position of the first `value` at or after `start`.
    pub fn index_of(&self, value: u8, start: usize) -> Option<usize> {
        self.buf
            .get(start..)?
            .iter()
            .position(|&b| b == value)
            .map(|i| start + i)
    }

    /// Bytes in `start..end` (absolute positions), without moving the cursor.
    pub fn subarray(&self, start: usize, end: usize) -> Result<&'a [u8]> {
        self.buf
            .get(start..end)
            .ok_or_else(|| anyhow!("subarray {start}..{end} out of range"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_little_endian_and_bounds_checks() {
        let data = [0x01, 0x02, 0x03, 0x04, 0x00, 0x00, 0x80, 0x3F];
        let mut r = ByteReader::new(&data);
        assert_eq!(r.u16_le().unwrap(), 0x0201);
        assert_eq!(r.u8().unwrap(), 3);
        assert_eq!(r.index_of(0, 0), Some(4));
        r.set_index(4);
        assert_eq!(r.f32_le().unwrap(), 1.0);
        assert_eq!(r.remaining(), 0);
        assert!(r.u8().is_err());
    }
}
