//! Clips. Every frame is a few moments put together, see `film` in the core.

use crate::gpu::card::Card;
use crate::{Done, Opened, Opts, camera, out_path, save};
use lepka_core::film::{self, Moment};
use lepka_core::render::{Picture, Stage, cells_for};
use lepka_core::tr;
use lepka_core::world::{Camera, World};
use rayon::prelude::*;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

pub fn ffmpeg(out: &Path, (w, h): (u32, u32), fps: f64, clear: bool) -> std::io::Result<Child> {
    let mut c = Command::new("ffmpeg");
    c.args(["-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", if clear { "rgba" } else { "rgb24" }])
        .args(["-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"]);
    if clear {
        // what video editors take with a see-through background
        return c
            .args(["-vf", "scale=out_color_matrix=bt709:out_range=tv:flags=accurate_rnd+full_chroma_int,format=yuva444p10le"])
            .args(["-c:v", "prores_ks", "-profile:v", "4444", "-alpha_bits", "16", "-vendor", "apl0"])
            .args(["-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-an"])
            .arg(out)
            .stdin(Stdio::piped())
            .spawn();
    }
    // players expect these for sRGB pictures; without them colours shift
    c.args(["-vf", "scale=out_color_matrix=bt709:out_range=tv:flags=accurate_rnd+full_chroma_int,format=yuv420p"])
        .args(["-c:v", "libx264", "-profile:v", "high", "-crf", "15", "-preset", "medium", "-g", &(fps.round().max(1.0)).to_string()])
        .args(["-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"])
        .args(["-movflags", "+faststart", "-an"])
        .arg(out)
        .stdin(Stdio::piped())
        .spawn()
}

/// One of the pictures that together make a frame.
#[derive(Clone, Copy, PartialEq)]
pub enum Pass {
    /// The scene as it is.
    Whole,
    /// On black and on white: together they tell what is see-through.
    Black,
    White,
    /// The same without the light that is only added to what is behind it.
    DarkBlack,
    DarkWhite,
}

impl Pass {
    pub fn of(o: &Opts) -> &'static [Pass] {
        match (o.clear, &o.light) {
            (_, Some(_)) => &[Pass::DarkBlack, Pass::DarkWhite, Pass::Black],
            (true, None) => &[Pass::Black, Pass::White],
            _ => &[Pass::Whole],
        }
    }
    /// Get a scene ready for it.
    pub fn set(self, w: &mut World) {
        w.finish.bare = match self {
            Pass::Whole => None,
            Pass::Black | Pass::DarkBlack => Some(0.0),
            Pass::White | Pass::DarkWhite => Some(1.0),
        };
        if matches!(self, Pass::DarkBlack | Pass::DarkWhite) {
            w.unlight();
        }
    }
}

/// A finished frame, or what of it goes into one file.
pub enum Frame {
    Plain(Vec<[u8; 3]>),
    Clear(Vec<[u8; 4]>),
}

impl Frame {
    fn bytes(&self) -> &[u8] {
        match self {
            Frame::Plain(v) => v.as_flattened(),
            Frame::Clear(v) => v.as_flattened(),
        }
    }
    pub fn png(self, (w, h): (u32, u32)) -> Vec<u8> {
        match self {
            Frame::Plain(rgb) => Picture { w, h, rgb, ids: Vec::new() }.png(),
            Frame::Clear(c) => Picture::png_clear(&c, w, h),
        }
    }
}

/// Put the pictures of a frame together: the frame and, if asked for, its light apart.
pub fn join(mut all: Vec<Vec<[u8; 3]>>) -> (Frame, Option<Frame>) {
    let lit = (all.len() == 3).then(|| all.pop().unwrap());
    if all.len() == 1 {
        return (Frame::Plain(all.pop().unwrap()), None);
    }
    let light = lit.map(|l| Frame::Plain(l.iter().zip(&all[0]).map(|(a, b)| [0, 1, 2].map(|k| a[k].saturating_sub(b[k]))).collect()));
    let pic = |rgb| Picture { w: 0, h: 0, rgb, ids: Vec::new() };
    let white = pic(all.pop().unwrap());
    (Frame::Clear(pic(all.pop().unwrap()).cut_out(&white)), light)
}

/// Light laid over other video as paint is right on black only: say so.
pub fn warn_light(s: &Opened, o: &Opts, length: f64) {
    if o.clear && o.light.is_none() && (0..12).any(|k| s.at(length * k as f64 / 12.0, &o.knobs).is_ok_and(|w| w.has_light())) {
        eprintln!(
            "{}",
            tr!(
                "В сцене есть свет (light, spark, hoop или ореол от glow). Без фона он сохраняется краской и на светлом видео\nбудет заметен. Чтобы лёг как свет, запиши его отдельно: --light свет.mp4, и наложи в режиме «сложение».",
                "The scene has light in it (light, spark, hoop or the halo of glow). With nothing behind, it is kept as paint and will\nshow on bright video. To lay it as light, write it apart: --light light.mp4, and blend it with \"add\"."
            )
        );
    }
}

/// What stays the same for all frames of a clip.
pub struct Plan<'a> {
    pub s: &'a Opened,
    pub o: &'a Opts,
    pub size: (u32, u32),
    /// The size before it was made even.
    asked: (u32, u32),
    pub fps: f64,
    pub frames: u32,
    /// The first frame to draw.
    first: u32,
    shutter: f64,
    /// The pictures each frame takes.
    passes: &'static [Pass],
    /// A scene without its own camera is filmed from one place.
    still: Option<Camera>,
}

/// The size asked for, or the one the scene is made for.
pub fn size_of(o: &Opts, w: &World, usual: (u32, u32)) -> (u32, u32) {
    o.size.or(w.finish.size).unwrap_or(usual)
}

impl<'a> Plan<'a> {
    /// `even`: the clip goes into a video, and those have even sizes only.
    pub fn new(s: &'a Opened, o: &'a Opts, even: bool) -> Result<Plan<'a>, String> {
        let first = s.at(0.0, &o.knobs)?;
        let fps = o.fps.unwrap_or(first.fps);
        let (w, h) = size_of(o, &first, (960, 540));
        let size = if even { (w & !1, h & !1) } else { (w, h) };
        let all = (first.length * fps).round().max(1.0) as u32;
        let (from, to) = o.part.map_or((0, all), |(a, b)| (((a * fps).round() as u32).min(all - 1), ((b * fps).round() as u32).min(all)));
        let frames = to.saturating_sub(from).max(1);
        let shutter = if o.blur { first.finish.shutter as f64 } else { 0.0 };
        let still = match first.camera {
            Some(_) => None,
            None => Some(camera(s, &Stage::new(first, 8), o, size.0 as f32 / size.1 as f32)?),
        };
        Ok(Plan { s, o, size, asked: (w, h), fps, frames, first: from, shutter, passes: Pass::of(o), still })
    }

    /// How many pictures all frames take.
    fn turns(&self) -> u32 {
        self.frames * self.passes.len() as u32
    }

    /// Which frame picture `i` is for, and which of its pictures it is.
    fn turn(&self, i: u32) -> (u32, Pass) {
        let n = self.passes.len() as u32;
        (i / n, self.passes[(i % n) as usize])
    }

    pub fn camera(&self, stage: &Stage) -> Result<Camera, String> {
        match self.still {
            Some(c) => Ok(c),
            None => camera(self.s, stage, self.o, self.size.0 as f32 / self.size.1 as f32),
        }
    }

    /// The moments that make up frame `i`: one when nothing moves, more the faster it goes.
    pub fn moments(&self, i: u32) -> Result<Vec<World>, String> {
        let t = (self.first + i) as f64 / self.fps;
        let first = self.s.at(t, &self.o.knobs)?;
        if self.shutter <= 0.0 {
            return Ok(vec![first]);
        }
        let open = self.shutter / self.fps;
        let last = self.s.at(t + open, &self.o.knobs)?;
        let eye = |w: &World| self.still.or(w.camera).unwrap_or(Camera { from: glam::Vec3::Z, look: glam::Vec3::ZERO, lens: 45.0 });
        let n = film::moments_for(film::travel(&first, &eye(&first), &last, &eye(&last), self.size.0, self.size.1));
        let mut out = vec![first];
        let rest: Result<Vec<World>, String> = (1..n).into_par_iter().map(|k| self.s.at(t + open * k as f64 / n as f64, &self.o.knobs)).collect();
        out.extend(rest?);
        Ok(out)
    }
}

/// Rays through every edge.
pub const RAYS: u32 = 4;

/// A frame, ready to be drawn.
pub type Ready = Vec<(Stage, Camera)>;

fn ready(p: &Plan, i: u32) -> Result<Ready, String> {
    let (i, pass) = p.turn(i);
    let mut worlds = p.moments(i)?;
    worlds.iter_mut().for_each(|w| pass.set(w));
    let cells = cells_for(&worlds[0], worlds.len() > 1 && p.o.fine.is_none());
    Stage::moments(worlds, cells, false)
        .into_iter()
        .map(|s| {
            let cam = p.camera(&s)?;
            Ok((s, cam))
        })
        .collect()
}

/// Several pictures in a row for the graphics card, starting with `at`.
pub fn ready_all(p: &Plan, at: std::ops::Range<u32>) -> Vec<Result<Ready, String>> {
    // the pictures of one frame differ in what is behind it alone
    let worlds: Vec<Result<Vec<World>, String>> = at
        .clone()
        .into_par_iter()
        .map(|i| {
            let (i, pass) = p.turn(i);
            let mut w = p.moments(i)?;
            w.iter_mut().for_each(|w| pass.set(w));
            Ok(w)
        })
        .collect();
    let (good, bad): (Vec<_>, Vec<_>) = worlds.into_iter().partition(|w| w.is_ok());
    // frames up to the first mistake come out, then the mistake
    let with_cameras = |s: Vec<Stage>| s.into_iter().map(|s| p.camera(&s).map(|c| (s, c))).collect();
    Stage::frames(good.into_iter().flatten().collect()).into_iter().map(with_cameras).chain(bad.into_iter().map(|b| Err(b.err().unwrap()))).collect()
}

/// A frame drawn by the processor.
pub fn by_processor(p: &Plan, i: u32) -> Result<Picture, String> {
    let ready = ready(p, i)?;
    let moments: Vec<Moment> = ready.iter().map(|(stage, cam)| Moment { stage, cam: *cam }).collect();
    let (w, h) = p.size;
    Ok(match p.o.fine {
        Some(rays) => film::fine(&moments, w, h, rays, p.turn(i).0 + 1),
        None => film::frame(&moments, w, h, RAYS, p.turn(i).0 + 1),
    })
}

/// Where the time of a clip went, in seconds. The first three follow one another.
#[derive(Default)]
pub struct Spent {
    /// The card had nothing to draw: the processor was still at it.
    pub unready: f64,
    /// Handing frames over to the card.
    pub handing: f64,
    /// We waited for the card.
    pub drawing: f64,
    /// Finished frames going out.
    pub taking: f64,
}

/// Frames drawn by the graphics card. While it draws some, the processor's cores
/// prepare the next ones.
pub fn by_card(p: &Plan, card: &mut Card, frames: std::ops::Range<u32>, mut take: impl FnMut(u32, Vec<[u8; 3]>) -> Done) -> Result<Spent, String> {
    let group = (rayon::current_num_threads() as u32).clamp(2, 8);
    let (send, get) = std::sync::mpsc::sync_channel::<Vec<(u32, Result<Ready, String>)>>(1);
    std::thread::scope(|s| {
        let all = frames.clone();
        s.spawn(move || {
            let mut at = all.start;
            while at < all.end {
                let end = (at + group).min(all.end);
                let list = (at..end).zip(ready_all(p, at..end)).collect();
                if send.send(list).is_err() {
                    return;
                }
                at = end;
            }
        });
        let mut done = frames.start;
        let mut spent = Spent::default();
        let waited = card.waited;
        let mut clock = Instant::now();
        let mut lap = |to: &mut f64| *to += std::mem::replace(&mut clock, Instant::now()).elapsed().as_secs_f64();
        for list in get {
            lap(&mut spent.unready);
            for (i, r) in list {
                let out = card.draw(&r?, p.size, RAYS, p.turn(i).0 + 1);
                lap(&mut spent.handing);
                if let Some(rgb) = out {
                    take(done, rgb)?;
                    done += 1;
                    lap(&mut spent.taking);
                }
            }
        }
        while let Some(rgb) = card.take() {
            lap(&mut spent.handing);
            take(done, rgb)?;
            done += 1;
            lap(&mut spent.taking);
        }
        spent.drawing = (card.waited - waited).as_secs_f64();
        spent.handing -= spent.drawing;
        Ok(spent)
    })
}

/// The card to draw with: a real one if there is one, unless the person chose.
pub fn pick_card(o: &Opts) -> Result<Option<Card>, String> {
    if o.fine.is_some() || o.card == Some(false) {
        return Ok(None);
    }
    match Card::open() {
        Ok(c) if c.real || o.card == Some(true) => Ok(Some(c)),
        Err(e) if o.card == Some(true) => Err(e),
        _ => Ok(None),
    }
}

/// Where finished frames go.
enum Kind {
    Video(Child),
    Animated(Vec<Vec<u8>>),
    /// One file a frame.
    Folder,
}

struct Sink {
    path: PathBuf,
    kind: Kind,
    size: (u32, u32),
    fps: f64,
    clear: bool,
}

fn ending(path: &Path) -> &str {
    // `cuts/0.5-1.2/` is a folder too
    if path.to_string_lossy().ends_with(['/', '\\']) {
        return "";
    }
    path.extension().and_then(|e| e.to_str()).unwrap_or("")
}

impl Sink {
    fn open(path: &Path, size: (u32, u32), fps: f64, clear: bool) -> Result<Sink, String> {
        let ext = ending(path);
        if clear && ext == "mp4" {
            return Err(tr!("в .mp4 прозрачного фона не бывает: -o ролик.mov или папка, -o кадры/", "an .mp4 cannot be see-through: -o clip.mov or a folder, -o frames/"));
        }
        let folder = ext.is_empty();
        if let Some(dir) = Some(if folder { path } else { path.parent().unwrap_or(Path::new("")) }).filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let kind = if folder {
            Kind::Folder
        } else if ext == "png" {
            Kind::Animated(Vec::new())
        } else {
            Kind::Video(ffmpeg(path, size, fps, clear).map_err(|_| {
                tr!(
                    "для .{} нужна программа ffmpeg, а её нет. Без неё можно так: -o ролик.png",
                    "a .{} needs the program ffmpeg, which is not installed. Without it: -o clip.png",
                    ext
                )
            })?)
        };
        Ok(Sink { path: path.into(), kind, size, fps, clear })
    }

    fn take(&mut self, i: u32, f: Frame) -> Done {
        match &mut self.kind {
            Kind::Video(c) => c.stdin.as_mut().unwrap().write_all(f.bytes()).map_err(|e| format!("ffmpeg: {e}")),
            Kind::Animated(all) => {
                all.push(f.bytes().to_vec());
                Ok(())
            }
            Kind::Folder => std::fs::write(self.path.join(format!("{i:05}.png")), f.png(self.size)).map_err(|e| e.to_string()),
        }
    }

    fn close(self) -> Done {
        match self.kind {
            Kind::Animated(all) => return save(&self.path, &animated(&all, self.size, self.fps, self.clear)?),
            Kind::Folder => {}
            Kind::Video(mut c) => {
                drop(c.stdin.take());
                if !c.wait().map_err(|e| e.to_string())?.success() {
                    return Err(tr!("ffmpeg не смог записать {}", "ffmpeg could not write {}", self.path.display()));
                }
            }
        }
        println!("{}", tr!("Записал {}", "Wrote {}", self.path.display()));
        Ok(())
    }
}

pub fn movie(s: &Opened, o: &Opts) -> Done {
    let path = out_path(s, o, if o.clear { "mov" } else { "mp4" });
    let video = |p: &Path| !matches!(ending(p), "" | "png");
    let p = Plan::new(s, o, video(&path) || o.light.as_deref().is_some_and(video))?;
    if p.asked != p.size {
        eprintln!(
            "{}",
            tr!(
                "Видео бывает только чётного размера: вместо {}x{} будет {}x{}, крайняя полоска в одну точку срезана.",
                "Videos have even sizes only: {}x{} becomes {}x{}, one line of dots at the edge is cut off.",
                p.asked.0, p.asked.1, p.size.0, p.size.1
            )
        );
    }
    warn_light(s, o, p.frames as f64 / p.fps);
    let mut sink = Sink::open(&path, p.size, p.fps, o.clear)?;
    let mut light = o.light.as_ref().map(|l| Sink::open(l, p.size, p.fps, false)).transpose()?;
    let start = Instant::now();
    let mut parts = Vec::new();
    let mut take = |i: u32, rgb: Vec<[u8; 3]>| -> Done {
        parts.push(rgb);
        if parts.len() < p.passes.len() {
            return Ok(());
        }
        let i = p.turn(i).0;
        let (frame, lit) = join(std::mem::take(&mut parts));
        sink.take(i, frame)?;
        if let (Some(s), Some(l)) = (&mut light, lit) {
            s.take(i, l)?;
        }
        if i % 10 == 9 || i == 0 || i + 1 == p.frames {
            eprint!("\r{}", tr!("кадр {} из {}, {:.0} с ", "frame {} of {}, {:.0} s ", i + 1, p.frames, start.elapsed().as_secs_f32()));
        }
        Ok(())
    };
    match pick_card(o)? {
        Some(mut card) => {
            eprintln!("{}", tr!("Рисует видеокарта: {}", "Drawn by the graphics card: {}", card.name));
            by_card(&p, &mut card, 0..p.turns(), &mut take)?;
        }
        None => {
            for i in 0..p.turns() {
                take(i, by_processor(&p, i)?.rgb)?;
            }
        }
    }
    eprintln!();
    sink.close()?;
    light.map_or(Ok(()), Sink::close)
}

fn animated(all: &[Vec<u8>], (w, h): (u32, u32), fps: f64, clear: bool) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(if clear { png::ColorType::Rgba } else { png::ColorType::Rgb });
    e.set_depth(png::BitDepth::Eight);
    e.set_animated(all.len() as u32, 0).map_err(|e| e.to_string())?;
    e.set_frame_delay(1000, (fps * 1000.0) as u16).map_err(|e| e.to_string())?;
    let mut w = e.write_header().map_err(|e| e.to_string())?;
    for f in all {
        w.write_image_data(f).map_err(|e| e.to_string())?;
    }
    w.finish().map_err(|e| e.to_string())?;
    Ok(out)
}
