//! Minimal OpenCTM reader.
//!
//! Supports file format v5 with MG2 compression (what RSI serves). Only vertex
//! positions and triangle indices are decoded; normals, UVs and attribute maps
//! are skipped (we compute our own normals). Ported from the reference
//! OpenCTM 1.0.3 decoder (compressMG2.c / stream.c).

use anyhow::{bail, ensure, Context, Result};

pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for p in &self.positions {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        (lo, hi)
    }
}

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*s)
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        ensure!(self.pos + n <= self.buf.len(), "unexpected end of CTM data at {}", self.pos);
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn string(&mut self) -> Result<()> {
        let n = self.u32()? as usize;
        self.bytes(n)?;
        Ok(())
    }
    fn expect_tag(&mut self, tag: &[u8; 4]) -> Result<()> {
        let got = self.u32()?;
        ensure!(
            got == fourcc(tag),
            "expected CTM section {:?}, found {:?}",
            std::str::from_utf8(tag).unwrap(),
            String::from_utf8_lossy(&got.to_le_bytes())
        );
        Ok(())
    }

    /// `_ctmStreamReadPackedInts`: LZMA-compressed, byte-interleaved big-endian ints.
    fn packed_ints(&mut self, count: usize, size: usize, signed: bool) -> Result<Vec<u32>> {
        let packed_size = self.u32()? as usize;
        let props = self.bytes(5)?;
        let data = self.bytes(packed_size)?;
        let out_len = count * size * 4;

        let mut input = Vec::with_capacity(5 + data.len());
        input.extend_from_slice(props);
        input.extend_from_slice(data);
        let mut tmp = Vec::with_capacity(out_len);
        let opts = lzma_rs::decompress::Options {
            unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(Some(out_len as u64)),
            ..Default::default()
        };
        lzma_rs::lzma_decompress_with_options(&mut &input[..], &mut tmp, &opts)
            .context("LZMA decode failed")?;
        ensure!(tmp.len() == out_len, "LZMA output {} bytes, expected {}", tmp.len(), out_len);

        let cs = count * size;
        let mut out = vec![0u32; cs];
        for i in 0..count {
            for k in 0..size {
                let b = i + k * count;
                let v = (tmp[b] as u32) << 24
                    | (tmp[b + cs] as u32) << 16
                    | (tmp[b + 2 * cs] as u32) << 8
                    | tmp[b + 3 * cs] as u32;
                out[i * size + k] = if signed {
                    // Undo zig-zag style sign folding.
                    if v & 1 != 0 { (-(((v as u64 + 1) >> 1) as i64)) as u32 } else { v >> 1 }
                } else {
                    v
                };
            }
        }
        Ok(out)
    }
}

pub fn decode(buf: &[u8]) -> Result<Mesh> {
    let mut r = Reader { buf, pos: 0 };
    r.expect_tag(b"OCTM").context("not an OpenCTM file")?;
    let version = r.u32()?;
    ensure!(version == 5, "unsupported OpenCTM version {version}");
    let method = r.u32()?;
    let vcount = r.u32()? as usize;
    let tcount = r.u32()? as usize;
    let _uv_maps = r.u32()?;
    let _attr_maps = r.u32()?;
    let _flags = r.u32()?;
    r.string()?; // comment

    if method != fourcc(b"MG2\0") {
        bail!(
            "unsupported CTM compression {:?} (only MG2)",
            String::from_utf8_lossy(&method.to_le_bytes())
        );
    }

    // MG2 header
    r.expect_tag(b"MG2H")?;
    let vprec = r.f32()?;
    let _nprec = r.f32()?;
    let mut min = [0f32; 3];
    let mut max = [0f32; 3];
    let mut div = [0u32; 3];
    for v in &mut min {
        *v = r.f32()?;
    }
    for v in &mut max {
        *v = r.f32()?;
    }
    for v in &mut div {
        *v = r.u32()?;
    }
    ensure!(div.iter().all(|&d| d > 0), "bad MG2 grid division");
    let size: [f32; 3] = std::array::from_fn(|i| (max[i] - min[i]) / div[i] as f32);

    // Vertices (grid-relative ints) and grid indices
    r.expect_tag(b"VERT")?;
    let ivert = r.packed_ints(vcount, 3, false)?;
    r.expect_tag(b"GIDX")?;
    let mut gidx = r.packed_ints(vcount, 1, false)?;
    for i in 1..vcount {
        gidx[i] = gidx[i].wrapping_add(gidx[i - 1]);
    }

    let mut positions = Vec::with_capacity(vcount);
    let zdiv = div[0] * div[1];
    let ydiv = div[0];
    let mut prev_grid = 0x7fff_ffffu32;
    let mut prev_dx: i32 = 0;
    for i in 0..vcount {
        let g = gidx[i];
        let gz = g / zdiv;
        let rem = g - gz * zdiv;
        let gy = rem / ydiv;
        let gx = rem - gy * ydiv;
        let origin = [
            gx as f32 * size[0] + min[0],
            gy as f32 * size[1] + min[1],
            gz as f32 * size[2] + min[2],
        ];
        let mut dx = ivert[i * 3] as i32;
        if g == prev_grid {
            dx = dx.wrapping_add(prev_dx);
        }
        positions.push([
            vprec * dx as f32 + origin[0],
            vprec * ivert[i * 3 + 1] as i32 as f32 + origin[1],
            vprec * ivert[i * 3 + 2] as i32 as f32 + origin[2],
        ]);
        prev_grid = g;
        prev_dx = dx;
    }

    // Triangle indices
    r.expect_tag(b"INDX")?;
    let mut idx = r.packed_ints(tcount, 3, false)?;
    for i in 0..tcount {
        if i >= 1 {
            idx[i * 3] = idx[i * 3].wrapping_add(idx[(i - 1) * 3]);
        }
        idx[i * 3 + 2] = idx[i * 3 + 2].wrapping_add(idx[i * 3]);
        if i >= 1 && idx[i * 3] == idx[(i - 1) * 3] {
            idx[i * 3 + 1] = idx[i * 3 + 1].wrapping_add(idx[(i - 1) * 3 + 1]);
        } else {
            idx[i * 3 + 1] = idx[i * 3 + 1].wrapping_add(idx[i * 3]);
        }
    }
    if let Some(bad) = idx.iter().find(|&&i| i as usize >= vcount) {
        bail!("triangle index {bad} out of range (vertex count {vcount})");
    }

    // NORM / TEXC / ATTR sections follow; not needed.
    Ok(Mesh { positions, indices: idx })
}
