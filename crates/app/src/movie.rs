//! Clips. Every frame is a few moments put together, see `film` in the core.

use crate::{Done, Opened, Opts, camera, out_path, save};
use lepka_core::film::{self, Moment};
use lepka_core::render::{Picture, Stage, cells_for};
use lepka_core::tr;
use lepka_core::world::{Camera, World};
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
    pub fps: f64,
    pub frames: u32,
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
        let frames = (first.length * fps).round().max(1.0) as u32;
        let shutter = if o.blur { first.finish.shutter as f64 } else { 0.0 };
        let still = match first.camera {
            Some(_) => None,
            None => Some(camera(s, &Stage::new(first, 8), o, size.0 as f32 / size.1 as f32)?),
        };
        Ok(Plan { s, o, size, fps, frames, shutter, still })
    }

    pub fn camera(&self, stage: &Stage) -> Result<Camera, String> {
        match self.still {
            Some(c) => Ok(c),
            None => camera(self.s, stage, self.o, self.size.0 as f32 / self.size.1 as f32),
        }
    }

    /// The moments that make up frame `i`: one when nothing moves, more the faster it goes.
    pub fn moments(&self, i: u32) -> Result<Vec<World>, String> {
        let t = i as f64 / self.fps;
        let first = self.s.at(t, &self.o.knobs)?;
        if self.shutter <= 0.0 {
            return Ok(vec![first]);
        }
        let open = self.shutter / self.fps;
        let last = self.s.at(t + open, &self.o.knobs)?;
        let eye = |w: &World| self.still.or(w.camera).unwrap_or(Camera { from: glam::Vec3::Z, look: glam::Vec3::ZERO, lens: 45.0 });
        let n = film::moments_for(film::travel(&first, &eye(&first), &last, &eye(&last), self.size.0, self.size.1));
        let mut out = vec![first];
        for k in 1..n {
            out.push(self.s.at(t + open * k as f64 / n as f64, &self.o.knobs)?);
        }
        Ok(out)
    }
}

/// A frame drawn by the processor.
pub fn by_processor(p: &Plan, i: u32) -> Result<Picture, String> {
    let worlds = p.moments(i)?;
    let live = worlds.len() > 1 && p.o.fine.is_none();
    let cells = cells_for(&worlds[0], live);
    let stages = Stage::moments(worlds, cells);
    let moments = stages.iter().map(|s| Ok(Moment { stage: s, cam: p.camera(s)? })).collect::<Result<Vec<_>, String>>()?;
    let (w, h) = p.size;
    Ok(match p.o.fine {
        Some(rays) => film::fine(&moments, w, h, rays, i + 1),
        None => film::frame(&moments, w, h, 4, i + 1),
    })
}

/// Where finished frames go.
enum Sink {
    Video(Child),
    Animated(Vec<Vec<[u8; 3]>>),
}

pub fn movie(s: &Opened, o: &Opts) -> Done {
    let p = Plan::new(s, o)?;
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
        if i == 0 || (i + 1) % 10 == 0 || i + 1 == p.frames {
            eprint!("\r{}", tr!("кадр {} из {}, {:.0} с ", "frame {} of {}, {:.0} s ", i + 1, p.frames, start.elapsed().as_secs_f32()));
        }
        Ok(())
    };
    for i in 0..p.frames {
        take(i, by_processor(&p, i)?.rgb)?;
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
