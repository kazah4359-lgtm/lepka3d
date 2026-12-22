//! Clips. Frames are computed one after another, all processor cores on each.

use crate::{Done, Opened, Opts, camera, draw, out_path, save};
use lepka_core::render::{Stage, cells_for};
use lepka_core::tr;
use std::io::Write;
use std::process::{Child, Command, Stdio};

fn ffmpeg(out: &std::path::Path, (w, h): (u32, u32), fps: f64) -> std::io::Result<Child> {
    Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24"])
        .args(["-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"])
        // players expect these for sRGB pictures; without them colours shift
        .args(["-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p"])
        .args(["-c:v", "libx264", "-crf", "16", "-preset", "slow", "-movflags", "+faststart"])
        .args(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "iec61966-2-1"])
        .arg(out)
        .stdin(Stdio::piped())
        .spawn()
}

pub fn movie(s: &Opened, o: &Opts) -> Done {
    let first = s.at(0.0, &o.knobs)?;
    let fps = o.fps.unwrap_or(first.fps);
    let frames = (first.length * fps).round().max(1.0) as u32;
    let (w, h) = o.size.unwrap_or((960, 540));
    // video codecs want even sizes
    let size = (w & !1, h & !1);
    let path = out_path(s, o, "mp4");
    let animated_png = path.extension().is_some_and(|e| e == "png");
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut pipe = if animated_png {
        None
    } else {
        Some(ffmpeg(&path, size, fps).map_err(|_| {
            tr!(
                "для .mp4 нужна программа ffmpeg, а её нет. Без неё можно так: -o ролик.png",
                "an .mp4 needs the program ffmpeg, which is not installed. Without it: -o clip.png"
            )
        })?)
    };
    let mut kept = Vec::new();
    let aspect = size.0 as f32 / size.1 as f32;
    let still = {
        // a scene without its own camera is filmed from one place
        let own = first.camera.is_some();
        let stage = Stage::new(first, 8);
        (!own).then(|| camera(s, &stage, o, aspect)).transpose()?
    };
    let start = std::time::Instant::now();
    for i in 0..frames {
        let world = s.at(i as f64 / fps, &o.knobs)?;
        let cells = cells_for(&world, false);
        let stage = Stage::new(world, cells);
        let cam = match still {
            Some(c) => c,
            None => camera(s, &stage, o, aspect)?,
        };
        let p = draw(&stage, &cam, size, o.fine, i + 1);
        match &mut pipe {
            Some(c) => c.stdin.as_mut().unwrap().write_all(p.rgb.as_flattened()).map_err(|e| format!("ffmpeg: {e}"))?,
            None => kept.push(p.rgb),
        }
        if i == 0 || (i + 1) % 10 == 0 || i + 1 == frames {
            eprint!("\r{}", tr!("кадр {} из {}, {:.0} с ", "frame {} of {}, {:.0} s ", i + 1, frames, start.elapsed().as_secs_f32()));
        }
    }
    eprintln!();
    if let Some(mut c) = pipe {
        drop(c.stdin.take());
        let ok = c.wait().map_err(|e| e.to_string())?.success();
        if !ok {
            return Err(tr!("ffmpeg не смог записать {}", "ffmpeg could not write {}", path.display()));
        }
        println!("{}", tr!("Записал {}", "Wrote {}", path.display()));
        return Ok(());
    }
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, size.0, size.1);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.set_animated(frames, 0).map_err(|e| e.to_string())?;
    e.set_frame_delay(1000, (fps * 1000.0) as u16).map_err(|e| e.to_string())?;
    let mut w = e.write_header().map_err(|e| e.to_string())?;
    for f in kept {
        w.write_image_data(f.as_flattened()).map_err(|e| e.to_string())?;
    }
    w.finish().map_err(|e| e.to_string())?;
    save(&path, &out)
}
