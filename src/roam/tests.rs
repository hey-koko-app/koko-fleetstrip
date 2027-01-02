use super::*;

const AREA: Area = Area { free: Rect::new(40.0, 30.0, 1500.0, 900.0), screen: (1540.0, 1000.0), scale: 2.0, dark: false };

fn window(id: u32, x: f32, y: f32, w: f32, h: f32) -> Window {
    Window { id, pid: id as i32 * 10, rect: Rect::new(x, y, w, h), widget: false }
}

fn stage(windows: &[Window], moving: &[u32], told: &[(u32, &'static str)], busy: Option<Rect>) -> Option<Stage> {
    Scene { area: AREA, windows, moving: &moving.iter().copied().collect(), told, busy }.stage()
}

/// The cards, each as its widget and its place.
fn cards(s: &Stage) -> Vec<(&str, [f32; 4])> {
    s.cards.iter().map(|c| (c.widget.as_str(), [c.x, c.y, c.width, c.height])).collect()
}

#[test]
fn windows_are_cards_as_far_as_they_are_seen() {
    // One in front, one half behind it, and one of which only the two ends of its upper edge are seen.
    let all = [window(1, 340.0, 230.0, 600.0, 400.0), window(2, 740.0, 330.0, 500.0, 400.0), window(3, 140.0, 530.0, 1000.0, 400.0)];
    let s = stage(&all, &[], &[], None).unwrap();
    assert_eq!((s.width, s.height), (1500, 914));
    // Places are from the corner of the free part of the screen.
    let (second, third) = ([("window", [900.0, 300.0, 300.0, 4.0]), ("window", [700.0, 696.0, 500.0, 4.0])], ("window", [100.0, 500.0, 200.0, 4.0]));
    // The lower edge of each, too, but for the last one's, which is on the floor.
    assert_eq!(cards(&s), [("window", [300.0, 200.0, 600.0, 400.0]), ("window", [300.0, 596.0, 600.0, 4.0]), second[0], second[1], third]);
    // While it moves, a window is nothing to stand on, and still hides what is behind it.
    let s = stage(&all, &[1], &[], None).unwrap();
    assert_eq!(cards(&s), [second[0], second[1], third]);
    // That of the app in which a session replied is called after the widget, and always low: nothing stands in it.
    let s = stage(&all, &[], &[(1, "claude")], None).unwrap();
    assert_eq!(cards(&s)[..2], [("claude", [300.0, 200.0, 600.0, 4.0]), ("window", [300.0, 596.0, 600.0, 4.0])]);
    // With no room above it, it is called about from its lower edge; also where the upper one is not seen.
    for all in [vec![window(1, 340.0, 90.0, 600.0, 400.0)], vec![window(2, 240.0, 130.0, 900.0, 200.0), window(1, 340.0, 230.0, 600.0, 260.0)]] {
        let s = stage(&all, &[], &[(1, "claude")], None).unwrap();
        let named: Vec<_> = cards(&s).into_iter().filter(|c| c.0 == "claude").collect();
        assert_eq!(named, [("claude", [300.0, 456.0, 600.0, 4.0])]);
    }
}

#[test]
fn of_a_window_half_off_the_screen_its_edge_on_it_counts() {
    let s = stage(&[window(1, -300.0, 430.0, 600.0, 900.0), window(2, 1400.0, 430.0, 600.0, 200.0)], &[], &[], None).unwrap();
    assert_eq!(cards(&s), [("window", [0.0, 400.0, 260.0, 4.0]), ("window", [1360.0, 400.0, 140.0, 4.0]), ("window", [1360.0, 596.0, 140.0, 4.0])]);
    // One as large as what is free has no edge with room above it, and one that has the whole screen is alone there.
    assert!(stage(&[window(1, 40.0, 30.0, 1500.0, 900.0)], &[], &[], None).unwrap().cards.is_empty());
    assert!(stage(&[window(2, 300.0, 300.0, 300.0, 300.0), window(1, 0.0, 0.0, 1540.0, 1000.0)], &[], &[], None).is_none());
}

#[test]
fn of_a_window_half_behind_others_its_sides_count_as_far_as_they_are_seen() {
    // The second one's left side is behind the first but for its lower part; of its right side all is seen.
    let all = [window(1, 340.0, 230.0, 600.0, 400.0), window(2, 740.0, 330.0, 500.0, 500.0)];
    let sides = |s: Stage| s.sides.into_iter().map(|s| (s.widget, s.x, s.y, s.height, s.right)).collect::<Vec<_>>();
    let w = |name: &str| name.to_string();
    assert_eq!(sides(stage(&all, &[], &[(2, "claude")], None).unwrap()), [(w("claude"), 700.0, 600.0, 200.0, true), (w("claude"), 1200.0, 300.0, 500.0, false)]);
    // One of which all is seen is a card, which has sides; of one that goes off the screen only that on it counts.
    assert_eq!(sides(stage(&all[..1], &[], &[], None).unwrap()), []);
    assert_eq!(sides(stage(&[window(1, -300.0, 430.0, 600.0, 300.0)], &[], &[], None).unwrap()), [(w("window"), 260.0, 400.0, 300.0, false)]);
}

#[test]
fn widgets_on_the_desktop_are_behind_all_windows() {
    let widget = |id, x, y| Window { widget: true, ..window(id, x, y, 164.0, 164.0) };
    let s = stage(&[window(1, 340.0, 230.0, 600.0, 400.0), widget(2, 300.0, 300.0), widget(3, 1100.0, 300.0)], &[], &[], None).unwrap();
    // One hardly looks out from behind the window; the other is as good as any window.
    assert!(cards(&s).contains(&("window", [1060.0, 270.0, 164.0, 164.0])) && !s.cards.iter().any(|c| c.x == 260.0));
    // Nobody works on them.
    assert!(stage(&[widget(3, 1100.0, 300.0)], &[], &[], None).unwrap().marks.is_empty());
}

#[test]
fn what_is_worked_on_is_kept_clear() {
    let busy = Some(Rect::new(140.0, 130.0, 260.0, 170.0));
    let s = stage(&[window(1, 340.0, 230.0, 600.0, 700.0), window(2, 140.0, 530.0, 1300.0, 400.0)], &[], &[], busy).unwrap();
    assert_eq!((s.texts, s.marks), (vec![[100, 100, 260, 170]], vec![[300, 200, 600, 700]]));
    // Along its lower edge, if that is not on the floor, hardly any of it counts.
    let marks = |w: Window| stage(&[w], &[], &[], None).unwrap().marks;
    assert_eq!(marks(window(1, 340.0, 230.0, 600.0, 400.0)), [[300, 200, 600, 310], [300, 539, 600, 32]]);
    assert_eq!(marks(window(1, 340.0, 230.0, 600.0, 80.0)), [[300, 219, 600, 32]]);
    // Where there is hardly any floor beside it, the window in front is as good as any other.
    let s = stage(&[window(1, 140.0, 230.0, 1100.0, 700.0)], &[], &[], None).unwrap();
    assert!(s.texts.is_empty() && s.marks.is_empty());
}

#[test]
fn a_stretch_is_left_open_beside_what_is_over_it() {
    let left = |over: &[(f32, f32)]| left_open((0.0, 10.0), over.iter().copied());
    assert_eq!(left(&[]), [(0.0, 10.0)]);
    assert_eq!(left(&[(2.0, 3.0), (6.0, 20.0)]), [(0.0, 2.0), (3.0, 6.0)]);
    assert_eq!(left(&[(-5.0, 4.0), (3.0, 10.0)]), []);
    assert_eq!(left(&[(20.0, 30.0)]), [(0.0, 10.0)]);
}

fn figure(id: u64, x: f32, image: u32) -> Figure {
    Figure { id, at: (x, 0.0), image, solid: false }
}

fn picture(id: u32) -> Image {
    Image { id, rgba: Vec::new(), width: 0, height: 0, rect: Rect::new(0.0, 0.0, 0.0, 0.0) }
}

#[test]
fn of_changes_not_asked_for_the_last_ones_count_and_no_picture_is_lost() {
    let mut all = Changes::default();
    assert!(all.is_empty());
    all.add(Changes { images: vec![picture(1), picture(2)], figures: vec![figure(7, 1.0, 1), figure(8, 1.0, 2)], ..Default::default() });
    all.add(Changes { images: vec![picture(3)], dropped: vec![1], figures: vec![figure(7, 2.0, 3)], ..Default::default() });
    assert_eq!(all.figures, [figure(8, 1.0, 2), figure(7, 2.0, 3)]);
    // One is gone, and comes again.
    all.add(Changes { gone: vec![8, 7], dropped: vec![2, 3], ..Default::default() });
    all.add(Changes { images: vec![picture(4)], figures: vec![figure(7, 5.0, 4)], ..Default::default() });
    assert_eq!((&all.figures, &all.gone, &all.dropped), (&vec![figure(7, 5.0, 4)], &vec![8, 7], &vec![1, 2, 3]));
    assert_eq!(all.images.iter().map(|i| i.id).collect::<Vec<_>>(), [1, 2, 3, 4]);
}

/// With a plugin that is a shell script.
#[cfg(unix)]
mod running {
    use super::*;
    use crate::plugins::Step;

    /// A screen made up, as it is now.
    #[derive(Clone, Default)]
    struct Seen(Arc<Mutex<(Vec<Window>, (f32, f32), bool)>>);

    impl Eyes for Seen {
        fn windows(&self) -> Vec<Window> {
            self.0.lock().unwrap().0.clone()
        }
        fn pointer(&self) -> (f32, f32) {
            self.0.lock().unwrap().1
        }
        fn away(&self) -> bool {
            self.0.lock().unwrap().2
        }
        fn line(&self, pid: i32) -> Vec<i32> {
            vec![pid, pid / 10, 10]
        }
    }

    /// A plugin of a white square, 20 units wide and high, that it puts by the middle of its lower edge.
    fn square() -> crate::render::Sprite {
        let mut p = tiny_skia::Pixmap::new(40, 40).unwrap();
        p.fill(tiny_skia::Color::WHITE);
        crate::render::Sprite::from_png(&p.encode_png().unwrap(), 20.0, (10.0, 20.0)).unwrap()
    }

    /// The plugin writes down what it is told; what it says is said for it.
    #[test]
    fn a_figure_goes_where_its_plugin_says() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("fleetstrip-roam-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("fish")).unwrap();
        std::fs::write(dir.join("fish/plugin.json"), r#"{"id":"fish","name":"Fish","api":1,"program":"fish","screen":true,"hears":["replies","clicks","drags","rides"]}"#).unwrap();
        std::fs::write(dir.join("fish/fish"), "#!/bin/sh\ncat > heard\n").unwrap();
        std::fs::set_permissions(dir.join("fish/fish"), std::fs::Permissions::from_mode(0o755)).unwrap();

        std::fs::create_dir_all(dir.join("crab")).unwrap();
        std::fs::write(dir.join("crab/plugin.json"), r#"{"id":"crab","name":"Crab","api":1,"program":"fish"}"#).unwrap();
        std::fs::copy(dir.join("fish/fish"), dir.join("crab/fish")).unwrap();

        let (seen, events) = (Seen::default(), Arc::new(Mutex::new(Vec::new())));
        seen.0.lock().unwrap().0 = vec![window(1, 340.0, 230.0, 600.0, 400.0)];
        let say = events.clone();
        let host = Host::for_screen(Some(dir.clone()), |_, _| {});
        let (changes, asked) = (Arc::<Mutex<Changes>>::default(), Arc::<AtomicBool>::default());
        let ask = asked.clone();
        let mut w = Worker::new(host, Box::new(seen.clone()), Box::new(move |e| say.lock().unwrap().push(e)), changes.clone(), Box::new(move || ask.store(true, Ordering::Relaxed)));
        // What is said, and what is shown then.
        let said = || std::mem::take(&mut *events.lock().unwrap());
        let taken = || {
            let (told, new) = (said().iter().any(|e| matches!(e, Event::Changed)), std::mem::take(&mut *changes.lock().unwrap()));
            assert_eq!(told, !new.is_empty());
            new
        };
        // Does what is due, and looks where the windows are if that is asked for.
        let eyes = seen.clone();
        let turn = move |w: &mut Worker, now: Instant| {
            w.turn(now, true);
            if asked.swap(false, Ordering::Relaxed) {
                w.sees((!eyes.away()).then(|| (eyes.windows(), eyes.pointer())), now);
                w.turn(now, true);
            }
        };
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        // Nothing to do while nothing is turned on.
        assert!(w.wakes(t0).is_none());
        // One that is not made for the screen does not run there, whatever the settings say.
        w.hear(Told::On(vec!["crab".into(), "fish".into()], Lang::En), t0);
        turn(&mut w, t0);
        assert!(matches!(said()[..], [Event::Area]) && w.wakes(t0).is_some_and(|t| t <= at(2000)));
        // None starts before it is known how large the screen is.
        assert!(!w.host.any());
        w.hear(Told::Area(Some(AREA)), at(1));
        turn(&mut w, at(1));
        assert!(w.host.any() && w.scale.load(Ordering::Relaxed) == 2.0f32.to_bits());
        let run = 1;
        w.hear(Told::Heard(run, Heard::Picture("a".into(), square())), at(2));
        let show = |x: f32, y: f32| vec![serde_json::from_value(serde_json::json!({ "picture": "a", "x": x, "y": y })).unwrap()];
        let step = |at: u64, x: f32, y: f32| Step::new(at, show(x, y));
        w.hear(Told::Heard(run, Heard::Play(vec![step(0, 100.0, 200.0), step(1000, 110.0, 200.0), step(1040, 114.0, 200.0)], at(10))), at(10));
        turn(&mut w, at(20));
        let new = taken();
        let ([f], [p]) = (&new.figures[..], &new.images[..]) else { panic!("{new:?}") };
        // Two pixels a point, and a pixel more on each side; its foot is at its place on the screen.
        assert_eq!((f.at, f.solid, f.image, p.width, p.height, p.rect), ((140.0, 230.0), false, p.id, 42, 42, Rect::new(-10.5, -20.5, 21.0, 21.0)));
        // Nothing new, nothing said; then it moves on, with the same picture, also between two steps.
        turn(&mut w, at(40));
        assert!(taken().is_empty());
        for (ms, x) in [(1030, 152.0), (1060, 154.0)] {
            turn(&mut w, at(ms));
            let new = taken();
            assert!(new.images.is_empty() && matches!(&new.figures[..], [f] if f.at.0 == x), "{new:?}");
        }
        // With the pointer on it, clicks are for it.
        seen.0.lock().unwrap().1 = (154.0, 225.0);
        turn(&mut w, at(1100));
        assert!(matches!(&taken().figures[..], [f] if f.solid));
        w.hear(Told::Unread(2), at(1110));
        // A hand that is not quite still clicks all the same.
        for (what, x) in [(Mouse::Down, 154.0), (Mouse::Drag, 156.0), (Mouse::Up, 157.0)] {
            w.hear(Told::Mouse(run, what, (x, 225.0)), at(1110));
        }
        w.hear(Told::Heard(run, Heard::OpenReply), at(1120));
        w.hear(Told::Heard(run, Heard::OpenReply), at(1130));
        assert!(matches!(said()[..], [Event::OpenReply]));
        // Held, it goes with the mouse, no further than the screen, and with the pointer where it was on it.
        let mut held = Vec::new();
        for (what, x, y) in [(Mouse::Down, 150.0, 220.0), (Mouse::Drag, 250.0, 320.0), (Mouse::Drag, 5000.0, 5000.0), (Mouse::Drag, 350.0, 420.0)] {
            w.hear(Told::Mouse(run, what, (x, y)), at(1200));
            turn(&mut w, at(1200));
            if what == Mouse::Drag {
                held.extend(taken().figures.into_iter().map(|f| (f.at, f.solid)));
            }
        }
        assert_eq!(held, [((254.0, 330.0), true), ((1510.0, 930.0), true), ((354.0, 430.0), true)]);
        seen.0.lock().unwrap().1 = (350.0, 420.0);
        w.hear(Told::Mouse(run, Mouse::Up, (350.0, 420.0)), at(1300));
        turn(&mut w, at(1300));
        assert!(taken().is_empty());
        w.hear(Told::Heard(run, Heard::Play(vec![step(0, 314.0, 600.0)], at(1400))), at(1400));
        seen.0.lock().unwrap().1 = (350.0, 625.0);
        turn(&mut w, at(1400));
        assert!(matches!(&taken().figures[..], [f] if f.at == (354.0, 630.0) && f.solid));
        // Resting there is no work.
        turn(&mut w, at(5000));
        assert!(w.busy.is_none());
        // A session of the app whose window this is replied.
        w.hear(Told::Replied(vec![77], Vec::new()), at(5010));
        // It stands on that window, which is dragged 100 points to the right and is seen on its way.
        w.hear(Told::Heard(run, Heard::Play(vec![step(0, 500.0, 201.0)], at(5020))), at(5020));
        seen.0.lock().unwrap().1 = (600.0, 240.0);
        w.hear(Told::Button(Some((600.0, 240.0))), at(5300));
        turn(&mut w, at(5300));
        taken();
        seen.0.lock().unwrap().0 = vec![window(1, 400.0, 230.0, 600.0, 400.0)];
        seen.0.lock().unwrap().1 = (670.0, 240.0);
        turn(&mut w, at(5340));
        // It is where the pointer has the window by now, not where that was seen.
        let places = |c: Changes| c.figures.iter().map(|f| f.at).collect::<Vec<_>>();
        assert!(places(taken()).last() == Some(&(610.0, 231.0)) && w.moves(at(5340)));
        seen.0.lock().unwrap().0 = vec![window(1, 440.0, 230.0, 600.0, 400.0)];
        seen.0.lock().unwrap().1 = (700.0, 240.0);
        turn(&mut w, at(5360));
        assert_eq!(places(taken()).last(), Some(&(640.0, 231.0)));
        // Let go, it stays there, and the plugin hears how far it came.
        w.hear(Told::Button(None), at(5400));
        seen.0.lock().unwrap().1 = (900.0, 800.0);
        for ms in [5400, 5500, 5600] {
            turn(&mut w, at(ms));
        }
        assert!(places(taken()).is_empty() && !w.moves(at(5600)) && w.windows[0].rect.x == 440.0);
        // The pointer rests somewhere for a while.
        turn(&mut w, at(6000));
        turn(&mut w, at(7600));
        assert_eq!(w.busy, Some(Rect::new(770.0, 715.0, 260.0, 170.0)));
        // A window that is gone while it is dragged, such as one of a tab, leaves it where it was by then.
        w.hear(Told::Button(Some((600.0, 240.0))), at(7700));
        seen.0.lock().unwrap().0 = vec![window(1, 460.0, 230.0, 600.0, 400.0)];
        seen.0.lock().unwrap().1 = (620.0, 240.0);
        [7700, 7740].into_iter().for_each(|ms| turn(&mut w, at(ms)));
        seen.0.lock().unwrap().0 = Vec::new();
        [7780, 7820].into_iter().for_each(|ms| turn(&mut w, at(ms)));
        assert!(w.host.foot(run, at(7820)) == Some((620.0, 201.0)) && !w.moves(at(7820)));
        // Nobody is there.
        taken();
        seen.0.lock().unwrap().2 = true;
        turn(&mut w, at(8000));
        let new = taken();
        assert!(new.gone == [1] && new.figures.is_empty() && !new.dropped.is_empty());
        let wanted = [
            "hello", r#"{"type":"stage","width":1500,"height":914,"desktop":0,"cards":[{"widget":"window","x":300.0,"y":200.0,"width":600.0,"height":400.0},{"widget":"window","x":300.0,"y":596.0,"width":600.0,"height":4.0}],"texts":[],"marks":[[300,200,600,310],[300,539,600,32]],"perches":[]}"#,
            r#"{"type":"clicked","x":114,"y":195,"on":"a","unread":2}"#, r#"{"type":"grabbed","x":214,"y":300}"#, r#"{"type":"dropped","x":314,"y":400}"#, r#""widget":"claude","x":300.0,"y":200.0,"width":600.0,"height":4.0"#, r#"{"type":"replied","claude":1,"codex":0}"#,
            r#"{"type":"moving"}"#, r#"{"type":"carried","x":100.0,"y":0.0}"#, r#""widget":"claude","x":400.0"#, r#""texts":[[730,685,260,170]]"#,
            r#"{"type":"moving"}"#, r#"{"type":"carried","x":20.0,"y":0.0}"#, r#""cards":[]"#, r#"{"type":"away"}"#,
        ];
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let heard = std::fs::read_to_string(dir.join("fish/heard")).unwrap_or_default();
            let lines: Vec<&str> = heard.lines().collect();
            if lines.len() == wanted.len() && lines.iter().zip(&wanted).all(|(l, w)| l.contains(w)) {
                break;
            }
            assert!(Instant::now() < end, "{heard}");
            std::thread::sleep(Duration::from_millis(20));
        }
        // Of pictures that are all different, only so many are kept; one shown again is not drawn anew.
        seen.0.lock().unwrap().2 = false;
        turn(&mut w, at(9100));
        let tall = |ms: u64, tall: f32| Step::new(ms, vec![serde_json::from_value(serde_json::json!({ "picture": "a", "x": 9, "y": 200, "tall": tall })).unwrap()]);
        w.hear(Told::Heard(run, Heard::Play((0..40).map(|i| tall(i * 100, 1.0 + (i % 38) as f32 / 100.0)).collect(), at(9200))), at(9200));
        taken();
        let (mut had, mut dropped) = (Vec::new(), Vec::new());
        for i in 0..40 {
            turn(&mut w, at(9210 + i * 100));
            let new = taken();
            had.extend(new.images.iter().map(|i| i.id));
            dropped.extend(new.dropped);
        }
        // The first was there already; it and the second of 38 were dropped by the time they came again.
        assert_eq!((had.len(), dropped.len(), &dropped[1..]), (39, 40 - KEPT, &had[..39 - KEPT]));
        // Turned off, it is let go, and there is nothing to do any more.
        w.hear(Told::On(Vec::new(), Lang::En), at(14_000));
        turn(&mut w, at(14_000));
        assert!(!w.host.any() && w.wakes(at(14_000)).is_none() && !dir.join("crab/heard").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two plugins that show the same picture, of which one says that it has a white edge: on dark windows that is dark.
    #[test]
    fn the_edge_of_a_figure_is_dark_where_windows_are() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("fleetstrip-edge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // White with a dark line round the middle of it, 40 x 40 pixels.
        let mut p = tiny_skia::Pixmap::new(40, 40).unwrap();
        for (i, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            let out = (i % 40).abs_diff(20).max((i / 40).abs_diff(20));
            px.copy_from_slice(&if (10..13).contains(&out) { [20, 20, 20, 255] } else { [255; 4] });
        }
        let png = p.encode_png().unwrap();
        for (id, edged, x) in [("crab", "", 100), ("fish", r#","edged":true"#, 300)] {
            let folder = dir.join(id);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("plugin.json"), format!(r#"{{"id":"{id}","name":"","api":1,"program":"run","screen":true{edged}}}"#)).unwrap();
            let mut said = format!("{{\"type\":\"picture\",\"name\":\"a\",\"width\":20,\"x\":10,\"y\":20,\"bytes\":{}}}\n", png.len()).into_bytes();
            said.extend(&png);
            said.extend(format!("\n{{\"type\":\"play\",\"steps\":[{{\"at\":0,\"show\":[{{\"picture\":\"a\",\"x\":{x},\"y\":200}}]}}]}}\n").bytes());
            std::fs::write(folder.join("said"), said).unwrap();
            std::fs::write(folder.join("run"), "#!/bin/sh\ncat said\ncat > heard\n").unwrap();
            std::fs::set_permissions(folder.join("run"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let (tx, rx) = mpsc::channel();
        let host = Host::for_screen(Some(dir.clone()), move |run, what| drop(tx.send((run, what))));
        let changes = Arc::<Mutex<Changes>>::default();
        let mut w = Worker::new(host, Box::new(Seen::default()), Box::new(|_| {}), changes.clone(), Box::new(|| {}));
        let now = Instant::now();
        w.hear(Told::On(vec!["crab".into(), "fish".into()], Lang::En), now);
        w.hear(Told::Area(Some(AREA)), now);
        w.turn(now, true);
        w.sees(Some((Vec::new(), (0.0, 0.0))), now);
        // A picture of each, and what it shows.
        for _ in 0..4 {
            let (run, what) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
            let what = match what {
                Heard::Picture(name, sprite) => Heard::Picture(name, sprite.fitted(AREA.scale)),
                other => other,
            };
            w.hear(Told::Heard(run, what), now);
        }
        // Where each is, and how light it is near its upper left corner and in its middle; only what is new.
        let shows = |w: &mut Worker, dark: bool| {
            w.hear(Told::Area(Some(Area { dark, ..AREA })), now);
            w.turn(Instant::now(), true);
            let new = std::mem::take(&mut *changes.lock().unwrap());
            let light = |p: &Image| [(4, 4), (21, 21)].map(|(x, y)| p.rgba[4 * (y * p.width as usize + x)]);
            let mut all: Vec<_> = new.figures.iter().map(|f| (f.at.0, new.images.iter().find(|p| p.id == f.image).map(light))).collect();
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            all
        };
        assert_eq!(shows(&mut w, false), [(140.0, Some([255, 255])), (340.0, Some([255, 255]))]);
        assert_eq!(shows(&mut w, true), [(140.0, Some([255, 255])), (340.0, Some([84, 255]))]);
        // Light again, they are shown as before, with the pictures there are.
        assert_eq!(shows(&mut w, false), [(140.0, None), (340.0, None)]);
        drop(w);
        // It is nothing the plugins are told of.
        let end = Instant::now() + Duration::from_secs(20);
        for id in ["crab", "fish"] {
            let heard = || std::fs::read_to_string(dir.join(id).join("heard")).unwrap_or_default();
            while !heard().contains("stage") && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(heard().matches("\"type\":\"stage\"").count(), 1, "{}", heard());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
