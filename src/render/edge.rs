//! The white edge round the pictures of some plugins, like that of a sticker: where
//! windows are dark it is dark too, as a white one would glare there.

use std::collections::VecDeque;
use tiny_skia::Pixmap;

/// What the edge is then, in place of white.
const DARK: [u8; 3] = [84, 84, 88];

/// What is at least as light as this may be of a white edge.
const WHITE: u32 = 235;

/// How light a pixel is where that is least, as if it were opaque.
fn least(pixel: &[u8]) -> u32 {
    let a = pixel[3] as u32;
    if a == 0 { 255 } else { (*pixel[..3].iter().min().unwrap_or(&0) as u32 * 255 / a).min(255) }
}

/// The pixels beside the one at `i` in a picture `w` pixels wide with `n` in all.
fn beside(i: usize, w: usize, n: usize) -> impl Iterator<Item = usize> {
    let x = i % w;
    [(x > 0).then(|| i - 1), (x + 1 < w).then_some(i + 1), i.checked_sub(w), (i + w < n).then_some(i + w)].into_iter().flatten()
}

/// Which pixels are of the white edge round a picture, or outside of it, and not what is
/// inside, as white as that may be. The dark line round that keeps them apart.
fn edge(picture: &Pixmap) -> Vec<bool> {
    let (w, n) = (picture.width() as usize, (picture.width() * picture.height()) as usize);
    let light = |i: usize| least(&picture.data()[4 * i..4 * i + 4]) >= WHITE;
    let mut of = vec![false; n];
    let mut next: VecDeque<usize> = (0..n).filter(|i| (i % w == 0 || i % w == w - 1 || *i < w || *i >= n - w) && light(*i)).collect();
    next.iter().for_each(|&i| of[i] = true);
    while let Some(i) = next.pop_front() {
        for j in beside(i, w, n).filter(|&j| light(j)) {
            if !std::mem::replace(&mut of[j], true) {
                next.push_back(j);
            }
        }
    }
    of
}

/// A picture with its white edge as it is where windows are dark.
pub(super) fn darkened(mut picture: Pixmap) -> Pixmap {
    let (w, n) = (picture.width() as usize, (picture.width() * picture.height()) as usize);
    let light: Vec<u32> = picture.data().chunks_exact(4).map(least).collect();
    let seen = |i: usize| picture.data()[4 * i + 3] > 0;
    // How much of each is of the edge: of those next to it, as much as they are lighter than the line there.
    let mut part: Vec<f32> = edge(&picture).into_iter().map(|of| if of { 1.0 } else { 0.0 }).collect();
    for _ in 0..2 {
        let before = part.clone();
        for i in (0..n).filter(|&i| before[i] == 0.0 && seen(i) && beside(i, w, n).any(|j| before[j] > 0.0)) {
            let line = beside(i, w, n).flat_map(|j| beside(j, w, n)).filter(|&j| seen(j)).map(|j| light[j]).min().unwrap_or(255).min(light[i]);
            if line < 150 {
                part[i] = (light[i] - line) as f32 / (255 - line) as f32;
            }
        }
    }
    for (pixel, part) in picture.data_mut().chunks_exact_mut(4).zip(part).filter(|(_, part)| *part > 0.0) {
        let a = pixel[3] as f32;
        pixel.iter_mut().zip(DARK).for_each(|(c, to)| *c = (*c as f32 - part * (255 - to) as f32 * a / 255.0).round().clamp(0.0, a) as u8);
    }
    picture
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, FillRule, Paint, PathBuilder, Transform};

    /// Discs one over the other, each of a radius and a shade: a white edge, a dark line, and what is inside that.
    fn discs(all: &[(f32, u8)]) -> Pixmap {
        let mut p = Pixmap::new(60, 60).unwrap();
        for (r, v) in all {
            let paint = Paint { shader: tiny_skia::Shader::SolidColor(Color::from_rgba8(*v, *v, *v, 255)), anti_alias: true, ..Default::default() };
            p.fill_path(&PathBuilder::from_circle(30.0, 30.0, *r).unwrap(), &paint, FillRule::Winding, Transform::identity(), None);
        }
        p
    }

    #[test]
    fn only_the_edge_gets_dark() {
        let light = discs(&[(28.0, 255), (22.0, 30), (19.0, 255)]);
        let dark = darkened(light.clone());
        let at = |p: &Pixmap, x| p.pixel(x, 30).map(|c| [c.red(), c.green(), c.blue(), c.alpha()]).unwrap();
        // The edge, the line, and the white inside that.
        assert_eq!([5, 9, 30].map(|x| at(&dark, x)), [[84, 84, 88, 255], [30, 30, 30, 255], [255; 4]]);
        assert!(light.pixels().iter().zip(dark.pixels()).all(|(a, b)| a.alpha() == b.alpha()));
        // Nothing white is left where the edge meets the line, nor at its outer side.
        let inside = |i: usize| ((i % 60) as f32 - 29.5).hypot((i / 60) as f32 - 29.5) < 21.0;
        let lightest = dark.pixels().iter().enumerate().filter(|(i, c)| !inside(*i) && c.alpha() > 0).map(|(_, c)| c.demultiply().red()).max();
        assert!(lightest.is_some_and(|l| l <= 90), "{lightest:?}");
    }

    #[test]
    fn a_picture_without_such_an_edge_stays_as_it_is() {
        let p = discs(&[(28.0, 120), (20.0, 255)]);
        // But for what comes of rounding where it is half seen.
        let off = darkened(p.clone()).data().iter().zip(p.data()).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(off.is_some_and(|o| o <= 2), "{off:?}");
    }
}
