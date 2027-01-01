//! Damped springs that can get a new target at any time and keep their speed, and the motion scheme.
use std::{env, sync::OnceLock};

/// Stiffness and damping ratio
pub type Kind = (f64, f64);

/// All movement of the shell. The numbers are the tokens of Material 3
pub struct Scheme {
    /// Small things: the shape behind an icon
    pub fast: Kind,
    /// The height of the panel, rows that move
    pub default: Kind,
    /// Corners are animated by CSS, which has no springs
    pub corners: &'static str,
    /// Without it everything is where it goes at once
    pub animated: bool,
}
const STANDARD: Scheme = Scheme { fast: (1400.0, 0.9), default: (700.0, 0.9), corners: "350ms cubic-bezier(0.27, 1.06, 0.18, 1)", animated: true };
const EXPRESSIVE: Scheme = Scheme { fast: (800.0, 0.6), default: (380.0, 0.8), corners: "350ms cubic-bezier(0.42, 1.67, 0.21, 0.9)", animated: true };
const NONE: Scheme = Scheme { corners: "0ms", animated: false, ..STANDARD };
/// For fades and scrolling, which never overshoot
pub const EFFECTS: Kind = (1600.0, 1.0);
/// See [`EFFECTS`]
pub const SCROLL: Kind = (800.0, 1.0);
/// For something large whose movement is what one looks at
pub const SLOW: Kind = (300.0, 0.9);
/// For a shape that turns far. Any faster, and with 60 frames a second its lobes seem to go the other way
const SPIN: Kind = (90.0, 1.0);
const FAR: f64 = 0.5;

/// `WAYLAND_SHELL_MOTION`: `standard`, `expressive` with more bounce, or `none`
pub fn motion() -> &'static Scheme {
    static SCHEME: OnceLock<&Scheme> = OnceLock::new();
    SCHEME.get_or_init(|| match env::var("WAYLAND_SHELL_MOTION").as_deref() { Ok("expressive") => &EXPRESSIVE, Ok("none") => &NONE, _ => &STANDARD })
}
/// Whether anything moves
pub fn animated() -> bool { motion().animated }

/// A number on its way to another one
#[derive(Clone, Copy)]
pub struct Spring {
    /// Where it is now
    pub value: f64,
    /// Where it goes. It can be set at any time
    pub target: f64,
    speed: f64,
    kind: Kind,
}

impl Spring {
    /// One that rests
    pub fn new(value: f64, kind: Kind) -> Self {
        Self { value, target: value, speed: 0.0, kind }
    }
    /// An angle. A long way takes longer
    pub fn turn(&mut self, to: f64) {
        if to == self.target { return }
        self.kind = if (to - self.value).abs() > FAR { SPIN } else { motion().default };
        self.target = to;
    }
    /// It rests there at once
    pub fn jump(&mut self, to: f64) {
        *self = Self::new(to, self.kind);
    }
    /// Exact solution, so a late frame does not change the curve. `dt` is in seconds. Returns whether it still moves.
    pub fn step(&mut self, dt: f64) -> bool {
        let (stiffness, ratio) = self.kind;
        let w = stiffness.sqrt();
        let (d, v) = (self.value - self.target, self.speed);
        let e = (-ratio * w * dt).exp();
        let (d2, v2) = if ratio < 1.0 {
            let wd = w * (1.0 - ratio * ratio).sqrt();
            let b = (v + ratio * w * d) / wd;
            let (sin, cos) = (wd * dt).sin_cos();
            let x = e * (d * cos + b * sin);
            (x, e * (b * wd * cos - d * wd * sin) - ratio * w * x)
        } else {
            let b = v + w * d;
            (e * (d + b * dt), e * (b - w * (d + b * dt)))
        };
        if d2.abs() < 0.001 && v2.abs() < 0.01 {
            self.jump(self.target);
            return false;
        }
        (self.value, self.speed) = (self.target + d2, v2);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far it goes past its target, in percent of the way, and the seconds until it stays within 1 %
    fn run(kind: Kind) -> (f64, f64) {
        let mut spring = Spring::new(0.0, kind);
        spring.target = 100.0;
        let (mut most, mut settled) = (0.0f64, 0.0);
        for frame in 1..2000 {
            let going = spring.step(0.001);
            most = most.max(spring.value - 100.0);
            if (spring.value - 100.0).abs() > 1.0 { settled = frame as f64 / 1000.0 }
            if !going { return (most, settled) }
        }
        panic!("never ends");
    }

    #[test]
    fn overshoot() {
        for (name, kind) in [("standard fast", STANDARD.fast), ("standard default", STANDARD.default), ("expressive fast", EXPRESSIVE.fast), ("expressive default", EXPRESSIVE.default)] {
            let (most, settled) = run(kind);
            println!("{name}: {most:.2} % too far, settled after {:.0} ms", settled * 1000.0);
            if name.starts_with("standard") { assert!(most < 0.2 && settled < 0.25, "{name}") }
        }
        assert!(run(EFFECTS).0 == 0.0 && run(SCROLL).0 == 0.0);
    }
}
