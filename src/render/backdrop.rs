//! A season's scene behind the cards, which are frosted glass on it.
//!
//! The cards and what is on them are drawn apart, on nothing, and then laid on
//! the scene. While only the scene moves, the pictures between the seconds need
//! not draw them again (`Canvas::move_scene`).

use super::{CORNER, Canvas, Part, Rect, lay, over, passing, rounded};
use crate::seasons::{Season, scatter, scene};
use crate::theme::Mode;
use tiny_skia::{FillRule, FilterQuality, Mask, Pixmap, Transform};

/// How opaque a card is on a scene: enough for the smallest text on it to be read.
pub(super) const GLASS: f32 = 0.75;
/// Side in units of the blocks the scene is averaged over to blur it under a card.
const FROST: f32 = 14.0;

pub(super) struct Backdrop {
    season: Season,
    mode: Mode,
    /// Seconds the scene has gone on, and those it had as it was drawn, while the
    /// picture is that with the cards on it and nothing else.
    at: f64,
    drawn: Option<f64>,
    /// The part of the scene that stands still, and a small blurred copy of it, a pixel to
    /// a block, with what stirs on it: blurred, that needs not stir.
    sharp: Pixmap,
    frost: Pixmap,
    /// The first with the second under each of `cards`, and the layout these are of.
    ground: Pixmap,
    ground_key: String,
    /// How much of what stirs shows at each pixel: none under a card. Empty if nothing does.
    open: Vec<u8>,
    /// Where the cards of the current layout are.
    pub cards: Vec<Rect>,
    /// The scene as last drawn, with what is blurred under the cards, and without these.
    air: Option<Pixmap>,
    /// The cards and what is on them as last drawn, on nothing.
    pub front: Option<Pixmap>,
    /// Those of the desktop left, its ground and what is open of it, while another comes; and whether that one is drawn.
    going: Option<(Pixmap, Pixmap, Vec<u8>)>,
    coming: bool,
}

impl Backdrop {
    /// Keeps what is on show, to take it away as the next desktop comes.
    pub fn hold(&mut self) {
        self.going = self.front.clone().map(|front| (front, self.ground.clone(), self.open.clone()));
        self.coming = false;
    }

    pub fn drop_held(&mut self) {
        (self.going, self.coming) = (None, false);
    }

    pub fn sliding(&self) -> bool {
        self.going.is_some() && self.coming
    }
}

impl Canvas {
    /// Has the scene of `season` behind the cards, `at` seconds on, or the plain
    /// background. To be called once the theme is set, before a layout is drawn.
    pub fn set_scene(&mut self, season: Option<Season>, at: f64) {
        let mode = self.theme.mode;
        if self.backdrop.as_ref().map(|b| (b.season, b.mode)) != season.map(|s| (s, mode)) {
            // The cards kept are of the other kind.
            self.end_layout();
            self.drop_held();
            self.backdrop = season.and_then(|s| self.backdrop_of(s, mode)).map(Box::new);
        }
        if let Some(b) = &mut self.backdrop {
            b.at = at;
        }
    }

    fn backdrop_of(&self, season: Season, mode: Mode) -> Option<Backdrop> {
        let mut sharp = Pixmap::new(self.pixmap.width(), self.pixmap.height())?;
        scene::still(season, mode, &mut sharp, (self.width, self.height), self.scale);
        let mut ground = sharp.clone();
        scene::stirring(season, mode, &mut ground, (self.width, self.height), self.scale, 0.0, None);
        let frost = averaged(&ground, self.frost_block())?;
        let (ground_key, open, cards) = (String::new(), Vec::new(), Vec::new());
        Some(Backdrop { season, mode, at: 0.0, sharp, frost, ground, ground_key, open, cards, air: None, front: None, going: None, coming: false, drawn: None })
    }

    /// `FROST` in pixels.
    fn frost_block(&self) -> usize {
        (FROST * self.scale).round().max(1.0) as usize
    }

    /// Lays what was drawn since `begin` on the scene, if there is one.
    pub fn lay_on_scene(&mut self) {
        let Some(mut b) = self.backdrop.take() else { return };
        // What was drawn becomes the front, and what was the front is drawn over.
        let spare = b.front.take().or_else(|| Pixmap::new(self.pixmap.width(), self.pixmap.height()));
        let Some(spare) = spare else {
            self.backdrop = Some(b);
            return;
        };
        b.front = Some(std::mem::replace(&mut self.pixmap, spare));
        if b.ground_key != self.base_key {
            self.lay_ground(&mut b);
        }
        self.backdrop = Some(b);
        self.move_scene_on();
    }

    /// The scene as it is now under the cards as last drawn. False, and nothing
    /// done, if there is no scene or nothing was drawn on it yet. It is not drawn
    /// again if it has not gone on since.
    pub fn move_scene(&mut self) -> bool {
        let ready = self.backdrop.as_ref().is_some_and(|b| b.front.is_some());
        if ready && self.backdrop.as_ref().is_some_and(|b| b.drawn != Some(b.at)) {
            self.move_scene_on();
        }
        ready
    }

    fn move_scene_on(&mut self) {
        let Some(b) = &mut self.backdrop else { return };
        b.drawn = Some(b.at);
        self.changed = None;
        let air = b.air.get_or_insert_with(|| b.ground.clone());
        air.data_mut().copy_from_slice(b.ground.data());
        scene::moving(b.season, b.mode, air, (self.width, self.height), self.scale, b.at, Some(&b.open));
        self.pixmap.data_mut().copy_from_slice(air.data());
        if let Some(front) = &b.front {
            lay(&mut self.pixmap, front, (0, 1.0));
        }
    }

    /// Takes `front` to be the cards and what is on them, of which only that in `part` changed.
    pub(super) fn lay_part(&mut self, front: Pixmap, part: &Part) {
        let Some(b) = &mut self.backdrop else { return };
        if let Some(air) = &b.air {
            part.each(&mut self.pixmap, air, |to, from| to.copy_from_slice(from));
            part.each(&mut self.pixmap, &front, |to, from| to.chunks_exact_mut(4).zip(from.chunks_exact(4)).for_each(|(b, a)| over(b, [a[0], a[1], a[2], a[3]])));
        }
        b.front = Some(front);
    }

    /// Something is drawn over the picture that the next one is not to have.
    pub fn spoil(&mut self) {
        self.changed = None;
        if let Some(b) = &mut self.backdrop {
            b.drawn = None;
        }
    }

    /// Draws over everything what scattered at the point `from` of the picture `t` seconds ago,
    /// if there is a scene. It is gone with the next picture, which a scene is under all of.
    pub fn scatter(&mut self, from: (f32, f32), seed: u32, t: f32) {
        self.spoil();
        if let Some(b) = &self.backdrop {
            scatter::scatter(b.season, b.mode, &mut self.pixmap, self.scale, from, seed, t);
        }
    }

    /// Blurs the still part of the scene under the cards of the layout just drawn.
    fn lay_ground(&mut self, b: &mut Backdrop) {
        b.ground.data_mut().copy_from_slice(b.sharp.data());
        b.ground_key.clone_from(&self.base_key);
        std::mem::swap(&mut self.pixmap, &mut b.ground);
        let units = self.frost_block() as f32 / self.scale;
        for r in &b.cards {
            self.pattern(*r, CORNER, &b.frost, Transform::from_scale(units, units), FilterQuality::Bilinear, 1.0);
        }
        std::mem::swap(&mut self.pixmap, &mut b.ground);
        if scene::stirs(b.season) {
            let Some(mut covered) = Mask::new(self.pixmap.width(), self.pixmap.height()) else { return };
            for path in b.cards.iter().filter_map(|r| rounded(*r, CORNER)) {
                covered.fill_path(&path, FillRule::Winding, true, self.transform());
            }
            b.open = covered.data().iter().map(|c| 255 - c).collect();
        }
    }

    /// `slide_held` on a scene, which stays where it is as the cards of one
    /// desktop go and those of the other come, each with what is blurred under them.
    pub(super) fn slide_on_scene(&mut self, k: f32, way: i32) {
        let Some(b) = &mut self.backdrop else { return };
        b.drawn = None;
        if k >= 1.0 {
            b.drop_held();
            self.move_scene();
            return;
        }
        let (Some((front, ground, open)), Some(next)) = (&b.going, &b.front) else { return };
        b.coming = true;
        let (going, coming) = passing(k, way, self.pixmap.width());
        self.pixmap.data_mut().copy_from_slice(b.sharp.data());
        lay(&mut self.pixmap, ground, (0, going.1));
        lay(&mut self.pixmap, &b.ground, (0, coming.1));
        // As open as the cards of both leave it, each as far as it is there.
        let left = |open: u8, there: f32| 1.0 - (255 - open) as f32 / 255.0 * there;
        let open: Vec<u8> = open.iter().zip(&b.open).map(|(&a, &z)| (255.0 * left(a, going.1) * left(z, coming.1)) as u8).collect();
        scene::moving(b.season, b.mode, &mut self.pixmap, (self.width, self.height), self.scale, b.at, Some(&open));
        lay(&mut self.pixmap, front, going);
        lay(&mut self.pixmap, next, coming);
    }
}

/// A small copy of `image`, a pixel to each block of `side` pixels: the
/// average of the block and those round it. Drawn large again, it is blurred.
fn averaged(image: &Pixmap, side: usize) -> Option<Pixmap> {
    let (iw, ih) = (image.width() as usize, image.height() as usize);
    let (w, h) = (iw.div_ceil(side), ih.div_ceil(side));
    // Red, green, blue, alpha, and how many.
    let mut blocks = vec![[0u32; 5]; w * h];
    for (y, row) in image.data().chunks_exact(iw * 4).enumerate() {
        let line = &mut blocks[(y / side) * w..(y / side + 1) * w];
        for (x, p) in row.chunks_exact(4).enumerate() {
            let b = &mut line[x / side];
            for c in 0..4 {
                b[c] += p[c] as u32;
            }
            b[4] += 1;
        }
    }
    let mut out = Pixmap::new(w as u32, h as u32)?;
    for (i, px) in out.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w, i / w);
        let mut sum = [0u32; 5];
        for line in y.saturating_sub(1)..(y + 2).min(h) {
            for b in &blocks[line * w + x.saturating_sub(1)..line * w + (x + 2).min(w)] {
                for c in 0..5 {
                    sum[c] += b[c];
                }
            }
        }
        for c in 0..4 {
            px[c] = (sum[c] / sum[4].max(1)) as u8;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Rgba, Theme};

    const CARD: Rect = Rect::new(20.0, 20.0, 100.0, 60.0);
    /// On the card.
    const TEXT: Rect = Rect::new(60.0, 40.0, 20.0, 20.0);

    fn canvas(season: Option<Season>, at: f64) -> Canvas {
        let mut c = Canvas::new(240, 100).unwrap();
        c.set_theme(Theme::on(Mode::Dark, season.is_some()));
        c.set_scene(season, at);
        c
    }

    fn draw(c: &mut Canvas, layout: &str, text: u32) {
        c.begin(layout);
        c.plain_card(CARD);
        c.fill_rect(TEXT, Rgba::hex(text));
        c.lay_on_scene();
    }

    fn at(c: &Canvas, x: u32, y: u32) -> (u8, u8, u8, u8) {
        let p = c.pixmap.pixel(x, y).unwrap();
        (p.red(), p.green(), p.blue(), p.alpha())
    }

    #[test]
    fn cards_are_glass_on_the_scene_and_what_is_on_them_is_not() {
        for season in Season::ALL {
            let mut c = canvas(Some(season), 3.0);
            // The second time, the card kept is used.
            for _ in 0..2 {
                draw(&mut c, "one", 0xFF0000);
                assert!(c.pixmap.pixels().iter().all(|p| p.alpha() == 255), "{season:?}");
                assert_eq!(at(&c, 70, 50), (255, 0, 0, 255));
            }
            // As much of the scene shows through as the glass lets, and all of it beside the card.
            let card = Theme::on(Mode::Dark, true).card_bottom;
            let (r, _, b, _) = at(&c, 30, 70);
            assert!(r as f32 >= card.r * 255.0 * GLASS - 2.0 && b as f32 <= card.b * 255.0 * GLASS + 255.0 * (1.0 - GLASS) + 2.0);
        }
    }

    #[test]
    fn the_scene_moves_under_cards_not_drawn_again() {
        let mut c = canvas(Some(Season::Winter), 0.0);
        assert!(!c.move_scene(), "nothing is drawn yet");
        draw(&mut c, "one", 0xFF0000);
        let before = c.pixmap.clone();
        c.set_scene(Some(Season::Winter), 2.0);
        assert!(c.move_scene());
        assert!(c.pixmap.data() != before.data() && at(&c, 70, 50) == (255, 0, 0, 255));
        // The same as with the cards drawn again.
        let moved = c.pixmap.clone();
        draw(&mut c, "one", 0xFF0000);
        assert!(c.pixmap.data() == moved.data());
        // The calibration picture leaves nothing to lay on a scene.
        c.end_layout();
        assert!(!c.move_scene());
    }

    #[test]
    fn one_card_is_drawn_again_by_itself() {
        let cards = [CARD, Rect::new(134.0, 20.0, 90.0, 60.0)];
        let on = |c: &mut Canvas, i: usize, text: u32| {
            c.plain_card(cards[i]);
            c.fill_rect(Rect::new(cards[i].x + 12.0, 40.0, 30.0, 20.0), Rgba::hex(text).alpha(0.8));
        };
        let both = |c: &mut Canvas, one: u32, two: u32| {
            c.begin("two");
            on(c, 0, one);
            on(c, 1, two);
            c.lay_on_scene();
        };
        for season in Season::ALL.into_iter().map(Some).chain([None]) {
            let mut c = canvas(season, 1.0);
            assert!(!c.redraw(cards[1], |_| panic!()), "nothing is drawn yet");
            both(&mut c, 0xFF0000, 0x00FF00);
            let before = c.pixmap.clone();
            // The same picture as with both drawn, also once the scene has gone on, and no trace of what was there.
            for (at, text) in [(1.0, 0x0000FF), (2.5, 0xFFFFFF), (2.5, 0x00FF00)] {
                c.set_scene(season, at);
                assert!(c.move_scene() == season.is_some() && c.redraw(cards[1], |c| on(c, 1, text)));
                let mut whole = canvas(season, at);
                both(&mut whole, 0xFF0000, text);
                assert!(c.pixmap.data() == whole.pixmap.data(), "{season:?} at {at}");
            }
            assert!(season.is_none() == (c.pixmap.data() == before.data()));
            // Nor is it forgotten as the scene goes on.
            c.set_scene(season, 4.0);
            c.move_scene();
            let mut whole = canvas(season, 4.0);
            both(&mut whole, 0xFF0000, 0x00FF00);
            assert!(c.pixmap.data() == whole.pixmap.data(), "{season:?}");
        }
    }

    #[test]
    fn a_scene_that_has_not_gone_on_is_not_drawn_again() {
        let mut c = canvas(Some(Season::Winter), 1.0);
        draw(&mut c, "one", 0xFF0000);
        let before = c.pixmap.clone();
        // A mark nobody took off shows whether it was.
        let mark = |c: &mut Canvas| c.pixmap.data_mut()[..4].copy_from_slice(&[1, 2, 3, 255]);
        let marked = |c: &Canvas| at(c, 0, 0) == (1, 2, 3, 255);
        mark(&mut c);
        c.set_scene(Some(Season::Winter), 1.0);
        assert!(c.move_scene() && marked(&c));
        c.set_scene(Some(Season::Winter), 1.1);
        assert!(c.move_scene() && !marked(&c));
        // It is after something was laid over it, as a desktop's name is, or petals that scatter.
        c.set_scene(Some(Season::Winter), 1.0);
        for over in [Canvas::spoil, |c: &mut Canvas| c.scatter((70.0, 50.0), 1, 0.3)] {
            mark(&mut c);
            over(&mut c);
            assert!(c.move_scene() && c.pixmap.data() == before.data());
        }
    }

    #[test]
    fn what_scatters_is_over_the_cards_and_leaves_no_trace() {
        for season in Season::ALL {
            let mut c = canvas(Some(season), 0.0);
            draw(&mut c, "one", 0xFF0000);
            let before = c.pixmap.clone();
            c.scatter((70.0, 50.0), 1, 0.3);
            let on = |r: Rect, c: &Canvas| {
                let all = (0..240 * 100).filter(|i| r.contains((i % 240) as f32, (i / 240) as f32));
                all.filter(|&i| c.pixmap.pixels()[i as usize] != before.pixels()[i as usize]).count()
            };
            assert!(on(TEXT, &c) > 0 && on(CARD, &c) > 100, "{season:?}");
            assert!(c.move_scene() && c.pixmap.data() == before.data(), "{season:?}");
        }
        // Without a season there is nothing to scatter.
        let mut c = canvas(None, 0.0);
        draw(&mut c, "one", 0xFF0000);
        let before = c.pixmap.clone();
        c.scatter((70.0, 50.0), 1, 0.3);
        assert!(c.pixmap.data() == before.data());
    }

    /// As a page of machines comes in: a card drawn on a layer is as much glass as any.
    #[test]
    fn a_card_on_a_layer_looks_the_same() {
        let picture = |layer: bool| {
            let mut c = canvas(Some(Season::Spring), 1.0);
            c.begin("one");
            let card = |c: &mut Canvas| c.plain_card(CARD);
            if layer { c.layer(CARD, 0.0, card) } else { card(&mut c) }
            c.lay_on_scene();
            c.pixmap
        };
        let (on_layer, plain) = (picture(true), picture(false));
        let off = on_layer.data().iter().zip(plain.data()).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(off.unwrap() <= 1, "{off:?}");
    }

    #[test]
    fn without_a_season_it_is_the_plain_background() {
        let mut plain = canvas(None, 0.0);
        draw(&mut plain, "one", 0xFF0000);
        let mut c = canvas(Some(Season::Spring), 0.0);
        draw(&mut c, "one", 0xFF0000);
        assert!(c.pixmap.data() != plain.pixmap.data());
        c.set_theme(Theme::get(Mode::Dark));
        c.set_scene(None, 0.0);
        draw(&mut c, "one", 0xFF0000);
        assert!(c.pixmap.data() == plain.pixmap.data() && !c.move_scene());
    }

    /// Contrast as WCAG has it: 4.5 is good for small text, 3 the least for large.
    #[test]
    fn the_faintest_text_can_be_read_on_every_scene() {
        let light = |r: f32, g: f32, b: f32| {
            let l = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
            0.2126 * l(r) + 0.7152 * l(g) + 0.0722 * l(b)
        };
        for season in Season::ALL {
            for mode in [Mode::Dark, Mode::Light] {
                let mut c = Canvas::scaled(1920, 400, 0.25).unwrap();
                c.set_theme(Theme::on(mode, true));
                c.set_scene(Some(season), 10.0);
                c.begin("one");
                c.plain_card(Rect::new(16.0, 16.0, 1888.0, 368.0));
                c.lay_on_scene();
                let ink = c.theme().ink3;
                let ink = light(ink.r, ink.g, ink.b);
                let on = |x: u32, y: u32| {
                    let p = c.pixmap.pixel(x, y).unwrap();
                    let under = light(p.red() as f32 / 255.0, p.green() as f32 / 255.0, p.blue() as f32 / 255.0);
                    (ink.max(under) + 0.05) / (ink.min(under) + 0.05)
                };
                let mut all: Vec<f32> = (8..92).flat_map(|y| (8..472).map(move |x| (x, y))).map(|(x, y)| on(x, y)).collect();
                all.sort_by(f32::total_cmp);
                let (worst, middle) = (all[all.len() / 100], all[all.len() / 2]);
                assert!(worst > 3.0 && middle > 4.5, "{season:?} {mode:?}: {worst:.1}, mostly {middle:.1}");
            }
        }
    }

    #[test]
    fn a_desktop_begins_to_go_and_ends_its_coming_without_a_jump() {
        let off = |a: &Pixmap, b: &Pixmap| a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        for season in Season::ALL {
            // Large enough for the branches.
            let mut c = Canvas::scaled(1920, 400, 0.25).unwrap();
            c.set_theme(Theme::on(Mode::Dark, true));
            c.set_scene(Some(season), 5.0);
            let card = |c: &mut Canvas, layout: &str, x: f32| {
                c.begin(layout);
                c.plain_card(Rect::new(x, 16.0, 700.0, 368.0));
                c.lay_on_scene();
                c.pixmap.clone()
            };
            let one = card(&mut c, "one", 100.0);
            c.hold();
            let two = card(&mut c, "two", 1000.0);
            c.slide_held(0.0, 1);
            assert!(off(&c.pixmap, &one) <= 2, "{season:?}: {}", off(&c.pixmap, &one));
            c.slide_held(0.5, 1);
            assert!(off(&c.pixmap, &one) > 20 && off(&c.pixmap, &two) > 20);
            c.slide_held(1.0, 1);
            assert!(off(&c.pixmap, &two) == 0, "{season:?}");
        }
    }

    #[test]
    fn desktops_pass_over_a_scene_that_stays() {
        let mut c = canvas(Some(Season::Autumn), 0.0);
        draw(&mut c, "one", 0xFF0000);
        c.hold();
        assert!(!c.sliding());
        draw(&mut c, "two", 0x0000FF);
        c.slide_held(0.1, 1);
        assert!(c.sliding());
        // Moved 6 pixels to the left, and still nearly there.
        assert!(at(&c, 57, 50).0 > 180, "{:?}", at(&c, 57, 50));
        c.slide_held(0.95, 1);
        assert!(at(&c, 70, 50).2 > 200, "{:?}", at(&c, 70, 50));
        c.slide_held(1.0, 1);
        assert!(!c.sliding() && at(&c, 70, 50) == (0, 0, 255, 255));
    }
}
