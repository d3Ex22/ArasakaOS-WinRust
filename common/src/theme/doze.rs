//! The idles played as scenes, and the rain of signs the change of picture shares with the idle's rain of code.
use super::{IDLE_DIM, Keys, Look, Parts};

/// One depth of the rain: its signs against the cell, its light, a fall's share of the time (least, spread), a trail's
/// signs (least, spread) and the share of its columns that rain.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Plane {
    pub size: f32,
    pub light: f32,
    pub fall: (f32, f32),
    pub trail: (usize, usize),
    pub odds: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RainDims {
    /// From the farthest to the nearest, and the one whose columns write or take away the picture.
    pub planes: &'static [Plane],
    pub writes: usize,
    /// A cell and its least, at 1080 lines; a sign's size in it, and its halo's blur.
    pub cell: (f32, f32),
    pub sign: f32,
    pub halo: f32,
    /// When a drop starts, in shares of the time (least, spread): the isolated ones and the share of the columns that
    /// have one, the shower, the second drop of a column after its first, as a share of its fall, and the last ones.
    pub first: (f32, f32),
    pub first_odds: f32,
    pub shower: (f32, f32),
    pub second: f32,
    pub second_odds: f32,
    pub last: (f32, f32),
    pub last_odds: f32,
    /// The dark a drop drags behind it: its signs, its light where it writes and where it only passes.
    pub wake: usize,
    pub wake_dark: f32,
    pub wake_pass: f32,
    /// How a trail cools: the signs still near white behind the head, and the power its light falls with.
    pub hot: f32,
    pub cool: f32,
    /// A sign's shortest turn (ms) and how many times longer the slowest takes; one in this many never turns, one in
    /// this many flares.
    pub turn: f32,
    pub turns: usize,
    pub frozen: usize,
    pub flare: usize,
    /// The least light of a sign in the colour of a dark picture.
    pub least: f32,
    /// One drop in this many takes the second accent, going idle.
    pub second_ink: usize,
}

/// How the widgets go as an idle scene plays: when each element starts and how long it takes, in shares of the scene,
/// and how its light goes on the way, from 0 lit to 1 dim, held at each key or straight between them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Fall {
    pub parts: Parts<(f32, f32)>,
    pub way: Keys,
    pub held: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DozeDims {
    pub rain: Fall,
    pub lockdown: Fall,
    pub blackout: Fall,
    pub dissolve: Fall,
    pub iris: Fall,
    /// A step of a cascade, in shares of the scene, and what the clock keeps.
    pub step: f32,
    pub clock: f32,
}

impl DozeDims {
    /// What an idle element keeps.
    pub fn rest(&self, clock: bool) -> f32 {
        if clock { self.clock } else { IDLE_DIM }
    }

    /// The widgets' fall in the idle scene `variant`.
    pub fn fall(&self, variant: &str) -> Fall {
        match variant {
            "lockdown" => self.lockdown,
            "blackout" => self.blackout,
            "dissolve" => self.dissolve,
            "iris" => self.iris,
            _ => self.rain,
        }
    }
}

/// How many times the idle's base each idle scene takes.
pub fn doze_length(variant: &str) -> f32 {
    match variant {
        "rain" => 7.0,
        "blackout" | "iris" => 6.5,
        _ => 6.0,
    }
}

/// The idle rain of code: the film's half-width katakana, mirrored, with its digits and a few kanji, in a face that has
/// them; one sign in this many is a kanji.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CodeDims {
    pub face: &'static str,
    pub kana: &'static str,
    pub kanji: &'static str,
    pub rain: RainDims,
}

/// Arasaka's lockdown: two blast doors of slats close from the top and the bottom onto the middle.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LockdownDims {
    /// Each door's slats; when they start, the travel of the one at the edge and of the one that meets the other
    /// door, in shares of the scene.
    pub slats: usize,
    pub start: f32,
    pub travel: (f32, f32),
    /// The doors' dark while they close, as a share of the idle's.
    pub tint: f32,
    /// The lit lip on each slat's leading edge, at 1080 lines; its warning flicker before the doors move and its
    /// light once they are shut.
    pub lip: f32,
    pub warn: Keys,
    pub shut: Keys,
    /// The seam lit where the doors meet, at 1080 lines, and its light from the moment they do.
    pub seam: f32,
    pub seam_keys: Keys,
    /// The seal stamped on the seam: what it reads, its size and stroke at 1080 lines, the kanji's share of it, its light
    /// from the moment the doors meet, and how much larger it comes down from.
    pub mark: &'static str,
    pub seal: f32,
    pub seal_line: f32,
    pub seal_text: f32,
    pub seal_keys: Keys,
    pub stamp: f32,
}

/// Neon's blackout: the city's grid fails district by district, from the edges in, each flickering out.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BlackoutDims {
    pub cells: (usize, usize),
    /// When the first district starts to fail and when the last one does, in shares of the scene, how unevenly, and
    /// how long a district takes.
    pub span: (f32, f32),
    pub uneven: f32,
    pub dying: f32,
    /// A district's dark as it fails and the light of its rim, in shares of its time.
    pub flicker: Keys,
    pub rim: Keys,
    /// The rim's stroke at 1080 lines and the wash inside it.
    pub line: f32,
    pub wash: f32,
}

/// Holo's dissolve: the picture goes out in scan lines that slide in from the sides, every other one first.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DissolveDims {
    /// A line's height at 1080 lines; when the first starts and the last, and how long each takes, in shares of the
    /// scene; how unevenly; how far it comes from, a share of the width.
    pub line: f32,
    pub span: (f32, f32),
    pub long: f32,
    pub uneven: f32,
    pub drift: f32,
    /// The glint on its leading end: its width, a share of the screen's, and its light along the line's time.
    pub glint: f32,
    pub glint_keys: Keys,
}

/// The iris: the dark closes on the clock like a lens, a reticle riding its edge, holds on it, then shuts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct IrisDims {
    /// The picture of the opening: its side in pixels, where the clear ends and the dark is whole, shares of its half.
    pub size: f32,
    pub clear: f32,
    pub dark: f32,
    /// The opening along the scene: shares of the time and of the reach from the clock to the farthest corner.
    pub open: Keys,
    /// The reticle: its stroke, its ticks' length as shares of its radius, and its light.
    pub line: f32,
    pub tick: f32,
    pub ring_keys: Keys,
}

impl Look {
    pub fn rain(&self) -> RainDims {
        RainDims {
            planes: &[
                Plane { size: 0.55, light: 0.34, fall: (0.34, 0.2), trail: (10, 14), odds: 0.8 },
                Plane { size: 1.0, light: 0.85, fall: (0.17, 0.25), trail: (12, 22), odds: 1.0 },
                Plane { size: 2.0, light: 1.0, fall: (0.13, 0.1), trail: (7, 7), odds: 0.4 },
            ],
            writes: 1,
            cell: (22.0, 14.0),
            sign: 0.82,
            halo: 0.22,
            first: (0.0, 0.16),
            first_odds: 0.14,
            shower: (0.12, 0.32),
            second: 0.45,
            second_odds: 0.6,
            last: (0.68, 0.14),
            last_odds: 0.07,
            wake: 12,
            wake_dark: 0.94,
            wake_pass: 0.6,
            hot: 3.0,
            cool: 1.0,
            turn: 70.0,
            turns: 7,
            frozen: 3,
            flare: 41,
            least: 0.7,
            second_ink: 6,
        }
    }

    pub fn doze(&self) -> DozeDims {
        let smooth: Keys = &[(0.0, 0.0), (1.0, 1.0)];
        DozeDims {
            rain: Fall {
                parts: Parts { gauge: (0.24, 0.14), button: (0.28, 0.16), player: (0.4, 0.16), acts: (0.46, 0.14), tray: (0.52, 0.16), clock: (0.84, 0.16) },
                way: &[(0.0, 0.0), (0.08, 0.35), (0.16, 0.1), (0.3, 0.55), (0.55, 0.45), (0.64, 0.85), (1.0, 1.0)],
                held: true,
            },
            lockdown: Fall {
                parts: Parts { gauge: (0.2, 0.1), acts: (0.24, 0.1), player: (0.26, 0.1), tray: (0.28, 0.1), button: (0.34, 0.08), clock: (0.62, 0.18) },
                way: smooth,
                held: false,
            },
            blackout: Fall {
                parts: Parts { tray: (0.12, 0.14), player: (0.2, 0.14), acts: (0.26, 0.12), gauge: (0.3, 0.14), button: (0.36, 0.16), clock: (0.74, 0.2) },
                way: &[(0.0, 0.0), (0.12, 0.85), (0.22, 0.15), (0.4, 0.95), (0.48, 0.4), (0.66, 1.0)],
                held: true,
            },
            dissolve: Fall {
                parts: Parts { gauge: (0.16, 0.2), button: (0.22, 0.22), acts: (0.3, 0.2), player: (0.34, 0.2), tray: (0.4, 0.2), clock: (0.66, 0.26) },
                way: &[(0.0, 0.0), (0.2, 0.3), (0.35, 0.22), (0.6, 0.7), (0.72, 0.62), (1.0, 1.0)],
                held: false,
            },
            iris: Fall {
                parts: Parts { tray: (0.08, 0.12), player: (0.12, 0.12), acts: (0.16, 0.12), gauge: (0.22, 0.14), button: (0.26, 0.14), clock: (0.7, 0.18) },
                way: smooth,
                held: false,
            },
            step: 0.012,
            clock: 0.52,
        }
    }

    pub fn code(&self) -> CodeDims {
        CodeDims {
            face: "Yu Gothic UI",
            kana: "ｦｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝ0123456789:=*+-<>¦",
            kanji: "日二十荒坂社",
            rain: RainDims {
                planes: &[
                    Plane { size: 0.6, light: 0.3, fall: (0.3, 0.22), trail: (12, 16), odds: 0.9 },
                    Plane { size: 1.0, light: 0.85, fall: (0.17, 0.25), trail: (14, 24), odds: 1.0 },
                    Plane { size: 1.7, light: 1.0, fall: (0.12, 0.1), trail: (8, 8), odds: 0.35 },
                ],
                sign: 0.9,
                halo: 0.3,
                hot: 1.6,
                cool: 1.3,
                turn: 90.0,
                flare: 29,
                second_ink: 9,
                ..self.rain()
            },
        }
    }

    pub fn lockdown(&self) -> LockdownDims {
        LockdownDims {
            slats: 3,
            start: 0.12,
            travel: (0.16, 0.3),
            tint: 1.5,
            lip: 3.0,
            warn: &[(0.0, 0.0), (0.02, 0.9), (0.04, 0.1), (0.07, 1.0), (0.09, 0.3), (0.11, 1.0)],
            shut: &[(0.0, 1.0), (0.1, 0.6), (0.4, 0.0)],
            seam: 4.0,
            seam_keys: &[(0.0, 1.0), (0.04, 0.35), (0.07, 0.8), (0.27, 0.25), (0.47, 0.0)],
            mark: "荒坂社",
            seal: 150.0,
            seal_line: 3.0,
            seal_text: 0.5,
            seal_keys: &[(0.0, 0.0), (0.04, 0.0), (0.05, 1.0), (0.07, 0.2), (0.1, 0.95), (0.32, 0.75), (0.5, 0.0)],
            stamp: 1.5,
        }
    }

    pub fn blackout(&self) -> BlackoutDims {
        BlackoutDims {
            cells: (20, 12),
            span: (0.04, 0.68),
            uneven: 0.35,
            dying: 0.2,
            flicker: &[(0.0, 0.0), (0.1, 0.9), (0.2, 0.1), (0.38, 1.0), (0.46, 0.35), (0.62, 1.0)],
            rim: &[(0.0, 0.0), (0.1, 1.0), (0.2, 0.2), (0.38, 0.9), (0.46, 0.5), (0.62, 0.7), (1.0, 0.0)],
            line: 1.5,
            wash: 0.12,
        }
    }

    pub fn dissolve(&self) -> DissolveDims {
        DissolveDims {
            line: 12.0,
            span: (0.06, 0.7),
            long: 0.18,
            uneven: 0.3,
            drift: 1.0,
            glint: 0.08,
            glint_keys: &[(0.0, 0.0), (0.1, 1.0), (0.6, 0.6), (1.0, 0.0)],
        }
    }

    pub fn iris(&self) -> IrisDims {
        IrisDims {
            size: 512.0,
            clear: 0.62,
            dark: 0.8,
            open: &[(0.0, 1.15), (0.42, 0.2), (0.66, 0.16), (0.96, 0.0)],
            line: 2.0,
            tick: 0.14,
            ring_keys: &[(0.0, 0.0), (0.1, 0.7), (0.42, 0.9), (0.44, 0.3), (0.46, 1.0), (0.66, 0.8), (0.9, 0.0)],
        }
    }
}
