//! The window animations on the real pixels: at each instant, which parts of the window's picture show where, as live
//! DWM thumbnails of the cloaked window. Pure geometry, the same for the shell and for its films.

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub fn at(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { left: x, top: y, right: x + w, bottom: y + h }
    }
    pub fn w(&self) -> f32 {
        self.right - self.left
    }
    pub fn h(&self) -> f32 {
        self.bottom - self.top
    }
    fn mid(&self) -> (f32, f32) {
        ((self.left + self.right) / 2.0, (self.top + self.bottom) / 2.0)
    }
    fn shifted(&self, dx: f32, dy: f32) -> Self {
        Self { left: self.left + dx, top: self.top + dy, right: self.right + dx, bottom: self.bottom + dy }
    }
    fn centred(&self, w: f32, h: f32) -> Self {
        let (x, y) = self.mid();
        Self::at(x - w / 2.0, y - h / 2.0, w, h)
    }
    fn grown(&self, by: f32) -> Self {
        Self { left: self.left - by, top: self.top - by, right: self.right + by, bottom: self.bottom + by }
    }
    fn lerp(a: Self, b: Self, t: f32) -> Self {
        let m = |x: f32, y: f32| x + (y - x) * t;
        Self { left: m(a.left, b.left), top: m(a.top, b.top), right: m(a.right, b.right), bottom: m(a.bottom, b.bottom) }
    }
    /// The part of `self` that `part` is of `whole`.
    fn mapped(&self, part: Rect, whole: Rect) -> Self {
        let (sx, sy) = (self.w() / whole.w().max(1.0), self.h() / whole.h().max(1.0));
        Self { left: self.left + (part.left - whole.left) * sx, top: self.top + (part.top - whole.top) * sy, right: self.left + (part.right - whole.left) * sx, bottom: self.top + (part.bottom - whole.top) * sy }
    }
}

/// What a window does, in screen pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Open(Rect),
    Close(Rect),
    /// From the window to its tile.
    Minimize(Rect, Rect),
    /// From its tile to the window.
    Restore(Rect, Rect),
    /// From the frame it had to the one it has.
    Maximize(Rect, Rect),
}

impl Way {
    /// The frame the window's picture has while this plays.
    pub fn body(self) -> Rect {
        match self {
            Way::Open(r) | Way::Close(r) | Way::Minimize(r, _) | Way::Restore(_, r) | Way::Maximize(_, r) => r,
        }
    }
    /// Every place it passes, for the overlay to hold them.
    pub fn span(self) -> Rect {
        let (a, b) = match self {
            Way::Open(r) | Way::Close(r) => (r, r),
            Way::Minimize(a, b) | Way::Restore(a, b) | Way::Maximize(a, b) => (a, b),
        };
        Rect { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
    }
}

/// One live part of the window's picture: `src` in the window's own pixels, `dst` on the screen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shot {
    pub src: Rect,
    pub dst: Rect,
    pub alpha: f32,
}

/// The theme's numbers for these motions, lengths already in pixels of the screen they play on. Times are shares of the
/// motion's time.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Dims {
    /// Bands: how many, when the first moves, the lag to the next, how long each takes, how far aside they come from (a
    /// share of the width), the light of the trail each leaves.
    pub bands: usize,
    pub band_from: f32,
    pub band_lag: f32,
    pub band_len: f32,
    pub band_stray: f32,
    pub trail: f32,
    /// Scan: when the front leaves the top and reaches the bottom; the smear's height (px) and length (share of the
    /// height) and light; the light of the picture ahead of the front.
    pub scan: (f32, f32),
    pub smear: f32,
    pub smear_long: f32,
    pub smear_light: f32,
    pub ahead: f32,
    /// Glitch: how the picture tears, how far its slices stray (share of the width), when they come in and when they
    /// settle, the hard steps, the light of the echo a thrown slice leaves.
    pub signal: Signal,
    pub stray: f32,
    pub drop: (f32, f32),
    pub steps: usize,
    pub fringe: f32,
    /// Projection: when it is a line, when it stands; the line (px), the dot (px), the overshoot, the shimmer's light.
    pub crt: (f32, f32),
    pub line: f32,
    pub dot: f32,
    pub overshoot: f32,
    pub shimmer: f32,
    /// To the tile: when it lands, how long it squashes first; the echoes, their lag and light; the jumps (share of the
    /// width).
    pub fly: f32,
    pub squash: f32,
    pub echoes: usize,
    pub echo_lag: f32,
    pub echo_light: f32,
    pub jump: f32,
    /// Maximizing: when it leaves the old frame and reaches the new; the flash around it (px) and its light.
    pub morph: (f32, f32),
    pub flash: f32,
    pub flash_light: f32,
}

fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

/// Where `k` is between `a` and `b`, as a share.
fn seg(k: f32, a: f32, b: f32) -> f32 {
    if b <= a { if k >= b { 1.0 } else { 0.0 } } else { clamp01((k - a) / (b - a)) }
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_in(t: f32) -> f32 {
    t.powi(3)
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 { 4.0 * t.powi(3) } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

/// Past 1 and back, by `over`.
fn back_out(t: f32, over: f32) -> f32 {
    let c = over * 10.0;
    1.0 + (c + 1.0) * (t - 1.0).powi(3) + c * (t - 1.0).powi(2)
}

/// A steady pseudo-random share for `i` and `j`.
fn noise(i: usize, j: usize) -> f32 {
    let mut x = (i as u32).wrapping_mul(0x9E37_79B9) ^ (j as u32).wrapping_mul(0x85EB_CA6B) ^ 0x27D4_EB2F;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65536.0
}

/// The bands' rows of a picture `h` high.
fn band(i: usize, n: usize, w: f32, h: f32) -> Rect {
    Rect { left: 0.0, top: h * i as f32 / n as f32, right: w, bottom: h * (i + 1) as f32 / n as f32 }
}

/// A signal breaking up: a picture cut in uneven slices, a run of neighbours thrown sideways together on each hard step
/// and now and then one alone the other way, the rest holding. Every glitch tears this way: on real pixels, on the
/// plates over a window, on popups, widgets, the wallpaper and the logo.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Signal {
    /// Slices, and the least weight of one against an even one.
    pub slices: usize,
    pub least: f32,
    /// The share of the slices a step throws together at most, and the odds that one outside that run jumps alone.
    pub run: f32,
    pub lone: f32,
    /// Glitches of one seed tear alike.
    pub seed: usize,
}

impl Signal {
    fn weight(&self, i: usize) -> f32 {
        self.least + noise(i, self.seed)
    }

    /// Slice `i`'s top and bottom, shares of the height.
    pub fn slice(&self, i: usize) -> (f32, f32) {
        let total: f32 = (0..self.slices).map(|j| self.weight(j)).sum();
        let top: f32 = (0..i).map(|j| self.weight(j)).sum();
        (top / total, (top + self.weight(i)) / total)
    }

    /// How far slice `i` is thrown on hard step `step`, -1 to 1, 0 where it holds.
    pub fn throw(&self, i: usize, step: usize) -> f32 {
        let n = self.slices.max(1);
        let roll = |k: usize| noise(step, self.seed.wrapping_mul(31).wrapping_add(k));
        let (start, long) = ((roll(1) * n as f32) as usize, 1 + (roll(2) * self.run * n as f32) as usize);
        let way = if roll(3) < 0.5 { -1.0 } else { 1.0 };
        let own = noise(i + n * step, self.seed ^ 0x5F35);
        if (start..start + long).contains(&i) {
            way * (0.4 + 0.6 * own)
        } else if roll(4 + i) < self.lone {
            -way * own * 0.5
        } else {
            0.0
        }
    }

    /// Whether slice `i` drops out for hard step `step`, `wild` the share of the signal lost.
    pub fn lost(&self, i: usize, step: usize, wild: f32) -> bool {
        noise(i + self.slices * step, self.seed ^ 0x2C9B) < self.lone * wild
    }
}

/// Slice `i` of `s` across a picture `w` by `h`.
fn slice(s: &Signal, i: usize, w: f32, h: f32) -> Rect {
    let (top, bottom) = s.slice(i);
    Rect { left: 0.0, top: top * h, right: w, bottom: bottom * h }
}

fn whole(w: f32, h: f32) -> Rect {
    Rect::at(0.0, 0.0, w, h)
}

/// How many shots `variant` plays for `way`: as many on every frame.
pub fn count(variant: &str, way: Way, d: &Dims) -> usize {
    let mut out = Vec::new();
    shots(variant, way, 0.0, d, &mut out);
    out.len()
}

/// The shots of `variant` playing `way` at `k`, a share of its time, into `out`. At the end of an opening, a restore or
/// a maximize the whole picture stands on the window, at full light; a closing and a minimize end with nothing lit.
pub fn shots(variant: &str, way: Way, k: f32, d: &Dims, out: &mut Vec<Shot>) {
    out.clear();
    let k = clamp01(k);
    let body = way.body();
    let (w, h) = (body.w(), body.h());
    match way {
        Way::Open(r) => open(variant, r, k, d, w, h, out),
        Way::Close(r) => close(variant, r, k, d, w, h, out),
        Way::Minimize(r, t) => {
            fly(variant, r, t, k, d, w, h, out);
            echoes(variant, r, t, k, d, w, h, out);
        }
        Way::Restore(t, r) => {
            fly(variant, r, t, 1.0 - k, d, w, h, out);
            echoes(variant, r, t, 1.0 - k, d, w, h, out);
        }
        Way::Maximize(a, b) => grow(variant, a, b, k, d, w, h, out),
    }
}

fn open(variant: &str, r: Rect, k: f32, d: &Dims, w: f32, h: f32, out: &mut Vec<Shot>) {
    match variant {
        "bands" => {
            for i in 0..d.bands {
                let from = d.band_from + d.band_lag * i as f32;
                let u = seg(k, from, from + d.band_len);
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let dx = side * (1.0 - ease_out(u)) * w * d.band_stray;
                let src = band(i, d.bands, w, h);
                let at = src.shifted(r.left, r.top);
                out.push(Shot { src, dst: at.shifted(dx * 2.0, 0.0), alpha: d.trail * (1.0 - u) * (u * 4.0).min(1.0) });
                out.push(Shot { src, dst: at.shifted(dx, 0.0), alpha: ease_out(u) });
            }
        }
        "scan" => {
            let p = ease_in_out(seg(k, d.scan.0, d.scan.1));
            let front = h * p;
            let src = Rect { bottom: front, ..whole(w, h) };
            out.push(Shot { src: whole(w, h), dst: r, alpha: d.ahead * (1.0 - p) * seg(k, 0.0, d.scan.0.max(0.01)) });
            out.push(Shot { src, dst: src.shifted(r.left, r.top), alpha: 1.0 });
            let strip = Rect { top: (front - d.smear).max(0.0), bottom: front.max(d.smear.min(h)), ..whole(w, h) };
            let long = h * d.smear_long * (1.0 - p);
            out.push(Shot { src: strip, dst: Rect { top: r.top + front, bottom: r.top + front + long, ..r }, alpha: d.smear_light * (1.0 - p) });
        }
        "glitch" => glitch(r, k, d, w, h, false, out),
        _ => {
            let (line, stand) = d.crt;
            let u1 = seg(k, 0.0, line);
            let u2 = seg(k, line, stand);
            let wide = d.dot + (w - d.dot) * ease_out(u1);
            let tall = d.line + (h - d.line) * back_out(u2, d.overshoot);
            out.push(Shot { src: whole(w, h), dst: r.centred(wide, tall.max(d.line)), alpha: ease_out(seg(u1, 0.0, 0.3)) });
            let flick = if (k * d.steps as f32 * 4.0) as usize % 2 == 0 { 1.0 } else { 0.4 };
            out.push(Shot { src: whole(w, h), dst: r.centred(wide, tall.max(d.line)).grown(d.line), alpha: d.shimmer * flick * u1 * (1.0 - u2) });
        }
    }
}

fn close(variant: &str, r: Rect, k: f32, d: &Dims, w: f32, h: f32, out: &mut Vec<Shot>) {
    match variant {
        "bands" => {
            for i in 0..d.bands {
                let from = d.band_from + d.band_lag * (d.bands - 1 - i) as f32;
                let u = seg(k, from, from + d.band_len);
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let dx = side * ease_in(u) * w * d.band_stray;
                let src = band(i, d.bands, w, h);
                let at = src.shifted(r.left, r.top);
                out.push(Shot { src, dst: at.shifted(dx * 2.0, 0.0), alpha: d.trail * u * (1.0 - u) * 4.0 });
                out.push(Shot { src, dst: at.shifted(dx, 0.0), alpha: 1.0 - ease_in(u) });
            }
        }
        "scan" => {
            let p = ease_in_out(seg(k, d.scan.0, d.scan.1));
            let front = h * (1.0 - p);
            let src = Rect { bottom: front, ..whole(w, h) };
            out.push(Shot { src: whole(w, h), dst: r, alpha: 0.0 });
            out.push(Shot { src, dst: src.shifted(r.left, r.top), alpha: if front > 0.0 { 1.0 } else { 0.0 } });
            let strip = Rect { top: (front - d.smear).max(0.0), bottom: front.max(d.smear.min(h)), ..whole(w, h) };
            let long = h * d.smear_long * p * (1.0 - p) * 4.0;
            out.push(Shot { src: strip, dst: Rect { top: r.top + front, bottom: r.top + front + long, ..r }, alpha: d.smear_light * (1.0 - seg(k, d.scan.1, 1.0)) });
        }
        "glitch" => glitch(r, k, d, w, h, true, out),
        _ => {
            let (line, dot) = d.crt;
            let u1 = seg(k, 0.0, line);
            let u2 = seg(k, line, dot);
            let tall = d.line + (h - d.line) * (1.0 - ease_in(u1));
            let wide = d.dot + (w - d.dot) * (1.0 - ease_in(u2));
            let gone = 1.0 - seg(k, dot, 1.0);
            out.push(Shot { src: whole(w, h), dst: r.centred(wide, tall), alpha: gone });
            out.push(Shot { src: whole(w, h), dst: r.centred(wide, tall).grown(d.line), alpha: d.shimmer * u1 * gone });
        }
    }
}

/// The signal cut: the picture's slices thrown aside in hard steps, each trailing a faint echo of itself; coming in
/// slice by slice as the signal settles on opening, breaking up harder until each drops out on closing.
fn glitch(r: Rect, k: f32, d: &Dims, w: f32, h: f32, leaving: bool, out: &mut Vec<Shot>) {
    let s = &d.signal;
    let step = (k * d.steps.max(1) as f32) as usize;
    let q = step as f32 / d.steps.max(1) as f32;
    let wild = if leaving { seg(q, 0.0, d.drop.1) } else { 1.0 - seg(q, d.drop.0, d.drop.1) };
    for echo in [true, false] {
        for i in 0..s.slices {
            let src = slice(s, i, w, h);
            let throw = s.throw(i, step) * wild;
            let dx = throw * w * d.stray;
            let on = if leaving { k < d.drop.0 + (d.drop.1 - d.drop.0) * noise(i, s.slices + 2) } else { k >= d.drop.0 * noise(i, s.slices + 1) } && !s.lost(i, step, wild);
            let shot = if echo { Shot { src, dst: src.shifted(r.left + dx * 2.0, r.top), alpha: d.fringe * throw.abs() } } else { Shot { src, dst: src.shifted(r.left + dx, r.top), alpha: 1.0 } };
            out.push(Shot { alpha: if on { shot.alpha } else { 0.0 }, ..shot });
        }
    }
}

/// The picture's slices over `at`, thrown aside by `wild` of `jump` (share of the width) on hard step `step`.
fn torn(at: Rect, step: usize, wild: f32, alpha: f32, d: &Dims, w: f32, h: f32, out: &mut Vec<Shot>) {
    for i in 0..d.signal.slices {
        let src = slice(&d.signal, i, w, h);
        let dx = d.signal.throw(i, step) * wild * at.w() * d.jump;
        out.push(Shot { src, dst: at.mapped(src, whole(w, h)).shifted(dx, 0.0), alpha });
    }
}

/// Window `r` going to tile `t` at `k`.
fn fly(variant: &str, r: Rect, t: Rect, k: f32, d: &Dims, w: f32, h: f32, out: &mut Vec<Shot>) {
    let landed = 1.0 - seg(k, d.fly, 1.0);
    match variant {
        "bands" => {
            for i in 0..d.bands {
                let lag = d.band_lag * (d.bands - 1 - i) as f32 * 0.5;
                let u = ease_in_out(seg(k, lag, d.fly - d.band_lag * 0.5 + lag));
                let src = band(i, d.bands, w, h);
                let from = src.shifted(r.left, r.top);
                out.push(Shot { src, dst: Rect::lerp(from, t.mapped(src, whole(w, h)), u), alpha: landed });
            }
        }
        "scan" => {
            let s = ease_in(seg(k, 0.0, d.squash));
            let line = Rect::at(r.left, r.mid().1 - d.line / 2.0, w, d.line);
            let squashed = Rect::lerp(r, line, s);
            let u = ease_in_out(seg(k, d.squash, d.fly));
            let tline = Rect::at(t.left, t.mid().1 - d.line / 2.0, t.w(), d.line);
            out.push(Shot { src: whole(w, h), dst: Rect::lerp(squashed, tline, u), alpha: landed });
        }
        "glitch" => {
            let steps = d.steps.max(1) as f32;
            let step = (ease_in_out(seg(k, 0.0, d.fly)) * steps).ceil();
            let q = step / steps;
            torn(Rect::lerp(r, t, q), step as usize, ((1.0 - q) * q * 4.0).min(1.0), landed, d, w, h, out);
        }
        _ => {
            let s = ease_in(seg(k, 0.0, d.squash));
            let line = r.centred(w, d.line);
            let squashed = Rect::lerp(r, line, s);
            let u = ease_in_out(seg(k, d.squash, d.fly));
            out.push(Shot { src: whole(w, h), dst: Rect::lerp(squashed, t.centred(t.w(), d.line), u), alpha: landed });
            out.push(Shot { src: whole(w, h), dst: Rect::lerp(squashed, t.centred(t.w(), d.line), u).grown(d.line), alpha: d.shimmer * s * landed });
        }
    }
}

/// The trail behind a picture flying to its tile: copies of it a little late, dimmer each.
fn echoes(variant: &str, r: Rect, t: Rect, k: f32, d: &Dims, w: f32, h: f32, out: &mut Vec<Shot>) {
    if variant == "bands" || variant == "glitch" {
        return;
    }
    let mut copy = Vec::new();
    let mut light = 1.0;
    for j in 1..=d.echoes {
        light *= d.echo_light;
        let late = k - d.echo_lag * j as f32;
        copy.clear();
        fly(variant, r, t, late.max(0.0), d, w, h, &mut copy);
        let moving = seg(k, 0.0, d.fly) * (1.0 - seg(k, d.fly, 1.0));
        let first = copy.first().copied();
        out.extend(first.map(|s| Shot { alpha: s.alpha * light * moving * if late > 0.0 { 1.0 } else { 0.0 }, ..s }));
    }
}

/// From frame `a` to frame `b`, the picture laid out for `b` all along.
fn grow(variant: &str, a: Rect, b: Rect, k: f32, d: &Dims, w: f32, h: f32, out: &mut Vec<Shot>) {
    let (from, to) = d.morph;
    match variant {
        "bands" => {
            for i in 0..d.bands {
                let lag = d.band_lag * (d.bands - 1 - i) as f32 * 0.5;
                let u = ease_in_out(seg(k, from + lag, to + lag * 0.5).min(1.0));
                let u = if k >= 1.0 { 1.0 } else { u };
                let src = band(i, d.bands, w, h);
                out.push(Shot { src, dst: Rect::lerp(a.mapped(src, whole(w, h)), b.mapped(src, whole(w, h)), u), alpha: 1.0 });
            }
        }
        "scan" => {
            let u = ease_in_out(seg(k, from, to));
            let at = Rect::lerp(a, b, u);
            out.push(Shot { src: whole(w, h), dst: at, alpha: 1.0 });
            let edge = Rect { top: at.bottom - d.smear, ..at };
            let strip = Rect { top: h - d.smear.min(h), ..whole(w, h) };
            out.push(Shot { src: strip, dst: Rect { bottom: edge.bottom + h * d.smear_long * (1.0 - u) * u * 4.0, ..edge }, alpha: d.smear_light * (1.0 - u) });
        }
        "glitch" => {
            let steps = d.steps.max(1) as f32;
            let step = if k >= 1.0 { steps } else { (ease_in_out(seg(k, from, to)) * steps).round() };
            let q = step / steps;
            torn(Rect::lerp(a, b, q), step as usize, ((1.0 - q) * q * 4.0).min(1.0), 1.0, d, w, h, out);
        }
        _ => {
            let u = back_out(seg(k, from, to), d.overshoot);
            let u = if k >= 1.0 { 1.0 } else { u };
            out.push(Shot { src: whole(w, h), dst: Rect::lerp(a, b, u), alpha: 1.0 });
            let f = seg(k, to, 1.0);
            out.push(Shot { src: whole(w, h), dst: b.grown(d.flash * f), alpha: d.flash_light * (1.0 - f) * seg(k, from, to) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dims() -> Dims {
        Dims {
            bands: 8,
            band_from: 0.04,
            band_lag: 0.06,
            band_len: 0.32,
            band_stray: 0.16,
            trail: 0.35,
            scan: (0.04, 0.86),
            smear: 3.0,
            smear_long: 0.08,
            smear_light: 0.55,
            ahead: 0.22,
            signal: Signal { slices: 9, least: 0.35, run: 0.45, lone: 0.15, seed: 0 },
            stray: 0.06,
            drop: (0.25, 0.8),
            steps: 5,
            fringe: 0.4,
            crt: (0.45, 0.8),
            line: 2.0,
            dot: 6.0,
            overshoot: 0.06,
            shimmer: 0.35,
            fly: 0.82,
            squash: 0.3,
            echoes: 3,
            echo_lag: 0.05,
            echo_light: 0.6,
            jump: 0.08,
            morph: (0.12, 0.7),
            flash: 10.0,
            flash_light: 0.5,
        }
    }

    const VARIANTS: [&str; 4] = ["bands", "scan", "glitch", "projection"];

    fn lit_area(s: &[Shot]) -> f32 {
        s.iter().filter(|s| s.alpha > 0.0).map(|s| s.dst.w().max(0.0) * s.dst.h().max(0.0) * s.alpha.min(1.0)).sum()
    }

    /// The full picture stands exactly on the window, at full light, and nothing else is lit.
    fn stands_on(s: &[Shot], r: Rect, w: f32, h: f32) -> bool {
        let close = |a: Rect, b: Rect| [(a.left, b.left), (a.top, b.top), (a.right, b.right), (a.bottom, b.bottom)].iter().all(|(x, y)| (x - y).abs() < 0.01);
        let lit: Vec<&Shot> = s.iter().filter(|s| s.alpha > 0.001 && s.dst.w() > 0.0 && s.dst.h() > 0.0).collect();
        let covered: f32 = lit.iter().filter(|s| s.alpha >= 0.999 && close(s.dst, s.src.shifted(r.left, r.top))).map(|s| s.src.w() * s.src.h()).sum();
        lit.iter().all(|s| s.alpha >= 0.999 && close(s.dst, s.src.shifted(r.left, r.top))) && (covered - w * h).abs() < 1.0
    }

    #[test]
    fn every_motion_ends_on_the_window_or_on_nothing() {
        let d = dims();
        let (r, t, big) = (Rect::at(100.0, 80.0, 640.0, 400.0), Rect::at(500.0, 1000.0, 40.0, 40.0), Rect::at(0.0, 0.0, 1200.0, 900.0));
        let mut out = Vec::new();
        for v in VARIANTS {
            for (way, ends_on) in [(Way::Open(r), Some(r)), (Way::Close(r), None), (Way::Minimize(r, t), None), (Way::Restore(t, r), Some(r)), (Way::Maximize(r, big), Some(big)), (Way::Maximize(big, r), Some(r))] {
                let n = count(v, way, &d);
                for i in 0..=100 {
                    shots(v, way, i as f32 / 100.0, &d, &mut out);
                    assert_eq!(out.len(), n, "{v} {way:?} at {i}");
                    assert!(out.iter().all(|s| s.alpha.is_finite() && (0.0..=1.0 + 1e-4).contains(&s.alpha)), "{v} {way:?} at {i}: {out:?}");
                    let body = way.body();
                    assert!(out.iter().all(|s| s.src.left >= -0.01 && s.src.top >= -0.01 && s.src.right <= body.w() + 0.01 && s.src.bottom <= body.h() + 0.01), "{v} {way:?} at {i}");
                }
                shots(v, way, 1.0, &d, &mut out);
                match ends_on {
                    Some(r) => assert!(stands_on(&out, r, r.w(), r.h()), "{v} {way:?}: {out:?}"),
                    None => assert!(lit_area(&out) < 1.0, "{v} {way:?}: {out:?}"),
                }
            }
        }
    }

    #[test]
    fn a_closing_starts_from_the_whole_window_and_an_opening_from_nothing() {
        let d = dims();
        let r = Rect::at(100.0, 80.0, 640.0, 400.0);
        let mut out = Vec::new();
        for v in VARIANTS {
            shots(v, Way::Close(r), 0.0, &d, &mut out);
            assert!(lit_area(&out) >= 640.0 * 400.0 * 0.99, "{v}: {}", lit_area(&out));
            shots(v, Way::Open(r), 0.0, &d, &mut out);
            assert!(lit_area(&out) < 640.0 * 400.0 * 0.3, "{v}: {}", lit_area(&out));
        }
    }
}
