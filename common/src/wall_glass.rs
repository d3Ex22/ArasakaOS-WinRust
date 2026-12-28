//! The desktop's wallpapers as other programs' glass shows them: arasaka-shell writes one small, blurred copy per screen
//! each time it draws its pictures, and a window lays the part it stands on under itself.
use crate::{style::mix, theme};
use std::path::{Path, PathBuf};

/// A cell of the copy, in screen pixels.
pub const CELL: usize = 8;
const MAGIC: &[u8; 4] = b"AWG1";
/// More cells than any screen has: a file that says so is broken.
const MOST: usize = 1 << 20;

/// One screen's copy: `cols` x `rows` colours (COLORREF), one per cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    pub screen: (i32, i32, i32, i32),
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<u32>,
}

pub fn file() -> PathBuf {
    crate::arasaka::dir().join("glass.bin")
}

fn rgb(c: u32) -> [u32; 3] {
    [c & 255, c >> 8 & 255, c >> 16 & 255]
}

impl Pane {
    /// The copy of a screen's picture, `w` x `h` BGRA pixels.
    pub fn new(screen: (i32, i32, i32, i32), px: &[u8], w: usize, h: usize) -> Pane {
        let (cols, rows) = (w.div_ceil(CELL), h.div_ceil(CELL));
        let mut cells = Vec::with_capacity(cols * rows);
        for y in 0..rows {
            for x in 0..cols {
                let (mut sum, mut n) = ([0u32; 3], 0);
                for py in y * CELL..((y + 1) * CELL).min(h) {
                    for p in px[(py * w + x * CELL) * 4..(py * w + ((x + 1) * CELL).min(w)) * 4].chunks_exact(4) {
                        sum = [sum[0] + p[2] as u32, sum[1] + p[1] as u32, sum[2] + p[0] as u32];
                        n += 1;
                    }
                }
                cells.push(sum.iter().rev().fold(0, |c, s| c << 8 | s / n));
            }
        }
        let mut pane = Pane { screen, cols, rows, cells };
        pane.soften();
        pane.soften();
        pane
    }

    /// Each cell the mean of the nine around it: no cell shows once the copy is stretched.
    fn soften(&mut self) {
        let was = self.cells.clone();
        for y in 0..self.rows {
            for x in 0..self.cols {
                let mut sum = [0u32; 3];
                for dy in 0..3 {
                    for dx in 0..3 {
                        let (cx, cy) = ((x + dx).saturating_sub(1).min(self.cols - 1), (y + dy).saturating_sub(1).min(self.rows - 1));
                        for (s, v) in sum.iter_mut().zip(rgb(was[cy * self.cols + cx])) {
                            *s += v;
                        }
                    }
                }
                self.cells[y * self.cols + x] = sum.iter().rev().fold(0, |c, s| c << 8 | s / 9);
            }
        }
    }

    /// Lays `surface` over the copy: the glass step everywhere, and more only where `text` and `dim` would not read.
    pub fn veil(&mut self, surface: u32, text: u32, dim: u32) {
        let light = theme::contrast(surface, 0) > theme::contrast(text, 0);
        let reads = |g: u32| {
            let grey = g << 16 | g << 8 | g;
            theme::contrast(text, grey) >= theme::LEGIBLE.0 && theme::contrast(dim, grey) >= theme::LEGIBLE.1
        };
        // the grey nearest the text it still reads on: no channel of a cell goes past it
        let (far, end) = if light { ((0..=255).find(|&g| reads(g)), u32::MAX) } else { ((0..=255).rev().find(|&g| reads(g)), 0) };
        let channel = |c: u32| rgb(c).into_iter().fold(end, |a, v| if light { a.min(v) } else { a.max(v) }) as f32;
        let ground = channel(surface);
        for c in &mut self.cells {
            let glass = mix(*c, surface, theme::GLASS);
            let v = channel(glass);
            let over = far.map_or(1.0, |far| if light { far as f32 - v } else { v - far as f32 } / (v - ground).abs().max(1.0));
            *c = mix(glass, surface, over.clamp(0.0, 1.0));
        }
    }

    fn holds(&self, (x, y): (i32, i32)) -> bool {
        let (l, t, r, b) = self.screen;
        x >= l && x < r && y >= t && y < b
    }

    /// Fills `dst`, `w` pixels a line (0x00RRGGBB), with what lies under a window whose top left is at `at` on the
    /// screens; past the screen's edge its last cells go on.
    pub fn fill(&self, dst: &mut [u32], w: usize, at: (i32, i32)) {
        const ONE: i32 = 256;
        // under one level, so the long dark gradients show no bands
        const DITHER: [[i32; 4]; 4] = [[0, 128, 32, 160], [192, 64, 224, 96], [48, 176, 16, 144], [240, 112, 208, 80]];
        let cell = CELL as i32;
        // from a cell's middle to the next one's
        let place = |v: i32, most: usize| {
            let v = v - cell / 2;
            let i = v.div_euclid(cell);
            let last = most as i32 - 1;
            (i.clamp(0, last) as usize, (i + 1).clamp(0, last) as usize, v.rem_euclid(cell))
        };
        let across: Vec<_> = (0..w as i32).map(|x| place(x + at.0 - self.screen.0, self.cols)).collect();
        let mut line = vec![[0i32; 3]; self.cols];
        for (y, out) in dst.chunks_mut(w.max(1)).enumerate() {
            let (a, b, k) = place(y as i32 + at.1 - self.screen.1, self.rows);
            for (x, l) in line.iter_mut().enumerate() {
                let (a, b) = (rgb(self.cells[a * self.cols + x]), rgb(self.cells[b * self.cols + x]));
                *l = std::array::from_fn(|i| (a[i] as i32 * (cell - k) + b[i] as i32 * k) * ONE / cell);
            }
            let dither = &DITHER[y & 3];
            for (x, (px, &(a, b, k))) in out.iter_mut().zip(&across).enumerate() {
                let (a, b, d) = (&line[a], &line[b], dither[x & 3]);
                let c = |i: usize| (((a[i] * (cell - k) + b[i] * k) / cell + d) >> 8) as u32;
                *px = c(0) << 16 | c(1) << 8 | c(2);
            }
        }
    }
}

/// The copy of the screen that holds the middle of a window of `size` standing at `at`, else the first one.
pub fn on(panes: &[Pane], at: (i32, i32), size: (usize, usize)) -> Option<&Pane> {
    let middle = (at.0 + size.0 as i32 / 2, at.1 + size.1 as i32 / 2);
    panes.iter().find(|p| p.holds(middle)).or(panes.first())
}

fn bytes(panes: &[Pane]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    for p in panes {
        let (l, t, r, b) = p.screen;
        [l, t, r, b, p.cols as i32, p.rows as i32].iter().for_each(|v| out.extend(v.to_le_bytes()));
        p.cells.iter().for_each(|c| out.extend(c.to_le_bytes()));
    }
    out
}

fn parse(data: &[u8]) -> Option<Vec<Pane>> {
    let mut rest = data.strip_prefix(MAGIC)?.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut out = Vec::new();
    while let Some(l) = rest.next() {
        let mut next = || rest.next().map(|v| v as i32);
        let screen = (l as i32, next()?, next()?, next()?);
        let (cols, rows) = (usize::try_from(next()?).ok()?, usize::try_from(next()?).ok()?);
        let n = cols.checked_mul(rows).filter(|n| (1..=MOST).contains(n))?;
        let cells: Vec<u32> = rest.by_ref().take(n).collect();
        if cells.len() != n {
            return None;
        }
        out.push(Pane { screen, cols, rows, cells });
    }
    Some(out)
}

pub fn write(path: &Path, panes: &[Pane]) -> std::io::Result<()> {
    crate::style::write_atomic_bytes(path, &bytes(panes))
}

/// The copies in `path`; `None` when there are none or the file is broken.
pub fn read(path: &Path) -> Option<Vec<Pane>> {
    parse(&std::fs::read(path).ok()?).filter(|p| !p.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(w: i32, h: i32) -> (i32, i32, i32, i32) {
        (-w, 40, 0, 40 + h)
    }

    #[test]
    fn a_flat_picture_stays_its_colour_wherever_the_window_stands() {
        let px: Vec<u8> = [30u8, 20, 200, 255].repeat(100 * 60);
        let p = Pane::new(screen(100, 60), &px, 100, 60);
        assert_eq!((p.cols, p.rows), (13, 8), "the last cells are cut short");
        for at in [(-100, 40), (-50, 60), (-5000, -5000), (5000, 5000)] {
            let mut dst = vec![0; 33 * 9];
            p.fill(&mut dst, 33, at);
            assert!(dst.iter().all(|&c| c == 0x00C8_141E), "{at:?}");
        }
    }

    #[test]
    fn the_picture_stays_in_place_as_the_window_moves() {
        let px: Vec<u8> = (0..64).flat_map(|y| (0..160).flat_map(move |x| [x as u8, y as u8, 0, 255])).collect();
        let p = Pane::new(screen(160, 64), &px, 160, 64);
        let (mut a, mut b) = (vec![0; 40 * 20], vec![0; 40 * 20]);
        p.fill(&mut a, 40, (-120, 50));
        p.fill(&mut b, 40, (-116, 54)); // by the dither's own step
        assert_eq!(a[4 * 40 + 4..4 * 40 + 40], b[..36]);
    }

    #[test]
    fn text_reads_on_every_cell_and_a_dark_picture_still_shows() {
        for (surface, text, dim) in [(0x000C_0A0A, 0x00F0_F0F0, 0x0090_9090), (0x00F6_F6F6, 0x0018_1818, 0x0060_6060)] {
            let cells = vec![0, 0x00FF_FFFF, 0x0000_00FF, 0x0000_FF00, 0x00FF_0000, 0x0020_1030, 0x00C0_D0E0];
            let mut p = Pane { screen: (0, 0, 56, 8), cols: 7, rows: 1, cells: cells.clone() };
            p.veil(surface, text, dim);
            for (was, c) in cells.iter().zip(&p.cells) {
                assert!(theme::contrast(text, *c) >= 4.4 && theme::contrast(dim, *c) >= 2.9, "{was:06X} -> {c:06X}");
            }
            assert_ne!(p.cells[5], p.cells[6], "the picture shows");
        }
    }

    #[test]
    fn the_file_reads_back_and_a_broken_one_is_refused() {
        let px = [1u8, 2, 3, 255].repeat(32 * 16);
        let panes = vec![Pane::new(screen(32, 16), &px, 32, 16), Pane::new(screen(16, 16), &px, 16, 16)];
        let data = bytes(&panes);
        assert_eq!(parse(&data), Some(panes));
        assert_eq!(parse(&data[..data.len() - 4]), None);
        assert_eq!(parse(b"nope"), None);
        let mut huge = MAGIC.to_vec();
        huge.extend([0u8; 16]);
        huge.extend([0xFF, 0xFF, 0xFF, 0x7F].repeat(2));
        assert_eq!(parse(&huge), None);
    }
}
