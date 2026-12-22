//! Straight RGBA8 pictures and the PNG files the bench writes and reads back: 8-bit RGBA, not interlaced. Only the
//! bench's own files are read, so nothing else of the format is needed.

pub struct Image {
    pub w: usize,
    pub h: usize,
    /// RGBA, straight alpha, rows top-down.
    pub px: Vec<u8>,
}

impl Image {
    pub fn new(w: usize, h: usize, fill: [u8; 4]) -> Image {
        Image { w, h, px: fill.repeat(w * h) }
    }

    /// The shell's raw snapshot: premultiplied BGRA, top-down.
    pub fn from_bgra_premul(w: usize, h: usize, raw: &[u8]) -> Image {
        let mut px = Vec::with_capacity(w * h * 4);
        for p in raw.chunks_exact(4) {
            let a = p[3] as u32;
            let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a / 2) / a).min(255) as u8 };
            px.extend_from_slice(&[un(p[2]), un(p[1]), un(p[0]), p[3]]);
        }
        Image { w, h, px }
    }

    pub fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.w + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    pub fn set(&mut self, x: usize, y: usize, c: [u8; 4]) {
        let i = (y * self.w + x) * 4;
        self.px[i..i + 4].copy_from_slice(&c);
    }

    /// `self` over `under` at (`x`, `y`) of it, as an opaque picture the size of `self`.
    pub fn over(&self, under: &Image, x: i64, y: i64) -> Image {
        let mut out = Image::new(self.w, self.h, [0, 0, 0, 255]);
        for j in 0..self.h {
            for i in 0..self.w {
                let (ux, uy) = ((x + i as i64).clamp(0, under.w as i64 - 1) as usize, (y + j as i64).clamp(0, under.h as i64 - 1) as usize);
                let (f, b) = (self.at(i, j), under.at(ux, uy));
                let a = f[3] as u32;
                let mix = |k: usize| ((f[k] as u32 * a + b[k] as u32 * (255 - a) + 127) / 255) as u8;
                out.set(i, j, [mix(0), mix(1), mix(2), 255]);
            }
        }
        out
    }

    /// Shrunk by a whole factor, each pixel the mean of its block.
    pub fn shrink(&self, k: usize) -> Image {
        let (w, h) = ((self.w / k).max(1), (self.h / k).max(1));
        let mut out = Image::new(w, h, [0; 4]);
        for y in 0..h {
            for x in 0..w {
                let mut s = [0u32; 4];
                for j in 0..k.min(self.h - y * k) {
                    for i in 0..k.min(self.w - x * k) {
                        let p = self.at(x * k + i, y * k + j);
                        (0..4).for_each(|c| s[c] += p[c] as u32);
                    }
                }
                let n = (k * k) as u32;
                out.set(x, y, s.map(|v| (v / n) as u8));
            }
        }
        out
    }
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32fast::hash(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i16 + b as i16 - c as i16;
    let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
    if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
}

/// The filter's prediction of byte `i` of a row, from the reconstructed row and the one above.
fn predict(kind: u8, row: &[u8], up: &[u8], i: usize) -> u8 {
    let a = if i >= 4 { row[i - 4] } else { 0 };
    let (b, c) = (up[i], if i >= 4 { up[i - 4] } else { 0 });
    match kind {
        1 => a,
        2 => b,
        3 => ((a as u16 + b as u16) / 2) as u8,
        4 => paeth(a, b, c),
        _ => 0,
    }
}

pub fn encode(img: &Image) -> Vec<u8> {
    let stride = img.w * 4;
    let mut raw = Vec::with_capacity((stride + 1) * img.h);
    let zero = vec![0u8; stride];
    let mut best = vec![0u8; stride];
    for y in 0..img.h {
        let row = &img.px[y * stride..(y + 1) * stride];
        let up = if y > 0 { &img.px[(y - 1) * stride..y * stride] } else { &zero[..] };
        // the filter with the smallest sum of residuals, the usual heuristic
        let mut best_kind = 0u8;
        let mut best_sum = u64::MAX;
        let mut cur = vec![0u8; stride];
        for kind in 0..5u8 {
            let mut sum = 0u64;
            for i in 0..stride {
                cur[i] = row[i].wrapping_sub(predict(kind, row, up, i));
                sum += (cur[i] as i8).unsigned_abs() as u64;
            }
            if sum < best_sum {
                (best_sum, best_kind) = (sum, kind);
                best.copy_from_slice(&cur);
            }
        }
        raw.push(best_kind);
        raw.extend_from_slice(&best);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(img.w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(img.h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
    chunk(&mut out, b"IEND", &[]);
    out
}

pub fn load(path: &std::path::Path) -> Option<Image> {
    decode(&std::fs::read(path).ok()?)
}

pub fn decode(data: &[u8]) -> Option<Image> {
    if data.get(..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let (mut at, mut w, mut h, mut idat) = (8, 0usize, 0usize, Vec::new());
    while at + 8 <= data.len() {
        let len = u32::from_be_bytes(data[at..at + 4].try_into().ok()?) as usize;
        let kind = &data[at + 4..at + 8];
        let body = data.get(at + 8..at + 8 + len)?;
        match kind {
            b"IHDR" => {
                (w, h) = (u32::from_be_bytes(body[0..4].try_into().ok()?) as usize, u32::from_be_bytes(body[4..8].try_into().ok()?) as usize);
                if body[8..13] != [8, 6, 0, 0, 0] {
                    return None;
                }
            }
            b"IDAT" => idat.extend_from_slice(body),
            _ => {}
        }
        at += 12 + len;
    }
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat).ok()?;
    let stride = w * 4;
    let mut px = vec![0u8; stride * h];
    for y in 0..h {
        let kind = *raw.get(y * (stride + 1))?;
        let src = raw.get(y * (stride + 1) + 1..(y + 1) * (stride + 1))?;
        let (done, rest) = px.split_at_mut(y * stride);
        let up = if y > 0 { done[(y - 1) * stride..].to_vec() } else { vec![0; stride] };
        let row = &mut rest[..stride];
        for i in 0..stride {
            row[i] = src[i].wrapping_add(predict(kind, row, &up, i));
        }
    }
    Some(Image { w, h, px })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_comes_back_as_written() {
        let mut img = Image::new(37, 23, [0; 4]);
        for y in 0..23 {
            for x in 0..37 {
                img.set(x, y, [(x * 7) as u8, (y * 11) as u8, ((x * y) % 256) as u8, (255 - x * 3) as u8]);
            }
        }
        let back = decode(&encode(&img)).unwrap();
        assert_eq!((back.w, back.h), (37, 23));
        assert!(back.px == img.px);
    }

    #[test]
    fn premultiplied_bgra_is_turned_straight() {
        let img = Image::from_bgra_premul(1, 1, &[0, 64, 128, 128]);
        assert_eq!(img.at(0, 0), [255, 128, 0, 128]);
    }
}
