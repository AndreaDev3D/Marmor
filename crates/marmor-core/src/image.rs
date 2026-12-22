//! Zero-dependency raster image decoding for reference drawings (blueprints, turnaround sheets, masks).
//!
//! Supports PNG (all colour types and bit depths, Adam7 interlacing, `tRNS`) and baseline / extended-sequential
//! Huffman JPEG (grayscale, YCbCr, Adobe RGB; any chroma subsampling; restart intervals). Progressive and
//! arithmetic-coded JPEGs are rejected with a clear message. Everything decodes to 8-bit RGBA.

/// An 8-bit RGBA raster, row-major, top row first.
use crate::fmath::Fmath;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl RgbaImage {
    /// A `width x height` image filled with one colour.
    pub fn new(width: usize, height: usize, fill: [u8; 4]) -> Self {
        let mut rgba = Vec::with_capacity(width * height * 4);
        for _ in 0..width * height {
            rgba.extend_from_slice(&fill);
        }
        Self { width, height, rgba }
    }

    /// Pixel at `(x, y)` (no bounds check beyond the slice's own).
    #[inline]
    pub fn get(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.width + x) * 4;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }

    /// Rec. 601 luma of pixel `(x, y)`, composited over white by its alpha.
    #[inline]
    pub fn luma(&self, x: usize, y: usize) -> u8 {
        let [r, g, b, a] = self.get(x, y);
        let l = (299 * r as u32 + 587 * g as u32 + 114 * b as u32) / 1000;
        let a = a as u32;
        ((l * a + 255 * (255 - a)) / 255) as u8
    }

    /// True if any pixel is not fully opaque.
    pub fn has_transparency(&self) -> bool {
        self.rgba.chunks_exact(4).any(|p| p[3] < 255)
    }
}

/// Width and height from the header of a PNG or JPEG, without decoding it.
pub fn image_dimensions(bytes: &[u8]) -> Option<(usize, usize)> {
    let be16 = |i: usize| Some(((*bytes.get(i)? as usize) << 8) | *bytes.get(i + 1)? as usize);
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Some(((be16(16)? << 16) | be16(18)?, (be16(20)? << 16) | be16(22)?));
    }
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    loop {
        if *bytes.get(i)? != 0xFF {
            return None;
        }
        let m = *bytes.get(i + 1)?;
        match m {
            0xFF => i += 1,
            0x01 | 0xD0..=0xD8 => i += 2,
            // Start-of-frame markers (C4, C8 and CC are other tables).
            0xC0..=0xCF if !matches!(m, 0xC4 | 0xC8 | 0xCC) => return Some((be16(i + 7)?, be16(i + 5)?)),
            0xD9 | 0xDA => return None,
            _ => i += 2 + be16(i + 2)?,
        }
    }
}

/// Decode a PNG or JPEG from memory (format sniffed from the magic bytes).
pub fn decode_image(bytes: &[u8]) -> Result<RgbaImage, String> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        decode_png(bytes)
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        decode_jpeg(bytes)
    } else {
        Err("unsupported image format (expected PNG or baseline JPEG)".into())
    }
}

// ------------------------------------------------------------------------------------------------ inflate

struct InflateBits<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    cnt: u32,
}

impl<'a> InflateBits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, buf: 0, cnt: 0 }
    }

    #[inline]
    fn need(&mut self, n: u32) -> Result<(), String> {
        while self.cnt < n {
            let b = *self.data.get(self.pos).ok_or("truncated deflate stream")?;
            self.pos += 1;
            self.buf |= (b as u64) << self.cnt;
            self.cnt += 8;
        }
        Ok(())
    }

    #[inline]
    fn bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.need(n)?;
        let v = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.cnt -= n;
        Ok(v)
    }

    fn align_byte(&mut self) {
        let drop = self.cnt % 8;
        self.buf >>= drop;
        self.cnt -= drop;
    }
}

/// Canonical Huffman table in "puff" form (counts per length + symbols sorted by code).
struct Huff {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huff {
    fn new(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        let mut offs = [0u16; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + counts[len];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offs[l as usize] as usize] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, br: &mut InflateBits<'_>) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= br.bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return self
                    .symbols
                    .get((index + code - first) as usize)
                    .copied()
                    .ok_or_else(|| "invalid Huffman code in deflate stream".to_string());
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("invalid Huffman code in deflate stream".into())
    }
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
];

/// Inflate a raw RFC 1951 deflate stream.
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    inflate_limited(data, usize::MAX)
}

/// [`inflate`] that fails once the output passes `limit` bytes (a small stream can expand a
/// thousandfold).
pub fn inflate_limited(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut br = InflateBits::new(data);
    let mut out: Vec<u8> = Vec::with_capacity(data.len().saturating_mul(4).min(limit));
    loop {
        let last = br.bits(1)?;
        match br.bits(2)? {
            0 => {
                br.align_byte();
                let len = br.bits(16)? as usize;
                let nlen = br.bits(16)? as usize;
                if len != (!nlen & 0xFFFF) {
                    return Err("corrupt stored deflate block".into());
                }
                // Drain whole bytes still held in the bit buffer first.
                let mut left = len;
                while left > 0 && br.cnt >= 8 {
                    out.push(br.bits(8)? as u8);
                    left -= 1;
                }
                let end = br.pos + left;
                if end > data.len() {
                    return Err("truncated stored deflate block".into());
                }
                out.extend_from_slice(&data[br.pos..end]);
                br.pos = end;
                if out.len() > limit {
                    return Err("deflate stream is longer than the image needs".into());
                }
            }
            1 => {
                let mut l = [0u8; 288];
                l[..144].fill(8);
                l[144..256].fill(9);
                l[256..280].fill(7);
                l[280..].fill(8);
                let lit = Huff::new(&l)?;
                let dist = Huff::new(&[5u8; 30])?;
                inflate_block(&mut br, &mut out, &lit, &dist, limit)?;
            }
            2 => {
                let hlit = br.bits(5)? as usize + 257;
                let hdist = br.bits(5)? as usize + 1;
                let hclen = br.bits(4)? as usize + 4;
                const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                let mut cl = [0u8; 19];
                for &o in ORDER.iter().take(hclen) {
                    cl[o] = br.bits(3)? as u8;
                }
                let clh = Huff::new(&cl)?;
                let mut lens = vec![0u8; hlit + hdist];
                let mut i = 0;
                while i < hlit + hdist {
                    let sym = clh.decode(&mut br)?;
                    match sym {
                        0..=15 => {
                            lens[i] = sym as u8;
                            i += 1;
                        }
                        16 => {
                            let prev = *lens.get(i.wrapping_sub(1)).ok_or("repeat with no previous length")?;
                            let n = 3 + br.bits(2)? as usize;
                            for _ in 0..n {
                                *lens.get_mut(i).ok_or("code lengths overflow")? = prev;
                                i += 1;
                            }
                        }
                        17 | 18 => {
                            let n = if sym == 17 { 3 + br.bits(3)? as usize } else { 11 + br.bits(7)? as usize };
                            for _ in 0..n {
                                *lens.get_mut(i).ok_or("code lengths overflow")? = 0;
                                i += 1;
                            }
                        }
                        _ => return Err("bad code-length symbol".into()),
                    }
                }
                let lit = Huff::new(&lens[..hlit])?;
                let dist = Huff::new(&lens[hlit..])?;
                inflate_block(&mut br, &mut out, &lit, &dist, limit)?;
            }
            _ => return Err("invalid deflate block type".into()),
        }
        if last == 1 {
            break;
        }
    }
    Ok(out)
}

fn inflate_block(br: &mut InflateBits<'_>, out: &mut Vec<u8>, lit: &Huff, dist: &Huff, limit: usize) -> Result<(), String> {
    loop {
        if out.len() > limit {
            return Err("deflate stream is longer than the image needs".into());
        }
        let sym = lit.decode(br)? as usize;
        if sym < 256 {
            out.push(sym as u8);
        } else if sym == 256 {
            return Ok(());
        } else {
            let li = sym - 257;
            if li >= 29 {
                return Err("bad length symbol".into());
            }
            let len = LEN_BASE[li] as usize + br.bits(LEN_EXTRA[li] as u32)? as usize;
            let di = dist.decode(br)? as usize;
            if di >= 30 {
                return Err("bad distance symbol".into());
            }
            let d = DIST_BASE[di] as usize + br.bits(DIST_EXTRA[di] as u32)? as usize;
            if d > out.len() {
                return Err("deflate distance before start of output".into());
            }
            let start = out.len() - d;
            for k in 0..len {
                let b = out[start + k];
                out.push(b);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ PNG

fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    let mut pos = 8;
    let (mut w, mut h, mut depth, mut ctype, mut interlace) = (0usize, 0usize, 0u8, 0u8, 0u8);
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();
    let mut seen_ihdr = false;
    while pos + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
        let tag = &bytes[pos + 4..pos + 8];
        let body = bytes.get(pos + 8..pos + 8 + len).ok_or("truncated PNG chunk")?;
        match tag {
            b"IHDR" => {
                if body.len() < 13 {
                    return Err("bad PNG IHDR".into());
                }
                w = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
                h = u32::from_be_bytes([body[4], body[5], body[6], body[7]]) as usize;
                depth = body[8];
                ctype = body[9];
                interlace = body[12];
                seen_ihdr = true;
            }
            b"PLTE" => palette = body.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            b"tRNS" => trns = body.to_vec(),
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        pos += 12 + len;
    }
    if !seen_ihdr || w == 0 || h == 0 {
        return Err("PNG has no valid IHDR".into());
    }
    if w.saturating_mul(h) > 100_000_000 {
        return Err(format!("PNG too large ({w}x{h})"));
    }
    let channels = match ctype {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return Err(format!("unsupported PNG colour type {ctype}")),
    };
    if !matches!(depth, 1 | 2 | 4 | 8 | 16) || (ctype != 0 && ctype != 3 && depth < 8) {
        return Err(format!("unsupported PNG bit depth {depth} for colour type {ctype}"));
    }
    if idat.len() < 2 || idat[0] & 0x0F != 8 {
        return Err("PNG IDAT is not a zlib deflate stream".into());
    }
    // Every row has at most 8 bytes a pixel plus a filter byte; Adam7 adds rows of its own.
    let raw = inflate_limited(&idat[2..], w * h * 8 + (w + h) * 16 + 1024)?;
    let bits_pp = channels * depth as usize;
    let bpp = bits_pp.div_ceil(8).max(1);
    let mut img = RgbaImage::new(w, h, [0, 0, 0, 255]);

    let sample_px = |line: &[u8], x: usize| -> [u8; 4] {
        let s = |c: usize| -> u16 {
            match depth {
                16 => u16::from_be_bytes([line[(x * channels + c) * 2], line[(x * channels + c) * 2 + 1]]),
                8 => line[x * channels + c] as u16,
                _ => {
                    let bit = x * depth as usize;
                    let byte = line[bit / 8];
                    let shift = 8 - depth as usize - (bit % 8);
                    ((byte >> shift) & ((1u8 << depth) - 1)) as u16
                }
            }
        };
        let to8 = |v: u16| -> u8 {
            match depth {
                16 => (v >> 8) as u8,
                8 => v as u8,
                d => ((v as u32 * 255) / ((1u32 << d) - 1)) as u8,
            }
        };
        match ctype {
            0 => {
                let v = s(0);
                let a = if trns.len() >= 2 && u16::from_be_bytes([trns[0], trns[1]]) == v { 0 } else { 255 };
                let g = to8(v);
                [g, g, g, a]
            }
            2 => {
                let (r, g, b) = (s(0), s(1), s(2));
                let a = if trns.len() >= 6
                    && u16::from_be_bytes([trns[0], trns[1]]) == r
                    && u16::from_be_bytes([trns[2], trns[3]]) == g
                    && u16::from_be_bytes([trns[4], trns[5]]) == b
                {
                    0
                } else {
                    255
                };
                [to8(r), to8(g), to8(b), a]
            }
            3 => {
                let i = s(0) as usize;
                let c = palette.get(i).copied().unwrap_or([0, 0, 0]);
                [c[0], c[1], c[2], trns.get(i).copied().unwrap_or(255)]
            }
            4 => {
                let g = to8(s(0));
                [g, g, g, to8(s(1))]
            }
            _ => [to8(s(0)), to8(s(1)), to8(s(2)), to8(s(3))],
        }
    };

    // (x0, y0, dx, dy) per Adam7 pass, or one full pass when not interlaced.
    let passes: &[(usize, usize, usize, usize)] = if interlace == 1 {
        &[(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)]
    } else {
        &[(0, 0, 1, 1)]
    };
    let mut off = 0usize;
    for &(x0, y0, dx, dy) in passes {
        if x0 >= w || y0 >= h {
            continue;
        }
        let pw = (w - x0).div_ceil(dx);
        let ph = (h - y0).div_ceil(dy);
        let line_len = (pw * bits_pp).div_ceil(8);
        let mut prev = vec![0u8; line_len];
        let mut cur = vec![0u8; line_len];
        for py in 0..ph {
            let ft = *raw.get(off).ok_or("truncated PNG image data")?;
            let src = raw.get(off + 1..off + 1 + line_len).ok_or("truncated PNG image data")?;
            off += 1 + line_len;
            for i in 0..line_len {
                let a = if i >= bpp { cur[i - bpp] } else { 0 } as i16;
                let b = prev[i] as i16;
                let c = if i >= bpp { prev[i - bpp] } else { 0 } as i16;
                let x = src[i];
                cur[i] = match ft {
                    0 => x,
                    1 => x.wrapping_add(a as u8),
                    2 => x.wrapping_add(b as u8),
                    3 => x.wrapping_add(((a + b) / 2) as u8),
                    4 => {
                        let p = a + b - c;
                        let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                        let pred = if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        };
                        x.wrapping_add(pred as u8)
                    }
                    _ => return Err(format!("bad PNG filter type {ft}")),
                };
            }
            let y = y0 + py * dy;
            for px in 0..pw {
                let x = x0 + px * dx;
                let p = sample_px(&cur, px);
                let i = (y * w + x) * 4;
                img.rgba[i..i + 4].copy_from_slice(&p);
            }
            std::mem::swap(&mut prev, &mut cur);
        }
    }
    Ok(img)
}

// ------------------------------------------------------------------------------------------------ JPEG

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61,
    54, 47, 55, 62, 63,
];

#[derive(Clone)]
struct JHuff {
    /// Fast path: 9-bit prefix -> (code length, symbol); length 0 = slow path.
    fast: Vec<(u8, u8)>,
    maxcode: [i32; 18],
    valptr: [i32; 17],
    mincode: [i32; 17],
    vals: Vec<u8>,
}

impl JHuff {
    fn new(counts: &[u8; 16], vals: Vec<u8>) -> Self {
        let mut maxcode = [-1i32; 18];
        let mut valptr = [0i32; 17];
        let mut mincode = [0i32; 17];
        let mut fast = vec![(0u8, 0u8); 512];
        let (mut code, mut k) = (0i32, 0i32);
        for len in 1..=16usize {
            let n = counts[len - 1] as i32;
            if n > 0 {
                valptr[len] = k;
                mincode[len] = code;
                for j in 0..n {
                    if len <= 9 {
                        let c = (code + j) << (9 - len);
                        let span = 1 << (9 - len);
                        let sym = vals.get((k + j) as usize).copied().unwrap_or(0);
                        for s in 0..span {
                            if let Some(slot) = fast.get_mut((c + s) as usize) {
                                *slot = (len as u8, sym);
                            }
                        }
                    }
                }
                code += n;
                k += n;
                maxcode[len] = code - 1;
            }
            code <<= 1;
        }
        maxcode[17] = i32::MAX;
        Self { fast, maxcode, valptr, mincode, vals }
    }
}

struct JBits<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    cnt: u32,
    hit_marker: bool,
}

impl JBits<'_> {
    #[inline]
    fn fill(&mut self) {
        while self.cnt <= 24 {
            let b = if self.hit_marker || self.pos >= self.data.len() {
                0
            } else if self.data[self.pos] == 0xFF {
                match self.data.get(self.pos + 1) {
                    Some(0) => {
                        self.pos += 2;
                        0xFF
                    }
                    Some(0xFF) => {
                        // fill byte before a marker
                        self.pos += 1;
                        continue;
                    }
                    _ => {
                        self.hit_marker = true;
                        0
                    }
                }
            } else {
                self.pos += 1;
                self.data[self.pos - 1]
            };
            self.buf |= (b as u32) << (24 - self.cnt);
            self.cnt += 8;
        }
    }

    #[inline]
    fn bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        if self.cnt < n {
            self.fill();
        }
        let v = self.buf >> (32 - n);
        self.buf <<= n;
        self.cnt -= n;
        v
    }

    #[inline]
    fn peek9(&mut self) -> u32 {
        if self.cnt < 9 {
            self.fill();
        }
        self.buf >> 23
    }

    fn decode(&mut self, h: &JHuff) -> Result<u8, String> {
        let p = self.peek9() as usize;
        let (l, s) = h.fast[p];
        if l > 0 {
            self.bits(l as u32);
            return Ok(s);
        }
        let mut code = self.bits(9) as i32;
        let mut len = 9usize;
        while code > h.maxcode[len] {
            code = (code << 1) | self.bits(1) as i32;
            len += 1;
            if len > 16 {
                return Err("bad JPEG Huffman code".into());
            }
        }
        h.vals
            .get((h.valptr[len] + code - h.mincode[len]) as usize)
            .copied()
            .ok_or_else(|| "bad JPEG Huffman code".to_string())
    }

    fn reset(&mut self) {
        self.buf = 0;
        self.cnt = 0;
        self.hit_marker = false;
    }
}

#[inline]
fn extend(v: u32, t: u32) -> i32 {
    if t == 0 {
        0
    } else if v < (1 << (t - 1)) {
        v as i32 - (1 << t) + 1
    } else {
        v as i32
    }
}

struct JComp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    td: usize,
    ta: usize,
    /// padded plane (stride = bw*8)
    plane: Vec<u8>,
    bw: usize,
    bh: usize,
    pred: i32,
}

fn idct_table() -> [[f32; 8]; 8] {
    let mut t = [[0f32; 8]; 8];
    for (x, row) in t.iter_mut().enumerate() {
        for (u, c) in row.iter_mut().enumerate() {
            let cu = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            *c = 0.5 * cu * (((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI) / 16.0).fcos();
        }
    }
    t
}

fn decode_jpeg(data: &[u8]) -> Result<RgbaImage, String> {
    let mut qt = [[0u16; 64]; 4];
    let mut dc: [Option<JHuff>; 4] = [None, None, None, None];
    let mut ac: [Option<JHuff>; 4] = [None, None, None, None];
    let mut comps: Vec<JComp> = Vec::new();
    let (mut width, mut height) = (0usize, 0usize);
    let (mut hmax, mut vmax) = (1usize, 1usize);
    let (mut mcux, mut mcuy) = (0usize, 0usize);
    let mut restart = 0usize;
    let mut adobe_transform: Option<u8> = None;
    let cos = idct_table();
    let mut pos = 2usize;

    let seg = |pos: usize| -> Result<&[u8], String> {
        let len = u16::from_be_bytes([
            *data.get(pos).ok_or("truncated JPEG")?,
            *data.get(pos + 1).ok_or("truncated JPEG")?,
        ]) as usize;
        if len < 2 {
            return Err("bad JPEG segment length".into());
        }
        data.get(pos + 2..pos + len).ok_or_else(|| "truncated JPEG segment".to_string())
    };

    loop {
        // find next marker
        while pos < data.len() && data[pos] != 0xFF {
            pos += 1;
        }
        while pos < data.len() && data[pos] == 0xFF {
            pos += 1;
        }
        let Some(&marker) = data.get(pos) else {
            break;
        };
        pos += 1;
        match marker {
            0xD8 | 0x01 | 0xD0..=0xD7 => {}
            0xD9 => break,
            0xC0 | 0xC1 => {
                let s = seg(pos)?;
                if s.len() < 6 || s[0] != 8 {
                    return Err("only 8-bit JPEG is supported".into());
                }
                height = u16::from_be_bytes([s[1], s[2]]) as usize;
                width = u16::from_be_bytes([s[3], s[4]]) as usize;
                let nc = s[5] as usize;
                if width == 0 || height == 0 {
                    return Err("JPEG with zero size (DNL not supported)".into());
                }
                if nc != 1 && nc != 3 {
                    return Err(format!("unsupported JPEG component count {nc} (CMYK not supported)"));
                }
                comps.clear();
                for c in 0..nc {
                    let b = s.get(6 + c * 3..9 + c * 3).ok_or("truncated JPEG SOF")?;
                    let (hh, vv) = ((b[1] >> 4) as usize, (b[1] & 15) as usize);
                    if !(1..=4).contains(&hh) || !(1..=4).contains(&vv) {
                        return Err("bad JPEG sampling factors".into());
                    }
                    comps.push(JComp {
                        id: b[0],
                        h: hh,
                        v: vv,
                        tq: (b[2] & 3) as usize,
                        td: 0,
                        ta: 0,
                        plane: Vec::new(),
                        bw: 0,
                        bh: 0,
                        pred: 0,
                    });
                }
                hmax = comps.iter().map(|c| c.h).max().unwrap_or(1);
                vmax = comps.iter().map(|c| c.v).max().unwrap_or(1);
                mcux = width.div_ceil(8 * hmax);
                mcuy = height.div_ceil(8 * vmax);
                for c in &mut comps {
                    c.bw = mcux * c.h;
                    c.bh = mcuy * c.v;
                    c.plane = vec![0u8; c.bw * 8 * c.bh * 8];
                }
                pos += s.len() + 2;
            }
            0xC2 | 0xC6 | 0xCA | 0xCE => {
                return Err("progressive JPEG is not supported: re-save the reference as baseline JPEG or PNG".into())
            }
            0xC3 | 0xC5 | 0xC7 | 0xC9..=0xCB | 0xCD | 0xCF => {
                return Err("lossless/arithmetic JPEG is not supported: re-save as baseline JPEG or PNG".into())
            }
            0xC4 => {
                let s = seg(pos)?;
                let mut i = 0;
                while i < s.len() {
                    let tc = s[i] >> 4;
                    let th = (s[i] & 3) as usize;
                    let mut counts = [0u8; 16];
                    counts.copy_from_slice(s.get(i + 1..i + 17).ok_or("truncated DHT")?);
                    let total: usize = counts.iter().map(|&c| c as usize).sum();
                    let vals = s.get(i + 17..i + 17 + total).ok_or("truncated DHT")?.to_vec();
                    let h = JHuff::new(&counts, vals);
                    if tc == 0 {
                        dc[th] = Some(h);
                    } else {
                        ac[th] = Some(h);
                    }
                    i += 17 + total;
                }
                pos += s.len() + 2;
            }
            0xDB => {
                let s = seg(pos)?;
                let mut i = 0;
                while i < s.len() {
                    let pq = s[i] >> 4;
                    let tq = (s[i] & 3) as usize;
                    for (k, q) in qt[tq].iter_mut().enumerate() {
                        *q = if pq == 0 {
                            *s.get(i + 1 + k).ok_or("truncated DQT")? as u16
                        } else {
                            u16::from_be_bytes([
                                *s.get(i + 1 + 2 * k).ok_or("truncated DQT")?,
                                *s.get(i + 2 + 2 * k).ok_or("truncated DQT")?,
                            ])
                        };
                    }
                    i += 1 + if pq == 0 { 64 } else { 128 };
                }
                pos += s.len() + 2;
            }
            0xDD => {
                let s = seg(pos)?;
                restart = u16::from_be_bytes([s[0], *s.get(1).ok_or("bad DRI")?]) as usize;
                pos += s.len() + 2;
            }
            0xEE => {
                let s = seg(pos)?;
                if s.len() >= 12 && &s[..5] == b"Adobe" {
                    adobe_transform = Some(s[11]);
                }
                pos += s.len() + 2;
            }
            0xDA => {
                let s = seg(pos)?;
                if comps.is_empty() {
                    return Err("JPEG scan before frame header".into());
                }
                let ns = s[0] as usize;
                let mut scan: Vec<usize> = Vec::with_capacity(ns);
                for k in 0..ns {
                    let b = s.get(1 + k * 2..3 + k * 2).ok_or("truncated SOS")?;
                    let ci = comps
                        .iter()
                        .position(|c| c.id == b[0])
                        .ok_or("SOS references unknown component")?;
                    comps[ci].td = (b[1] >> 4) as usize & 3;
                    comps[ci].ta = (b[1] & 15) as usize & 3;
                    comps[ci].pred = 0;
                    scan.push(ci);
                }
                pos += s.len() + 2;
                let mut bits = JBits { data, pos, buf: 0, cnt: 0, hit_marker: false };
                let total_units = if ns == 1 {
                    let c = &comps[scan[0]];
                    let cw = (width * c.h).div_ceil(hmax);
                    let ch = (height * c.v).div_ceil(vmax);
                    cw.div_ceil(8) * ch.div_ceil(8)
                } else {
                    mcux * mcuy
                };
                let mut coef = [0f32; 64];
                let mut tmp = [0f32; 64];
                for unit in 0..total_units {
                    if restart > 0 && unit > 0 && unit % restart == 0 {
                        // byte-align, skip the RSTn marker and reset predictors
                        bits.reset();
                        while bits.pos + 1 < data.len()
                            && !(data[bits.pos] == 0xFF && (0xD0..=0xD7).contains(&data[bits.pos + 1]))
                        {
                            bits.pos += 1;
                        }
                        bits.pos = (bits.pos + 2).min(data.len());
                        for &ci in &scan {
                            comps[ci].pred = 0;
                        }
                    }
                    let mut blocks: Vec<(usize, usize, usize)> = Vec::with_capacity(10);
                    if ns == 1 {
                        let c = &comps[scan[0]];
                        let cw = (width * c.h).div_ceil(hmax).div_ceil(8);
                        blocks.push((scan[0], unit % cw, unit / cw));
                    } else {
                        let (mx, my) = (unit % mcux, unit / mcux);
                        for &ci in &scan {
                            let c = &comps[ci];
                            for by in 0..c.v {
                                for bx in 0..c.h {
                                    blocks.push((ci, mx * c.h + bx, my * c.v + by));
                                }
                            }
                        }
                    }
                    for (ci, bx, by) in blocks {
                        let c = &mut comps[ci];
                        let dch = dc[c.td].as_ref().ok_or("missing JPEG DC table")?;
                        let ach = ac[c.ta].as_ref().ok_or("missing JPEG AC table")?;
                        let q = &qt[c.tq];
                        coef.fill(0.0);
                        let t = bits.decode(dch)? as u32;
                        let diff = extend(bits.bits(t), t);
                        c.pred += diff;
                        coef[0] = c.pred as f32 * q[0] as f32;
                        let mut k = 1usize;
                        while k < 64 {
                            let rs = bits.decode(ach)?;
                            let (r, sz) = ((rs >> 4) as usize, (rs & 15) as u32);
                            if sz == 0 {
                                if r == 15 {
                                    k += 16;
                                    continue;
                                }
                                break;
                            }
                            k += r;
                            if k > 63 {
                                break;
                            }
                            coef[ZIGZAG[k]] = extend(bits.bits(sz), sz) as f32 * q[k] as f32;
                            k += 1;
                        }
                        // separable IDCT: rows then columns
                        for y in 0..8 {
                            for x in 0..8 {
                                let mut sum = 0.0;
                                for u in 0..8 {
                                    sum += cos[x][u] * coef[y * 8 + u];
                                }
                                tmp[y * 8 + x] = sum;
                            }
                        }
                        if bx >= c.bw || by >= c.bh {
                            continue;
                        }
                        let stride = c.bw * 8;
                        for x in 0..8 {
                            for (y, cos_y) in cos.iter().enumerate() {
                                let mut sum = 0.0;
                                for (v, &cv) in cos_y.iter().enumerate() {
                                    sum += cv * tmp[v * 8 + x];
                                }
                                let val = (sum + 128.0).round().clamp(0.0, 255.0) as u8;
                                c.plane[(by * 8 + y) * stride + bx * 8 + x] = val;
                            }
                        }
                    }
                }
                pos = bits.pos;
            }
            _ => {
                let s = seg(pos)?;
                pos += s.len() + 2;
            }
        }
    }
    if comps.is_empty() || width == 0 {
        return Err("JPEG has no frame".into());
    }
    let mut img = RgbaImage::new(width, height, [0, 0, 0, 255]);
    let rgb_direct = comps.len() == 3 && adobe_transform == Some(0);
    for y in 0..height {
        for x in 0..width {
            let sample = |c: &JComp| -> f32 {
                let sx = x * c.h / hmax;
                let sy = y * c.v / vmax;
                c.plane[sy * c.bw * 8 + sx] as f32
            };
            let px = if comps.len() == 1 {
                let g = sample(&comps[0]) as u8;
                [g, g, g, 255]
            } else if rgb_direct {
                [sample(&comps[0]) as u8, sample(&comps[1]) as u8, sample(&comps[2]) as u8, 255]
            } else {
                let (yy, cb, cr) = (sample(&comps[0]), sample(&comps[1]) - 128.0, sample(&comps[2]) - 128.0);
                let r = yy + 1.402 * cr;
                let g = yy - 0.344_136 * cb - 0.714_136 * cr;
                let b = yy + 1.772 * cb;
                [
                    r.round().clamp(0.0, 255.0) as u8,
                    g.round().clamp(0.0, 255.0) as u8,
                    b.round().clamp(0.0, 255.0) as u8,
                    255,
                ]
            };
            let i = (y * width + x) * 4;
            img.rgba[i..i + 4].copy_from_slice(&px);
        }
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_roundtrip_rgba_and_rgb() {
        let (w, h) = (37usize, 11usize);
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[(x * 7) as u8, (y * 20) as u8, ((x + y) * 3) as u8, (255 - x) as u8]);
            }
        }
        let png = crate::render::encode_png_rgba(w as u32, h as u32, &rgba);
        let img = decode_image(&png).expect("decode rgba png");
        assert_eq!((img.width, img.height), (w, h));
        assert_eq!(img.rgba, rgba);

        let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let png = crate::render::encode_png_rgb_bytes(w as u32, h as u32, &rgb);
        let img = decode_image(&png).expect("decode rgb png");
        for (a, b) in img.rgba.chunks_exact(4).zip(rgb.chunks_exact(3)) {
            assert_eq!(&a[..3], b);
            assert_eq!(a[3], 255);
        }
    }

    #[test]
    fn inflate_stored_block() {
        // BFINAL=1, BTYPE=00, LEN=3, NLEN=!3, "abc"
        let data = [0x01, 0x03, 0x00, 0xFC, 0xFF, b'a', b'b', b'c'];
        assert_eq!(inflate(&data).expect("inflate"), b"abc");
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode_image(b"GIF89a....").is_err());
        assert!(decode_image(&[0xFF, 0xD8, 0xFF, 0xD9]).is_err());
    }
}
