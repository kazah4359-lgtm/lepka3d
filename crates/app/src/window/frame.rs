//! Where the picture of a scene made for a screen goes in the window: all of it is
//! seen, and its edge stays visible when the view is moved by hand.

use eframe::egui::{self, Color32, Mesh, Painter, Pos2, Rect, Stroke, pos2, vec2};
use lepka_core::world::Camera;

/// Some room is left around the screen, so that its edge is seen.
const ROOM: f32 = 12.0;

/// The largest place for a screen of this size in the middle of the view.
pub fn place(view: Rect, (w, h): (u32, u32)) -> Rect {
    let room = (view.size() - vec2(ROOM, ROOM) * 2.0).max(view.size() * 0.5);
    let k = (room.x / w as f32).min(room.y / h as f32);
    Rect::from_center_size(view.center(), vec2(w as f32, h as f32) * k)
}

/// The corners of what the scene's own camera films, seen by another camera.
/// `tall` is the height of the film for a width of 1.
pub fn corners(own: &Camera, tall: f32, cam: &Camera, view: Rect) -> Option<[Pos2; 4]> {
    let far = (own.look - own.from).length();
    let (r, u, f, k) = own.basis();
    let (cr, cu, cf, ck) = cam.basis();
    let mut out = [Pos2::ZERO; 4];
    for (to, (x, y)) in out.iter_mut().zip([(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)]) {
        let p = own.from + (f + r * (x * k) + u * (y * k * tall)) * far - cam.from;
        let depth = p.dot(cf);
        // it goes behind the eye: there is no edge to draw
        if depth < far * 1e-3 {
            return None;
        }
        let at = vec2(p.dot(cr), -p.dot(cu)) * (view.width() * 0.5 / (ck * depth));
        *to = view.center() + at;
    }
    Some(out)
}

/// Dim everything outside the screen and draw its edge.
pub fn edge(paint: &Painter, c: [Pos2; 4]) {
    let mid = c.iter().fold(egui::Vec2::ZERO, |s, p| s + p.to_vec2()) / 4.0;
    let far = |p: Pos2| pos2(mid.x, mid.y) + (p.to_vec2() - mid) * 200.0;
    let mut m = Mesh::default();
    for p in c {
        m.colored_vertex(p, Color32::from_black_alpha(150));
        m.colored_vertex(far(p), Color32::from_black_alpha(150));
    }
    for i in 0..4u32 {
        let j = (i + 1) % 4;
        m.add_triangle(i * 2, i * 2 + 1, j * 2);
        m.add_triangle(i * 2 + 1, j * 2 + 1, j * 2);
    }
    paint.add(m);
    paint.add(egui::Shape::closed_line(c.to_vec(), Stroke::new(1.0, Color32::from_white_alpha(140))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn near(a: Pos2, b: Pos2) -> bool {
        (a - b).length() < 0.05
    }

    #[test]
    fn a_tall_screen_is_seen_whole() {
        let view = Rect::from_min_size(pos2(10.0, 20.0), vec2(980.0, 760.0));
        for size in [(480, 1520), (1520, 480), (600, 600)] {
            let at = place(view, size);
            assert!(view.shrink(ROOM - 0.01).contains_rect(at), "{at:?}");
            assert!((at.aspect_ratio() - size.0 as f32 / size.1 as f32).abs() < 1e-3);
            // the edge drawn for a view by hand starts right where the picture was
            let (w, h) = (size.0 as f32, size.1 as f32);
            let look = Vec3::new(w * 0.5, h * 0.5, 0.0);
            let far = 2.0 * w.max(h);
            let own = Camera { from: look + Vec3::Z * far, look, lens: 36.0 * far / w };
            let cam = Camera { lens: own.lens * at.width() / view.width(), ..own };
            let c = corners(&own, h / w, &cam, view).unwrap();
            assert!(near(c[0], at.left_top()) && near(c[2], at.right_bottom()), "{c:?} {at:?}");
        }
    }
}
