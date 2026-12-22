//! Finished frames: flat things, halo, motion.

use lepka_core::film::{self, Moment};
use lepka_core::render::{Picture, Stage};
use lepka_core::shelf::Image;
use lepka_core::world::World;
use lepka_core::{Scene, sheet};
use std::collections::HashMap;

fn world(src: &str, t: f64) -> World {
    let s = Scene::parse(src).unwrap_or_else(|d| panic!("{}", d.show("test", src)));
    // every dot of it has its own colour
    let rgba: Vec<u8> = (0..64 * 48u32).flat_map(|i| [(i % 64 * 4) as u8, (i / 64 * 5) as u8, 90, 255]).collect();
    s.shelf.put("ramp.png", Image::new(64, 48, &rgba));
    s.at(t, &HashMap::new()).unwrap_or_else(|d| panic!("{}", d.show("test", src)))
}

fn draw(worlds: Vec<World>, (w, h): (u32, u32), rays: u32) -> Picture {
    let stages = Stage::moments(worlds, 32, false);
    let cam = stages[0].camera(w as f32 / h as f32);
    let moments: Vec<Moment> = stages.iter().map(|stage| Moment { stage, cam }).collect();
    film::frame(&moments, w, h, rays, 0)
}

fn at(p: &Picture, x: u32, y: u32) -> [i32; 3] {
    p.rgb[(y * p.w + x) as usize].map(i32::from)
}

/// On a screen a picture comes out dot for dot, whatever else is around.
#[test]
fn pictures_keep_their_dots() {
    let p = draw(vec![world("screen(100, 80) picture(\"ramp.png\") at (50, 40, 0) ball(5) at (95, 75, 0)", 0.0)], (100, 80), 4);
    for (x, y) in [(18, 16), (40, 30), (81, 63), (50, 20)] {
        let want = [(x as i32 - 18) * 4, (y as i32 - 16) * 5, 90];
        let got = at(&p, x, y);
        assert!((0..3).all(|k| (got[k] - want[k]).abs() <= 1), "at {x}, {y}: {got:?} and not {want:?}");
    }
}

/// The colours of a backdrop are the ones a brand book gives, whatever the light.
#[test]
fn backdrop_keeps_its_colours() {
    for (sky, top, bottom) in [("#8c0a16, #8c0a16", [140, 10, 22], [140, 10, 22]), ("#d8202c, #ffffff", [216, 32, 44], [255, 255, 255])] {
        let src = format!("screen(60, 200) sky({sky}) ball(20) at (30, 100, 0) color #2a6");
        let quick = draw(vec![world(&src, 0.0)], (60, 200), 4);
        let w = world(&src, 0.0);
        let cam = w.camera.unwrap();
        let fine = Stage::new(w, 32).fine(&cam, 60, 200, 4, 1);
        for p in [quick, fine] {
            for (y, want) in [(0, top), (199, bottom)] {
                let got = at(&p, 5, y);
                assert!((0..3).all(|k| (got[k] - want[k]).abs() <= 1), "sky({sky}) in row {y}: {got:?} and not {want:?}");
            }
        }
    }
}

/// `--clear`: a scene cut out of its background and laid over a colour is the scene
/// drawn on that colour.
#[test]
fn cut_out_and_laid_back() {
    let src = "screen(120, 90) steam(100, 90, 0.3) at (60, 45, 0) ball(20) at (40, 45, 10) color #d63 picture(\"ramp.png\", 40) at (90, 60, 0) blur 3 card(30, 30) at (90, 20, 0) color #28c opacity 0.5";
    let on = |bare: Option<f32>, sky: &str| {
        let mut w = world(&format!("{src} sky({sky}, {sky})"), 0.0);
        w.sky_top = glam::Vec3::splat(0.5); // light stays the same
        w.sky_bottom = w.sky_top;
        w.finish.bare = bare;
        draw(vec![w], (120, 90), 4)
    };
    let cut = on(Some(0.0), "#000").cut_out(&on(Some(1.0), "#000"));
    let grey = on(Some(0.4), "#000");
    let mut far = 0;
    for (c, want) in cut.iter().zip(&grey.rgb) {
        for k in 0..3 {
            let a = c[3] as f32 / 255.0;
            let got = c[k] as f32 * a + 0.4 * 255.0 * (1.0 - a);
            far += u32::from((got - want[k] as f32).abs() > 14.0);
        }
    }
    assert!(cut.iter().any(|c| c[3] == 0) && cut.iter().any(|c| c[3] == 255) && cut.iter().any(|c| (60..200).contains(&c[3])));
    // edges are put together in light, not in the numbers of a file: a little off there
    assert!(far < 120 * 90 * 3 / 50, "{far} numbers of {} differ", 120 * 90 * 3);
}

/// A pool is its picture while it is calm, throws liquid over the rim after a blow
/// and is that picture again in the end.
#[test]
fn a_pool_splashes_and_calms_down() {
    let show = |t: f64| draw(vec![world(&format!("screen(160, 160) sky(#000, #000) pool(40, {t}, \"ramp.png\") at (80, 80, 0) color #fa4"), 0.0)], (160, 160), 1);
    let (calm, blown, last) = (show(-1.0), show(0.6), show(1.749));
    // the ramp is stretched over the whole vessel
    let mid = at(&calm, 80, 80);
    assert!((mid[0] - 126).abs() < 8 && (mid[1] - 117).abs() < 8 && (mid[2] - 90).abs() < 4, "the calm middle is {mid:?}");
    let outside = |p: &Picture| (0..160 * 160u32).filter(|i| ((i % 160) as f32 - 79.5).hypot((i / 160) as f32 - 79.5) > 42.0 && at(p, i % 160, i / 160).iter().sum::<i32>() > 60).count();
    assert_eq!((outside(&calm), outside(&last)), (0, 0));
    assert!(outside(&blown) > 600, "only {} dots are over the rim", outside(&blown));
    let far = calm.rgb.iter().zip(&last.rgb).filter(|(a, b)| (0..3).any(|k| a[k].abs_diff(b[k]) > 6)).count();
    assert!(far < 200, "{far} dots have not come back");
}

/// Out of focus there is as much of a picture as in focus, only spread.
#[test]
fn blur_keeps_the_amount() {
    let sum = |blur: f32| {
        let p = draw(vec![world(&format!("screen(160, 140) sky(#000, #000) picture(\"ramp.png\") at (80, 70, 0) blur {blur}"), 0.0)], (160, 140), 1);
        (p.rgb.iter().map(|c| c[0] as f32).sum::<f32>(), at(&p, 80, 70)[2], at(&p, 47, 70)[2])
    };
    let (sharp, soft) = (sum(0.0), sum(6.0));
    assert!((sharp.0 / soft.0 - 1.0).abs() < 0.03, "{} and {}", sharp.0, soft.0);
    assert!((soft.1 - 90).abs() < 12 && soft.2 > 15 && sharp.2 == 0, "{soft:?} {sharp:?}");
}

/// Metal on a dark backdrop shines: it mirrors a studio.
#[test]
fn metal_is_not_black() {
    let p = draw(vec![world("screen(100, 100) sky(#300, #300) ball(40) at (50, 50, 0) color mat(#ffc23a, rough=0.2, metal=1)", 0.0)], (100, 100), 4);
    let top = at(&p, 50, 25);
    assert!(top[0] > 150 && top[1] > 90, "the lit side of a gold ball is {top:?}");
}

/// What glows has light around it, and nothing else changes.
#[test]
fn halo_is_only_around_light() {
    let src = |glow: f32, halo: f32| format!("screen(120, 120) sky(#000, #000) sun((0, 0, 1), #fff, 0) halo({halo}) ball(15) at (60, 60, 0) color #fa4 glow {glow}");
    let p = |glow, halo| draw(vec![world(&src(glow, halo), 0.0)], (120, 120), 1);
    let (dark, lit, off) = (p(0.0, 1.0), p(2.0, 1.0), p(2.0, 0.0));
    assert!(at(&lit, 60, 36)[0] > at(&off, 60, 36)[0] + 10, "no halo: {:?}", at(&lit, 60, 36));
    assert!(at(&lit, 60, 36)[0] > at(&lit, 60, 6)[0], "the halo does not die down");
    assert_eq!(dark.rgb, p(0.0, 0.0).rgb, "a halo without any light");
}

/// A frame of moving things is the same as all its moments drawn in full and added
/// up, though most of it is drawn only once.
#[test]
fn shortcuts_of_motion_do_not_show() {
    let src = "screen(200, 160) length(1) sky(#345, #123) halo(0) shake((200 * t, 0))
        for i in 0..40 { card(9, 9) at (i % 10 * 20 + 10 + 4 * t, int(i / 10) * 40 + 20, 0) color #a33 }
        light(70) at (60, 100, 0) color #fa5 opacity 0.3 + 5 * t
        picture(\"ramp.png\") at (50 + 900 * t, 80, 5) opacity 0.9
        clay(5) { ball(16) at (140, 40 + 800 * t, 10) color #3cf ball(12) at (160, 40 + 600 * t, 10) color #fc3 }
        box(22, 22, 22) at (150, 120, 20) turn (20, 30, 400 * t) color #c4a
        for i in 0..60 { ball(1.5) at (70 + 500 * t * rand(i), 40 + 30 * rand(i, 1), 10) color #fff }
        if t > 0.007 { ball(8) at (30, 30, 10) color #0f0 }";
    let n = 8;
    let worlds = || (0..n).map(|k| world(src, k as f64 * 0.002)).collect::<Vec<_>>();
    let quick = draw(worlds(), (200, 160), 1);
    let mut sum = vec![[0.0f32; 3]; 200 * 160];
    for (k, w) in worlds().into_iter().enumerate() {
        // the rays of moment k go through the same place inside a dot
        let stage = Stage::new(w, 32);
        let cam = stage.camera(1.25);
        let one = film::whole(&Moment { stage: &stage, cam }, 200, 160, k as u32);
        for (s, c) in sum.iter_mut().zip(&one) {
            for i in 0..3 {
                s[i] += c[i] / n as f32;
            }
        }
    }
    let mut far = 0;
    let mut all = 0.0;
    for (a, b) in quick.rgb.iter().zip(&sum) {
        let b = film::encode((*b).into()) * 255.0;
        let d = (0..3).map(|k| (a[k] as f32 - b[k]).abs()).fold(0.0, f32::max);
        far += usize::from(d > 14.0);
        all += d;
    }
    assert!(all / 32000.0 < 1.5, "{} steps apart on average", all / 32000.0);
    assert!(far < 640, "{far} dots of 32000 are off");
}

/// What stands behind a clear body shows through, bent; a body that is not clear hides it.
#[test]
fn clear_things_show_what_is_behind() {
    let src = |clear: f32| format!("screen(160, 120) sky(#fff, #fff) card(8, 120) at (92, 60, 0) color #000 ball(12) at (60, 60, 10) color #0a0 ball(40) at (80, 60, 60) color mat(#fff, rough=0.05, clear={clear})");
    let p = |clear| draw(vec![world(&src(clear), 0.0)], (160, 120), 4);
    let (glass, stone) = (p(0.95), p(0.0));
    // rows cross a black line and a green ball
    let dark = |p: &Picture, y: u32| (45..116).filter(|x| at(p, *x, y).iter().sum::<i32>() < 200).collect::<Vec<_>>();
    assert!(dark(&stone, 60).is_empty(), "stone is see-through");
    let middle = dark(&glass, 60);
    assert!(!middle.is_empty(), "nothing shows through glass");
    let near = |l: &[u32]| l.iter().map(|x| *x as f32).sum::<f32>() / l.len() as f32;
    assert!((near(&middle) - 92.0).abs() > 2.0, "the line is not bent: {}", near(&middle));
    let green = (45..90).filter(|x| { let c = at(&glass, *x, 60); c[1] > c[0] + 30 && c[1] > c[2] + 30 }).count();
    assert!(green > 8, "the ball behind is not seen");
}

/// A turned sheet is drawn between its own sides, and nothing of it gets lost there:
/// no blurred edge, no shadow.
#[test]
fn turned_sheets_are_whole() {
    let src = "screen(200, 200) picture(\"ramp.png\", 90) at (70, 130, 0) turn (0, 0, 33) shadow [8, -9, 7, 0.8]
        card(110, 14) round 5 at (120, 70, 0) turn (0, 40, -52) color #fc3 blur 6
        picture(\"ramp.png\", 60) at (150, 150, 30) turn (20, 0, 70) blur 3 card(60, 9) at (40, 40, 0) turn (0, 0, 12) shadow [3, -3, 4, 1]
        pool(26, 0.5) at (150, 45, 0) turn (0, 0, 30)";
    let w = world(src, 0.0);
    let list = sheet::sheets(&w, &w.camera.unwrap(), 200, 200);
    let images: Vec<&Image> = w.pictures.iter().map(|p| &**p).collect();
    // on white, so that shadows count as well, and on black
    for (s, ground) in list.iter().flat_map(|s| [(*s, 1.0), (*s, 0.0)]) {
        let mut one = vec![film::Dot { paint: glam::Vec3::splat(ground), ..film::Dot::EMPTY }; 200 * 200];
        let mut two = one.clone();
        sheet::paint(&[s], &images, &mut one, 200, 0);
        sheet::paint(&[sheet::Sheet { room: -1.0, ..s }], &images, &mut two, 200, 0);
        let off = one.iter().zip(&two).map(|(a, b)| (a.paint - b.paint).abs().max_element()).fold(0.0, f32::max);
        assert!(off < 1.0 / 255.0, "kind {}: off by {off}", s.kind);
    }
}

/// With the light taken out of a see-through scene and added again over another
/// background, the scene looks as if it had been drawn there.
#[test]
fn light_can_be_added_later() {
    let on = |sky: &str| format!("screen(120, 80) sky({sky}, {sky}) light(30) at (60, 40, 0) color #48f hoop(26, 3) at (60, 40, 0) color #6cf card(30, 20) at (80, 40, 0) color #d33");
    let pass = |bare: f32, lit: bool| {
        let mut w = world(&on("#000000"), 0.0);
        w.finish.bare = Some(bare);
        if !lit {
            w.unlight();
        }
        draw(vec![w], (120, 80), 4)
    };
    let (black, white, full) = (pass(0.0, false), pass(1.0, false), pass(0.0, true));
    let cut = black.cut_out(&white);
    for (sky, v) in [("#ffffff", 255), ("#305070", 0)] {
        let base = if v == 255 { [255; 3] } else { [0x30, 0x50, 0x70] };
        let want = draw(vec![world(&on(sky), 0.0)], (120, 80), 4);
        let mut worst = 0;
        for i in 0..want.rgb.len() {
            let [r, g, b, a] = cut[i].map(i32::from);
            for (k, c) in [r, g, b].into_iter().enumerate() {
                let light = full.rgb[i][k] as i32 - black.rgb[i][k] as i32;
                let got = ((c * a + base[k] * (255 - a)) as f32 / 255.0).round() as i32 + light.max(0);
                worst = worst.max((got.min(255) - want.rgb[i][k] as i32).abs());
            }
        }
        assert!(worst <= 3, "over {sky}: off by {worst}");
    }
}
