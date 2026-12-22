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

fn ffmpeg(out: &Path, (w, h): (u32, u32), fps: f64, clear: bool) -> std::io::Result<Child> {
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
    /// Each frame is drawn twice, on black and on white, to find out what is see-through.
    twice: bool,
    /// A scene without its own camera is filmed from one place.
    still: Option<Camera>,
}

/// The size asked for, or the one the scene is made for.
pub fn size_of(o: &Opts, w: &World, usual: (u32, u32)) -> (u32, u32) {
    o.size.or(w.finish.size).unwrap_or(usual)
}

impl<'a> Plan<'a> {
    pub fn new(s: &'a Opened, o: &'a Opts) -> Result<Plan<'a>, String> {
        let first = s.at(0.0, &o.knobs)?;
        let fps = o.fps.unwrap_or(first.fps);
        let (w, h) = size_of(o, &first, (960, 540));
        // video codecs want even sizes
        let size = (w & !1, h & !1);
        let all = (first.length * fps).round().max(1.0) as u32;
        let (from, to) = o.part.map_or((0, all), |(a, b)| (((a * fps).round() as u32).min(all - 1), ((b * fps).round() as u32).min(all)));
        let frames = to.saturating_sub(from).max(1);
        let shutter = if o.blur { first.finish.shutter as f64 } else { 0.0 };
        let still = match first.camera {
            Some(_) => None,
            None => Some(camera(s, &Stage::new(first, 8), o, size.0 as f32 / size.1 as f32)?),
        };
        Ok(Plan { s, o, size, asked: (w, h), fps, frames, first: from, shutter, twice: o.clear, still })
    }

    /// How many pictures all frames take.
    fn turns(&self) -> u32 {
        self.frames * (1 + u32::from(self.twice))
    }

    /// Which frame picture `i` is for, and what is behind it.
    fn turn(&self, i: u32) -> (u32, Option<f32>) {
        if self.twice { (i / 2, Some((i % 2) as f32)) } else { (i, None) }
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
const RAYS: u32 = 4;

/// A frame, ready to be drawn.
pub type Ready = Vec<(Stage, Camera)>;

pub fn ready(p: &Plan, i: u32, live: bool) -> Result<Ready, String> {
    let (i, bare) = p.turn(i);
    let mut worlds = p.moments(i)?;
    worlds.iter_mut().for_each(|w| w.finish.bare = bare);
    let cells = cells_for(&worlds[0], live || (worlds.len() > 1 && p.o.fine.is_none()));
    Stage::moments(worlds, cells, live)
        .into_iter()
        .map(|s| {
            let cam = p.camera(&s)?;
            Ok((s, cam))
        })
        .collect()
}

/// A frame drawn by the processor.
pub fn by_processor(p: &Plan, i: u32) -> Result<Picture, String> {
    let ready = ready(p, i, false)?;
    let moments: Vec<Moment> = ready.iter().map(|(stage, cam)| Moment { stage, cam: *cam }).collect();
    let (w, h) = p.size;
    Ok(match p.o.fine {
        Some(rays) => film::fine(&moments, w, h, rays, p.turn(i).0 + 1),
        None => film::frame(&moments, w, h, RAYS, p.turn(i).0 + 1),
    })
}

/// Frames drawn by the graphics card. While it draws some, the processor's cores
/// prepare the next ones.
pub fn by_card(p: &Plan, card: &mut Card, frames: std::ops::Range<u32>, mut take: impl FnMut(u32, Vec<[u8; 3]>) -> Done) -> Done {
    let group = (rayon::current_num_threads() as u32).clamp(2, 8);
    let (send, get) = std::sync::mpsc::sync_channel::<Vec<(u32, Result<Ready, String>)>>(1);
    std::thread::scope(|s| {
        let all = frames.clone();
        s.spawn(move || {
            let mut at = all.start;
            while at < all.end {
                let end = (at + group).min(all.end);
                let list = (at..end).into_par_iter().map(|i| (i, ready(p, i, true))).collect();
                if send.send(list).is_err() {
                    return;
                }
                at = end;
            }
        });
        let mut done = frames.start;
        for list in get {
            for (i, r) in list {
                if let Some(rgb) = card.draw(&r?, p.size, RAYS, p.turn(i).0 + 1) {
                    take(done, rgb)?;
                    done += 1;
                }
            }
        }
        while let Some(rgb) = card.take() {
            take(done, rgb)?;
            done += 1;
        }
        Ok(())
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
enum Sink {
    Video(Child),
    Animated(Vec<Vec<u8>>),
    /// One file a frame.
    Folder(PathBuf),
}

pub fn movie(s: &Opened, o: &Opts) -> Done {
    let p = Plan::new(s, o)?;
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
    let path = out_path(s, o, if o.clear { "mov" } else { "mp4" });
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if o.clear && ext == "mp4" {
        return Err(tr!("в .mp4 прозрачного фона не бывает: -o ролик.mov или папка, -o кадры/", "an .mp4 cannot be see-through: -o clip.mov or a folder, -o frames/"));
    }
    let folder = ext.is_empty();
    if let Some(dir) = Some(if folder { &*path } else { path.parent().unwrap_or(Path::new("")) }).filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut sink = if folder {
        Sink::Folder(path.clone())
    } else if ext == "png" {
        Sink::Animated(Vec::new())
    } else {
        Sink::Video(ffmpeg(&path, p.size, p.fps, o.clear).map_err(|_| {
            tr!(
                "для .{} нужна программа ffmpeg, а её нет. Без неё можно так: -o ролик.png",
                "a .{} needs the program ffmpeg, which is not installed. Without it: -o clip.png",
                ext
            )
        })?)
    };
    let start = std::time::Instant::now();
    let (w, h) = p.size;
    let mut black = None;
    let mut take = |i: u32, rgb: Vec<[u8; 3]>| -> Done {
        let (i, bare) = p.turn(i);
        let mut data = rgb;
        let clear = match bare {
            Some(0.0) => {
                black = Some(data);
                return Ok(());
            }
            Some(_) => {
                let pic = |rgb| Picture { w, h, rgb, ids: Vec::new() };
                Some(pic(black.take().unwrap()).cut_out(&pic(std::mem::take(&mut data))))
            }
            None => None,
        };
        let bytes = clear.as_ref().map_or(data.as_flattened(), |c| c.as_flattened());
        match &mut sink {
            Sink::Video(c) => c.stdin.as_mut().unwrap().write_all(bytes).map_err(|e| format!("ffmpeg: {e}"))?,
            Sink::Animated(all) => all.push(bytes.to_vec()),
            Sink::Folder(dir) => {
                let png = clear.as_ref().map_or_else(|| Picture { w, h, rgb: std::mem::take(&mut data), ids: Vec::new() }.png(), |c| Picture::png_clear(c, w, h));
                std::fs::write(dir.join(format!("{:05}.png", i)), png).map_err(|e| e.to_string())?;
            }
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
    let done = || println!("{}", tr!("Записал {}", "Wrote {}", path.display()));
    match sink {
        Sink::Video(mut c) => {
            drop(c.stdin.take());
            if !c.wait().map_err(|e| e.to_string())?.success() {
                return Err(tr!("ffmpeg не смог записать {}", "ffmpeg could not write {}", path.display()));
            }
            done();
            Ok(())
        }
        Sink::Animated(all) => save(&path, &animated(&all, p.size, p.fps, o.clear)?),
        Sink::Folder(_) => {
            done();
            Ok(())
        }
    }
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
