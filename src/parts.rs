//! JPEG pictures that follow each other, of which only what changed is encoded again.
//!
//! A JPEG may be cut into parts that do not depend on each other, by restart markers, which
//! every baseline decoder knows. Each part here is a cell of a grid on the picture: one that has
//! the same pixels as in the picture before is taken over as it was encoded then. Decoded, the
//! picture is the same as if all of it had been encoded at once.

use crate::output::{Chroma, QUALITIES};
use crate::panel::MAX_JPEG;
use crate::spans::Spans;
use mozjpeg_sys::{
    J_COLOR_SPACE, J_INT_PARAM, JINT_COMPRESS_PROFILE_VALUE, JPEG_LIB_VERSION, jpeg_CreateCompress, jpeg_abort_compress, jpeg_c_set_int_param,
    jpeg_common_struct, jpeg_compress_struct, jpeg_destroy_compress, jpeg_error_mgr, jpeg_finish_compress, jpeg_mem_dest, jpeg_set_defaults, jpeg_set_quality,
    jpeg_start_compress, jpeg_std_error, jpeg_write_scanlines,
};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// How wide a part is, in pixels, if the picture's width can be divided by that.
const WIDE: usize = 128;

/// How a picture is cut into parts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    width: usize,
    height: usize,
    /// How many of the squares it is encoded in are in a part, side by side, and how large they are.
    squares: usize,
    side: usize,
    /// How many parts there are across and down.
    across: usize,
    down: usize,
}

impl Grid {
    fn of(width: usize, height: usize, chroma: Chroma) -> Self {
        let side = if chroma == Chroma::Half { 16 } else { 8 };
        let row = width.div_ceil(side);
        // Each row of squares has to begin with a part of its own.
        let squares = if row % (WIDE / side) == 0 { WIDE / side } else { row };
        Self { width, height, squares, side, across: row / squares, down: height.div_ceil(side) }
    }

    fn len(&self) -> usize {
        self.across * self.down
    }

    /// Notes which parts of `now` are not as in `before`, which only differ where `spans` says.
    fn compare(&self, before: &[u8], now: &[u8], spans: &Spans, changed: &mut [bool]) {
        let wide = self.squares * self.side;
        for (y, span) in spans.rows() {
            let line = &mut changed[y / self.side * self.across..][..self.across];
            for part in span.start / wide..span.end.div_ceil(wide) {
                let of = (y * self.width + part * wide) * 4..(y * self.width + (part * wide + wide).min(self.width)) * 4;
                line[part] = line[part] || before[of.clone()] != now[of];
            }
        }
    }

    /// The parts that are `changed`, as few rectangles of them: from column to column, and from row to row.
    fn areas(&self, changed: &[bool]) -> Vec<((usize, usize), (usize, usize))> {
        let mut all: Vec<((usize, usize), (usize, usize))> = Vec::new();
        for (y, line) in changed.chunks_exact(self.across).enumerate() {
            let mut x = 0;
            while x < self.across {
                let long = line[x..].iter().take_while(|c| **c).count();
                if long > 0 {
                    // As wide as one that ends right above it, it makes that higher.
                    match all.iter_mut().find(|(columns, rows)| *columns == (x, x + long) && rows.1 == y) {
                        Some((_, rows)) => rows.1 += 1,
                        None => all.push(((x, x + long), (y, y + 1))),
                    }
                }
                x += long.max(1);
            }
        }
        all
    }
}

/// libjpeg's encoder, set up once for many small pictures.
struct Coder {
    jpeg: Box<jpeg_compress_struct>,
    _errors: Box<jpeg_error_mgr>,
    out: Vec<u8>,
    /// What it is set up for.
    set: Option<(u8, Chroma)>,
}

#[cold]
extern "C-unwind" fn failed(_: &mut jpeg_common_struct) {
    // As the crate `mozjpeg` does: libjpeg would end the program instead.
    std::panic::resume_unwind(Box::new("libjpeg failed"));
}

extern "C-unwind" fn silent(_: &mut jpeg_common_struct, _: std::ffi::c_int) {}

impl Coder {
    fn new() -> Self {
        // SAFETY: both structs are plain data, filled in by the calls; each has a place of its own on the heap, where
        // it stays as long as the other. `in_color_space` has to be known to `jpeg_set_defaults`, called by `set_up`.
        unsafe {
            let mut errors: Box<jpeg_error_mgr> = Box::new(std::mem::zeroed());
            jpeg_std_error(&mut errors);
            errors.error_exit = Some(failed);
            errors.emit_message = Some(silent);
            let mut jpeg: Box<jpeg_compress_struct> = Box::new(std::mem::zeroed());
            jpeg.common.err = &mut *errors;
            jpeg_CreateCompress(&mut *jpeg, JPEG_LIB_VERSION, size_of::<jpeg_compress_struct>());
            Self { jpeg, _errors: errors, out: vec![0; 256 * 1024], set: None }
        }
    }

    fn set_up(&mut self, quality: u8, chroma: Chroma) {
        if self.set == Some((quality, chroma)) {
            return;
        }
        let j = &mut *self.jpeg;
        // SAFETY: a struct made by `new`, between two pictures; the components are as many as said once the defaults are set.
        unsafe {
            (j.in_color_space, j.input_components) = (J_COLOR_SPACE::JCS_EXT_RGBA, 4);
            jpeg_c_set_int_param(j, J_INT_PARAM::JINT_COMPRESS_PROFILE, JINT_COMPRESS_PROFILE_VALUE::JCP_FASTEST as _);
            jpeg_set_defaults(j);
            jpeg_set_quality(j, quality as _, 0);
            let parts = std::slice::from_raw_parts_mut(j.comp_info, j.num_components as usize);
            for (i, c) in parts.iter_mut().enumerate() {
                let finer = if i == 0 && chroma == Chroma::Half { 2 } else { 1 };
                (c.h_samp_factor, c.v_samp_factor) = (finer, finer);
            }
        }
        self.set = Some((quality, chroma));
    }

    /// The area of `w` x `h` pixels at (x, y) of a picture `width` pixels wide, as a JPEG by itself,
    /// with a restart marker after each `squares`.
    fn encode(&mut self, rgba: &[u8], width: usize, (x, y): (usize, usize), (w, h): (usize, usize), squares: usize) -> Vec<u8> {
        assert!(x + w <= width && (y + h) * width * 4 <= rgba.len() && w > 0 && h > 0);
        let j = &mut *self.jpeg;
        (j.image_width, j.image_height, j.restart_interval) = (w as _, h as _, squares as _);
        let (mut at, mut long) = (self.out.as_mut_ptr(), self.out.len() as std::ffi::c_ulong);
        let own = at;
        // SAFETY: the rows are in `rgba`, as asserted. What is written goes to `out`, or if that is too small to
        // memory libjpeg takes from malloc, which is given back here; `at` and `long` are there until the end of it.
        unsafe {
            jpeg_mem_dest(j, &mut at, &mut long);
            jpeg_start_compress(j, 1);
            let rows: Vec<*const u8> = (y..y + h).map(|y| rgba[(y * width + x) * 4..].as_ptr()).collect();
            let mut done = 0;
            while done < h {
                let n = jpeg_write_scanlines(j, rows[done..].as_ptr(), (h - done) as _) as usize;
                if n == 0 {
                    break;
                }
                done += n;
            }
            jpeg_finish_compress(j);
            let jpeg = std::slice::from_raw_parts(at, long as usize).to_vec();
            if at != own {
                libc::free(at.cast());
                // Large enough the next time.
                self.out.resize(jpeg.len() * 3 / 2, 0);
            }
            jpeg
        }
    }
}

impl Drop for Coder {
    fn drop(&mut self) {
        // SAFETY: a struct made by `new`, also one that failed in the middle of a picture.
        unsafe {
            jpeg_abort_compress(&mut self.jpeg);
            jpeg_destroy_compress(&mut self.jpeg);
        }
    }
}

/// What a JPEG begins with until its pixels do, and its parts. None if it is none.
fn cut(jpeg: &[u8]) -> Option<(&[u8], Vec<&[u8]>)> {
    let mut at = 2;
    loop {
        let (marker, long) = (jpeg.get(at..at + 2)?, jpeg.get(at + 2..at + 4)?);
        at += 2 + u16::from_be_bytes([long[0], long[1]]) as usize;
        if marker == [0xFF, 0xDA] {
            break;
        }
    }
    let (head, rest) = (jpeg.get(..at)?, jpeg.get(at..)?.strip_suffix(&[0xFF, 0xD9])?);
    let (mut parts, mut from) = (Vec::new(), 0);
    for i in memchr::memchr_iter(0xFF, rest) {
        // Any other 0xFF is followed by 0.
        if matches!(rest.get(i + 1), Some(0xD0..=0xD7)) {
            parts.push(&rest[from..i]);
            from = i + 2;
        }
    }
    parts.push(&rest[from..]);
    Some((head, parts))
}

/// The picture encoded last, with its colour at one resolution.
#[derive(Default)]
struct Kept {
    grid: Option<Grid>,
    rgba: Vec<u8>,
    /// What may have changed since.
    spans: Spans,
    head: Vec<u8>,
    parts: Vec<Vec<u8>>,
    /// Which of the qualities it has, and which the next one is to begin with.
    quality: usize,
    next: usize,
}

/// Encodes pictures, and keeps the last one.
pub struct Parts {
    coder: Coder,
    /// That with colour at full resolution, and the one at half.
    kept: [Kept; 2],
    /// How many parts were encoded so far.
    #[cfg(test)]
    coded: usize,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            coder: Coder::new(),
            kept: Default::default(),
            #[cfg(test)]
            coded: 0,
        }
    }
}

impl Parts {
    /// Hears of every picture, encoded or not, what of it may not be as in the one before; None for all.
    pub fn note(&mut self, changed: Option<&Spans>) {
        for kept in &mut self.kept {
            let Some(grid) = kept.grid else { continue };
            match changed.filter(|c| c.height() == grid.height) {
                Some(changed) => kept.spans.join(changed),
                None => kept.spans = Spans::all(grid.width, grid.height),
            }
        }
    }

    /// The picture as a JPEG of at most `most` bytes if that can be, as `output::jpeg_near` has it. None if it cannot be encoded.
    pub fn jpeg(&mut self, rgba: &[u8], width: u32, height: u32, chroma: Chroma, most: usize) -> Option<Vec<u8>> {
        let made = catch_unwind(AssertUnwindSafe(|| self.make(rgba, width as usize, height as usize, chroma, most)));
        made.unwrap_or_else(|_| {
            *self = Self::default();
            None
        })
    }

    fn make(&mut self, rgba: &[u8], width: usize, height: usize, chroma: Chroma, most: usize) -> Option<Vec<u8>> {
        if width == 0 || height == 0 || rgba.len() != width * height * 4 {
            return None;
        }
        let grid = Grid::of(width, height, chroma);
        let kept = &mut self.kept[(chroma == Chroma::Half) as usize];
        if kept.grid != Some(grid) {
            *kept = Kept { grid: Some(grid), rgba: rgba.to_vec(), spans: Spans::none(height), parts: vec![Vec::new(); grid.len()], ..Default::default() };
            kept.quality = usize::MAX;
        }
        let mut changed = vec![false; grid.len()];
        grid.compare(&kept.rgba, rgba, &std::mem::replace(&mut kept.spans, Spans::none(height)), &mut changed);
        for quality in kept.next..QUALITIES.len() {
            if quality != kept.quality {
                changed.fill(true);
            }
            self.coder.set_up(QUALITIES[quality], chroma);
            let size = grid.squares * grid.side;
            for ((left, right), (top, bottom)) in grid.areas(&changed) {
                let (x, y) = (left * size, top * grid.side);
                let (w, h) = ((right * size).min(width) - x, (bottom * grid.side).min(height) - y);
                let jpeg = self.coder.encode(rgba, width, (x, y), (w, h), grid.squares);
                for y in y..y + h {
                    let row = (y * width + x) * 4..(y * width + x + w) * 4;
                    kept.rgba[row.clone()].copy_from_slice(&rgba[row]);
                }
                let (head, parts) = cut(&jpeg).filter(|(_, parts)| parts.len() == (right - left) * (bottom - top))?;
                if parts.len() == grid.len() {
                    // That of a smaller area says how small that is.
                    kept.head = head.to_vec();
                }
                #[cfg(test)]
                {
                    self.coded += parts.len();
                }
                let places = (top..bottom).flat_map(|y| (left..right).map(move |x| y * grid.across + x));
                for (place, part) in places.zip(parts) {
                    kept.parts[place].clear();
                    kept.parts[place].extend_from_slice(part);
                }
            }
            kept.quality = quality;
            changed.fill(false);
            let long = kept.head.len() + kept.parts.iter().map(|p| p.len() + 2).sum::<usize>();
            kept.next = if long < most / 10 * 6 { quality.saturating_sub(1) } else { quality };
            if (long <= most || quality + 1 == QUALITIES.len()) && long < MAX_JPEG {
                let mut jpeg = Vec::with_capacity(long);
                jpeg.extend_from_slice(&kept.head);
                for (i, part) in kept.parts.iter().enumerate() {
                    if i > 0 {
                        jpeg.extend_from_slice(&[0xFF, 0xD0 + ((i - 1) % 8) as u8]);
                    }
                    jpeg.extend_from_slice(part);
                }
                jpeg.extend_from_slice(&[0xFF, 0xD9]);
                return Some(jpeg);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output;

    fn decoded(jpeg: &[u8]) -> (usize, usize, Vec<u8>) {
        let mut d = mozjpeg::Decompress::new_mem(jpeg).unwrap().rgba().unwrap();
        let pixels: Vec<u8> = d.read_scanlines().unwrap();
        let size = (d.width(), d.height());
        // Anything wrong with the data would have been warned of.
        d.finish().unwrap();
        (size.0, size.1, pixels)
    }

    /// A picture with soft and hard edges, and squares on it that go elsewhere with `t`.
    fn picture(w: usize, h: usize, t: usize) -> Vec<u8> {
        let mut p: Vec<u8> = (0..w * h).flat_map(|i| { let (x, y) = (i % w, i / w); [(x / 3) as u8, (y * 2) as u8, ((x ^ y) & 64) as u8 * 2, 255] }).collect();
        for n in 0..3 {
            let (left, top) = ((n * 331 + t * 17) % (w - 20), (n * 57 + t * 5) % (h - 20));
            for y in top..top + 20 {
                p[(y * w + left) * 4..(y * w + left + 20) * 4].copy_from_slice(&[250, 30 * n as u8, 60, 255].repeat(20));
            }
        }
        p
    }

    #[test]
    fn a_picture_of_parts_is_the_same_as_one_encoded_at_once() {
        // Also where the width or the height is no number of whole parts or squares.
        for (w, h) in [(1920, 400), (1920, 440), (1920, 462), (640, 172), (300, 90), (320, 240)] {
            for chroma in [Chroma::Half, Chroma::Full] {
                let mut parts = Parts::default();
                for t in [0, 1, 1, 2, 40] {
                    let p = picture(w, h, t);
                    parts.note(None);
                    let one = parts.jpeg(&p, w as u32, h as u32, chroma, MAX_JPEG).unwrap();
                    let whole = output::jpeg(&p, w as u32, h as u32, chroma, MAX_JPEG).unwrap();
                    assert!(decoded(&one) == decoded(&whole), "{w} x {h}, {chroma:?}, {t}");
                    // The markers cost hardly anything.
                    assert!(one.len() < whole.len() + whole.len() / 20 + 4 * Grid::of(w, h, chroma).len(), "{} and {}", one.len(), whole.len());
                }
            }
        }
    }

    #[test]
    fn only_what_changed_is_encoded_again() {
        let (w, h) = (1920, 400);
        let mut parts = Parts::default();
        let mut coded = |t, chroma| {
            let before = parts.coded;
            parts.note(None);
            parts.jpeg(&picture(w, h, t), w as u32, h as u32, chroma, MAX_JPEG).unwrap();
            parts.coded - before
        };
        assert_eq!((coded(0, Chroma::Half), coded(0, Chroma::Half)), (375, 0));
        // Three squares of 20 pixels gone and come again, each on four parts at most.
        assert!((3..=24).contains(&coded(1, Chroma::Half)));
        // That with colour in full is kept by itself.
        assert_eq!((coded(1, Chroma::Full), coded(1, Chroma::Full), coded(1, Chroma::Half)), (750, 0, 0));
    }

    #[test]
    fn what_changed_is_remembered_until_it_is_encoded() {
        let (w, h) = (640, 96);
        let mut parts = Parts::default();
        let mut p = picture(w, h, 0);
        let whole = |p: &[u8], chroma| decoded(&output::jpeg(p, w as u32, h as u32, chroma, MAX_JPEG).unwrap());
        for chroma in [Chroma::Half, Chroma::Full] {
            parts.jpeg(&p, w as u32, h as u32, chroma, MAX_JPEG).unwrap();
        }
        // One picture changes in a row at the top and is encoded with half the colour, the next one further down.
        for (x, y) in [(100, 3), (500, 50)] {
            p[(y * w + x) * 4..][..400].fill(255);
            let mut changed = Spans::none(h);
            changed.add(x..x + 100, y..y + 1);
            parts.note(Some(&changed));
            assert!(decoded(&parts.jpeg(&p, w as u32, h as u32, Chroma::Half, MAX_JPEG).unwrap()) == whole(&p, Chroma::Half));
        }
        // That in full colour has both to catch up with.
        assert!(decoded(&parts.jpeg(&p, w as u32, h as u32, Chroma::Full, MAX_JPEG).unwrap()) == whole(&p, Chroma::Full));
    }

    #[test]
    fn one_too_large_is_made_smaller_as_a_whole() {
        // Noise, which is large at any quality.
        let mut n = 7u32;
        let noise: Vec<u8> = (0..320 * 64 * 4).map(|_| { n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (n >> 24) as u8 }).collect();
        let mut p = Parts::default();
        let mut of = |most| (p.jpeg(&noise, 320, 64, Chroma::Half, most).unwrap(), p.coded);
        let (large, first) = of(MAX_JPEG);
        let most = large.len() * 3 / 4;
        let (small, then) = of(most);
        assert!(small.len() <= most && then > first);
        // The next one at that quality at once; the least good one is taken even if it is too large still.
        assert!(of(most) == (small.clone(), then));
        assert!(of(10).0.len() < small.len());
        // Nothing to encode, and pixels of another size than said.
        assert!(p.jpeg(&[], 0, 0, Chroma::Half, MAX_JPEG).is_none() && p.jpeg(&noise, 320, 65, Chroma::Half, MAX_JPEG).is_none());
    }

    #[test]
    fn what_changed_is_few_areas() {
        let grid = Grid::of(1920, 400, Chroma::Half);
        assert_eq!((grid.across, grid.down, grid.squares, Grid::of(300, 90, Chroma::Half).across), (15, 25, 8, 1));
        let mut changed = vec![false; grid.len()];
        for (x, y) in [(2, 1), (3, 1), (2, 2), (3, 2), (3, 3), (9, 2), (14, 24)] {
            changed[y * 15 + x] = true;
        }
        assert_eq!(grid.areas(&changed), [((2, 4), (1, 3)), ((9, 10), (2, 3)), ((3, 4), (3, 4)), ((14, 15), (24, 25))]);
        assert_eq!(grid.areas(&vec![true; 375]), [((0, 15), (0, 25))]);
    }
}
