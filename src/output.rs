//! Turns a drawn picture into what the panel takes: oriented, padded and JPEG-encoded.

use crate::panel::MAX_JPEG;
use crate::spans::Spans;
use std::borrow::Cow;
use tiny_skia::Pixmap;

/// Turns the picture the way the panel is mounted and pads it to `height` rows
/// (centred, black) as the settings ask. A `standing` picture, drawn taller than
/// wide, is turned a quarter counter-clockwise so that its top lies along the
/// panel's left edge; `rotate_180` then turns the whole upside down. Returns
/// RGBA bytes with the width and height; the picture itself when nothing changes.
pub fn orient(p: &Pixmap, standing: bool, rotate_180: bool, height: u32) -> (Cow<'_, [u8]>, u32, u32) {
    let (pw, ph) = (p.width() as usize, p.height() as usize);
    let (w, h) = if standing { (ph, pw) } else { (pw, ph) };
    if !standing && !rotate_180 && height as usize <= h {
        return (Cow::Borrowed(p.data()), w as u32, h as u32);
    }
    let out_h = (height as usize).max(h);
    if !standing && out_h == h {
        // The last pixel first.
        let mut out = vec![0u8; w * h * 4];
        out.chunks_exact_mut(4).zip(p.data().rchunks_exact(4)).for_each(|(o, i)| o.copy_from_slice(i));
        return (Cow::Owned(out), w as u32, h as u32);
    }
    let mut out = vec![0u8; w * out_h * 4];
    for px in out.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let top = (out_h - h) / 2;
    let row = w * 4;
    let src = p.data();
    for y in 0..h {
        let dst = &mut out[(top + y) * row..(top + y + 1) * row];
        if standing {
            // The panel's row y is the picture's column pw - 1 - y, read from the top down.
            let column = pw - 1 - y;
            for (x, px) in dst.chunks_exact_mut(4).enumerate() {
                let i = (x * pw + column) * 4;
                px.copy_from_slice(&src[i..i + 4]);
            }
        } else {
            dst.copy_from_slice(&src[y * row..(y + 1) * row]);
        }
    }
    if rotate_180 {
        // Reversing the bytes reverses the pixel order and each pixel's channels;
        // the second pass puts the channels back.
        out.reverse();
        for px in out.chunks_exact_mut(4) {
            px.reverse();
        }
    }
    (Cow::Owned(out), w as u32, out_h as u32)
}

/// Darkens pixels to `percent` of their brightness. The panel has no control
/// of its own backlight (its maker's app does the same), so every colour value
/// is scaled: 50 looks about half as bright. Black stays as black as the panel
/// shows it.
pub fn dim(rgba: &mut [u8], percent: u32) {
    if percent >= 100 {
        return;
    }
    // Divided by 4 and by 25, as no number here is large. In a form that many are done at once.
    let percent = percent as u16;
    rgba.iter_mut().for_each(|c| *c = (((*c as u16 * percent + 50) >> 2) as u32 * 5243 >> 17) as u8);
    rgba.chunks_exact_mut(4).for_each(|px| px[3] = 255);
}

/// How a picture is turned into what a panel takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    /// As `orient` has it.
    pub standing: bool,
    pub rotate_180: bool,
    pub height: u32,
    /// As `turn` has it.
    pub degrees: u32,
    /// Its brightness in percent.
    pub brightness: u32,
}

/// The picture last turned into what the panel takes, for the next one to change only what is another.
#[derive(Default)]
pub struct Turned {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Which picture it is of, by where its pixels are in memory, and how large, and how it was turned.
    of: Option<(usize, (u32, u32), Way)>,
}

impl Turned {
    /// Takes the picture `p`, of which only what is `changed` may have since the last time, or all if None.
    /// Returns what may have changed of it as the panel takes it; None for all.
    pub fn take(&mut self, p: &Pixmap, way: Way, changed: Option<Spans>) -> Option<Spans> {
        let (w, h) = (p.width(), p.height());
        let of = Some((p.data().as_ptr() as usize, (w, h), way));
        let same = std::mem::replace(&mut self.of, of) == of;
        if way.standing || way.height > h || way.degrees == 90 || way.degrees == 270 {
            let (rgba, w, h) = orient(p, way.standing, way.rotate_180, way.height);
            let (rgba, w, h) = turn(rgba, w, h, way.degrees);
            (self.rgba, self.width, self.height) = (rgba.into_owned(), w, h);
            dim(&mut self.rgba, way.brightness);
            return None;
        }
        // A row is one here too.
        let changed = changed.filter(|c| same && c.height() == h as usize);
        (self.width, self.height) = (w, h);
        self.rgba.resize(p.data().len(), 0);
        let (w, h) = (w as usize, h as usize);
        let all = if changed.is_none() { Some(Spans::all(w, h)) } else { None };
        for (y, span) in changed.as_ref().or(all.as_ref())?.rows() {
            let from = &p.data()[(y * w + span.start) * 4..(y * w + span.end) * 4];
            // Upside down, the last pixel is the first.
            let at = if way.rotate_180 { (h - 1 - y) * w + w - span.end } else { y * w + span.start };
            let to = &mut self.rgba[at * 4..][..from.len()];
            if way.rotate_180 {
                to.chunks_exact_mut(4).zip(from.rchunks_exact(4)).for_each(|(o, i)| o.copy_from_slice(i));
            } else {
                to.copy_from_slice(from);
            }
            dim(to, way.brightness);
        }
        changed.map(|c| if way.rotate_180 { c.upside_down(w) } else { c })
    }
}

/// Turns a picture clockwise by a quarter (90) or three (270), for panels whose
/// rows run the other way; other angles leave it as it is. Returns RGBA bytes
/// with the width and height.
pub fn turn(rgba: Cow<'_, [u8]>, w: u32, h: u32, degrees: u32) -> (Cow<'_, [u8]>, u32, u32) {
    if degrees != 90 && degrees != 270 {
        return (rgba, w, h);
    }
    let (wide, high) = (w as usize, h as usize);
    let mut out = vec![0u8; rgba.len()];
    for (i, px) in out.chunks_exact_mut(4).enumerate() {
        // The turned picture's row and column, and where that pixel was.
        let (y, x) = (i / high, i % high);
        let from = if degrees == 90 { (high - 1 - x) * wide + y } else { x * wide + wide - 1 - y };
        px.copy_from_slice(&rgba[from * 4..from * 4 + 4]);
    }
    (Cow::Owned(out), h, w)
}

/// The picture as raw pixels of 16 bits.
pub fn rgb565(rgba: &[u8], big_endian: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() / 2);
    for px in rgba.chunks_exact(4) {
        let v = (px[0] as u16 >> 3) << 11 | (px[1] as u16 >> 2) << 5 | px[2] as u16 >> 3;
        out.extend_from_slice(&if big_endian { v.to_be_bytes() } else { v.to_le_bytes() });
    }
    out
}

/// How finely a JPEG keeps colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chroma {
    /// 4:4:4, full resolution: small coloured text stays sharp. The panel
    /// decodes about 13 such pictures a second.
    Full,
    /// 4:2:0, half resolution each way: coloured edges soften a little, and
    /// the panel decodes about 26 a second.
    Half,
}

impl Chroma {
    /// As FLEETSTRIP_TIMING writes it.
    pub fn name(self) -> &'static str {
        match self {
            Chroma::Full => "4:4:4",
            Chroma::Half => "4:2:0",
        }
    }
}

/// Encodes the picture, keeping colour as `chroma` says. Quality steps down
/// only if the picture would have more than `most` bytes, the last step being
/// good enough unless it exceeds what the panel accepts.
pub fn jpeg(rgba: &[u8], width: u32, height: u32, chroma: Chroma, most: usize) -> Option<Vec<u8>> {
    jpeg_near(rgba, width, height, chroma, most, &mut 0)
}

/// The qualities tried, the best first.
pub(crate) const QUALITIES: [u8; 5] = [95, 90, 85, 75, 60];

/// The same for one of many pictures alike that follow each other fast: only the
/// first is tried at every quality. `from` is where to begin, for the next one.
pub fn jpeg_near(rgba: &[u8], width: u32, height: u32, chroma: Chroma, most: usize, from: &mut usize) -> Option<Vec<u8>> {
    let mut last = None;
    for (i, &q) in QUALITIES.iter().enumerate().skip(*from) {
        let out = encode_moz(rgba, width, height, q, chroma)?;
        // With much room to spare, a better one may do next time.
        *from = if out.len() < most / 10 * 6 { i.saturating_sub(1) } else { i };
        let enough = out.len() <= most;
        last = Some(out).filter(|o| o.len() < MAX_JPEG);
        if enough && last.is_some() {
            break;
        }
    }
    last
}

/// libjpeg-turbo (through mozjpeg, set to its fastest baseline profile): SIMD on
/// ARM and x86, and the C sources build without extra tools.
fn encode_moz(rgba: &[u8], width: u32, height: u32, quality: u8, chroma: Chroma) -> Option<Vec<u8>> {
    use mozjpeg::{ColorSpace, Compress};
    std::panic::catch_unwind(|| {
        let mut c = Compress::new(ColorSpace::JCS_EXT_RGBA);
        c.set_fastest_defaults();
        c.set_size(width as usize, height as usize);
        c.set_quality(quality as f32);
        let side = if chroma == Chroma::Half { 2 } else { 1 };
        c.set_chroma_sampling_pixel_sizes((side, side), (side, side));
        let mut c = c.start_compress(Vec::with_capacity(512 * 1024)).ok()?;
        c.write_scanlines(rgba).ok()?;
        c.finish().ok()
    })
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_alike_are_tried_at_one_quality_only() {
        // Noise, which is large at any quality.
        let mut n = 7u32;
        let rgba: Vec<u8> = (0..128 * 64 * 4).map(|_| { n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (n >> 24) as u8 }).collect();
        let sizes: Vec<usize> = QUALITIES.iter().map(|&q| encode_moz(&rgba, 128, 64, q, Chroma::Half).unwrap().len()).collect();
        let most = (sizes[2] + sizes[3]) / 2;
        let mut from = 0;
        assert_eq!(jpeg_near(&rgba, 128, 64, Chroma::Half, most, &mut from).unwrap().len(), sizes[3]);
        assert_eq!(from, 3);
        // The next one like it at once; one that is much smaller gets better again.
        assert_eq!(jpeg_near(&rgba, 128, 64, Chroma::Half, most, &mut from).unwrap().len(), sizes[3]);
        let grey = vec![128; rgba.len()];
        jpeg_near(&grey, 128, 64, Chroma::Half, most, &mut from).unwrap();
        assert_eq!(from, 2);
        // The least good one is taken even if it is too large still.
        assert_eq!(jpeg_near(&rgba, 128, 64, Chroma::Half, 10, &mut from).unwrap().len(), sizes[4]);
    }

    #[test]
    fn rotation_and_padding() {
        let mut p = Pixmap::new(2, 1).unwrap();
        p.data_mut().copy_from_slice(&[1, 1, 1, 255, 2, 2, 2, 255]);
        let (v, w, h) = orient(&p, false, true, 3);
        assert_eq!((w, h), (2, 3));
        // As high as it is, nothing is added.
        assert_eq!(orient(&p, false, true, 1).0[..], [2, 2, 2, 255, 1, 1, 1, 255]);
        // Row 1 holds the picture, reversed; rows 0 and 2 are black.
        assert_eq!(&v[8..16], &[2, 2, 2, 255, 1, 1, 1, 255]);
        assert_eq!(&v[0..4], &[0, 0, 0, 255]);
    }

    /// A picture 2 wide and 3 high, each pixel's red its number, row by row.
    fn standing_picture() -> Pixmap {
        let mut p = Pixmap::new(2, 3).unwrap();
        for (n, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[n as u8, 0, 0, 255]);
        }
        p
    }

    fn reds(v: &[u8]) -> Vec<u8> {
        v.chunks_exact(4).map(|px| px[0]).collect()
    }

    #[test]
    fn a_standing_picture_lies_with_its_top_on_the_left() {
        let p = standing_picture();
        // 0 1      1 3 5
        // 2 3  ->  0 2 4
        // 4 5
        let (v, w, h) = orient(&p, true, false, 2);
        assert_eq!((w, h), (3, 2));
        assert_eq!(reds(&v), [1, 3, 5, 0, 2, 4]);
        // Upside down, its top is on the right; padded, it keeps to the middle rows.
        let (v, w, h) = orient(&p, true, true, 4);
        assert_eq!((w, h), (3, 4));
        assert_eq!(reds(&v), [0, 0, 0, 4, 2, 0, 5, 3, 1, 0, 0, 0]);
    }

    #[test]
    fn a_picture_turns_clockwise() {
        // 0 1 2      3 0      2 5
        // 3 4 5  ->  4 1  or  1 4
        //            5 2      0 3
        let p: Vec<u8> = (0..6).flat_map(|n| [n, 0, 0, 255]).collect();
        let turned = |degrees| {
            let (v, w, h) = turn(Cow::Borrowed(&p), 3, 2, degrees);
            (reds(&v), w, h)
        };
        assert_eq!(turned(90), (vec![3, 0, 4, 1, 5, 2], 2, 3));
        assert_eq!(turned(270), (vec![2, 5, 1, 4, 0, 3], 2, 3));
        assert_eq!(turned(0), (vec![0, 1, 2, 3, 4, 5], 3, 2));
    }

    #[test]
    fn raw_pixels_keep_five_six_and_five_bits() {
        let px = [0xFF, 0, 0, 255, 0, 0xFF, 0, 255, 0, 0, 0xFF, 255];
        assert_eq!(rgb565(&px, true), [0xF8, 0x00, 0x07, 0xE0, 0x00, 0x1F]);
        assert_eq!(rgb565(&px, false), [0x00, 0xF8, 0xE0, 0x07, 0x1F, 0x00]);
    }

    #[test]
    fn dimming_scales_colours() {
        let mut px = [200, 100, 1, 255, 255, 0, 50, 255];
        dim(&mut px, 50);
        assert_eq!(px, [100, 50, 1, 255, 128, 0, 25, 255]);
        let all: Vec<u8> = (0..=255).flat_map(|c| [c, c, c, 255]).collect();
        for percent in 0..=100 {
            let mut out = all.clone();
            dim(&mut out, percent);
            let right = |c: usize| ((c as u32 * percent + 50) / 100) as u8;
            assert!(out.chunks_exact(4).enumerate().all(|(c, px)| px == [right(c), right(c), right(c), 255]), "{percent}");
        }
    }

    #[test]
    fn only_what_changed_is_turned_again() {
        let picture = |n: usize| (0..8 * 6).flat_map(|i| [(i * 5 + n) as u8, (i / 8) as u8, 9, 255]).collect::<Vec<u8>>();
        let whole = |p: &Pixmap, way: Way| {
            let (rgba, w, h) = orient(p, way.standing, way.rotate_180, way.height);
            let (rgba, w, h) = turn(rgba, w, h, way.degrees);
            let mut rgba = rgba.into_owned();
            dim(&mut rgba, way.brightness);
            (rgba, w, h)
        };
        let plain = Way { standing: false, rotate_180: false, height: 6, degrees: 0, brightness: 100 };
        let ways = [
            plain,
            Way { rotate_180: true, brightness: 90, ..plain },
            Way { brightness: 40, height: 4, degrees: 180, ..plain },
            Way { height: 8, rotate_180: true, ..plain },
            Way { standing: true, brightness: 70, ..plain },
            Way { degrees: 90, ..plain },
        ];
        for (i, way) in ways.into_iter().enumerate() {
            let mut p = Pixmap::new(8, 6).unwrap();
            p.data_mut().copy_from_slice(&picture(0));
            let mut t = Turned::default();
            // The first time it is all, whatever is said.
            assert_eq!(t.take(&p, way, Some(Spans::none(6))), None);
            assert!((t.rgba.clone(), t.width, t.height) == whole(&p, way));
            // Three pixels of the second row.
            p.data_mut()[40..52].copy_from_slice(&picture(3)[40..52]);
            let of = |across: std::ops::Range<usize>, row: usize| { let mut s = Spans::none(6); s.add(across, row..row + 1); Some(s) };
            let changed = t.take(&p, way, of(2..5, 1));
            assert!((t.rgba.clone(), t.width, t.height) == whole(&p, way), "{way:?}");
            // Upside down, the second row is the last but one.
            let wanted = [of(2..5, 1), of(3..6, 4), of(2..5, 1)];
            assert_eq!(changed, wanted.into_iter().nth(i).flatten(), "{way:?}");
            // Turned another way, or another picture, it is all again.
            assert!(t.take(&p, Way { brightness: 55, ..way }, Some(Spans::none(6))).is_none() && t.take(&p.clone(), way, Some(Spans::none(6))).is_none());
            assert!(t.rgba == whole(&p, way).0);
        }
    }

    /// The sampling factors of each component in a baseline JPEG's frame header.
    fn sampling(j: &[u8]) -> Vec<u8> {
        let at = j.windows(2).position(|w| w == [0xFF, 0xC0]).expect("baseline frame header");
        let components = j[at + 9] as usize;
        (0..components).map(|i| j[at + 11 + 3 * i]).collect()
    }

    #[test]
    fn encodes_a_baseline_jpeg_with_the_colour_asked_for() {
        let rgba = vec![40u8; 1920 * 400 * 4];
        let full = jpeg(&rgba, 1920, 400, Chroma::Full, MAX_JPEG).unwrap();
        assert_eq!(&full[0..2], &[0xFF, 0xD8]);
        assert!(full.len() < MAX_JPEG);
        assert_eq!(sampling(&full), [0x11, 0x11, 0x11]);
        // Half: the brightness sampled twice as finely as the colour, each way.
        let half = jpeg(&rgba, 1920, 400, Chroma::Half, MAX_JPEG).unwrap();
        assert_eq!(sampling(&half), [0x22, 0x11, 0x11]);
        // A picture full of detail is made smaller where time is short, but is there however little there is.
        let noise: Vec<u8> = (0..320 * 240 * 4u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let of = |most| jpeg(&noise, 320, 240, Chroma::Half, most).unwrap().len();
        let (whole, less) = (of(MAX_JPEG), of(60_000));
        assert!(less <= 60_000 && less < whole, "{less} of {whole}");
        assert!(of(10) < less && of(10) > 10);
    }
}
