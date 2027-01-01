//! What scatters where a picture with a season on it is clicked: cherry
//! blossoms and petals in spring, green leaves in summer, yellow ones in autumn
//! and snowflakes in winter. They burst apart, are slowed by the air, and float
//! down as they fade. As in `scene`, where each is follows from the time alone.

use super::Season;
use super::scene::{Brush, LEAF_LIT, LEAF_SHADE, MAPLE, MAPLE_SHADE, PETAL, Shape, add, chance, swing, turned};
use crate::theme::{Mode, Rgba};
use std::f32::consts::TAU;
use tiny_skia::{PathBuilder, Pixmap};

/// Seconds until the last of it is gone.
pub const LIFE: f32 = 2.6;
/// How many pieces there are.
const COUNT: u32 = 32;
/// How fast the air slows them: after 1/DRAG seconds, a third of the speed is left.
const DRAG: f32 = 3.4;

/// One of them, as it is at a moment.
struct Piece {
    /// Its number, by which its looks are chosen.
    n: u32,
    at: (f32, f32),
    /// 0 for the smallest, 1 for the largest.
    large: f32,
    /// As it has grown since the click, from nearly nothing to 1.
    grown: f32,
    turn: f32,
    /// How much of its width is seen as it turns over, up to 1.
    wide: f32,
    alpha: f32,
}

/// Draws what scattered from the point `from`, in units, `t` seconds after, over
/// `p`, a picture at `scale` pixels per unit. Each `seed` scatters in its own way.
pub fn scatter(season: Season, mode: Mode, p: &mut Pixmap, scale: f32, from: (f32, f32), seed: u32, t: f32) {
    let size = (p.width() as f32 / scale, p.height() as f32 / scale);
    let mut b = Brush::on(p, size, scale);
    for piece in pieces(from, seed, t) {
        match season {
            Season::Spring => b.cherry(&piece, mode),
            Season::Summer => b.two_halves(&piece, (LEAF_LIT, LEAF_SHADE), (11.0, 20.0), [(0x6CC24A, 0x4C9F38), (0x4FA83D, 0x35842F), (0x8FD35A, 0x6DB844)]),
            Season::Autumn => {
                let colors = match mode {
                    Mode::Dark => [(0xFFC93C, 0xE8A820), (0xF7B52E, 0xDB9420), (0xFFDC70, 0xF0BE45)],
                    Mode::Light => [(0xF7B52E, 0xDB9420), (0xEFA11C, 0xCF850F), (0xFFC93C, 0xE8A820)],
                };
                b.two_halves(&piece, (MAPLE, MAPLE_SHADE), (10.0, 18.0), colors);
            }
            Season::Winter => b.flake(&piece, mode),
        }
    }
}

/// Those still to be seen.
fn pieces(from: (f32, f32), seed: u32, t: f32) -> impl Iterator<Item = Piece> {
    (0..COUNT).filter_map(move |i| {
        let n = seed.wrapping_mul(COUNT).wrapping_add(i);
        let age = t / (LIFE * (0.65 + 0.35 * chance(n, 101)));
        if !(0.0..1.0).contains(&age) {
            return None;
        }
        // How long it would have flown at its first speed to be as far, and to have fallen as far at its last.
        let flown = (1.0 - (-DRAG * t).exp()) / DRAG;
        let fallen = t - flown;
        let way = (i as f32 + chance(n, 102)) / COUNT as f32 * TAU;
        let speed = 50.0 + 430.0 * chance(n, 103);
        let large = chance(n, 104);
        let sway = 9.0 * swing(t as f64, 2.0 + 1.5 * chance(n, 105), turned(n, 106)) * (1.0 - (-2.0 * t).exp());
        // A little more up than down, as if tossed.
        let at = (from.0 + way.cos() * speed * flown + sway, from.1 + (way.sin() * speed - 70.0) * flown + (34.0 + 30.0 * large) * fallen);
        let turn = turned(n, 107) + (chance(n, 108) - 0.5) * (16.0 * flown + 1.6 * t);
        let wide = 0.4 + 0.6 * swing(t as f64, 2.2 + 2.0 * chance(n, 109), turned(n, 110)).abs();
        let fade = ((age - 0.5) / 0.5).clamp(0.0, 1.0);
        Some(Piece { n, at, large, grown: (0.25 + t / 0.16).min(1.0), turn, wide, alpha: 1.0 - fade * fade * (3.0 - 2.0 * fade) })
    })
}

impl Piece {
    fn size(&self, (small, large): (f32, f32)) -> f32 {
        (small + (large - small) * self.large) * self.grown
    }

    /// One of three, by chance.
    fn of<T: Copy>(&self, three: [T; 3]) -> T {
        three[(chance(self.n, 111) * 3.0) as usize % 3]
    }
}

impl Brush<'_> {
    /// A petal, or a whole blossom.
    fn cherry(&mut self, p: &Piece, mode: Mode) {
        let (colors, heart) = match mode {
            Mode::Dark => ([0xE88BAE, 0xFFC4DA, 0xFFE6EF], 0xC2517D),
            Mode::Light => ([0xE8749C, 0xF08DB0, 0xF7A9C3], 0xC2436F),
        };
        let c = Rgba::hex(p.of(colors)).alpha(p.alpha);
        let mut pb = PathBuilder::new();
        if p.n % 4 != 0 {
            add(&mut pb, PETAL, p.at, p.size((7.0, 13.0)), p.wide, p.turn);
            self.fill(pb, c);
            return;
        }
        // Five petals, their tips at the heart.
        let size = p.size((5.0, 7.5));
        for i in 0..5 {
            let turn = p.turn + i as f32 * TAU / 5.0;
            add(&mut pb, PETAL, (p.at.0 + turn.sin() * size, p.at.1 - turn.cos() * size), size, 1.15, turn);
        }
        self.fill(pb, c);
        self.disc(p.at.0, p.at.1, size * 0.36, Rgba::hex(heart).alpha(p.alpha));
    }

    /// A leaf of two halves, the lit one and the other, in one of three pairs of colours.
    fn two_halves(&mut self, p: &Piece, shapes: (Shape, Shape), sizes: (f32, f32), colors: [(u32, u32); 3]) {
        let (lit, shade) = p.of(colors);
        for (shape, c) in [(shapes.0, lit), (shapes.1, shade)] {
            let mut pb = PathBuilder::new();
            add(&mut pb, shape, p.at, p.size(sizes), p.wide, p.turn);
            self.fill(pb, Rgba::hex(c).alpha(p.alpha));
        }
    }

    /// A crystal with six arms, or a small round flake.
    fn flake(&mut self, p: &Piece, mode: Mode) {
        // White does not show on light cards.
        let c = match mode {
            Mode::Dark => p.of([0xFFFFFF, 0xE3F1FF, 0xBFE0FF]),
            Mode::Light => p.of([0x4F97D0, 0x6FAEDD, 0x86BCE6]),
        };
        let c = Rgba::hex(c).alpha(p.alpha);
        if p.n % 3 == 0 {
            self.disc(p.at.0, p.at.1, p.size((1.6, 3.4)), c);
            return;
        }
        let size = p.size((8.0, 15.0));
        let thick = (size * 0.13).max(1.3);
        let mut pb = PathBuilder::new();
        for i in 0..6 {
            let way = p.turn + i as f32 * TAU / 6.0;
            let out = |from: (f32, f32), way: f32, far: f32| (from.0 + way.cos() * far, from.1 + way.sin() * far);
            bar(&mut pb, p.at, out(p.at, way, size), thick);
            for (along, long) in [(0.42, 0.34), (0.68, 0.24)] {
                let fork = out(p.at, way, size * along);
                for side in [-1.0, 1.0] {
                    bar(&mut pb, fork, out(fork, way + side * TAU / 6.0, size * long), thick * 0.85);
                }
            }
        }
        self.fill(pb, c);
    }
}

/// Adds a straight line, always the same way round, so that where two cross both fill.
fn bar(pb: &mut PathBuilder, a: (f32, f32), b: (f32, f32), thick: f32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let k = thick / 2.0 / dx.hypot(dy).max(1e-3);
    let (nx, ny) = (-dy * k, dx * k);
    pb.move_to(a.0 - nx, a.1 - ny);
    pb.line_to(b.0 - nx, b.1 - ny);
    pb.line_to(b.0 + nx, b.1 + ny);
    pb.line_to(a.0 + nx, a.1 + ny);
    pb.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where there is something, and how much in all, `t` seconds after a click in the middle.
    fn after(season: Season, mode: Mode, seed: u32, t: f32) -> (Vec<(i32, i32)>, u64) {
        let mut p = Pixmap::new(400, 400).unwrap();
        scatter(season, mode, &mut p, 1.0, (200.0, 200.0), seed, t);
        let some = p.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 0);
        (some.map(|(i, _)| (i as i32 % 400, i as i32 / 400)).collect(), p.pixels().iter().map(|p| p.alpha() as u64).sum())
    }

    #[test]
    fn it_bursts_apart_from_the_click_falls_and_is_gone() {
        for season in Season::ALL {
            for mode in [Mode::Dark, Mode::Light] {
                let far = |on: &[(i32, i32)]| on.iter().map(|(x, y)| (x - 200).abs().max((y - 200).abs())).max().unwrap();
                let (first, _) = after(season, mode, 1, 0.02);
                let (apart, full) = after(season, mode, 1, 0.5);
                assert!(far(&first) < 40, "{season:?} {mode:?}: {}", far(&first));
                // To all sides, but not all over a strip.
                let sides = [apart.iter().any(|p| p.0 < 150), apart.iter().any(|p| p.0 > 250), apart.iter().any(|p| p.1 < 150), apart.iter().any(|p| p.1 > 250)];
                assert!(sides == [true; 4] && far(&apart) < 180, "{season:?} {mode:?}: {sides:?} {}", far(&apart));
                let (late, faded) = after(season, mode, 1, LIFE * 0.8);
                let middle = |on: &[(i32, i32)]| on.iter().map(|p| p.1 as f32).sum::<f32>() / on.len() as f32;
                assert!(middle(&late) > middle(&apart) && faded < full / 2, "{season:?} {mode:?}");
                assert!(after(season, mode, 1, LIFE).0.is_empty());
            }
        }
    }

    #[test]
    fn no_two_clicks_scatter_alike() {
        for season in Season::ALL {
            let of = |seed| after(season, Mode::Dark, seed, 0.5).0;
            assert!(of(1) == of(1) && of(1) != of(2) && !of(u32::MAX).is_empty(), "{season:?}");
        }
    }
}
