//! Living wallpapers, as the previous theme had them: a picture may rain, have dust float in its light or lightning
//! in its clouds, as `Wallpapers\effets.txt` says (`01 V.jpg = pluie eclairs`). Drawn at half size, 12 times a
//! second, on a layer of its own over the picture: the picture itself is never drawn again.
use crate::{
    bar::pal,
    wall::Dice,
    widgets::Kept,
};
use arasaka_ui::{Dc, Gpu, ID2D1Bitmap1, ID2D1Brush, rgba, v};
use winrust_common::theme::{self, EffectDims, FLICKER};
use arasaka_ui::Instant;
use std::time::Duration;
use windows::{
    Win32::Graphics::Direct2D::*,
    core::{Interface, Result},
};

fn fx() -> EffectDims {
    theme::global().effects()
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Kinds {
    pub rain: bool,
    pub dust: bool,
    pub bolts: bool,
}

impl Kinds {
    pub fn any(self) -> bool {
        self.rain || self.dust || self.bolts
    }
}

/// The effects of the picture `name`, from the list beside the pictures.
pub fn kinds(name: &str) -> Kinds {
    let text = std::fs::read_to_string(crate::config::dir().join("Wallpapers").join("effets.txt")).unwrap_or_default();
    kinds_in(&text, name)
}

fn kinds_in(text: &str, name: &str) -> Kinds {
    let Some((_, list)) = text.lines().filter_map(|l| l.split_once('=')).find(|(n, _)| n.trim().eq_ignore_ascii_case(name)) else { return Kinds::default() };
    let words: Vec<String> = list.split([' ', ',']).map(|w| w.trim().to_lowercase()).collect();
    let has = |k: &str| words.iter().any(|w| w == k);
    Kinds { rain: has("pluie"), dust: has("poussiere") || has("poussière"), bolts: has("eclairs") || has("éclairs") }
}

struct Streak {
    x: f32,
    y: f32,
    speed: f32,
    len: f32,
    shade: usize,
}

struct Mote {
    x: f32,
    y: f32,
    r: f32,
    vx: f32,
    vy: f32,
    alpha: f32,
    phase: f32,
    ember: bool,
}

/// A flash: where it lights the clouds, and the opacity steps it flickers through.
struct Flash {
    x: f32,
    y: f32,
    step: usize,
    at: Instant,
}

pub struct Fx {
    pub kinds: Kinds,
    w: f32,
    h: f32,
    dice: Dice,
    rain: Vec<Streak>,
    dust: Vec<Mote>,
    flash: Option<Flash>,
    next_flash: Instant,
    /// The rain's four shades, and the flash's glow, moved and dimmed for each flash.
    pens: Kept<([ID2D1Brush; 4], ID2D1RadialGradientBrush)>,
    d: EffectDims,
}

impl Fx {
    /// `w`, `h`: the layer's size, half the screen's.
    pub fn new(kinds: Kinds, w: f32, h: f32) -> Self {
        let d = fx();
        let mut me = Self { kinds, w, h, dice: Dice::new(), rain: Vec::new(), dust: Vec::new(), flash: None, next_flash: Instant::now(), pens: Kept::default(), d };
        if kinds.rain {
            me.rain = (0..(w * h / d.rain_area) as usize).map(|_| me.streak(true)).collect();
        }
        if kinds.dust {
            me.dust = (0..(w * h / d.dust_area).round() as usize).map(|_| me.mote(None)).collect();
        }
        me.next_flash = me.after_flash();
        me
    }

    fn unit(&mut self) -> f32 {
        self.dice.below(1_000_000) as f32 / 1_000_000.0
    }

    fn streak(&mut self, anywhere: bool) -> Streak {
        let (z, d) = (self.unit(), self.d);
        let (right, above, spread) = d.drop_room;
        let x = self.unit() * (self.w + right);
        let y = if anywhere { self.unit() * self.h } else { -above - self.unit() * spread };
        // the brightest shade is the last, and only the bright share gets it
        let dim = d.rain_alpha.len() - 1;
        let shade = if self.unit() < d.bright { dim } else { (z * dim as f32) as usize };
        Streak { x, y, speed: d.drop_speed.0 + z * d.drop_speed.1, len: d.drop_len.0 + z * d.drop_len.1, shade }
    }

    fn mote(&mut self, y: Option<f32>) -> Mote {
        let (z, d) = (self.unit(), self.d);
        Mote {
            x: self.unit() * self.w,
            y: y.unwrap_or_else(|| self.unit() * self.h),
            r: d.mote_r.0 + z * d.mote_r.1,
            vx: (self.unit() - 0.5) * d.mote_vx,
            vy: -d.mote_vy.0 - self.unit() * d.mote_vy.1,
            alpha: d.mote_alpha.0 + z * d.mote_alpha.1,
            phase: self.unit() * d.phase.0,
            ember: self.unit() < d.embers,
        }
    }

    fn after_flash(&mut self) -> Instant {
        Instant::now() + Duration::from_millis(self.d.bolt_ms.0 + self.dice.below(self.d.bolt_ms.1 as usize) as u64)
    }

    /// Moves everything one frame on; returns the time to the next frame, in ms.
    pub fn step(&mut self) -> u32 {
        let d = self.d;
        for i in 0..self.rain.len() {
            let s = &mut self.rain[i];
            s.y += s.speed;
            s.x -= s.speed * d.slant;
            if s.y > self.h + d.drop_out {
                self.rain[i] = self.streak(false);
            }
        }
        for i in 0..self.dust.len() {
            let m = &mut self.dust[i];
            m.x += m.vx;
            m.y += m.vy;
            m.phase += d.phase.1;
            if m.y < -d.mote_out || m.x < -d.mote_out || m.x > self.w + d.mote_out {
                self.dust[i] = self.mote(Some(self.h + d.mote_in));
            }
        }
        if self.kinds.bolts {
            let now = Instant::now();
            match &mut self.flash {
                Some(f) if now >= f.at => {
                    f.step += 1;
                    if f.step >= FLICKER.len() {
                        self.flash = None;
                        self.next_flash = self.after_flash();
                    } else {
                        f.at = now + Duration::from_millis(FLICKER[f.step].1);
                    }
                }
                None if now >= self.next_flash => {
                    let (x0, xs, y0, ys) = self.d.bolt_at;
                    let (x, y) = (x0 + self.unit() * xs, y0 + self.unit() * ys);
                    self.flash = Some(Flash { x, y, step: 0, at: now + Duration::from_millis(FLICKER[0].1) });
                }
                _ => {}
            }
        }
        if self.flash.is_some() {
            self.d.flash_ms
        } else if self.resting() {
            (self.next_flash.saturating_duration_since(Instant::now()).as_millis() as u32).max(self.d.frame_ms)
        } else {
            self.d.frame_ms
        }
    }

    /// Only lightning and no flash under way: nothing to draw until the next one.
    pub fn resting(&self) -> bool {
        !self.kinds.rain && !self.kinds.dust && self.flash.is_none()
    }

    pub fn draw(&self, gpu: &Gpu, dc: &Dc, mote: &ID2D1Bitmap1, ember: &ID2D1Bitmap1) -> Result<()> {
        unsafe {
            for m in &self.dust {
                let a = m.alpha * (self.d.twinkle.0 + self.d.twinkle.1 * m.phase.sin());
                let r = arasaka_ui::rect(m.x - m.r, m.y - m.r, m.r * 2.0, m.r * 2.0);
                dc.DrawBitmap(if m.ember { ember } else { mote }, Some(&r), a, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
            }
            if self.rain.is_empty() && self.flash.is_none() {
                return Ok(());
            }
            let pens = self.pens.get(|| {
                let b = |hex: u32, a: f32| gpu.brush(rgba(hex, a));
                let (d, glare) = (self.d, theme::global().desk().glare);
                let [(s0, r0, a0), (s1, r1, a1)] = d.bolt_glow;
                let stops = [(s0, rgba(winrust_common::style::mix(glare, pal::red(), r0), a0)), (s1, rgba(winrust_common::style::mix(glare, pal::red(), r1), a1)), (1.0, rgba(0, 0.0))];
                let glow = gpu.radial(0.0, 0.0, self.w * d.bolt_size.0, self.h * d.bolt_size.1, &stops)?.cast()?;
                let [a, b2, c, e] = d.rain_alpha;
                Ok(([b(pal::ink(), a)?, b(pal::ink(), b2)?, b(pal::ink(), c)?, b(pal::red(), e)?], glow))
            })?;
            let (shades, glow) = &*pens;
            for (k, pen) in shades.iter().enumerate() {
                for s in self.rain.iter().filter(|s| s.shade == k) {
                    dc.DrawLine(v(s.x, s.y), v(s.x + s.len * self.d.slant, s.y - s.len), pen, 1.0, None);
                }
            }
            if let Some(f) = &self.flash {
                let a = FLICKER[f.step].0;
                if a > 0.0 {
                    glow.SetCenter(v(f.x * self.w, f.y * self.h));
                    glow.SetOpacity(a);
                    dc.FillRectangle(&arasaka_ui::rect(0.0, 0.0, self.w, self.h), glow);
                }
            }
        }
        Ok(())
    }
}

/// A soft round glow, 16 pixels across, stamped for every grain of dust.
pub fn sprite(gpu: &Gpu, colour: u32) -> Result<ID2D1Bitmap1> {
    let mut px = vec![0u8; 16 * 16 * 4];
    let peak = theme::global().effects().sprite;
    for y in 0..16 {
        for x in 0..16 {
            let d = (((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt() / 8.0).min(1.0);
            let a = peak * (1.0 - d);
            let i = (y * 16 + x) * 4;
            px[i] = ((colour & 0xFF) as f32 * a) as u8;
            px[i + 1] = (((colour >> 8) & 0xFF) as f32 * a) as u8;
            px[i + 2] = (((colour >> 16) & 0xFF) as f32 * a) as u8;
            px[i + 3] = (255.0 * a) as u8;
        }
    }
    gpu.bitmap(16, 16, &px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_are_read_per_picture() {
        let text = "01 V.jpg = pluie\r\n02 Judy.jpg = pluie eclairs\r\n03 Panam.jpg = poussiere\r\n";
        assert_eq!(kinds_in(text, "02 judy.jpg"), Kinds { rain: true, dust: false, bolts: true });
        assert_eq!(kinds_in(text, "03 Panam.jpg"), Kinds { rain: false, dust: true, bolts: false });
        assert!(!kinds_in(text, "04 Other.jpg").any());
    }

    #[test]
    fn rain_falls_and_comes_back_from_the_top() {
        let mut fx = Fx::new(Kinds { rain: true, ..Default::default() }, 640.0, 360.0);
        assert!(!fx.rain.is_empty());
        for _ in 0..100 {
            fx.step();
        }
        assert!(fx.rain.iter().all(|s| s.y <= 360.0 + 20.0 + 44.0));
    }

    #[test]
    fn dust_is_as_dense_on_every_screen() {
        let dust = |w: f32, h: f32| Fx::new(Kinds { dust: true, ..Default::default() }, w, h).dust.len();
        assert_eq!((dust(960.0, 540.0), dust(1920.0, 1080.0), dust(640.0, 360.0)), (70, 280, 31));
    }
}
