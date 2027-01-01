//! What a season looks like behind the cards: a still picture, drawn once, what
//! stirs in its place on it, the blossoms and leaves on the branches, and what
//! moves behind and before those. Where a petal or a snowflake is follows from
//! the time alone, so that any number of pictures a second, or one left out,
//! looks right. All of it is drawn here; there are no picture files.

use super::Season;
use crate::render::over;
use crate::theme::{Mode, Rgba};
use std::f64::consts::TAU;
use tiny_skia::{FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, Rect, SpreadMode, Transform};

/// How fast everything moves, of the speeds given below: slowly enough that a
/// step from one picture to the next is a pixel or so, at eight pictures a second.
const PACE: f64 = 0.25;

/// Draws the part of the scene that stands still over all of `p`, a picture of
/// `width` x `height` units at `scale` pixels per unit.
pub fn still(season: Season, mode: Mode, p: &mut Pixmap, (width, height): (f32, f32), scale: f32) {
    let mut b = Brush::on(p, (width, height), scale);
    match (season, mode) {
        (Season::Spring, Mode::Dark) => b.spring_night(),
        (Season::Spring, Mode::Light) => b.spring_day(),
        (Season::Summer, Mode::Dark) => b.summer_night(),
        (Season::Summer, Mode::Light) => b.summer_day(),
        (Season::Autumn, Mode::Dark) => b.autumn_dusk(),
        (Season::Autumn, Mode::Light) => b.autumn_day(),
        (Season::Winter, mode) => b.winter(mode),
    }
}

/// Whether anything stirs in its place in the scene of `season`.
pub fn stirs(season: Season) -> bool {
    season != Season::Winter
}

/// What something small could sit on in the scene of `season`: its left and right
/// ends, not steep, along the upper edge.
pub fn perches(season: Season, (width, height): (f32, f32)) -> Vec<((f32, f32), (f32, f32))> {
    let mut limbs = Vec::new();
    for t in trees(width) {
        grow(&mut limbs, &mut Vec::new(), t.from, t.dir, t.long, t.thick, &mut t.seed.clone());
    }
    let ends = limbs.into_iter().map(|(a, b, thick)| (if a.0 < b.0 { (a, b) } else { (b, a) }, thick));
    let firm = ends.filter(|((a, b), thick)| {
        let inside = a.0 > 0.0 && b.0 < width && a.1.min(b.1) > 0.0 && a.1.max(b.1) < height;
        inside && *thick > 3.0 && b.0 - a.0 > 20.0 && (b.1 - a.1).abs() < 0.6 * (b.0 - a.0)
    });
    let top = |thick: f32| if season == Season::Winter { snow_on(thick).1 } else { thick / 2.0 };
    firm.map(|((a, b), thick)| ((a.0, a.1 - top(thick)), (b.0, b.1 - top(thick)))).collect()
}

/// Draws what stirs in its place, `t` seconds on, over the still part: as much
/// of it as `open` lets show, a byte for each pixel, or all of it.
pub fn stirring(season: Season, mode: Mode, p: &mut Pixmap, (width, height): (f32, f32), scale: f32, t: f64, open: Option<&[u8]>) {
    let mut b = Brush { p, w: width, h: height, k: scale, open };
    let t = t * PACE;
    match (season, mode) {
        (Season::Spring, mode) => b.blossoms(mode, t),
        (Season::Summer, mode) => b.green_branches(mode, t),
        (Season::Autumn, mode) => b.maple_branches(mode, t),
        (Season::Winter, _) => {}
    }
}

/// Draws all that moves, `t` seconds on, over the still part: what stirs in its
/// place as `stirring` does, and what moves behind and before it.
pub fn moving(season: Season, mode: Mode, p: &mut Pixmap, (width, height): (f32, f32), scale: f32, t: f64, open: Option<&[u8]>) {
    if season == Season::Summer {
        let mut b = Brush::on(p, (width, height), scale);
        if mode == Mode::Dark { b.stars(t * PACE) } else { b.clouds(t * PACE) }
    }
    stirring(season, mode, p, (width, height), scale, t, open);
    let mut b = Brush::on(p, (width, height), scale);
    let t = t * PACE;
    match (season, mode) {
        (Season::Spring, mode) => b.petals(mode, t),
        (Season::Summer, Mode::Dark) => b.fireflies(t),
        (Season::Summer, Mode::Light) => {
            b.green_leaves(t);
            b.fluff(t);
        }
        (Season::Autumn, mode) => b.maple_leaves(mode, t),
        (Season::Winter, mode) => b.snow(mode, t),
    }
}

/// A number from 0 to 1, always the same for `n` and `k`: a scene is as if by chance, and the same each time.
pub(super) fn chance(n: u32, k: u32) -> f32 {
    let mut x = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (k as u64 + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

/// The same as an angle.
pub(super) fn turned(n: u32, k: u32) -> f32 {
    chance(n, k) * TAU as f32
}

/// Where something that was at `from` is after `t` seconds at `speed`, starting
/// over past `span`. In f64, so that it moves as evenly after months as at first.
fn drift(from: f32, speed: f32, span: f32, t: f64) -> f32 {
    (from as f64 + t * speed as f64).rem_euclid(span as f64) as f32
}

/// To and fro between -1 and 1, `pace` radians a second.
pub(super) fn swing(t: f64, pace: f32, phase: f32) -> f32 {
    ((t * pace as f64).rem_euclid(TAU) as f32 + phase).sin()
}

/// The height of a ridge at `x`: round `y`, up to `up` higher or lower, in waves `long` wide.
fn ridge(x: f32, y: f32, up: f32, long: f32, seed: u32) -> f32 {
    let wave = |n: u32, times: f32| ((x / long * times + chance(seed, n) * 6.28) * 6.28).sin();
    y - up * (0.55 * wave(1, 1.0) + 0.3 * wave(2, 2.3) + 0.15 * wave(3, 5.1))
}

/// Shapes about 1 across to either side of (0, 0), as points.
pub(super) type Shape = &'static [(f32, f32)];

pub(super) const PETAL: Shape =
    &[(0.0, 1.0), (0.38, 0.62), (0.58, 0.1), (0.52, -0.45), (0.28, -0.88), (0.0, -0.66), (-0.28, -0.88), (-0.52, -0.45), (-0.58, 0.1), (-0.38, 0.62)];
#[rustfmt::skip]
pub(super) const MAPLE: Shape = &[
    (0.0, -1.0), (0.14, -0.66), (0.32, -0.74), (0.27, -0.36), (0.56, -0.60), (0.62, -0.42), (0.96, -0.38), (0.80, -0.16), (0.90, -0.02),
    (0.44, 0.22), (0.50, 0.38), (0.07, 0.32), (0.05, 0.95), (-0.05, 0.95), (-0.07, 0.32), (-0.50, 0.38), (-0.44, 0.22), (-0.90, -0.02),
    (-0.80, -0.16), (-0.96, -0.38), (-0.62, -0.42), (-0.56, -0.60), (-0.27, -0.36), (-0.32, -0.74), (-0.14, -0.66),
];
/// The half of a maple leaf the light does not fall on.
#[rustfmt::skip]
pub(super) const MAPLE_SHADE: Shape = &[
    (0.0, -1.0), (-0.14, -0.66), (-0.32, -0.74), (-0.27, -0.36), (-0.56, -0.60), (-0.62, -0.42), (-0.96, -0.38), (-0.80, -0.16),
    (-0.90, -0.02), (-0.44, 0.22), (-0.50, 0.38), (-0.07, 0.32), (0.0, 0.32),
];
/// A green leaf's two halves, either side of its rib: the one the light falls on, with the stalk, and the other.
pub(super) const LEAF_LIT: Shape =
    &[(0.0, -1.0), (0.20, -0.72), (0.36, -0.38), (0.42, -0.02), (0.34, 0.34), (0.16, 0.62), (0.04, 0.74), (0.05, 1.05), (-0.03, 1.05), (0.0, 0.74)];
pub(super) const LEAF_SHADE: Shape = &[(0.0, -1.0), (-0.20, -0.72), (-0.36, -0.38), (-0.42, -0.02), (-0.34, 0.34), (-0.16, 0.62), (0.0, 0.74)];

/// Adds `shape` to a path, its middle at (x, y), `size` large, as `wide` as it is seen from the side, and turned by `turn`.
pub(super) fn add(pb: &mut PathBuilder, shape: Shape, (x, y): (f32, f32), size: f32, wide: f32, turn: f32) {
    let (sin, cos) = turn.sin_cos();
    for (i, &(px, py)) in shape.iter().enumerate() {
        let (px, py) = (px * size * wide, py * size);
        let (px, py) = (x + px * cos - py * sin, y + px * sin + py * cos);
        if i == 0 { pb.move_to(px, py) } else { pb.line_to(px, py) }
    }
    pb.close();
}

/// How far a leaf reaches from its middle, stalk and all, and where the end of its stalk is.
const REACH: f32 = 1.1;
const STALK: f32 = 1.0;

/// Petals or leaves falling: how many on a strip, how large in units, and how
/// fast, the nearer ones larger and faster.
struct Falling {
    count: u32,
    shape: Shape,
    size: (f32, f32),
    /// Units a second downward.
    down: (f32, f32),
    /// Units a second to the right.
    wind: f32,
    /// How far they swing to either side.
    sway: f32,
    seed: u32,
}

/// A branch: where it comes in, which way, how long and thick it is, and by which chance it grows.
struct Tree {
    from: (f32, f32),
    dir: f32,
    long: f32,
    thick: f32,
    seed: u32,
}

/// Where branches come in on a picture `w` units wide: from the right, the left
/// and the top. The same in every season, as if it were one view all year.
fn trees(w: f32) -> [Tree; 3] {
    [
        Tree { from: (w + 10.0, 30.0), dir: 2.92, long: 620.0, thick: 11.0, seed: 7 },
        Tree { from: (-10.0, 14.0), dir: 0.2, long: 470.0, thick: 9.0, seed: 91 },
        Tree { from: (w * 0.56, -12.0), dir: 0.9, long: 230.0, thick: 6.0, seed: 40 },
    ]
}

/// Part of a branch: from, to, and how thick.
type Limb = ((f32, f32), (f32, f32), f32);
/// Where blossoms or leaves can sit on a twig, and which way it goes there.
type Tip = ((f32, f32), f32);

/// Grows a branch from `at` toward `dir`, with its twigs.
fn grow(limbs: &mut Vec<Limb>, tips: &mut Vec<Tip>, at: (f32, f32), dir: f32, long: f32, thick: f32, n: &mut u32) {
    const STEPS: u32 = 7;
    let (mut at, mut dir, mut thick) = (at, dir, thick);
    for i in 0..STEPS {
        *n += 1;
        dir += (chance(*n, 1) - 0.5) * 0.42;
        let step = long / STEPS as f32;
        let to = (at.0 + dir.cos() * step, at.1 + dir.sin() * step);
        limbs.push((at, to, thick));
        at = to;
        thick *= 0.86;
        if thick > 1.0 && i > 0 && chance(*n, 2) < 0.75 {
            let side = if chance(*n, 3) < 0.5 { -1.0 } else { 1.0 };
            let twig = dir + side * (0.4 + chance(*n, 4) * 0.5);
            grow(limbs, tips, at, twig, long * (0.3 + 0.25 * chance(*n, 5)), thick * 0.62, n);
        }
        if thick < 3.2 {
            tips.push((at, dir));
        }
    }
}

/// A picture of a leaf, upright, `REACH` to either side of its middle, and how wide the leaf on it is, as in its shape.
struct Pressed {
    picture: Pixmap,
    wide: f32,
}

/// The snow on a branch `thick` units thick: how deep it is, and how far its top is over the middle of the branch.
fn snow_on(thick: f32) -> (f32, f32) {
    let deep = 1.2 + thick * 0.4;
    (deep, thick * 0.4 + deep / 2.0)
}

/// A light breeze: it comes and goes, runs along a branch, and moves its end
/// more than where it comes in. How far it sways what is at (x, y) of `tree`, and when.
fn breeze(tree: &Tree, (x, y): (f32, f32), t: f64) -> (f32, f32) {
    let strength = 0.7 + 0.3 * swing(t, 1.3, 0.0);
    let far = ((x - tree.from.0).hypot(y - tree.from.1) / tree.long).min(1.0);
    (strength * (1.0 + 2.6 * far), -(x + y) / 170.0)
}

/// Draws on a picture in the layout's units.
pub(super) struct Brush<'a> {
    p: &'a mut Pixmap,
    w: f32,
    h: f32,
    /// Pixels per unit.
    k: f32,
    /// How much of something round shows at each pixel, if not all.
    open: Option<&'a [u8]>,
}

impl<'a> Brush<'a> {
    /// For all of a picture of `w` x `h` units at `k` pixels per unit.
    pub(super) fn on(p: &'a mut Pixmap, (w, h): (f32, f32), k: f32) -> Self {
        Brush { p, w, h, k, open: None }
    }
}

impl Brush<'_> {
    fn scaled(&self) -> Transform {
        Transform::from_scale(self.k, self.k)
    }

    pub(super) fn fill(&mut self, shapes: PathBuilder, c: Rgba) {
        if let Some(path) = shapes.finish() {
            self.p.fill_path(&path, &plain(c), FillRule::Winding, self.scaled(), None);
        }
    }

    /// The sky, from its top down: (0 to 1 of the height, colour).
    fn sky(&mut self, stops: &[(f32, u32)]) {
        let stops = stops.iter().map(|&(at, c)| GradientStop::new(at, Rgba::hex(c).color())).collect();
        let shader = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, self.h), stops, SpreadMode::Pad, Transform::identity());
        // To the last pixel, where the picture is a little larger than the layout in it.
        let (w, h) = (self.p.width() as f32 / self.k + 1.0, self.p.height() as f32 / self.k + 1.0);
        if let (Some(shader), Some(all)) = (shader, Rect::from_xywh(0.0, 0.0, w, h)) {
            self.p.fill_rect(all, &Paint { shader, ..Default::default() }, self.scaled(), None);
        }
    }

    /// Light round a point, gone `radius` from it.
    fn light(&mut self, x: f32, y: f32, radius: f32, c: Rgba) {
        // By the square of the distance, which needs no root: how much of it there is.
        const STEPS: usize = 256;
        let faded: [f32; STEPS + 1] = std::array::from_fn(|i| {
            let far = (i as f32 / STEPS as f32).sqrt();
            let between = |from: (f32, f32), to: (f32, f32)| from.1 + (to.1 - from.1) * (far - from.0) / (to.0 - from.0);
            c.a * match far {
                f if f < 0.35 => between((0.0, 1.0), (0.35, 0.45)),
                f if f < 0.7 => between((0.35, 0.45), (0.7, 0.12)),
                _ => between((0.7, 0.12), (1.0, 0.0)),
            }
        });
        let reach = (radius * self.k).max(0.01);
        let to_step = STEPS as f32 / (reach * reach);
        self.round(x, y, reach, c, |square| {
            let step = square * to_step;
            if step < STEPS as f32 { faded[step as usize] } else { 0.0 }
        });
    }

    /// A disc with a soft edge of a pixel.
    pub(super) fn disc(&mut self, x: f32, y: f32, radius: f32, c: Rgba) {
        let r = radius * self.k;
        self.round(x, y, r + 0.5, c, |square| c.a * (r + 0.5 - square.sqrt()).clamp(0.0, 1.0));
    }

    /// Something round, as opaque as `alpha` says for the square of the
    /// distance from its middle, in pixels: nothing beyond `reach`.
    #[inline(always)]
    fn round(&mut self, x: f32, y: f32, reach: f32, c: Rgba, alpha: impl Fn(f32) -> f32) {
        self.patch(x, y, (reach, reach), |dx, dy| {
            let a = alpha(dx * dx + dy * dy);
            [c.r * a, c.g * a, c.b * a, a]
        });
    }

    /// The pixels up to `reach` across and down to either side of a point, each in
    /// the premultiplied colour it has by how far it is from there, in pixels.
    #[inline(always)]
    fn patch(&mut self, x: f32, y: f32, reach: (f32, f32), color: impl Fn(f32, f32) -> [f32; 4]) {
        let (x, y) = (x * self.k, y * self.k);
        let (w, h) = (self.p.width() as usize, self.p.height() as usize);
        // The pixels from one edge to the other; none if it is outside the picture.
        let range = |middle: f32, reach: f32, most: usize| (middle - reach).floor().max(0.0) as usize..((middle + reach).ceil().max(0.0) as usize).min(most);
        let (across, down) = (range(x, reach.0, w), range(y, reach.1, h));
        if across.is_empty() {
            return;
        }
        let data = self.p.data_mut();
        for row in down {
            let dy = row as f32 + 0.5 - y;
            let line = &mut data[(row * w + across.start) * 4..(row * w + across.end) * 4];
            for (pixel, column) in line.chunks_exact_mut(4).zip(across.clone()) {
                let open = self.open.map_or(255, |open| open[row * w + column]);
                if open == 0 {
                    continue;
                }
                let c = color(column as f32 + 0.5 - x, dy).map(|c| c * open as f32);
                if c[3] >= 0.5 {
                    over(pixel, c.map(|c| (c + 0.5) as u8));
                }
            }
        }
    }

    /// A line with round ends, `thick` units thick.
    fn line(&mut self, a: (f32, f32), b: (f32, f32), thick: f32, c: Rgba) {
        let half = ((b.0 - a.0) / 2.0 * self.k, (b.1 - a.1) / 2.0 * self.k);
        let square = (half.0 * half.0 + half.1 * half.1).max(1e-6);
        let r = thick / 2.0 * self.k;
        let reach = (half.0.abs() + r + 0.5, half.1.abs() + r + 0.5);
        self.patch((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, reach, |dx, dy| {
            // From the nearest point of the line.
            let along = ((dx * half.0 + dy * half.1) / square).clamp(-1.0, 1.0);
            let (dx, dy) = (dx - along * half.0, dy - along * half.1);
            let a = c.a * (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            [c.r * a, c.g * a, c.b * a, a]
        });
    }

    /// A leaf made of `parts`, upright, `size` large, for `leaf` to draw many times.
    fn pressed(&self, parts: &[(Shape, u32)], size: f32) -> Option<Pressed> {
        let side = (2.0 * REACH * size * self.k).ceil().max(8.0);
        let mut p = Pixmap::new(side as u32, side as u32)?;
        let to = Transform::from_translate(REACH, REACH).post_scale(side / (2.0 * REACH), side / (2.0 * REACH));
        for &(shape, c) in parts {
            let mut pb = PathBuilder::new();
            for (i, &(x, y)) in shape.iter().enumerate() {
                if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
            }
            pb.close();
            p.fill_path(&pb.finish()?, &plain(Rgba::hex(c)), FillRule::Winding, to, None);
        }
        let wide = parts.iter().flat_map(|(shape, _)| shape.iter()).fold(0.0, |wide: f32, (x, _)| wide.max(x.abs()));
        Some(Pressed { picture: p, wide })
    }

    /// `leaf` on its stalk at (x, y), `size` large, its tip toward `dir`, and as `wide` as it is seen from the side.
    fn leaf(&mut self, leaf: &Pressed, (x, y): (f32, f32), size: f32, dir: f32, wide: f32) {
        let (sin, cos) = dir.sin_cos();
        let (side, data) = (leaf.picture.width() as usize, leaf.picture.data());
        let middle = side as f32 / 2.0 - 0.5;
        let long = REACH * size * self.k;
        let grown = side as f32 / 2.0 / long;
        let across = leaf.wide * wide * size * self.k + 1.0;
        let reach = (cos.abs() * long + sin.abs() * across, sin.abs() * long + cos.abs() * across);
        self.patch(x + cos * size * STALK, y + sin * size * STALK, reach, |dx, dy| {
            let (u, v) = (middle + (dy * cos - dx * sin) * grown / wide, middle - (dx * cos + dy * sin) * grown);
            let last = side as f32 - 1.0;
            if !(0.0..last).contains(&u) || !(0.0..last).contains(&v) {
                return [0.0; 4];
            }
            // Between the four pixels round there.
            let (i, j) = (u as usize, v as usize);
            let (fu, fv) = (u - i as f32, v - j as f32);
            let at = (j * side + i) * 4;
            let (top, bottom) = (&data[at..at + 8], &data[at + side * 4..at + side * 4 + 8]);
            // Most of the picture is beside the leaf.
            if top[3] | top[7] | bottom[3] | bottom[7] == 0 {
                return [0.0; 4];
            }
            std::array::from_fn(|c| {
                let of = |line: &[u8]| line[c] as f32 * (1.0 - fu) + line[c + 4] as f32 * fu;
                (of(top) * (1.0 - fv) + of(bottom) * fv) / 255.0
            })
        });
    }

    /// The sun or the moon at `x`, `y`, and the light round it.
    fn orb(&mut self, x: f32, y: f32, radius: f32, c: Rgba, halo: f32, glow: Rgba) {
        self.light(x, y, halo, glow);
        self.light(x, y, radius, c);
    }

    /// Hills from side to side; see `ridge`.
    fn hills(&mut self, y: f32, up: f32, long: f32, seed: u32, c: Rgba) {
        let (right, bottom) = (self.w + 8.0, self.h + 4.0);
        let mut pb = PathBuilder::new();
        pb.move_to(-4.0, bottom);
        let mut x = -4.0;
        while x <= right {
            pb.line_to(x, ridge(x, y, up, long, seed));
            x += 6.0;
        }
        pb.line_to(right, bottom);
        pb.close();
        self.fill(pb, c);
    }

    /// As many of something as `strip` on the 1920 x 400 strip, by the size of the picture.
    fn crowd(&self, strip: u32) -> u32 {
        (strip as f32 * (self.w * self.h / (1920.0 * 400.0)).max(0.2)) as u32
    }

    // MARK: Branches

    /// The branches, bare.
    fn branches(&mut self, wood: Rgba) {
        for (from, to, thick) in self.limbs() {
            self.line(from, to, thick, wood);
        }
    }

    fn limbs(&self) -> Vec<Limb> {
        let mut limbs = Vec::new();
        for t in trees(self.w) {
            grow(&mut limbs, &mut Vec::new(), t.from, t.dir, t.long, t.thick, &mut t.seed.clone());
        }
        limbs
    }

    /// Leaves on the branches, of three kinds: how many of 1 there are, how
    /// large, and how much they hang rather than go where the twig goes. The
    /// breeze turns them on their stalks.
    fn leaves(&mut self, kinds: [Option<Pressed>; 3], many: f32, size: (f32, f32), hang: f32, t: f64) {
        for tree in trees(self.w) {
            let mut tips = Vec::new();
            grow(&mut Vec::new(), &mut tips, tree.from, tree.dir, tree.long, tree.thick, &mut tree.seed.clone());
            for (i, &(at, dir)) in tips.iter().enumerate() {
                let (sway, along) = breeze(&tree, at, t);
                let gust = swing(t, 4.5, along);
                for (j, kind) in kinds.iter().enumerate() {
                    let n = (i * 3 + j) as u32 + tree.seed * 1000;
                    let Some(kind) = kind.as_ref().filter(|_| chance(n, 9) < many) else { continue };
                    let dir = dir + (chance(n, 1) - 0.5) * 3.4;
                    let own = swing(t, 5.0 + 3.0 * chance(n, 5), turned(n, 6));
                    let dir = (dir.sin() + hang).atan2(dir.cos()) + 0.05 * sway * gust + 0.06 * own;
                    let at = (at.0 + (chance(n, 2) - 0.5) * 8.0 + 0.3 * sway * gust, at.1 + (chance(n, 3) - 0.5) * 8.0);
                    self.leaf(kind, at, size.0 + (size.1 - size.0) * chance(n, 4), dir, 0.6 + 0.4 * chance(n, 7));
                }
            }
        }
    }

    // MARK: Spring

    fn spring_night(&mut self) {
        let (w, h) = (self.w, self.h);
        self.sky(&[(0.0, 0x1B1533), (0.55, 0x3A2350), (1.0, 0x5C3357)]);
        self.orb(w * 0.3, h * 0.25, 60.0, Rgba::hex(0xFFF3F8).alpha(0.95), 420.0, Rgba::hex(0xFFD9EC).alpha(0.30));
        self.hills(h * 0.74, 34.0, 900.0, 3, Rgba::hex(0x3A2450).alpha(0.9));
        self.hills(h * 0.86, 26.0, 640.0, 5, Rgba::hex(0x25183A));
        self.branches(Rgba::hex(0x1C1020));
    }

    fn spring_day(&mut self) {
        let (w, h) = (self.w, self.h);
        self.sky(&[(0.0, 0xBFE0F5), (0.6, 0xFBE3EC), (1.0, 0xFFF1E6)]);
        self.light(w * 0.3, h * 0.2, 460.0, Rgba::hex(0xFFFFFF).alpha(0.8));
        self.hills(h * 0.74, 34.0, 900.0, 3, Rgba::hex(0xBFE0C0).alpha(0.8));
        self.hills(h * 0.87, 26.0, 640.0, 5, Rgba::hex(0x93CC93));
        self.branches(Rgba::hex(0x7A5548));
    }

    /// The blossoms on the branches, in three colours, the deepest at the back,
    /// stirred by the breeze, and each a little in its own way.
    fn blossoms(&mut self, mode: Mode, t: f64) {
        let (colors, heart) = match mode {
            Mode::Dark => ([0xB8587F, 0xE88BAE, 0xFFC4DA], 0xA83F68),
            Mode::Light => ([0xF08DB0, 0xF9B4CB, 0xFFE0EA], 0xD9597F),
        };
        for tree in trees(self.w) {
            let (mut tips, mut n) = (Vec::new(), tree.seed);
            grow(&mut Vec::new(), &mut tips, tree.from, tree.dir, tree.long, tree.thick, &mut n);
            for (layer, c) in colors.into_iter().enumerate() {
                for (i, &((x, y), _)) in tips.iter().enumerate() {
                    let n = (i * 3 + layer) as u32 + tree.seed * 1000;
                    let (sway, along) = breeze(&tree, (x, y), t);
                    let own = 5.0 + 3.0 * chance(n, 5);
                    let x = x + (chance(n, 1) - 0.5) * 26.0 + sway * swing(t, 4.5, along) + 0.8 * swing(t, own, turned(n, 6));
                    let y = y + (chance(n, 2) - 0.5) * 26.0 + 0.4 * sway * swing(t, 4.5, along + 1.2) + 0.6 * swing(t, own, turned(n, 7));
                    let (size, turn) = (6.0 + chance(n, 3) * 5.0, turned(n, 4) + 0.12 * swing(t, own, turned(n, 8)));
                    for petal in 0..5 {
                        let a = turn + petal as f32 * TAU as f32 / 5.0;
                        self.disc(x + a.cos() * size * 0.55, y + a.sin() * size * 0.55, size * 0.48, Rgba::hex(c));
                    }
                    // Of those in front, the heart shows.
                    if layer == 2 {
                        self.disc(x, y, 1.8, Rgba::hex(heart));
                    }
                }
            }
        }
    }

    fn petals(&mut self, mode: Mode, t: f64) {
        let colors = match mode {
            Mode::Dark => [Rgba::hex(0xE88BAE).alpha(0.8), Rgba::hex(0xFFC4DA).alpha(0.92), Rgba::hex(0xFFE6EF)],
            Mode::Light => [0xF08DB0, 0xF7A9C3, 0xFFD3E1].map(Rgba::hex),
        };
        self.falling(&Falling { count: 96, shape: PETAL, size: (4.0, 11.0), down: (16.0, 38.0), wind: -26.0, sway: 26.0, seed: 1 }, &colors, t);
    }

    /// `f`, in `colors` by turns, swinging and turning over as they fall.
    fn falling(&mut self, f: &Falling, colors: &[Rgba], t: f64) {
        // They come in and go beyond the edges.
        let (across, down) = (self.w + 120.0, self.h + 80.0);
        let count = self.crowd(f.count);
        for (first, &c) in colors.iter().enumerate() {
            let mut pb = PathBuilder::new();
            for i in (first as u32..count).step_by(colors.len()) {
                let n = i + f.seed * 1000;
                let near = chance(n, 1);
                let size = f.size.0 + (f.size.1 - f.size.0) * near * near;
                let pace = 0.5 + chance(n, 5) * 0.8;
                let y = drift(chance(n, 2) * down, f.down.0 + (f.down.1 - f.down.0) * near, down, t) - 40.0;
                let x = drift(chance(n, 3) * across + swing(t, pace, turned(n, 4)) * f.sway, f.wind * (0.6 + 0.8 * near), across, t) - 60.0;
                let turn = drift(turned(n, 6), (chance(n, 8) - 0.5) * 0.8, TAU as f32, t) + swing(t, pace * 0.9, turned(n, 7)) * 1.3;
                // Seen more or less from the side.
                let wide = 0.35 + 0.65 * swing(t, pace * 1.3, turned(n, 9)).abs();
                add(&mut pb, f.shape, (x, y), size, wide, turn);
            }
            self.fill(pb, c);
        }
    }

    // MARK: Summer

    fn summer_night(&mut self) {
        let (w, h) = (self.w, self.h);
        self.sky(&[(0.0, 0x061230), (0.55, 0x0C2F55), (1.0, 0x14595F)]);
        // The Milky Way, slanting over the sky, and the stars that do not twinkle.
        for i in 0..46 {
            let f = i as f32 / 45.0;
            let c = Rgba::hex(if i % 3 == 0 { 0xB9A3FF } else { 0x8FC6FF });
            self.light(w * (0.28 + 0.5 * f), h * (0.75 - 0.85 * f) + (chance(i, 1) - 0.5) * 70.0, 90.0 + chance(i, 2) * 90.0, c.alpha(0.10));
        }
        for (count, size, a) in [(420, 0.9, 0.55), (90, 1.5, 0.8)] {
            let mut pb = PathBuilder::new();
            for i in 0..self.crowd(count) {
                pb.push_circle(chance(i, 11) * w, chance(i, 12) * h * 0.82, size * (0.6 + chance(i, 13) * 0.7));
            }
            self.fill(pb, Rgba::hex(0xE8F1FF).alpha(a));
        }
        self.hills(h * 0.80, 30.0, 820.0, 21, Rgba::hex(0x0C3A44));
        self.hills(h * 0.92, 18.0, 520.0, 22, Rgba::hex(0x072428));
    }

    /// Branches in leaf, the wood too, as clouds pass and stars twinkle behind it.
    fn green_branches(&mut self, mode: Mode, t: f64) {
        let (wood, lit, shade) = match mode {
            Mode::Dark => (0x0A1A20, [0x0F4038, 0x1A5C48, 0x2C7C58], [0x0B322F, 0x13493C, 0x1F6349]),
            Mode::Light => (0x6B4A38, [0x3F8F35, 0x5DB040, 0x86CC55], [0x2F7A2E, 0x46983A, 0x66B244]),
        };
        self.branches(Rgba::hex(wood));
        let size = (9.0, 15.0);
        let kinds = std::array::from_fn(|i| self.pressed(&[(LEAF_LIT, lit[i]), (LEAF_SHADE, shade[i])], size.1));
        self.leaves(kinds, 1.0, size, 0.35, t);
    }

    /// The stars that twinkle.
    fn stars(&mut self, t: f64) {
        for i in 0..self.crowd(26) {
            let lit = 0.5 + 0.5 * swing(t, 0.6 + chance(i, 21), turned(i, 22));
            self.light(chance(i, 23) * self.w, chance(i, 24) * self.h * 0.7, 7.0, Rgba::hex(0xFFFFFF).alpha(lit));
        }
    }

    /// Fireflies, glowing and fading as they wander over the hills.
    fn fireflies(&mut self, t: f64) {
        let (w, h) = (self.w, self.h);
        for i in 0..self.crowd(38) {
            let (a, b) = (turned(i, 31), turned(i, 32));
            let x = chance(i, 33) * w + swing(t, 0.23, a) * 60.0 + swing(t, 0.61, b) * 18.0;
            let y = h * (0.35 + 0.6 * chance(i, 34)) + swing(t, 0.31, b) * 34.0 + swing(t, 0.83, a) * 9.0;
            let lit = (0.5 + 0.5 * swing(t, 0.9 + chance(i, 35), a)).powi(2);
            self.light(x, y, 26.0, Rgba::hex(0xD6FF5C).alpha(0.75 * lit));
            self.light(x, y, 6.0, Rgba::hex(0xFBFFD8).alpha(lit));
        }
    }

    fn summer_day(&mut self) {
        let (w, h) = (self.w, self.h);
        self.sky(&[(0.0, 0x4FB1F0), (0.6, 0xA6DBF7), (1.0, 0xE3F6E9)]);
        self.light(w * 0.82, 20.0, 460.0, Rgba::hex(0xFFF6C9).alpha(0.95));
        self.hills(h * 0.76, 34.0, 820.0, 21, Rgba::hex(0x86CFA0));
        self.hills(h * 0.88, 22.0, 520.0, 22, Rgba::hex(0x4FB06A));
    }

    fn clouds(&mut self, t: f64) {
        let span = self.w + 500.0;
        // One to each 480 units or so, and never none.
        let count = (span / 480.0).round() as u32;
        for i in 0..count {
            let size = 46.0 + 30.0 * chance(i, 41);
            let x = drift((chance(i, 42) * 0.25 + i as f32 / count as f32) * span, 7.0 + 5.0 * chance(i, 43), span, t) - 250.0;
            let y = self.h * (0.12 + 0.36 * chance(i, 44));
            let mut pb = PathBuilder::new();
            for puff in 0..7 {
                let f = puff as f32 / 6.0 - 0.5;
                let high = 0.25 - f * f;
                pb.push_circle(x + f * size * 4.2, y - high * size * 1.6, size * (0.42 + 2.0 * high * (0.7 + 0.3 * chance(i, 50 + puff))));
            }
            self.fill(pb, Rgba::hex(0xFFFFFF).alpha(0.82));
        }
    }

    /// A few leaves, each drawn as its two halves.
    fn green_leaves(&mut self, t: f64) {
        for (shape, colors) in [(LEAF_LIT, [0x6CC24A, 0x4FA83D, 0x8FD35A]), (LEAF_SHADE, [0x4C9F38, 0x35842F, 0x6DB844])] {
            let f = Falling { count: 20, shape, size: (9.0, 19.0), down: (12.0, 26.0), wind: 24.0, sway: 30.0, seed: 3 };
            self.falling(&f, &colors.map(Rgba::hex), t);
        }
    }

    /// Dandelion seeds on the wind.
    fn fluff(&mut self, t: f64) {
        let span = self.w + 60.0;
        for i in 0..self.crowd(34) {
            let x = drift(chance(i, 61) * span, 18.0 + 16.0 * chance(i, 62), span, t) - 30.0;
            let y = self.h * chance(i, 63) + swing(t, 0.4 + 0.4 * chance(i, 64), turned(i, 65)) * 22.0;
            self.light(x, y, 6.0 + 5.0 * chance(i, 66), Rgba::hex(0xFFFFFF).alpha(0.95));
        }
    }

    // MARK: Autumn

    fn autumn_dusk(&mut self) {
        let (w, h) = (self.w, self.h);
        self.sky(&[(0.0, 0x1E1430), (0.5, 0x5A2A33), (0.8, 0xA24B2B), (1.0, 0xC76A2E)]);
        self.orb(w * 0.68, h * 0.7, 74.0, Rgba::hex(0xFFE3AE).alpha(0.95), 520.0, Rgba::hex(0xFFB45C).alpha(0.55));
        self.hills(h * 0.72, 40.0, 760.0, 31, Rgba::hex(0x6E2F2C).alpha(0.9));
        self.hills(h * 0.86, 30.0, 540.0, 32, Rgba::hex(0x3A1820));
        self.branches(Rgba::hex(0x1C0E16));
    }

    fn autumn_day(&mut self) {
        let (w, h) = (self.w, self.h);
        self.sky(&[(0.0, 0xCFE3EE), (0.55, 0xFBE6C8), (1.0, 0xF9CF94)]);
        self.light(w * 0.68, h * 0.35, 480.0, Rgba::hex(0xFFFFFF).alpha(0.75));
        self.hills(h * 0.72, 40.0, 760.0, 31, Rgba::hex(0xF0B06A).alpha(0.8));
        self.hills(h * 0.86, 30.0, 540.0, 32, Rgba::hex(0xD9803C));
        self.branches(Rgba::hex(0x6A4638));
    }

    /// The leaves still on the branches, fewer than in summer.
    fn maple_branches(&mut self, mode: Mode, t: f64) {
        let (lit, shade) = match mode {
            Mode::Dark => ([0xA8322A, 0xD8492B, 0xF08A2C], [0x8A2624, 0xB83A25, 0xD67022]),
            Mode::Light => ([0xC4402A, 0xE86A22, 0xF7AE36], [0xA53220, 0xCF5518, 0xE8951F]),
        };
        let size = (9.0, 15.0);
        let kinds = std::array::from_fn(|i| self.pressed(&[(MAPLE, lit[i]), (MAPLE_SHADE, shade[i])], size.1));
        self.leaves(kinds, 0.62, size, 0.9, t);
    }

    fn maple_leaves(&mut self, mode: Mode, t: f64) {
        let colors = match mode {
            Mode::Dark => [0xD8492B, 0xF08A2C, 0xFFC145, 0xA8322A],
            Mode::Light => [0xD9482A, 0xEE7F22, 0xF5B02E, 0xB53A24],
        };
        let f = Falling { count: 64, shape: MAPLE, size: (7.0, 19.0), down: (18.0, 42.0), wind: 24.0, sway: 34.0, seed: 2 };
        self.falling(&f, &colors.map(Rgba::hex), t);
    }

    // MARK: Winter

    fn winter(&mut self, mode: Mode) {
        let (w, h) = (self.w, self.h);
        let [far, trees, near, snow, wood] = match mode {
            Mode::Dark => {
                self.sky(&[(0.0, 0x081428), (0.6, 0x1B3A5E), (1.0, 0x3F6A8C)]);
                // Northern lights.
                for i in 0..60 {
                    let f = i as f32 / 59.0;
                    let c = Rgba::hex(if i % 4 == 0 { 0x7C8CFF } else { 0x3FE0B0 });
                    self.light(w * (0.05 + 0.6 * f), h * (0.30 + 0.13 * (f * 9.0).sin()), 80.0 + 50.0 * chance(i, 1), c.alpha(0.13));
                }
                [0x2B5170, 0x0D2338, 0x9FBCD3, 0xC9DDEB, 0x4B4A5C]
            }
            Mode::Light => {
                self.sky(&[(0.0, 0xA9CDE8), (0.6, 0xDCEBF6), (1.0, 0xF6FAFD)]);
                self.light(w * 0.25, h * 0.2, 420.0, Rgba::hex(0xFFFFFF).alpha(0.9));
                [0xC3DBEC, 0x5E8AA6, 0xF3F8FC, 0xFFFFFF, 0x5F4A44]
            }
        }
        .map(Rgba::hex);
        self.hills(h * 0.70, 46.0, 700.0, 41, far);
        let mut pb = PathBuilder::new();
        for i in 0..self.crowd(90) {
            let x = chance(i, 3) * w;
            fir(&mut pb, x, ridge(x, h * 0.88, 16.0, 560.0, 42) + 8.0, 40.0 + 80.0 * chance(i, 4) * chance(i, 5));
        }
        self.fill(pb, trees);
        self.hills(h * 0.88, 16.0, 560.0, 42, near);
        self.hills(h * 0.96, 10.0, 420.0, 43, snow);
        self.branches(wood);
        // Snow lies on what is not steep, the less the steeper it is.
        for (i, (from, to, thick)) in self.limbs().into_iter().enumerate() {
            let flat = (to.0 - from.0).abs() / (to.0 - from.0).hypot(to.1 - from.1);
            if flat > 0.5 {
                let (deep, top) = snow_on(thick);
                let up = top - deep / 2.0;
                let deep = deep * flat * (0.75 + 0.5 * chance(i as u32, 71));
                self.line((from.0, from.1 - up), (to.0, to.1 - up), deep, snow);
            }
        }
    }

    /// Snow at three distances, the nearer larger and faster.
    fn snow(&mut self, mode: Mode, t: f64) {
        let c = Rgba::hex(if mode == Mode::Dark { 0xF2F8FF } else { 0xFFFFFF });
        let (across, down) = (self.w + 40.0, self.h + 20.0);
        for (near, (count, size, speed, a)) in [(170, 1.4, 16.0, 0.6), (90, 2.6, 28.0, 0.8), (34, 4.6, 46.0, 0.9)].into_iter().enumerate() {
            let near = near as u32 + 1;
            for i in 0..self.crowd(count) {
                let n = i + 5000 * near;
                let y = drift(chance(n, 1) * down, speed * (0.8 + 0.4 * chance(n, 2)), down, t) - 10.0;
                let sway = swing(t, 0.4 + chance(n, 4) * 0.6, turned(n, 5)) * 14.0;
                let x = drift(chance(n, 3) * across + sway, 9.0 * near as f32, across, t) - 20.0;
                self.disc(x, y, size * (0.7 + 0.6 * chance(n, 6)), c.alpha(a));
            }
        }
    }
}

fn plain(c: Rgba) -> Paint<'static> {
    let mut p = Paint { anti_alias: true, ..Default::default() };
    p.set_color(c.color());
    p
}

/// A fir `high` units high, its foot at `x`, `y`.
fn fir(pb: &mut PathBuilder, x: f32, y: f32, high: f32) {
    for (from, to, wide) in [(0.0, 0.5, 0.17), (0.25, 0.75, 0.24), (0.5, 1.0, 0.31)] {
        let (top, bottom, wide) = (y - high * (1.0 - from), y - high * (1.0 - to), high * wide);
        pb.move_to(x, top);
        pb.line_to(x + wide, bottom);
        pb.quad_to(x, bottom - high * 0.05, x - wide, bottom);
        pb.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_fills_every_picture_and_moves() {
        for season in Season::ALL {
            for mode in [Mode::Dark, Mode::Light] {
                for size in [(1920.0, 400.0), (400.0, 1920.0), (1280.0, 480.0), (400.0, 400.0), (320.0, 240.0)] {
                    // Drawn small, which is quick.
                    let scale = 0.2;
                    let mut ground = Pixmap::new((size.0 * scale) as u32, (size.1 * scale) as u32).unwrap();
                    still(season, mode, &mut ground, size, scale);
                    let at = |t| {
                        let mut p = ground.clone();
                        moving(season, mode, &mut p, size, scale, t, None);
                        p
                    };
                    let first = at(0.0);
                    assert!(first.pixels().iter().all(|p| p.alpha() == 255), "{season:?} {mode:?} {size:?}");
                    assert!(first.data() == at(0.0).data() && first.data() != at(2.0).data(), "{season:?} {mode:?} {size:?}");
                }
            }
        }
    }

    #[test]
    fn there_are_branches_to_sit_on_in_every_season() {
        for season in Season::ALL {
            for size in [(1920.0, 400.0), (400.0, 1920.0), (1164.0, 400.0)] {
                let found = perches(season, size);
                assert!(!found.is_empty() && found.iter().all(|(a, b)| a.0 < b.0 && b.0 < size.0 && a.1.max(b.1) < size.1), "{season:?} {size:?}");
            }
        }
    }

    #[test]
    fn blossoms_and_leaves_stir_a_little_where_they_show() {
        let size = (1920.0, 400.0);
        // How many pixels, of 4 units each: the tip of a leaf that turns on its stalk goes further than a blossom.
        for (season, far) in [(Season::Spring, 2), (Season::Summer, 3), (Season::Autumn, 3)] {
            assert!(stirs(season));
            let stirred = |t: f64, open: Option<&[u8]>| {
                let mut p = Pixmap::new(480, 100).unwrap();
                stirring(season, Mode::Dark, &mut p, size, 0.25, t, open);
                p
            };
            let (first, later) = (stirred(0.0, None), stirred(3.0, None));
            assert!(first.data() != later.data());
            // They stay about where they are: no pixel is far from one that had some before.
            let on = |p: &Pixmap, x: i32, y: i32| (0..480).contains(&x) && (0..100).contains(&y) && p.pixel(x as u32, y as u32).unwrap().alpha() > 128;
            for (x, y) in (0..480).flat_map(|x| (0..100).map(move |y| (x, y))).filter(|&(x, y)| on(&later, x, y)) {
                assert!((-far..=far).any(|dx| (-far..=far).any(|dy| on(&first, x + dx, y + dy))) || y < 3 || !(3..477).contains(&x), "{season:?} {x} {y}");
            }
            // Nothing shows where nothing may.
            let mut open = vec![255; 480 * 100];
            open[..480 * 50].fill(0);
            let half = stirred(0.0, Some(&open));
            assert!(half.pixels()[..480 * 50].iter().all(|p| p.alpha() == 0) && half.pixels()[480 * 50..] == first.pixels()[480 * 50..]);
        }
        assert!(!stirs(Season::Winter));
    }

    #[test]
    fn it_moves_as_evenly_after_a_year_as_at_first() {
        let year = 365.0 * 86_400.0;
        for t in [0.0, year] {
            // An eighth of a second at 16 units a second is 2 units, but where it starts over.
            let steps: Vec<f32> = (0..80).map(|i| drift(3.0, 16.0, 480.0, t + (i + 1) as f64 / 8.0) - drift(3.0, 16.0, 480.0, t + i as f64 / 8.0)).collect();
            assert!(steps.iter().filter(|&&s| (s - 2.0).abs() > 0.01).count() <= 1, "{steps:?}");
            assert!((swing(t + 0.125, 1.0, 0.0) - swing(t, 1.0, 0.0)).abs() < 0.13);
        }
        assert_eq!(drift(3.0, -16.0, 480.0, 1.0), 467.0);
    }
}
