//! Clips. Every frame is a few moments put together, see `film` in the core.

use crate::gpu::card::Card;
use crate::{Done, Opened, Opts, camera, out_path, save};
use lepka_core::film::{self, Moment};
use lepka_core::render::{Picture, Stage, cells_for};
use lepka_core::tr;
use lepka_core::world::{Camera, World};
use rayon::prelude::*;
use std::io::Write;
use std::process::{Child, Command, Stdio};

fn ffmpeg(out: &std::path::Path, (w, h): (u32, u32), fps: f64) -> std::io::Result<Child> {
    Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24"])
        .args(["-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"])
        // players expect these for sRGB pictures; without them colours shift
        .args(["-vf", "scale=out_color_matrix=bt709:out_range=tv:flags=accurate_rnd+full_chroma_int,format=yuv420p"])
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
        Ok(Plan { s, o, size, asked: (w, h), fps, frames, first: from, shutter, still })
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
    let worlds = p.moments(i)?;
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
        Some(rays) => film::fine(&moments, w, h, rays, i + 1),
        None => film::frame(&moments, w, h, RAYS, i + 1),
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
                if let Some(rgb) = card.draw(&r?, p.size, RAYS, i + 1) {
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
    Animated(Vec<Vec<[u8; 3]>>),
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
    let path = out_path(s, o, "mp4");
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut sink = if path.extension().is_some_and(|e| e == "png") {
        Sink::Animated(Vec::new())
    } else {
        Sink::Video(ffmpeg(&path, p.size, p.fps).map_err(|_| {
            tr!(
                "для .mp4 нужна программа ffmpeg, а её нет. Без неё можно так: -o ролик.png",
                "an .mp4 needs the program ffmpeg, which is not installed. Without it: -o clip.png"
            )
        })?)
    };
    let start = std::time::Instant::now();
    let mut take = |i: u32, rgb: Vec<[u8; 3]>| -> Done {
        match &mut sink {
            Sink::Video(c) => c.stdin.as_mut().unwrap().write_all(rgb.as_flattened()).map_err(|e| format!("ffmpeg: {e}"))?,
            Sink::Animated(all) => all.push(rgb),
        }
        if i % 10 == 9 || i == 0 || i + 1 == p.frames {
            eprint!("\r{}", tr!("кадр {} из {}, {:.0} с ", "frame {} of {}, {:.0} s ", i + 1, p.frames, start.elapsed().as_secs_f32()));
        }
        Ok(())
    };
    match pick_card(o)? {
        Some(mut card) => {
            eprintln!("{}", tr!("Рисует видеокарта: {}", "Drawn by the graphics card: {}", card.name));
            by_card(&p, &mut card, 0..p.frames, &mut take)?;
        }
        None => {
            for i in 0..p.frames {
                take(i, by_processor(&p, i)?.rgb)?;
            }
        }
    }
    eprintln!();
    match sink {
        Sink::Video(mut c) => {
            drop(c.stdin.take());
            if !c.wait().map_err(|e| e.to_string())?.success() {
                return Err(tr!("ffmpeg не смог записать {}", "ffmpeg could not write {}", path.display()));
            }
            println!("{}", tr!("Записал {}", "Wrote {}", path.display()));
            Ok(())
        }
        Sink::Animated(all) => save(&path, &animated(&all, p.size, p.fps)?),
    }
}

fn animated(all: &[Vec<[u8; 3]>], (w, h): (u32, u32), fps: f64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.set_animated(all.len() as u32, 0).map_err(|e| e.to_string())?;
    e.set_frame_delay(1000, (fps * 1000.0) as u16).map_err(|e| e.to_string())?;
    let mut w = e.write_header().map_err(|e| e.to_string())?;
    for f in all {
        w.write_image_data(f.as_flattened()).map_err(|e| e.to_string())?;
    }
    w.finish().map_err(|e| e.to_string())?;
    Ok(out)
}
