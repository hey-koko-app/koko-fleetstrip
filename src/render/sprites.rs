//! Small pictures laid over a finished picture and taken off it again, so that
//! nothing under them is drawn anew while only they move.

use super::{CORNER, Canvas, Rect, edge};
use crate::spans::Spans;
use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform};

/// The widest and highest picture taken, in pixels.
const LARGEST: u32 = 2048;

/// A picture to lay over others, at any size.
pub struct Sprite {
    /// The picture, and copies of it, each half as large as the one before.
    sizes: Vec<Pixmap>,
    /// How many units wide it is shown.
    width: f32,
    /// The point of it, in units from its top left corner, that comes to where it is put.
    foot: (f32, f32),
    /// Its one copy is for so many pixels per unit, with its foot between two pixels: see `fitted`.
    fitted: Option<f32>,
    /// It has a white edge all round, which is dark where windows are, if it is `fitted` for a screen.
    edged: bool,
    /// Whether that is dark now, and what is to change for the other.
    dark: bool,
    other: Option<Other>,
    /// Copies like that for the canvases it was put on, the last one used last.
    fits: RefCell<Vec<Fit>>,
}

/// A sprite drawn at `scale` pixels per unit, and how many pixels its foot is from the top left corner.
struct Fit {
    scale: f32,
    picture: Pixmap,
    foot: (i32, i32),
}

/// How a picture looks with its edge the other way, dark or light: the ranges of its bytes that differ, and what is in them then.
struct Other {
    at: Vec<Range<usize>>,
    bytes: Vec<u8>,
}

impl Other {
    /// What `then` has in other ways than `now`, which is as large.
    fn of(now: &Pixmap, then: &Pixmap) -> Self {
        let (mut at, mut bytes) = (Vec::<Range<usize>>::new(), Vec::new());
        for (i, (_, b)) in now.data().chunks_exact(4).zip(then.data().chunks_exact(4)).enumerate().filter(|(_, (a, b))| a != b) {
            match at.last_mut().filter(|r| r.end == 4 * i) {
                Some(r) => r.end += 4,
                None => at.push(4 * i..4 * i + 4),
            }
            bytes.extend_from_slice(b);
        }
        Self { at, bytes }
    }

    /// Puts that into the picture, and keeps what was there.
    fn swap(&mut self, picture: &mut Pixmap) {
        let mut rest = &mut self.bytes[..];
        for r in &self.at {
            let (one, more) = rest.split_at_mut(r.len());
            picture.data_mut()[r.clone()].swap_with_slice(one);
            rest = more;
        }
    }
}

/// For so many canvases of different scales copies are kept: the panel's and the floating window's.
const FITS: usize = 2;

impl Sprite {
    pub fn from_png(png: &[u8], width: f32, foot: (f32, f32)) -> Result<Self, String> {
        // Its size, which a PNG begins with, before anything is made for it.
        let side = |at: usize| png.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_be_bytes);
        if ![16, 20].iter().all(|&at| side(at).is_some_and(|n| (1..=LARGEST).contains(&n))) {
            return Err(format!("no PNG of at most {LARGEST} x {LARGEST} pixels"));
        }
        let picture = Pixmap::decode_png(png).map_err(|e| e.to_string())?;
        if !(width.is_finite() && width > 0.0 && foot.0.is_finite() && foot.1.is_finite()) {
            return Err("no size to show it at".into());
        }
        Ok(Self::of(sizes(picture), width, foot))
    }

    fn of(sizes: Vec<Pixmap>, width: f32, foot: (f32, f32)) -> Self {
        Self { sizes, width, foot, fitted: None, edged: false, dark: false, other: None, fits: RefCell::default() }
    }

    /// The same, which has a white edge all round if it is `edged`.
    pub fn edged(self, edged: bool) -> Self {
        Self { edged, ..self }
    }

    /// It drawn once for pictures of `scale` pixels per unit. None if that is too large.
    fn fit(&self, scale: f32) -> Option<Fit> {
        let height = self.area((0.0, 0.0), false, 1.0).h;
        // How far it reaches from its foot, in pixels.
        let [left, top] = [self.foot.0, self.foot.1].map(|v| (v * scale).ceil() + 1.0);
        let [right, bottom] = [self.width - self.foot.0, height - self.foot.1].map(|v| (v * scale).ceil() + 1.0);
        let (w, h, size) = (left + right, top + bottom, 1.0..=2.0 * LARGEST as f32);
        let mut picture = if size.contains(&w) && size.contains(&h) { Pixmap::new(w as u32, h as u32)? } else { return None };
        let (from, place) = self.placed((left, top), false, 1.0, scale);
        picture.draw_pixmap(0, 0, from.as_ref(), &PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() }, place, None);
        Some(Fit { scale, picture, foot: (left as i32, top as i32) })
    }

    /// The same for a picture of `scale` pixels per unit only: `figure` lays it down then without drawing it anew.
    /// From then on its edge, if it has one, can be dark.
    pub fn fitted(self, scale: f32) -> Self {
        let Some(Fit { picture, foot, .. }) = self.fit(scale) else { return self };
        let dark = self.edged.then(|| Self::of(sizes(edge::darkened(self.sizes[0].clone())), self.width, self.foot).fit(scale)).flatten();
        let other = dark.map(|d| Other::of(&picture, &d.picture));
        let (width, foot) = (picture.width() as f32 / scale, (foot.0 as f32 / scale, foot.1 as f32 / scale));
        Self { fitted: Some(scale), edged: self.edged, other, ..Self::of(vec![picture], width, foot) }
    }

    /// Has its edge be as it is where windows are `dark`, or are not, if it has one and is `fitted`.
    pub fn set_dark(&mut self, dark: bool) {
        let changes = std::mem::replace(&mut self.dark, dark) != dark;
        if let Some(other) = self.other.as_mut().filter(|_| changes) {
            other.swap(&mut self.sizes[0]);
            self.fits.get_mut().clear();
        }
    }

    /// Whether there is something of it at `point` while its foot is at `place`,
    /// turned round and `tall` as `Canvas::put_sprite` has it.
    pub fn is_at(&self, point: (f32, f32), place: (f32, f32), flip: bool, tall: f32) -> bool {
        let (across, down) = (point.0 - place.0, (point.1 - place.1) / tall);
        let (x, y) = (self.foot.0 + if flip { -across } else { across }, self.foot.1 + down);
        let picture = &self.sizes[0];
        let per_unit = picture.width() as f32 / self.width;
        // `pixel` goes on in the next row beyond the right edge.
        (0.0..self.width).contains(&x) && y >= 0.0 && picture.pixel((x * per_unit) as u32, (y * per_unit) as u32).is_some_and(|p| p.alpha() > 64)
    }

    /// What it takes up while its foot is at `place`, turned round and `tall` as `Canvas::put_sprite` has it.
    pub fn area(&self, place: (f32, f32), flip: bool, tall: f32) -> Rect {
        let height = self.width * self.sizes[0].height() as f32 / self.sizes[0].width() as f32;
        let left = if flip { self.width - self.foot.0 } else { self.foot.0 };
        Rect::new(place.0 - left, place.1 - self.foot.1 * tall, self.width, height * tall)
    }

    /// The copy to draw at `scale` pixels per unit, and its own pixels per unit:
    /// the smallest that need not be enlarged.
    fn size_for(&self, scale: f32) -> (&Pixmap, f32) {
        let per_unit = |p: &Pixmap| p.width() as f32 / self.width;
        let fits = self.sizes.iter().rev().find(|p| per_unit(p) >= scale * 0.99).unwrap_or(&self.sizes[0]);
        (fits, per_unit(fits))
    }

    /// Lays it on a picture of `scale` pixels per unit, its foot between the pixels nearest to `place`, without drawing it
    /// anew each time. False if it cannot be.
    fn put(&self, on: &mut Pixmap, place: (f32, f32), flip: bool, scale: f32) -> bool {
        let mut fits = self.fits.borrow_mut();
        match fits.iter().position(|f| f.scale == scale) {
            Some(i) => fits[i..].rotate_left(1),
            None => {
                let Some(fit) = self.fit(scale) else { return false };
                if fits.len() == FITS {
                    fits.remove(0);
                }
                fits.push(fit);
            }
        }
        let Some(Fit { picture, foot, .. }) = fits.last() else { return false };
        let left = if flip { picture.width() as i32 - foot.0 } else { foot.0 };
        lay(on, picture, ((place.0 * scale).round() as i32 - left, (place.1 * scale).round() as i32 - foot.1), flip);
        true
    }

    /// The copy to draw at `scale`, and how: its foot at `place`, in pixels, turned round and `tall` as `Canvas::put_sprite` has it.
    fn placed(&self, place: (f32, f32), flip: bool, tall: f32, scale: f32) -> (&Pixmap, Transform) {
        let (picture, per_unit) = self.size_for(scale);
        let k = scale / per_unit;
        let (across, down) = (if flip { -k } else { k }, k * tall);
        (picture, Transform::from_row(across, 0.0, 0.0, down, place.0 - self.foot.0 * per_unit * across, place.1 - self.foot.1 * per_unit * down))
    }
}

/// A sprite where it is to be, for `figure`.
pub struct Laid<'a> {
    pub sprite: &'a Sprite,
    /// What its plugin calls it.
    pub name: &'a str,
    /// Where its foot is.
    pub at: (f32, f32),
    pub flip: bool,
    pub tall: f32,
    /// The cards it is behind.
    pub behind: Vec<Rect>,
}

/// Sprites laid over nothing, one over the other, `scale` pixels to a unit, with nothing of them
/// where the cards are that they are behind: the picture, and where its top left corner is, in
/// pixels from the point `from`. None if there is nothing to see.
pub fn figure(all: &[Laid], from: (f32, f32), scale: f32) -> Option<(Pixmap, (i32, i32))> {
    let fits = |l: &&Laid| [l.at.0, l.at.1, l.tall].iter().all(|v| v.is_finite()) && (0.1..=10.0).contains(&l.tall);
    let all: Vec<&Laid> = all.iter().filter(fits).collect();
    let near = |l: &Laid| (l.at.0 - from.0, l.at.1 - from.1);
    let areas = all.iter().map(|l| l.sprite.area(near(l), l.flip, l.tall));
    let edges = areas.fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |e, r| (e.0.min(r.x), e.1.min(r.y), e.2.max(r.max_x()), e.3.max(r.max_y())));
    let (left, top) = ((edges.0 * scale).floor() - 1.0, (edges.1 * scale).floor() - 1.0);
    let (width, height) = ((edges.2 * scale).ceil() + 1.0 - left, (edges.3 * scale).ceil() + 1.0 - top);
    let side = 1.0..=2.0 * LARGEST as f32;
    if all.is_empty() || !side.contains(&width) || !side.contains(&height) {
        return None;
    }
    let mut picture = Pixmap::new(width as u32, height as u32)?;
    let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
    for l in all {
        let (x, y) = near(l);
        if l.sprite.fitted == Some(scale) && l.tall == 1.0 && l.behind.is_empty() {
            let one = &l.sprite.sizes[0];
            let foot = (l.sprite.foot.0 * scale).round();
            let (dx, dy) = ((x * scale - left).round() - if l.flip { one.width() as f32 - foot } else { foot }, (y * scale - top).round() - (l.sprite.foot.1 * scale).round());
            lay(&mut picture, one, (dx as i32, dy as i32), l.flip);
            continue;
        }
        let (sprite, place) = l.sprite.placed((x * scale - left, y * scale - top), l.flip, l.tall, scale);
        if l.behind.is_empty() {
            picture.draw_pixmap(0, 0, sprite.as_ref(), &paint, place, None);
            continue;
        }
        let mut one = Pixmap::new(width as u32, height as u32)?;
        one.draw_pixmap(0, 0, sprite.as_ref(), &paint, place, None);
        for (i, pixel) in one.data_mut().chunks_exact_mut(4).enumerate() {
            let (px, py) = (i % width as usize, i / width as usize);
            let middle = (from.0 + (left + px as f32 + 0.5) / scale, from.1 + (top + py as f32 + 0.5) / scale);
            let open = 1.0 - l.behind.iter().map(|r| covered(r, middle, scale)).fold(0.0, f32::max);
            pixel.iter_mut().for_each(|c| *c = (*c as f32 * open + 0.5) as u8);
        }
        picture.draw_pixmap(0, 0, one.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
    Some((picture, (left as i32, top as i32)))
}

/// Lays `one` on a picture, pixel by pixel, its top left corner at `at`, or turned round left to right.
fn lay(picture: &mut Pixmap, one: &Pixmap, at: (i32, i32), flip: bool) {
    let (w, h, wide) = (picture.width() as i32, picture.height() as i32, one.width() as i32);
    let (row, from) = (w as usize * 4, one.data());
    let columns = (-at.0).max(0)..(w - at.0).min(wide);
    for y in (-at.1).max(0)..(h - at.1).min(one.height() as i32) {
        let to = &mut picture.data_mut()[(y + at.1) as usize * row..][..row];
        for x in columns.clone() {
            let column = if flip { wide - 1 - x } else { x };
            let n = ((y * wide + column) * 4) as usize;
            let (s, d) = (&from[n..n + 4], &mut to[((x + at.0) * 4) as usize..][..4]);
            match (s[3], d[3]) {
                (0, _) => {}
                (255, _) | (_, 0) => d.copy_from_slice(s),
                (a, _) => d.iter_mut().zip(s).for_each(|(d, s)| *d = (*s as u32 + (*d as u32 * (255 - a as u32) + 127) / 255).min(255) as u8),
            }
        }
    }
}

/// A picture, and copies of it, each half as large as the one before.
fn sizes(picture: Pixmap) -> Vec<Pixmap> {
    let mut sizes = vec![picture];
    while let Some(half) = sizes.last().filter(|p| p.width().min(p.height()) >= 16).and_then(halved) {
        sizes.push(half);
    }
    sizes
}

/// Half as large, each pixel the average of four.
fn halved(p: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (p.width() as usize / 2, p.height() as usize / 2);
    let (row, from) = (p.width() as usize * 4, p.data());
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let at = 2 * y * row + 8 * x;
            for c in at..at + 4 {
                out.push(((from[c] as u32 + from[c + 4] as u32 + from[c + row] as u32 + from[c + row + 4] as u32 + 2) / 4) as u8);
            }
        }
    }
    Pixmap::from_vec(out, IntSize::from_wh(w as u32, h as u32)?)
}

/// How far a sprite behind a card of glass is blurred, in units.
const FROSTED: f32 = 4.0;

/// Blurs a picture, each pixel becoming the average of those within `r` of it
/// in its row and then in its column, twice over: nearly as a lens would.
fn blur(p: &mut Pixmap, r: usize) {
    let (w, h) = (p.width() as usize, p.height() as usize);
    // Lines of `long` pixels, those of a line `step` apart and the lines `next` apart.
    let mut pass = |lines: usize, next: usize, long: usize, step: usize| {
        let data = p.data_mut();
        let mut line = vec![[0u32; 4]; long];
        for l in 0..lines {
            let at = |i: usize| (l * next + i * step) * 4;
            for (i, px) in line.iter_mut().enumerate() {
                *px = std::array::from_fn(|c| data[at(i) + c] as u32);
            }
            let mut sum = [0u32; 4];
            for px in line.iter().take(r) {
                (0..4).for_each(|c| sum[c] += px[c]);
            }
            for i in 0..long {
                if let Some(px) = line.get(i + r) {
                    (0..4).for_each(|c| sum[c] += px[c]);
                }
                if let Some(px) = i.checked_sub(r + 1).map(|i| line[i]) {
                    (0..4).for_each(|c| sum[c] -= px[c]);
                }
                (0..4).for_each(|c| data[at(i) + c] = (sum[c] / (2 * r as u32 + 1)) as u8);
            }
        }
    };
    for _ in 0..2 {
        pass(h, w, w, 1);
        pass(w, 1, h, w);
    }
}

/// How much of a pixel whose middle is at (x, y) a card covers, from 0 to 1, at `scale` pixels per unit.
fn covered(card: &Rect, (x, y): (f32, f32), scale: f32) -> f32 {
    let (dx, dy) = ((x - card.mid_x()).abs() - card.w / 2.0 + CORNER, (y - card.mid_y()).abs() - card.h / 2.0 + CORNER);
    let outside = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - CORNER;
    (0.5 - outside * scale).clamp(0.0, 1.0)
}

/// A sprite as it was laid on a picture: where the same is again, the same is seen.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Put {
    /// Which it is, by where it is in memory.
    sprite: usize,
    place: (f32, f32),
    flip: bool,
    tall: f32,
    behind: Vec<[f32; 4]>,
    /// The columns and the rows of pixels it may be on, from one to before another.
    across: (usize, usize),
    down: (usize, usize),
}

/// What a sprite covers, as it was.
pub(super) struct Under {
    put: Put,
    left: usize,
    top: usize,
    width: usize,
    pixels: Vec<u8>,
}

/// Side in units of the blocks `Canvas::marks` looks at.
const MARK: f32 = 10.0;

/// Puts back what was covered.
fn lift<'a>(p: &mut Pixmap, covered: impl Iterator<Item = &'a Under>) {
    let row = p.width() as usize * 4;
    for u in covered {
        let lines = p.data_mut().chunks_exact_mut(row).skip(u.top);
        for (line, was) in lines.zip(u.pixels.chunks_exact(u.width * 4)) {
            line[u.left * 4..(u.left + u.width) * 4].copy_from_slice(was);
        }
    }
}

impl Canvas {
    /// Lays `s` over the picture, its foot at (x, y), turned round left to right
    /// if `flip`, and `tall` times as high as it is, from its foot; but behind
    /// the cards `behind`, over which nothing of it is laid. Through cards of
    /// glass it is seen dimly.
    pub fn put_sprite(&mut self, s: &Sprite, (x, y): (f32, f32), flip: bool, tall: f32, behind: &[Rect]) {
        if ![x, y, tall].iter().all(|v| v.is_finite()) || !(0.1..=10.0).contains(&tall) {
            return;
        }
        let (picture, place) = s.placed((x * self.scale, y * self.scale), flip, tall, self.scale);
        let (across, down, dx, dy) = (place.sx, place.sy, place.tx, place.ty);
        let far = dx + picture.width() as f32 * across;
        let (w, h) = (self.pixmap.width() as f32, self.pixmap.height() as f32);
        // What is blurred reaches a little further.
        let soft = if behind.is_empty() || self.backdrop.is_none() { 0 } else { (FROSTED * self.scale).round().max(1.0) as usize };
        let more = 2.0 + 2.0 * soft as f32;
        let (left, right) = ((dx.min(far) - more).floor().clamp(0.0, w), (dx.max(far) + more).ceil().clamp(0.0, w));
        let (top, bottom) = ((dy - more).floor().clamp(0.0, h), (dy + picture.height() as f32 * down + more).ceil().clamp(0.0, h));
        if left >= right || top >= bottom {
            return;
        }
        let box_of = |r: &&Rect| r.x * self.scale < right && r.max_x() * self.scale > left && r.y * self.scale < bottom && r.max_y() * self.scale > top;
        let behind: Vec<Rect> = behind.iter().filter(box_of).copied().collect();
        if !behind.is_empty() && self.sliding() {
            // The cards are on their way, and it would be behind nothing.
            return;
        }
        let (left, top, width) = (left as usize, top as usize, (right - left) as usize);
        let row = self.pixmap.width() as usize * 4;
        let mut pixels = Vec::with_capacity(width * (bottom as usize - top) * 4);
        for line in self.pixmap.data().chunks_exact(row).skip(top).take(bottom as usize - top) {
            pixels.extend_from_slice(&line[left * 4..(left + width) * 4]);
        }
        let cards = behind.iter().map(|r| [r.x, r.y, r.w, r.h]).collect();
        let put = Put { sprite: s as *const Sprite as usize, place: (x, y), flip, tall, behind: cards, across: (left, left + width), down: (top, bottom as usize) };
        self.under.push(Under { put, left, top, width, pixels });
        if behind.is_empty() && tall == 1.0 && s.put(&mut self.pixmap, (x, y), flip, self.scale) {
            return;
        }
        let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
        if behind.is_empty() {
            self.pixmap.draw_pixmap(0, 0, picture.as_ref(), &paint, place, None);
            return;
        }
        let Some(mut sharp) = Pixmap::new(width as u32, bottom as u32 - top as u32) else { return };
        sharp.draw_pixmap(0, 0, picture.as_ref(), &paint, place.post_translate(-(left as f32), -(top as f32)), None);
        self.lay_behind(sharp, (left, top), soft, &behind);
    }

    /// Lays `sharp` on the picture, its top left pixel at `at`, but under what is of the cards `behind`.
    fn lay_behind(&mut self, sharp: Pixmap, at: (usize, usize), soft: usize, behind: &[Rect]) {
        let front = self.backdrop.as_ref().and_then(|b| b.front.as_ref()).filter(|f| f.width() == self.pixmap.width());
        let dim = front.map(|_| {
            let mut p = sharp.clone();
            blur(&mut p, soft);
            p
        });
        let (row, scale, width) = (self.pixmap.width() as usize, self.scale, sharp.width() as usize);
        let out = self.pixmap.data_mut();
        for (i, s) in sharp.data().chunks_exact(4).enumerate() {
            let (px, py) = (at.0 + i % width, at.1 + i / width);
            let middle = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
            let hidden = behind.iter().map(|r| covered(r, middle, scale)).fold(0.0, f32::max);
            let n = (py * row + px) * 4;
            let pixel = &mut out[n..n + 4];
            // On top it is as anything laid over the picture; behind a card, that is laid over it again.
            let open = |c: usize, was: f32| s[c] as f32 + was * (1.0 - s[3] as f32 / 255.0);
            let card = front.map(|f| &f.data()[n..n + 4]);
            for c in 0..4 {
                let was = pixel[c] as f32;
                let under = match (&dim, card) {
                    (Some(dim), Some(card)) if hidden > 0.0 => {
                        let (d, own) = (&dim.data()[i * 4..i * 4 + 4], card[c] as f32);
                        let through = 1.0 - card[3] as f32 / 255.0;
                        own + (was - own).max(0.0) * (1.0 - d[3] as f32 / 255.0) + d[c] as f32 * through
                    }
                    _ => was,
                };
                pixel[c] = (open(c, was) * (1.0 - hidden) + under * hidden + 0.5).min(255.0) as u8;
            }
        }
    }

    /// Takes all sprites off again. To be called before the picture is drawn on or kept.
    pub fn lift_sprites(&mut self) {
        // The last one laid first: it may have covered others.
        lift(&mut self.pixmap, self.under.iter().rev());
        self.under.clear();
    }

    /// What may have changed since this was last asked, sprites and all; None if anything may.
    pub fn take_changed(&mut self) -> Option<Spans> {
        let now: Vec<Put> = self.under.iter().map(|u| u.put.clone()).collect();
        let before = std::mem::replace(&mut self.laid, now);
        let mut changed = self.changed.replace(Spans::none(self.pixmap.height() as usize))?;
        let now = &self.laid;
        let (gone, new) = (before.iter().filter(|p| !now.contains(p)), now.iter().filter(|p| !before.contains(p)));
        // Those that stayed cover each other as before, unless another is on top now.
        let (were, are) = (before.iter().filter(|p| now.contains(p)), now.iter().filter(|p| before.contains(p)));
        let turned = if were.eq(are.clone()) { None } else { Some(are) };
        for p in gone.chain(new).chain(turned.into_iter().flatten()) {
            changed.add(p.across.0..p.across.1, p.down.0..p.down.1);
        }
        Some(changed)
    }

    /// Where something is drawn on the cards of the layout last drawn, be it
    /// text, a meter or a picture: rectangles of whole blocks of `MARK` units.
    pub fn marks(&self) -> Vec<Rect> {
        let drawn = match &self.backdrop {
            Some(b) => b.front.as_ref().map(Cow::Borrowed),
            None if self.under.is_empty() => Some(Cow::Borrowed(&self.pixmap)),
            None => {
                // Without what is laid over it.
                let mut p = self.pixmap.clone();
                lift(&mut p, self.under.iter().rev());
                Some(Cow::Owned(p))
            }
        };
        let (Some(drawn), Some(bare)) = (drawn, self.base.as_ref().filter(|_| !self.base_key.is_empty())) else { return Vec::new() };
        if (drawn.width(), drawn.height()) != (bare.width(), bare.height()) {
            return Vec::new();
        }
        let (side, row) = ((MARK * self.scale).round().max(1.0) as usize, drawn.width() as usize * 4);
        let across = (drawn.width() as usize).div_ceil(side);
        let mut marks: Vec<Rect> = Vec::new();
        for (j, (rows, bares)) in drawn.data().chunks(side * row).zip(bare.data().chunks(side * row)).enumerate() {
            let mut differ = vec![0u32; across];
            for (line, was) in rows.chunks_exact(row).zip(bares.chunks_exact(row)) {
                for (i, (a, b)) in line.chunks_exact(4).zip(was.chunks_exact(4)).enumerate() {
                    differ[i / side] += a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 28) as u32;
                }
            }
            // Runs of blocks with more on them than a stray pixel; one just below another as wide makes it higher.
            let (mut i, unit) = (0, side as f32 / self.scale);
            while i < across {
                let long = differ[i..].iter().take_while(|&&n| n > 2).count();
                if long > 0 {
                    let r = Rect::new(i as f32 * unit, j as f32 * unit, long as f32 * unit, unit);
                    match marks.iter_mut().rev().find(|m| m.x == r.x && m.w == r.w && (m.max_y() - r.y).abs() < 0.01) {
                        Some(above) => above.h += unit,
                        None => marks.push(r),
                    }
                }
                i += long.max(1);
            }
        }
        marks
    }

    /// Whether the picture, but for sprites, is as a layout was last drawn, with
    /// no scene behind it that would have moved on.
    pub fn stands(&self) -> bool {
        self.backdrop.is_none() && !self.base_key.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::super::Rect;
    use super::*;
    use crate::theme::Rgba;

    /// 40 x 20 pixels, the left half red and the right half blue, shown 20 units wide, put by the middle of its lower edge.
    fn flag() -> Sprite {
        let mut p = Pixmap::new(40, 20).unwrap();
        for (i, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(if i % 40 < 20 { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
        }
        Sprite::from_png(&p.encode_png().unwrap(), 20.0, (10.0, 10.0)).unwrap()
    }

    fn canvas(scale: f32) -> Canvas {
        let mut c = Canvas::scaled(100, 60, scale).unwrap();
        c.begin("one");
        c.plain_card(Rect::new(10.0, 10.0, 80.0, 40.0));
        c.fill_rect(Rect::new(20.0, 20.0, 30.0, 20.0), Rgba::hex(0x00FF00));
        c
    }

    fn at(c: &Canvas, x: f32, y: f32) -> [u8; 3] {
        let k = c.scale();
        let p = c.pixmap.pixel((x * k) as u32, (y * k) as u32).unwrap();
        [p.red(), p.green(), p.blue()]
    }

    #[test]
    fn sprites_are_put_by_their_foot_and_leave_no_trace() {
        for scale in [0.5, 1.0, 1.5, 2.0, 3.0] {
            let mut c = canvas(scale);
            let before = c.pixmap.clone();
            c.put_sprite(&flag(), (50.0, 40.0), false, 1.0, &[]);
            assert_eq!((at(&c, 45.0, 35.0), at(&c, 55.0, 35.0)), ([255, 0, 0], [0, 0, 255]), "at {scale}");
            assert_eq!((at(&c, 45.0, 28.0), at(&c, 45.0, 42.0)), ([0, 255, 0], at(&canvas(scale), 45.0, 42.0)));
            // Another over it, the other way round and twice as high.
            c.put_sprite(&flag(), (52.0, 40.0), true, 2.0, &[]);
            assert_eq!((at(&c, 47.0, 25.0), at(&c, 57.0, 25.0)), ([0, 0, 255], [255, 0, 0]), "at {scale}");
            c.lift_sprites();
            assert!(c.pixmap.data() == before.data(), "at {scale}");
        }
    }

    #[test]
    fn it_is_known_what_changed() {
        use crate::seasons::Season;
        let (one, two) = (flag(), flag());
        for season in [None, Some(Season::Winter)] {
            let mut c = Canvas::new(100, 60).unwrap();
            c.set_scene(season, 0.0);
            let card = Rect::new(10.0, 10.0, 80.0, 40.0);
            let draw = |c: &mut Canvas| {
                c.begin("one");
                c.plain_card(card);
                c.lay_on_scene();
            };
            draw(&mut c);
            let mut before = Pixmap::new(100, 60).unwrap();
            // What is said has to cover what really changed, and is said to be all only where it may be.
            let mut look = |c: &mut Canvas, all: bool, most: usize| {
                let spans = c.take_changed();
                assert_eq!(spans.is_none(), all, "{season:?}");
                let spans: std::collections::HashMap<_, _> = spans.unwrap_or(Spans::all(100, 60)).rows().collect();
                let differ = |x: usize, y: usize| c.pixmap.pixels()[y * 100 + x] != before.pixels()[y * 100 + x];
                assert!((0..6000).all(|i| !differ(i % 100, i / 100) || spans.get(&(i / 100)).is_some_and(|s| s.contains(&(i % 100)))), "{season:?}");
                assert!(all || spans.len() <= most && spans.values().all(|s| s.len() <= if most == 44 { 84 } else { 50 }), "{season:?}: {spans:?}");
                before = c.pixmap.clone();
            };
            look(&mut c, true, 60);
            look(&mut c, false, 0);
            let put = |c: &mut Canvas, all: &[(&Sprite, f32, f32)]| {
                c.lift_sprites();
                all.iter().for_each(|(s, x, y)| c.put_sprite(s, (*x, *y), false, 1.0, &[]));
            };
            put(&mut c, &[(&one, 30.0, 20.0), (&two, 60.0, 50.0)]);
            look(&mut c, false, 32);
            // The same again is no change; only one of them moves; they change places; one is gone.
            put(&mut c, &[(&one, 30.0, 20.0), (&two, 60.0, 50.0)]);
            look(&mut c, false, 0);
            put(&mut c, &[(&one, 30.0, 20.0), (&two, 35.0, 50.0)]);
            look(&mut c, false, 16);
            put(&mut c, &[(&one, 30.0, 20.0), (&two, 35.0, 22.0)]);
            look(&mut c, false, 40);
            put(&mut c, &[(&two, 35.0, 22.0), (&one, 30.0, 20.0)]);
            look(&mut c, false, 20);
            put(&mut c, &[(&one, 30.0, 20.0)]);
            look(&mut c, false, 18);
            // A card is drawn again by itself, the scene goes on, something scatters, and all is drawn again.
            c.lift_sprites();
            c.redraw(card, |c| c.fill_rect(Rect::new(20.0, 20.0, 9.0, 9.0), Rgba::hex(0x00FF00)));
            look(&mut c, false, 44);
            if season.is_some() {
                c.set_scene(season, 3.0);
                c.move_scene();
                look(&mut c, true, 60);
                c.scatter((50.0, 30.0), 1, 0.3);
                look(&mut c, true, 60);
                c.move_scene();
                look(&mut c, true, 60);
            }
            draw(&mut c);
            look(&mut c, true, 60);
        }
    }

    #[test]
    fn a_figure_is_what_sprites_show_by_themselves() {
        let flag = flag();
        let laid = |at, flip, tall, behind: &[Rect]| Laid { sprite: &flag, name: "flag", at, flip, tall, behind: behind.to_vec() };
        for scale in [1.0, 2.0] {
            // The colour at a point, in units, of a figure drawn about (500, 300).
            let at = |all: &[Laid], x: f32, y: f32| {
                let (p, (left, top)) = figure(all, (500.0, 300.0), scale).unwrap();
                let px = p.pixel((((x - 500.0) * scale) as i32 - left) as u32, (((y - 300.0) * scale) as i32 - top) as u32).unwrap();
                [px.red(), px.blue(), px.alpha()]
            };
            let one = [laid((500.0, 300.0), false, 1.0, &[])];
            assert_eq!([at(&one, 495.0, 295.0), at(&one, 505.0, 295.0)], [[255, 0, 255], [0, 255, 255]], "at {scale}");
            // Another before it, turned round and higher.
            let two = [laid((500.0, 300.0), false, 1.0, &[]), laid((504.0, 300.0), true, 2.0, &[])];
            assert_eq!([at(&two, 492.0, 295.0), at(&two, 497.0, 285.0), at(&two, 510.0, 285.0), at(&two, 492.0, 285.0)], [[255, 0, 255], [0, 255, 255], [255, 0, 255], [0, 0, 0]]);
            // Nothing of it where a card is that it is behind.
            let half = [laid((500.0, 300.0), false, 1.0, &[Rect::new(500.0, 200.0, 90.0, 200.0)])];
            assert_eq!([at(&half, 495.0, 295.0), at(&half, 505.0, 295.0)], [[255, 0, 255], [0, 0, 0]]);
        }
        // One fitted is laid down the same way, but for its edges where it was between two pixels.
        for scale in [1.0, 1.5, 2.0] {
            let (a, b) = (self::flag(), self::flag().fitted(scale));
            for (x, flip, tall) in [(50.0, false, 1.0), (50.3, true, 1.0), (49.8, false, 1.25)] {
                let at = |sprite: &Sprite, dx: f32, dy: f32| {
                    let all = [Laid { sprite, name: "flag", at: (x, 30.0), flip, tall, behind: Vec::new() }, Laid { sprite, name: "flag", at: (x + 14.0, 32.0), flip, tall, behind: Vec::new() }];
                    let (p, (left, top)) = figure(&all, (50.0, 30.0), scale).unwrap();
                    p.pixel(((dx * scale) as i32 - left) as u32, ((dy * scale) as i32 - top) as u32).map(|p| (p.red(), p.blue(), p.alpha()))
                };
                for (dx, dy) in [(-7.0, -5.0), (-3.0, -3.0), (2.0, -5.0), (7.0, -5.0), (12.0, -2.0), (20.0, -4.0), (-2.0, 1.0)] {
                    assert_eq!(at(&a, dx, dy), at(&b, dx, dy), "at {scale}, {x} {flip} {tall}: ({dx}, {dy})");
                }
            }
            assert!(b.is_at((45.0, 35.0), (50.0, 40.0), false, 1.0) && !b.is_at((45.0, 41.5), (50.0, 40.0), false, 1.0) && !b.is_at((37.0, 35.0), (50.0, 40.0), false, 1.0));
        }
        assert!(figure(&[], (0.0, 0.0), 1.0).is_none() && figure(&[laid((f32::NAN, 0.0), false, 1.0, &[])], (0.0, 0.0), 1.0).is_none());
        assert!(figure(&[laid((0.0, 0.0), false, 1.0, &[]), laid((1e9, 0.0), false, 1.0, &[])], (0.0, 0.0), 1.0).is_none());
    }

    #[test]
    fn its_edge_is_dark_and_light_again() {
        // White with a dark line round the middle of it, 40 x 40 pixels.
        let mut p = Pixmap::new(40, 40).unwrap();
        for (i, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            let out = (i % 40).abs_diff(20).max((i / 40).abs_diff(20));
            px.copy_from_slice(&if (10..13).contains(&out) { [20, 20, 20, 255] } else { [255; 4] });
        }
        let png = p.encode_png().unwrap();
        let sprite = |edged| Sprite::from_png(&png, 20.0, (10.0, 20.0)).unwrap().edged(edged);
        // How light it is at its edge and in the middle.
        let at = |s: &Sprite| {
            let (p, (left, top)) = figure(&[Laid { sprite: s, name: "a", at: (0.0, 0.0), flip: false, tall: 1.0, behind: Vec::new() }], (0.0, 0.0), 2.0).unwrap();
            [(-18, -38), (0, -20)].map(|(x, y)| p.pixel((x - left) as u32, (y - top) as u32).unwrap().red())
        };
        let mut s = sprite(true).fitted(2.0);
        let was = s.sizes[0].data().to_vec();
        for (dark, edge) in [(false, 255), (true, 84), (true, 84), (false, 255)] {
            s.set_dark(dark);
            assert_eq!((at(&s), s.sizes[0].data() == was), ([edge, 255], !dark));
        }
        // One that does not say it has such an edge keeps its white, and so does one that is not for a screen.
        for mut s in [sprite(false).fitted(2.0), sprite(true)] {
            s.set_dark(true);
            assert_eq!(at(&s), [255, 255]);
        }
    }

    #[test]
    fn a_sprite_goes_through_between_two_cards() {
        use crate::seasons::Season;
        use crate::theme::{Mode, Theme};
        let (one, two) = (Rect::new(0.0, 0.0, 47.0, 60.0), Rect::new(53.0, 0.0, 47.0, 60.0));
        for (season, scale) in [(None, 1.0), (None, 2.0), (Some(Season::Winter), 1.0), (Some(Season::Winter), 1.5)] {
            let mut c = Canvas::scaled(100, 60, scale).unwrap();
            c.set_theme(Theme::on(Mode::Dark, season.is_some()));
            c.set_scene(season, 0.0);
            c.begin("two");
            c.plain_card(one);
            c.plain_card(two);
            c.fill_rect(Rect::new(54.0, 32.0, 2.0, 2.0), Rgba::hex(0x00FF00));
            c.lay_on_scene();
            let before = c.pixmap.clone();
            let was = [44.0, 50.0, 57.0].map(|x| at(&c, x, 35.0));
            // Red from 40 to 50 and blue from 50 to 60: before the one card, and behind the other.
            c.put_sprite(&flag(), (50.0, 40.0), false, 1.0, &[two]);
            assert_eq!((at(&c, 44.0, 35.0), at(&c, 51.0, 35.0)), ([255, 0, 0], [0, 0, 255]), "{season:?}");
            let behind = at(&c, 57.0, 35.0);
            if season.is_some() {
                assert!(behind[2] > was[2][2] + 15 && behind[2] < 160, "{behind:?} was {:?}", was[2]);
            } else {
                assert_eq!(behind, was[2]);
            }
            // What is on that card is over it.
            assert_eq!(at(&c, 55.0, 33.0), [0, 255, 0]);
            c.lift_sprites();
            assert!(c.pixmap.data() == before.data());
        }
    }

    #[test]
    fn nothing_is_behind_cards_on_their_way() {
        use crate::seasons::Season;
        for season in [None, Some(Season::Winter)] {
            let mut c = Canvas::new(100, 60).unwrap();
            c.set_scene(season, 0.0);
            let card = Rect::new(10.0, 10.0, 80.0, 40.0);
            let draw = |c: &mut Canvas, layout: &str| {
                c.begin(layout);
                c.plain_card(card);
                c.lay_on_scene();
            };
            draw(&mut c, "one");
            c.hold();
            draw(&mut c, "two");
            c.slide_held(0.4, 1);
            let before = c.pixmap.clone();
            c.put_sprite(&flag(), (12.0, 40.0), false, 1.0, &[card]);
            assert!(c.pixmap.data() == before.data(), "{season:?}");
            // Before the cards it is seen all the while.
            c.put_sprite(&flag(), (12.0, 40.0), false, 1.0, &[]);
            assert!(c.pixmap.data() != before.data());
        }
    }

    #[test]
    fn a_point_is_on_a_sprite_where_it_is_drawn() {
        // Only the left half of it is anything.
        let mut p = Pixmap::new(40, 20).unwrap();
        p.data_mut().chunks_exact_mut(4).enumerate().filter(|(i, _)| i % 40 < 20).for_each(|(_, px)| px.copy_from_slice(&[255; 4]));
        let half = Sprite::from_png(&p.encode_png().unwrap(), 20.0, (10.0, 10.0)).unwrap();
        let on = |x: f32, y: f32, flip, tall| half.is_at((x, y), (50.0, 40.0), flip, tall);
        assert_eq!([on(45.0, 35.0, false, 1.0), on(55.0, 35.0, false, 1.0), on(55.0, 35.0, true, 1.0)], [true, false, true]);
        assert_eq!([on(45.0, 25.0, false, 1.0), on(45.0, 25.0, false, 2.0), on(45.0, 41.0, false, 1.0), on(39.0, 35.0, false, 1.0)], [false, true, false, false]);
        // Nor is it beyond either side, where the picture's next row would begin.
        assert_eq!([on(65.0, 35.0, false, 1.0), on(35.0, 35.0, true, 1.0), on(125.0, 31.0, false, 1.0)], [false; 3]);
    }

    #[test]
    fn sprites_may_be_half_outside_or_nowhere() {
        let mut c = canvas(1.0);
        let before = c.pixmap.clone();
        for place in [(0.0, 5.0), (100.0, 65.0), (-500.0, 0.0), (50.0, 4000.0), (f32::NAN, 1.0)] {
            c.put_sprite(&flag(), place, false, 1.0, &[]);
        }
        assert_eq!(at(&c, 5.0, 2.0), [0, 0, 255]);
        c.lift_sprites();
        assert!(c.pixmap.data() == before.data());
    }

    #[test]
    fn marks_are_where_something_is_on_a_card() {
        for scale in [1.0, 2.0] {
            let mut c = canvas(scale);
            // The green field, 30 x 20 units at (20, 20), with a sprite over it or not.
            assert_eq!(c.marks(), [Rect::new(20.0, 20.0, 30.0, 20.0)]);
            c.put_sprite(&flag(), (70.0, 45.0), false, 1.0, &[]);
            assert_eq!(c.marks(), [Rect::new(20.0, 20.0, 30.0, 20.0)]);
        }
        assert!(Canvas::new(50, 50).unwrap().marks().is_empty());
    }

    #[test]
    fn only_pictures_of_a_reasonable_size_are_taken() {
        assert!(Sprite::from_png(b"no picture at all, but long enough", 10.0, (0.0, 0.0)).is_err());
        let png = Pixmap::new(4, 4).unwrap().encode_png().unwrap();
        assert!(Sprite::from_png(&png, 0.0, (0.0, 0.0)).is_err() && Sprite::from_png(&png, 4.0, (0.0, 0.0)).is_ok());
        let mut huge = png.clone();
        huge[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        assert!(Sprite::from_png(&huge, 4.0, (0.0, 0.0)).is_err());
    }
}
