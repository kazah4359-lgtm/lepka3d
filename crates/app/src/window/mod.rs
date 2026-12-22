//! The live window: the scene moves, the file is watched, and what is dragged
//! with the mouse is written back into the text.

mod frame;
mod jobs;

use eframe::{egui, egui_wgpu, wgpu};
use egui::{Color32, Key, Rect, RichText, Sense, vec2};
use glam::{Affine3A, Vec3};
use crate::gpu::{self, Gpu};
use jobs::{Ask, Job, Talk};
use lepka_core::shelf::Shelf;
use lepka_core::diag::{Span, line_col};
use lepka_core::film::Moment;
use lepka_core::render::{Stage, cells_for};
use lepka_core::world::{Camera, What, World, linear_to_srgb};
use lepka_core::{Scene, edit, tr};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn run(path: &Path) -> Result<(), String> {
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.device_descriptor = Arc::new(|a: &wgpu::Adapter| wgpu::DeviceDescriptor {
        label: Some("lepka"),
        required_limits: gpu::limits(a).unwrap_or_else(|_| a.limits()),
        ..Default::default()
    });
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]).with_min_inner_size([640.0, 420.0]),
        wgpu_options: egui_wgpu::WgpuConfiguration { wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup), ..Default::default() },
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let path = path.to_path_buf();
    // a mistake in the file is shown in the window; a file that is not there is an error
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    eframe::run_native(
        &format!("{name} · lepka"),
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, path, text)?))),
    )
    .map_err(|e| {
        tr!(
            "окно не открылось: {}\nБез окна работают look, shot, movie и mesh.",
            "the window did not open: {}\nThe commands look, shot, movie and mesh work without one.",
            e
        )
    })
}

/// A camera that is moved by hand.
#[derive(Clone, Copy)]
struct Orbit {
    look: Vec3,
    yaw: f32,
    pitch: f32,
    dist: f32,
    lens: f32,
}

impl Orbit {
    fn of(c: &Camera) -> Orbit {
        let d = c.from - c.look;
        let dist = d.length().max(1e-3);
        Orbit { look: c.look, yaw: d.x.atan2(d.z), pitch: (d.y / dist).clamp(-1.0, 1.0).asin(), dist, lens: c.lens }
    }
    fn camera(&self) -> Camera {
        let (s, c) = self.pitch.sin_cos();
        let d = Vec3::new(self.yaw.sin() * c, s, self.yaw.cos() * c);
        Camera { from: self.look + d * self.dist, look: self.look, lens: self.lens }
    }
}

/// A part being moved with the mouse.
struct Drag {
    /// The text and what it said when the button went down.
    text: String,
    scene: Scene,
    node: Span,
    /// World to the space the part's `at` is written in.
    inv: Affine3A,
    /// Where the part was grabbed and the way the camera looked.
    grip: Vec3,
    moved: bool,
}

struct App {
    path: PathBuf,
    /// Pictures of the scene: they lie next to its file, wherever the window was opened from.
    shelf: Arc<Shelf>,
    text: String,
    scene: Option<Scene>,
    /// A mistake in the file; a mistake that shows up only at this moment of the clip.
    error: Option<String>,
    slip: Option<String>,
    seen: Option<std::time::SystemTime>,
    last_look: Instant,

    knobs: HashMap<String, f64>,
    t: f64,
    playing: bool,
    stage: Option<Stage>,
    /// The scene must be computed again; the picture must be drawn again.
    stale: bool,
    redraw: bool,

    orbit: Option<Orbit>,
    /// Start of the selected statement in the text.
    picked: Option<u32>,
    drag: Option<Drag>,
    undo: Vec<String>,
    redo: Vec<String>,

    gpu: Gpu,
    texture: Option<(wgpu::Texture, egui::TextureId)>,
    /// Share of full resolution, chosen by how fast the graphics card is.
    sharp: f32,
    slow_card: bool,

    words: String,
    talk: Talk,
    jobs: Vec<Job>,
    log: Vec<(Color32, String)>,
}

const WARM: Color32 = Color32::from_rgb(255, 138, 61);
const RED: Color32 = Color32::from_rgb(255, 107, 107);
const QUIET: Color32 = Color32::from_rgb(150, 150, 160);
/// What is around a screen.
const AROUND: Color32 = Color32::from_rgb(20, 20, 23);

impl App {
    fn new(cc: &eframe::CreationContext, path: PathBuf, text: String) -> Result<App, String> {
        let state = cc.wgpu_render_state.as_ref().ok_or("no graphics")?;
        gpu::limits(&state.adapter)?;
        let slow_card = state.adapter.get_info().device_type == wgpu::DeviceType::Cpu;
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let mut app = App {
            shelf: Scene::shelf_in(path.parent().unwrap_or(Path::new(""))),
            path,
            text: String::new(),
            scene: None,
            error: None,
            slip: None,
            seen: None,
            last_look: Instant::now(),
            knobs: HashMap::new(),
            t: 0.0,
            playing: true,
            stage: None,
            stale: true,
            redraw: true,
            orbit: None,
            picked: None,
            drag: None,
            undo: Vec::new(),
            redo: Vec::new(),
            gpu: Gpu::new(&state.device, &state.queue),
            texture: None,
            sharp: 0.4,
            slow_card,
            words: String::new(),
            talk: Talk::new(),
            jobs: Vec::new(),
            log: Vec::new(),
        };
        app.seen = app.mtime();
        app.read(text);
        Ok(app)
    }

    fn mtime(&self) -> Option<std::time::SystemTime> {
        std::fs::metadata(&self.path).and_then(|m| m.modified()).ok()
    }

    /// Take a new text. When it has a mistake, the last good scene stays on the screen.
    fn read(&mut self, text: String) {
        self.text = text;
        match Scene::parse_in(&self.text, self.shelf.clone()).and_then(|s| s.at(self.t, &self.knobs).map(|_| s)) {
            Ok(s) => {
                // the selected statement may have moved: look for its name
                if let (Some(at), Some(old)) = (self.picked, &self.scene) {
                    let span = Span { start: at, end: at };
                    if edit::find(&s.stmts, span).is_none_or(|n| {
                        edit::find(&old.stmts, span).is_some_and(|o| o.label != n.label || o.kind != n.kind)
                    }) {
                        self.picked = edit::find(&old.stmts, span)
                            .and_then(|o| o.label.clone())
                            .and_then(|l| named(&s, &l));
                    }
                }
                self.scene = Some(s);
                self.error = None;
            }
            Err(d) => self.error = Some(d.show(&self.name(), &self.text)),
        }
        self.stale = true;
    }

    fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().to_string()
    }

    /// Has the file been changed by someone else?
    fn watch(&mut self) {
        if self.last_look.elapsed() < Duration::from_millis(200) || self.drag.is_some() {
            return;
        }
        self.last_look = Instant::now();
        let now = self.mtime();
        if now == self.seen {
            return;
        }
        if let Ok(text) = std::fs::read_to_string(&self.path) {
            self.seen = now;
            // an editor may empty the file for a moment before writing it
            if text != self.text && !(text.is_empty() && !self.text.is_empty()) {
                self.undo.push(std::mem::take(&mut self.text));
                self.redo.clear();
                self.read(text);
            }
        }
    }

    /// Our own change: into the window, into the file, into the undo list.
    fn change(&mut self, text: String) {
        if text == self.text {
            return;
        }
        self.undo.push(self.text.clone());
        self.redo.clear();
        self.write(text);
    }

    fn write(&mut self, text: String) {
        self.read(text);
        if let Err(e) = std::fs::write(&self.path, &self.text) {
            self.log.push((RED, format!("{}: {e}", self.path.display())));
        }
        self.seen = self.mtime();
    }

    fn step_back(&mut self, forward: bool) {
        let (from, to) = if forward { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        if let Some(text) = from.pop() {
            to.push(self.text.clone());
            self.write(text);
        }
    }

    fn compute(&mut self) {
        let Some(scene) = &self.scene else { return };
        match scene.at(self.t, &self.knobs) {
            Ok(w) => {
                let cells = cells_for(&w, true);
                self.stage = Some(Stage::new(w, cells));
                self.slip = None;
            }
            Err(d) => self.slip = Some(tr!("момент {:.2} с\n{}", "at {:.2} s\n{}", self.t, d.show(&self.name(), &scene.src))),
        }
    }

    /// The camera as if the picture took up all of `view`, and the place of the screen in it.
    fn camera(&self, stage: &Stage, view: Rect) -> (Camera, Option<Rect>) {
        let screen = stage.world.finish.size.map(|s| frame::place(view, s));
        let own = stage.camera(screen.unwrap_or(view).aspect_ratio());
        let mut cam = self.orbit.map_or(own, |o| o.camera());
        if let Some(s) = screen {
            cam.lens *= s.width() / view.width();
        }
        (cam, screen)
    }

    /// The view by hand, or the scene's own to start one from.
    fn turned(&self, stage: &Stage, view: Rect) -> Orbit {
        let screen = stage.world.finish.size.map_or(view, |s| frame::place(view, s));
        self.orbit.unwrap_or_else(|| Orbit::of(&stage.camera(screen.aspect_ratio())))
    }

    // ------------------------------------------------------------ the picture

    fn view(&mut self, ui: &mut egui::Ui, state: &egui_wgpu::RenderState) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let ppp = ui.ctx().pixels_per_point();
        let paint = ui.painter_at(rect);
        self.mouse(ui, rect, &resp);
        if self.stale {
            self.compute();
            self.redraw = true;
        }
        // is it dark around the picture, and how much room is left beside it?
        let (mut dark, mut beside) = (false, 0.0);
        if let Some(stage) = &self.stage {
            let (mut cam, screen) = self.camera(stage, rect);
            if let Some(s) = screen {
                (dark, beside) = (true, s.left() - rect.left());
            }
            // the scene's own view of a screen is just the picture the clip will have
            let mut place = rect;
            if let (Some(s), None) = (screen, self.orbit) {
                (place, cam) = (s, stage.camera(s.aspect_ratio()));
            }
            let full = place.size() * ppp;
            let busy = self.playing || self.drag.is_some() || resp.dragged();
            // a picture that stands still can afford smooth edges
            let most = if self.slow_card { 0.6 } else if busy { 1.0 } else { 2.0 };
            self.sharp = self.sharp.min(most);
            let size = [(full.x * self.sharp) as u32, (full.y * self.sharp) as u32].map(|v| v.clamp(16, 8192));
            let same = self.texture.as_ref().is_some_and(|(t, _)| [t.width(), t.height()] == size);
            if !same || self.redraw {
                if !same {
                    let t = gpu::texture(&state.device, size[0], size[1]);
                    let v = t.create_view(&Default::default());
                    let mut r = state.renderer.write();
                    if let Some((_, old)) = self.texture.take() {
                        r.free_texture(&old);
                    }
                    let id = r.register_native_texture(&state.device, &v, wgpu::FilterMode::Linear);
                    self.texture = Some((t, id));
                }
                let start = Instant::now();
                if self.stale {
                    let (w, at) = (&stage.world, self.picked);
                    let mine = |i: u32| at.is_some() && w.path(i).iter().any(|&k| Some(w.items[k as usize].span.start) == at);
                    self.gpu.load(stage, &mine);
                }
                let to = &self.texture.as_ref().unwrap().0;
                self.gpu.moments(&[Moment { stage, cam }], (size[0], size[1]), 1, true);
                self.gpu.develop(stage, &cam, 1, to, |_| {});
                let _ = state.device.poll(wgpu::PollType::wait_indefinitely());
                // as sharp as the card can manage: smooth while moving, fine when still
                let took = start.elapsed().as_secs_f32().max(1e-4);
                let goal = if busy { 0.022 } else { 0.25 };
                let next = (self.sharp * (goal / took).sqrt().clamp(0.5, 1.6)).clamp(0.15, most);
                if (next / self.sharp - 1.0).abs() > 0.15 {
                    self.sharp = next;
                    ui.ctx().request_repaint();
                }
                self.stale = false;
                self.redraw = false;
            }
            let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            if dark {
                paint.rect_filled(rect, 0.0, AROUND);
            }
            paint.image(self.texture.as_ref().unwrap().1, place, uv, Color32::WHITE);
            if screen.is_some() && self.orbit.is_some() {
                let own = stage.camera(1e-6);
                let (w, h) = stage.world.finish.size.unwrap_or((1, 1));
                if let Some(c) = frame::corners(&own, h as f32 / w as f32, &cam, rect) {
                    frame::edge(&paint, c);
                }
            }
        }
        if let Some(e) = self.error.as_ref().or(self.slip.as_ref()) {
            let text = ui.painter().layout(e.clone(), egui::FontId::monospace(13.0), Color32::WHITE, rect.width() - 48.0);
            let at = rect.left_top() + vec2(16.0, 16.0);
            let r = Rect::from_min_size(at, text.size()).expand(8.0);
            ui.painter().rect_filled(r, 6.0, Color32::from_rgba_unmultiplied(120, 20, 20, 235));
            ui.painter().galley(at, text, Color32::WHITE);
        } else if self.undo.is_empty() && self.picked.is_none() {
            let ink = if dark { Color32::from_white_alpha(150) } else { Color32::from_black_alpha(130) };
            let text = tr!(
                "Щёлкни по части и тащи. Пустое место крутит вид, колесо приближает, правая кнопка сдвигает.",
                "Click a part and drag it. Empty space turns the view, the wheel zooms, the right button slides."
            );
            // beside an upright screen, not across it
            let wide = if beside > 120.0 { beside } else { rect.width() } - 28.0;
            let text = paint.layout(text, egui::FontId::proportional(13.0), ink, wide);
            paint.galley(rect.left_bottom() + vec2(14.0, -12.0 - text.size().y), text, ink);
        }
    }

    fn mouse(&mut self, ui: &egui::Ui, rect: Rect, resp: &egui::Response) {
        let Some(stage) = &self.stage else { return };
        let (cam, _) = self.camera(stage, rect);
        let (w, h) = (rect.width().max(1.0) as u32, rect.height().max(1.0) as u32);
        let at = |p: egui::Pos2| (p.x - rect.left(), p.y - rect.top());
        let (r, u, _, k) = cam.basis();
        let dot = 2.0 * k / rect.width();

        if resp.hovered() {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y + (i.zoom_delta() - 1.0) * 400.0);
            if wheel != 0.0 {
                let mut o = self.turned(stage, rect);
                o.dist = (o.dist * (-wheel * 0.0025).exp()).clamp(stage.size * 0.05, stage.size * 60.0);
                self.orbit = Some(o);
                self.redraw = true;
            }
        }
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let (x, y) = at(p);
            let hit = stage.pick(&cam, w, h, x, y);
            self.picked = hit.and_then(|(item, _)| next_pick(&stage.world, item, self.picked));
            self.stale = true;
            return;
        }
        if resp.drag_started_by(egui::PointerButton::Primary)
            && self.error.is_none()
            && let (Some(at_), Some(p)) = (self.picked, ui.input(|i| i.pointer.press_origin()))
        {
            let (x, y) = at(p);
            let w3 = &stage.world;
            if let Some((item, grip)) = stage.pick(&cam, w, h, x, y)
                && let Some(&i) = w3.path(item).iter().find(|&&i| w3.items[i as usize].span.start == at_)
                && let Some(scene) = &self.scene
            {
                let node = w3.items[i as usize].span;
                let inv = place_of_at(w3, item, i).inverse();
                self.drag = Some(Drag { text: self.text.clone(), scene: scene.clone(), node, inv, grip, moved: false });
            }
        }
        if resp.drag_stopped()
            && let Some(d) = self.drag.take()
        {
            if d.moved {
                let now = std::mem::replace(&mut self.text, d.text);
                self.change(now);
            }
            return;
        }
        if !resp.dragged() {
            return;
        }
        if let Some(d) = &mut self.drag
            && let (Some(p), Some(from)) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.press_origin()))
        {
            let depth = (d.grip - cam.from).dot(cam.basis().2);
            let m = p - from;
            let mut by = (r * m.x - u * m.y) * dot * depth;
            if ui.input(|i| i.modifiers.shift) {
                // along the ground: up on the screen is away from the camera
                let ahead = Vec3::new(-r.z, 0.0, r.x) * -1.0;
                by = (r * m.x + ahead * m.y * -1.0) * dot * depth;
            }
            let by = d.inv.transform_vector3(by);
            d.moved |= m.length() > 2.0;
            let text = d.moved.then(|| edit::shift(&d.text, &d.scene.stmts, d.node, by)).flatten();
            if let Some(text) = text
                && text != self.text
            {
                self.read(text);
            }
            return;
        }
        let d = resp.drag_delta();
        if d != egui::Vec2::ZERO {
            let mut o = self.turned(stage, rect);
            if resp.dragged_by(egui::PointerButton::Primary) {
                o.yaw -= d.x * 0.008;
                o.pitch = (o.pitch + d.y * 0.008).clamp(-1.5, 1.5);
            } else {
                o.look += (u * d.y - r * d.x) * dot * o.dist;
            }
            if let Some(g) = stage.world.ground {
                // stay above the ground: from below there is nothing to see
                let lowest = ((g.y - o.look.y) / o.dist).clamp(-1.0, 1.0).asin() + 0.02;
                o.pitch = o.pitch.max(lowest.min(1.5));
            }
            self.orbit = Some(o);
            self.redraw = true;
        }
    }

    // ----------------------------------------------------------- the controls

    fn timeline(&mut self, ui: &mut egui::Ui) {
        let len = self.stage.as_ref().map_or(1.0, |s| s.world.length);
        ui.horizontal(|ui| {
            let word = if self.playing { tr!("Стоп", "Stop") } else { tr!("Пуск", "Play") };
            if ui.add_sized([60.0, 26.0], egui::Button::new(word)).clicked() {
                self.playing = !self.playing;
                self.redraw = true;
            }
            let wide = (ui.available_width() - 190.0).max(80.0);
            ui.spacing_mut().slider_width = wide;
            let line = ui.add(egui::Slider::new(&mut self.t, 0.0..=len).show_value(false));
            if line.dragged() || line.changed() {
                self.playing = false;
                self.stale = true;
            }
            ui.label(tr!("{:.2} из {:.1} с", "{:.2} of {:.1} s", self.t, len));
            let own = self.orbit.is_none();
            if ui.add_enabled(!own, egui::Button::new(tr!("Вид сцены", "Scene view"))).clicked() {
                self.orbit = None;
                self.redraw = true;
            }
        });
    }

    fn side(&mut self, ui: &mut egui::Ui) {
        self.talk_box(ui);
        ui.separator();
        self.knob_box(ui);
        self.part_box(ui);
        self.list_box(ui);
        ui.separator();
        ui.horizontal(|ui| {
            for (word, cmd, ext) in [
                (tr!("Картинка", "Picture"), "shot", "png"),
                (tr!("Ролик", "Clip"), "movie", "mp4"),
                (tr!("Сетка", "Mesh"), "mesh", "glb"),
            ] {
                if ui.button(&word).clicked() {
                    self.export(ui.ctx(), word, cmd, ext);
                }
            }
        });
    }

    fn talk_box(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new(tr!("Скажи, что сделать", "Say what to do")).strong());
        let busy = self.jobs.iter().any(|j| j.title == "Claude");
        let hint = tr!("Например: сделай ему шляпу и пусть машет рукой", "For example: give it a hat and let it wave");
        let edit = egui::TextEdit::multiline(&mut self.words).desired_rows(3).desired_width(f32::INFINITY).hint_text(hint);
        let r = ui.add_enabled(!busy, edit);
        let enter = r.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
        ui.horizontal(|ui| {
            if busy {
                ui.spinner();
                if ui.button(tr!("Остановить", "Stop")).clicked() {
                    self.jobs.retain(|j| j.title != "Claude");
                }
            } else {
                let ready = !self.words.trim().is_empty();
                if ui.add_enabled(ready, egui::Button::new(tr!("Сделать", "Do it"))).clicked() || (enter && ready) {
                    self.ask(ui.ctx());
                }
            }
        });
        egui::ScrollArea::vertical().id_salt("log").max_height(130.0).stick_to_bottom(true).show(ui, |ui| {
            for (c, l) in &self.log {
                ui.label(RichText::new(l).color(*c).size(12.5));
            }
        });
    }

    fn ask(&mut self, ctx: &egui::Context) {
        let words = self.words.trim().to_string();
        let picked = self.node().map(|n| {
            (n.label.clone().unwrap_or(n.kind.clone()), line_col(self.scene.as_ref().map_or(&self.text, |s| &s.src), n.span.start as usize).0)
        });
        self.log.push((QUIET, words.clone()));
        let c = ctx.clone();
        let ask = Ask { words: &words, scene: &self.path, picked, time: self.t };
        match self.talk.ask(&ask, move || c.request_repaint()) {
            Ok(j) => {
                self.jobs.push(j);
                self.words.clear();
            }
            Err(e) => self.log.push((RED, e)),
        }
    }

    fn export(&mut self, ctx: &egui::Context, title: String, cmd: &str, ext: &str) {
        let Ok(exe) = std::env::current_exe() else { return };
        let out = self.path.with_extension(ext);
        let mut c = std::process::Command::new(exe);
        c.arg(cmd).arg(&self.path).arg("-o").arg(&out).args(["--time", &self.t.to_string()]);
        for (k, v) in &self.knobs {
            c.args(["--set", &format!("{k}={v}")]);
        }
        if cmd == "shot" {
            c.args(["--fine", "96"]);
        }
        c.env("LEPKA_LANG", if lepka_core::diag::russian() { "ru" } else { "en" });
        let w = ctx.clone();
        match Job::start(title, c, move || w.request_repaint()) {
            Ok(j) => self.jobs.push(j),
            Err(e) => self.log.push((RED, e.to_string())),
        }
    }

    fn knob_box(&mut self, ui: &mut egui::Ui) {
        let knobs = self.stage.as_ref().map(|s| s.world.knobs.clone()).unwrap_or_default();
        for k in &knobs {
            let mut v = k.value;
            ui.label(k.title.as_ref().unwrap_or(&k.name));
            ui.spacing_mut().slider_width = (ui.available_width() - 60.0).max(60.0);
            let r = ui.add(egui::Slider::new(&mut v, k.min..=k.max).max_decimals(3));
            if r.changed() {
                self.knobs.insert(k.name.clone(), v);
                self.stale = true;
            }
            // a finished move goes into the file, so that everyone sees it
            if (r.drag_stopped() || (r.changed() && !r.dragged())) && self.error.is_none() {
                let v = self.knobs.remove(&k.name).unwrap_or(v);
                if let Some(text) = edit::knob(&self.text, k, v) {
                    self.change(text);
                } else {
                    self.knobs.insert(k.name.clone(), v);
                }
            }
        }
        if !knobs.is_empty() {
            ui.separator();
        }
    }

    fn node(&self) -> Option<&lepka_core::ast::Node> {
        let at = self.picked?;
        edit::find(&self.scene.as_ref()?.stmts, Span { start: at, end: at })
    }

    fn part_box(&mut self, ui: &mut egui::Ui) {
        let Some(n) = self.node().cloned() else { return };
        let Some(stage) = &self.stage else { return };
        let Some(item) = stage.world.items.iter().find(|i| !i.inner && i.span.start == n.span.start) else { return };
        let (color, place) = (item.mat.color, item.place);
        let Some(scene) = &self.scene else { return };
        let line = line_col(&scene.src, n.span.start as usize).0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(n.label.as_ref().unwrap_or(&n.kind)).color(WARM).strong().size(15.0));
            ui.label(RichText::new(tr!("строка {}", "line {}", line)).color(QUIET));
        });
        let mut new = None;
        ui.horizontal(|ui| {
            ui.label(tr!("Место", "Place"));
            let now = Vec3::from(place.translation);
            let mut v = now;
            let mut changed = false;
            for k in 0..3 {
                changed |= ui.add(egui::DragValue::new(&mut v[k]).speed(0.01).max_decimals(3)).changed();
            }
            if changed {
                new = edit::shift(&self.text, &scene.stmts, n.span, v - now);
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr!("Повернуть", "Turn"));
            for (k, a) in ["x", "y", "z"].iter().enumerate() {
                for by in [-15.0, 15.0f32] {
                    if ui.small_button(format!("{a}{}", if by < 0.0 { "-" } else { "+" })).clicked() {
                        let mut v = Vec3::ZERO;
                        v[k] = by;
                        new = edit::turn(&self.text, &scene.stmts, n.span, v);
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr!("Цвет", "Colour"));
            let mut c = [color.x, color.y, color.z].map(|v| (linear_to_srgb(v) * 255.0).round() as u8);
            if ui.color_edit_button_srgb(&mut c).changed() {
                let hex = format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
                new = edit::set(&self.text, &scene.stmts, n.span, "color", &hex);
            }
        });
        if let Some(text) = new
            && self.error.is_none()
        {
            self.change(text);
        }
        ui.separator();
    }

    fn list_box(&mut self, ui: &mut egui::Ui) {
        let Some(stage) = &self.stage else { return };
        let w = &stage.world;
        let mut rows: Vec<(u32, String, usize)> = Vec::new();
        for (i, it) in w.items.iter().enumerate() {
            if let Some(l) = &it.label
                && !rows.iter().any(|r| r.0 == it.span.start)
            {
                rows.push((it.span.start, l.clone(), levels(w, i as u32).len()));
            }
        }
        rows.sort_by_key(|r| r.0);
        if rows.is_empty() {
            return;
        }
        ui.label(RichText::new(tr!("Части", "Parts")).strong());
        egui::ScrollArea::vertical().id_salt("parts").max_height(ui.available_height() - 60.0).show(ui, |ui| {
            for (at, name, depth) in rows {
                ui.horizontal(|ui| {
                    ui.add_space(depth as f32 * 10.0 - 10.0);
                    if ui.selectable_label(self.picked == Some(at), name).clicked() {
                        self.picked = Some(at);
                        self.stale = true;
                    }
                });
            }
        });
    }

    fn keys(&mut self, ui: &egui::Ui) {
        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let (space, esc, undo, redo) = ui.input(|i| {
            let z = i.modifiers.command && i.key_pressed(Key::Z);
            (i.key_pressed(Key::Space), i.key_pressed(Key::Escape), z && !i.modifiers.shift, (z && i.modifiers.shift) || (i.modifiers.command && i.key_pressed(Key::Y)))
        });
        if space {
            self.playing = !self.playing;
            self.redraw = true;
        }
        if esc {
            self.picked = None;
            self.stale = true;
        }
        if undo || redo {
            self.step_back(redo);
        }
    }

    fn follow_jobs(&mut self) {
        let mut i = 0;
        while i < self.jobs.len() {
            let (lines, end) = self.jobs[i].news();
            let claude = self.jobs[i].title == "Claude";
            for l in lines {
                self.log.push((if claude { Color32::WHITE } else { QUIET }, l));
            }
            if let Some(ok) = end {
                if !ok {
                    self.log.push((RED, tr!("{}: не получилось", "{}: failed", self.jobs[i].title)));
                }
                self.jobs.remove(i);
            } else {
                i += 1;
            }
        }
        let extra = self.log.len().saturating_sub(200);
        self.log.drain(..extra);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let Some(state) = frame.wgpu_render_state().cloned() else { return };
        self.watch();
        self.follow_jobs();
        self.keys(ui);
        if self.playing && self.drag.is_none() {
            let len = self.stage.as_ref().map_or(1.0, |s| s.world.length);
            self.t = (self.t + ui.input(|i| i.stable_dt).min(0.1) as f64) % len;
            self.stale = true;
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(if self.jobs.is_empty() { 200 } else { 100 }));
        }
        egui::Panel::right("side").default_size(300.0).size_range(240.0..=480.0).show(ui, |ui| self.side(ui));
        egui::Panel::bottom("time").exact_size(40.0).show(ui, |ui| {
            ui.add_space(5.0);
            self.timeline(ui);
        });
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.view(ui, &state));
    }
}

/// Statements around an item, the outermost first. `mirror` makes several items of one statement.
fn levels(w: &World, item: u32) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for i in w.path(w.written(item)) {
        let s = w.items[i as usize].span.start;
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// The first click takes the whole thing, the next one on the same spot goes a level deeper.
fn next_pick(w: &World, item: u32, now: Option<u32>) -> Option<u32> {
    let levels = levels(w, item);
    let k = now.and_then(|n| levels.iter().position(|l| *l == n)).map_or(0, |k| (k + 1) % levels.len());
    levels.get(k).copied()
}

/// The space in which the `at` of item `i` is written, for the copy of it that holds `leaf`.
fn place_of_at(w: &World, leaf: u32, i: u32) -> Affine3A {
    let up = w.items[i as usize].parent.map_or(Affine3A::IDENTITY, |p| w.to_world(p));
    // `mirror` makes a pair: moving the reflected half moves the original the other way
    if let What::Group(kids) = &w.items[i as usize].what
        && let [a, b] = kids[..]
        && w.items[a as usize].span == w.items[i as usize].span
        && w.path(leaf).contains(&b)
    {
        return up * w.items[b as usize].place * w.items[a as usize].place.inverse();
    }
    up
}

fn named(s: &Scene, label: &str) -> Option<u32> {
    fn walk(stmts: &[lepka_core::ast::Stmt], label: &str) -> Option<u32> {
        use lepka_core::ast::Stmt::*;
        stmts.iter().find_map(|s| match s {
            Node(n) if n.label.as_deref() == Some(label) => Some(n.span.start),
            Node(n) => walk(n.body.as_deref()?, label),
            Shape { body, .. } | For { body, .. } => walk(body, label),
            If { yes, no, .. } => walk(yes, label).or_else(|| walk(no, label)),
            _ => None,
        })
    }
    walk(&s.stmts, label)
}
