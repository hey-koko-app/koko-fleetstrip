//! Windows on their way, as one dragged by its title bar: where they came from, which is where the
//! stage has them until they stay, and how far they are from there. What stands on one goes along.

use super::{LEDGE, Window};
use crate::plugins::Moved;
use crate::render::Rect;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// A window that was let go stays once it was seen in one place for so long; one that is held still, later.
const STAYS: Duration = Duration::from_millis(150);
const HELD: Duration = Duration::from_millis(600);
/// One that moves for so long without the mouse is nothing to stand on.
const RESTLESS: Duration = Duration::from_secs(3);
/// Dragged faster than this, in points a second, it throws off what stands on it.
const FLING: f32 = 3200.0;
/// The time the speed of the pointer is taken over.
const TRAIL: Duration = Duration::from_millis(80);

struct Way {
    /// Where it was, where it was last seen, and when it was last seen to go on; and since when it is on its way.
    from: Rect,
    now: Rect,
    changed: Instant,
    since: Instant,
    /// Where the pointer was while the window was still where it was, if that drags it; and how far
    /// the window is off from where the pointer would have it, as the system may not let it go there.
    grip: Option<((f32, f32), (f32, f32))>,
    /// Nothing stands on it any more.
    flung: bool,
}

impl Way {
    fn is_as_large(&self) -> bool {
        (self.now.w - self.from.w).abs() < 1.0 && (self.now.h - self.from.h).abs() < 1.0
    }

    /// How far it is from where it was. Where it is now is only known from a while ago: the
    /// pointer that drags it says it better.
    fn by(&self, pointer: (f32, f32), top: f32) -> (f32, f32) {
        match self.grip.filter(|_| self.is_as_large()) {
            // The system lets no window go above the menu bar.
            Some((grip, off)) => (pointer.0 - grip.0 + off.0, (pointer.1 - grip.1 + off.1).max(top.min(self.from.y) - self.from.y)),
            None => (self.now.x - self.from.x, self.now.y - self.from.y),
        }
    }
}

#[derive(Default)]
pub(super) struct Ways {
    all: HashMap<u32, Way>,
    /// Where the mouse's button went down, while it is.
    press: Option<(f32, f32)>,
    trail: VecDeque<((f32, f32), Instant)>,
}

impl Ways {
    pub fn any(&self) -> bool {
        self.all.values().any(|w| !w.flung)
    }

    /// Whether no window is on its way, nor was thrown about.
    pub fn none(&self) -> bool {
        self.all.is_empty()
    }

    /// Whether windows are to be looked at often: as one may be dragged, or is on its way.
    pub fn watched(&self) -> Option<Duration> {
        let often = if !self.all.is_empty() { 12 } else if self.press.is_some() { 30 } else { return None };
        Some(Duration::from_millis(often))
    }

    /// The mouse's button went down at a point, or up again.
    pub fn press(&mut self, at: Option<(f32, f32)>, pointer: (f32, f32), top: f32, now: Instant) {
        self.press = at;
        if at.is_none() {
            for w in self.all.values_mut().filter(|w| w.grip.is_some()) {
                let by = w.by(pointer, top);
                (w.now.x, w.now.y, w.grip, w.changed) = (w.from.x + by.0, w.from.y + by.1, None, now);
            }
        }
    }

    /// Where the pointer is now.
    pub fn point(&mut self, pointer: (f32, f32), now: Instant) {
        while self.trail.front().is_some_and(|(_, t)| now > *t + TRAIL) {
            self.trail.pop_front();
        }
        self.trail.push_back((pointer, now));
    }

    /// How fast the pointer goes.
    fn speed(&self) -> f32 {
        match (self.trail.front(), self.trail.back()) {
            (Some((a, from)), Some((b, to))) if *to > *from + TRAIL / 4 => (a.0 - b.0).hypot(a.1 - b.1) / (*to - *from).as_secs_f32(),
            _ => 0.0,
        }
    }

    /// The windows as they are seen now, with the pointer where it was then, after they were at `before` on the stage.
    /// Returns them as the stage is to have them: where they were, if they are on their way.
    pub fn see(&mut self, before: &[Window], mut windows: Vec<Window>, pointer: (f32, f32), now: Instant) -> Vec<Window> {
        self.all.retain(|id, _| windows.iter().any(|w| w.id == *id));
        // What the pointer went on since may not be seen yet.
        let slack = 12.0 + 0.04 * self.speed();
        for w in &mut windows {
            let Some(from) = before.iter().find(|o| o.id == w.id).map(|o| o.rect) else { continue };
            if from == w.rect && !self.all.contains_key(&w.id) {
                continue;
            }
            let way = self.all.entry(w.id).or_insert(Way { from, now: from, changed: now, since: now, grip: None, flung: false });
            if way.now != w.rect {
                let first = way.now == way.from;
                (way.now, way.changed) = (w.rect, now);
                if let (Some(press), true) = (self.press, way.is_as_large()) {
                    let seen = (w.rect.x - from.x, w.rect.y - from.y);
                    let off = |grip: (f32, f32)| (seen.0 - (pointer.0 - grip.0), seen.1 - (pointer.1 - grip.1));
                    if first && way.grip.is_none() {
                        // Held since the button went down, or the pointer does something else, such as to tell a menu where it goes.
                        let (x, y) = off(press);
                        way.grip = (x.abs().min(y.abs()) < 60.0 + 2.0 * slack).then_some((press, (0.0, 0.0)));
                    }
                    if let Some((grip, apart)) = &mut way.grip {
                        let (x, y) = off(*grip);
                        *apart = (if x.abs() > slack { x } else { 0.0 }, if y.abs() > slack { y } else { 0.0 });
                    }
                }
            }
            if self.press.is_none() && now > way.since + RESTLESS {
                way.flung = true;
            }
            w.rect = from;
        }
        windows
    }

    /// Those that throw off what stands on them, from now on.
    pub fn fling(&mut self) -> bool {
        let fast = self.speed() > FLING;
        let all = self.all.values_mut().filter(|w| fast && w.grip.is_some() && !w.flung);
        all.map(|w| w.flung = true).count() > 0
    }

    /// Nothing is to stand on these.
    pub fn flung(&self) -> impl Iterator<Item = u32> {
        self.all.iter().filter(|(_, w)| w.flung).map(|(id, _)| *id)
    }

    /// Whether all of them stay where they are by now.
    pub fn stay(&self, now: Instant) -> bool {
        let long = if self.press.is_some() { HELD } else { STAYS };
        !self.all.is_empty() && self.all.values().all(|w| now >= w.changed + long)
    }

    /// Has `windows` be where they are now, as they stay there.
    pub fn end(&mut self, windows: &mut [Window]) {
        for w in windows {
            if let Some(way) = self.all.remove(&w.id) {
                w.rect = way.now;
            }
        }
        self.all.clear();
    }

    /// Where on the stage what stands there goes along, and how far that is from where it was: the first
    /// place that something is in counts. `seen` says whether that is as last seen, not as the pointer has it.
    pub fn moved(&self, windows: &[Window], pointer: (f32, f32), free: Rect, seen: bool) -> Vec<Moved> {
        /// Near a window's sides and below it is what holds on to it there.
        const SIDE: f32 = 50.0;
        const BELOW: f32 = 110.0;
        let local = |r: &Rect| Rect::new(r.x - free.x, r.y - free.y, r.w, r.h);
        let edges = |r: &Rect| [Rect::new(r.x - 4.0, r.y - 2.0, r.w + 8.0, 6.0), Rect::new(r.x - 4.0, r.max_y() - 6.0, r.w + 8.0, 7.0)];
        let (mut own, mut rest, mut wide) = (Vec::new(), Vec::new(), Vec::new());
        for w in windows {
            let r = local(&w.rect);
            let Some(way) = self.all.get(&w.id).filter(|w| !w.flung) else {
                // No more than where one stands on it: there is more near it that is on others.
                let on = |y: f32| Rect::new(r.x - 4.0, y - 1.5, r.w + 8.0, 3.0);
                rest.extend([on(r.y + 1.0), on(r.max_y() - LEDGE + 1.0)].map(|place| Moved { place, by: (0.0, 0.0), beside: false, card: None }));
                continue;
            };
            let by = if seen { (way.now.x - way.from.x, way.now.y - way.from.y) } else { way.by(pointer, free.y) };
            let [top, bottom] = edges(&r);
            let beside = |place, by| Moved { place, by, beside: true, card: None };
            if way.is_as_large() {
                own.extend([top, bottom].map(|place| Moved { place, by, beside: false, card: None }));
                wide.push(Moved { card: Some(r), ..beside(Rect::new(r.x - SIDE, r.y, r.w + 2.0 * SIDE, r.h + BELOW), by) });
            } else {
                // Made larger or smaller, each edge goes its own way, and not along itself.
                let (low, right) = (way.now.max_y() - way.from.max_y(), way.now.max_x() - way.from.max_x());
                own.extend([(top, by.1), (bottom, low)].map(|(place, y)| Moved { place, by: (0.0, y), beside: false, card: None }));
                wide.push(beside(Rect::new(r.x - SIDE, r.y, SIDE, r.h), (by.0, 0.0)));
                wide.push(beside(Rect::new(r.max_x(), r.y, SIDE, r.h), (right, 0.0)));
                wide.push(beside(Rect::new(r.x, r.max_y(), r.w, BELOW), (0.0, low)));
            }
        }
        // What is on the floor stays, whatever is above it.
        let floor = Moved { place: Rect::new(-1000.0, free.h - 5.0, free.w + 2000.0, 1000.0), by: (0.0, 0.0), beside: false, card: None };
        own.into_iter().chain([floor]).chain(rest).chain(wide).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FREE: Rect = Rect::new(40.0, 30.0, 1500.0, 900.0);

    fn window(id: u32, x: f32, y: f32) -> Window {
        Window { id, pid: 1, rect: Rect::new(x, y, 600.0, 300.0), widget: false }
    }

    /// How far what stands at a point of the stage goes along.
    fn by(all: &[Moved], x: f32, y: f32) -> (f32, f32) {
        all.iter().find(|m| m.place.contains(x, y)).map_or((0.0, 0.0), |m| m.by)
    }

    /// The same for what holds on to something there.
    fn by_holding(all: &[Moved], x: f32, y: f32) -> (f32, f32) {
        all.iter().find(|m| m.beside && m.place.contains(x, y)).map_or((0.0, 0.0), |m| m.by)
    }

    /// What holds on to its side goes along even where the edge of a window behind it is as high.
    #[test]
    fn what_holds_on_to_a_window_does_not_stand_on_another() {
        let t0 = Instant::now();
        let (settled, mut ways) = (vec![window(1, 340.0, 230.0), window(2, 100.0, 379.0)], Ways::default());
        ways.press(Some((400.0, 240.0)), (400.0, 240.0), FREE.y, t0);
        ways.see(&settled, vec![window(1, 390.0, 250.0), window(2, 100.0, 379.0)], (450.0, 260.0), t0);
        let all = ways.moved(&settled, (450.0, 260.0), FREE, false);
        assert_eq!([by_holding(&all, 264.0, 350.0), by(&all, 264.0, 350.0), by_holding(&all, 264.0, 300.0)], [(50.0, 20.0), (0.0, 0.0), (50.0, 20.0)]);
        // Above the floor, below a window that is low, it hangs from that.
        assert_eq!([by_holding(&all, 500.0, 596.0), by_holding(&all, 1000.0, 300.0)], [(50.0, 20.0), (0.0, 0.0)]);
    }

    #[test]
    fn a_window_dragged_is_where_the_pointer_has_it() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let (settled, mut ways) = (vec![window(1, 340.0, 230.0), window(2, 300.0, 600.0)], Ways::default());
        assert!(ways.watched().is_none());
        ways.press(Some((400.0, 240.0)), (400.0, 240.0), FREE.y, at(0));
        ways.point((400.0, 240.0), at(0));
        assert!(ways.watched().is_some() && !ways.any());
        // Seen 30 points on, while the pointer is 40 on by now.
        ways.point((440.0, 250.0), at(40));
        let stage = ways.see(&settled, vec![window(1, 370.0, 237.0), window(2, 300.0, 600.0)], (440.0, 250.0), at(40));
        assert!(stage == settled && ways.any() && !ways.stay(at(100)));
        let moved = |ways: &Ways, pointer| ways.moved(&settled, pointer, FREE, false);
        // On its upper and its lower edge, holding on to its side and hanging from it; not on the other one, nor on the floor below.
        let all = moved(&ways, (450.0, 260.0));
        for (x, y) in [(400.0, 201.0), (400.0, 497.0), (280.0, 350.0), (500.0, 575.0 - 4.0 + 20.0)] {
            assert_eq!(by(&all, x, y), (50.0, 20.0), "({x}, {y})");
        }
        for (x, y) in [(400.0, 571.0), (400.0, 867.0), (600.0, 900.0), (1200.0, 300.0)] {
            assert_eq!(by(&all, x, y), (0.0, 0.0), "({x}, {y})");
        }
        // The menu bar stops it, whatever the pointer does; it is seen elsewhere than that has it.
        assert_eq!(by(&moved(&ways, (450.0, -500.0)), 400.0, 201.0), (50.0, -200.0));
        ways.see(&settled, vec![window(1, 540.0, 237.0), window(2, 300.0, 600.0)], (440.0, 250.0), at(60));
        assert_eq!(by(&moved(&ways, (450.0, 250.0)), 400.0, 201.0), (210.0, 10.0));
        // Let go, it is where it was then until it is seen; once it was for a while, it stays.
        ways.press(None, (460.0, 250.0), FREE.y, at(100));
        assert_eq!(by(&moved(&ways, (900.0, 900.0)), 400.0, 201.0), (220.0, 10.0));
        let mut stage = ways.see(&settled, vec![window(1, 561.0, 240.0), window(2, 300.0, 600.0)], (900.0, 900.0), at(110));
        assert!(!ways.stay(at(200)) && ways.stay(at(260)));
        assert_eq!(by(&ways.moved(&settled, (0.0, 0.0), FREE, true), 400.0, 201.0), (221.0, 10.0));
        ways.end(&mut stage);
        assert!(stage == [window(1, 561.0, 240.0), window(2, 300.0, 600.0)] && !ways.any() && ways.watched().is_none());
    }

    #[test]
    fn one_made_larger_takes_each_edge_along_by_itself() {
        let t0 = Instant::now();
        let (settled, mut ways) = (vec![window(1, 340.0, 230.0)], Ways::default());
        ways.press(Some((940.0, 530.0)), (940.0, 530.0), FREE.y, t0);
        let larger = Window { rect: Rect::new(340.0, 210.0, 650.0, 370.0), ..settled[0] };
        ways.see(&settled, vec![larger], (990.0, 580.0), t0);
        let all = ways.moved(&settled, (990.0, 580.0), FREE, false);
        // Up with the upper edge, down with the lower one, and to the right with the right one.
        assert_eq!([by(&all, 400.0, 201.0), by(&all, 400.0, 497.0), by(&all, 930.0, 350.0), by(&all, 280.0, 350.0), by_holding(&all, 500.0, 596.0)], [(0.0, -20.0), (0.0, 50.0), (50.0, 0.0), (0.0, 0.0), (0.0, 50.0)]);
    }

    #[test]
    fn dragged_too_fast_it_throws_everything_off() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let (settled, mut ways) = (vec![window(1, 340.0, 230.0)], Ways::default());
        ways.press(Some((400.0, 240.0)), (400.0, 240.0), FREE.y, at(0));
        ways.point((400.0, 240.0), at(0));
        ways.point((430.0, 240.0), at(30));
        ways.see(&settled, vec![window(1, 370.0, 230.0)], (430.0, 240.0), at(30));
        assert!(!ways.fling() && ways.flung().next().is_none());
        ways.point((700.0, 240.0), at(60));
        assert!(ways.fling() && !ways.fling() && ways.flung().eq([1]) && !ways.any());
        assert_eq!(by(&ways.moved(&settled, (700.0, 240.0), FREE, false), 400.0, 201.0), (0.0, 0.0));
        // One that goes on by itself for long is nothing to stand on either; one that is gone is forgotten.
        let mut ways = Ways::default();
        for i in 0..40 {
            ways.see(&settled, vec![window(1, 341.0 + i as f32, 230.0)], (0.0, 0.0), at(100 * i));
        }
        assert!(ways.flung().eq([1]));
        ways.see(&settled, Vec::new(), (0.0, 0.0), at(5000));
        assert!(ways.watched().is_none());
    }
}
