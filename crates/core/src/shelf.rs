//! Picture files a scene uses. Each is read once and kept ready to be drawn at
//! any size, together with blurred outlines for its shadow.

use crate::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub start: u32,
    pub w: u32,
    pub h: u32,
}

/// Colours are stored already multiplied by how solid they are, four bytes a dot.
#[derive(Debug)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub dots: Vec<u32>,
    /// Each half the size of the one before.
    pub levels: Vec<Level>,
    /// The outline blurred more and more: level `k` by `SOFT * 2^k` dots of the
    /// picture. They reach `MARGIN` own dots over the picture's edge.
    pub soft: Vec<Level>,
}

pub const SOFT: f32 = 1.5;
pub const MARGIN: u32 = 5;

pub fn unpack(v: u32) -> [f32; 4] {
    v.to_le_bytes().map(|b| b as f32 / 255.0)
}

fn pack(v: [f32; 4]) -> u32 {
    u32::from_le_bytes(v.map(|b| (b * 255.0 + 0.5) as u8))
}

impl Image {
    /// `rgba`: four bytes a dot, colours not multiplied, rows from the top.
    pub fn new(w: u32, h: u32, rgba: &[u8]) -> Image {
        let dots: Vec<[f32; 4]> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let a = c[3] as f32 / 255.0;
                [c[0] as f32 / 255.0 * a, c[1] as f32 / 255.0 * a, c[2] as f32 / 255.0 * a, a]
            })
            .collect();
        let mut out = Image { w, h, dots: Vec::new(), levels: Vec::new(), soft: Vec::new() };
        let mut keep = |list: &mut Vec<Level>, w: u32, h: u32, d: &[[f32; 4]]| {
            list.push(Level { start: out.dots.len() as u32, w, h });
            out.dots.extend(d.iter().map(|v| pack(*v)));
        };
        let (mut levels, mut soft) = (Vec::new(), Vec::new());
        let (mut lw, mut lh, mut d) = (w, h, dots);
        loop {
            keep(&mut levels, lw, lh, &d);
            // the outline at this size, with room for the blur around it
            let (bw, bh) = (lw + 2 * MARGIN, lh + 2 * MARGIN);
            let mut a = vec![0.0f32; (bw * bh) as usize];
            for y in 0..lh {
                for x in 0..lw {
                    a[((y + MARGIN) * bw + x + MARGIN) as usize] = d[(y * lw + x) as usize][3];
                }
            }
            let b: Vec<[f32; 4]> = blur(&a, bw as usize, bh as usize).into_iter().map(|a| [0.0, 0.0, 0.0, a]).collect();
            keep(&mut soft, bw, bh, &b);
            if lw.max(lh) < 8 || levels.len() == 10 {
                break;
            }
            (d, lw, lh) = half(&d, lw, lh);
        }
        out.levels = levels;
        out.soft = soft;
        out
    }

    /// Numbers for the shaders rather than colours: one size, four bytes a dot as they are.
    pub fn raw(w: u32, h: u32, rgba: &[u8]) -> Image {
        let dots = rgba.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        Image { w, h, dots, levels: vec![Level { start: 0, w, h }], soft: Vec::new() }
    }

    /// The steam worked out by `examples/bake_steam.rs`.
    pub fn steam() -> Arc<Image> {
        static STEAM: OnceLock<Arc<Image>> = OnceLock::new();
        STEAM.get_or_init(|| Image::own(include_bytes!("../assets/steam.png"))).clone()
    }

    /// The splash worked out by `examples/bake_splash.rs`.
    pub fn splash() -> Arc<Image> {
        static SPLASH: OnceLock<Arc<Image>> = OnceLock::new();
        SPLASH.get_or_init(|| Image::own(include_bytes!("../assets/splash.png"))).clone()
    }

    fn own(png: &[u8]) -> Arc<Image> {
        let mut r = png::Decoder::new(std::io::Cursor::new(png)).read_info().expect("it is a picture");
        let mut buf = vec![0; r.output_buffer_size().unwrap_or(0)];
        let i = r.next_frame(&mut buf).expect("it is whole");
        Arc::new(Image::raw(i.width, i.height, &buf[..i.buffer_size()]))
    }

    pub fn png(data: &[u8]) -> Result<Image, String> {
        let mut d = png::Decoder::new(std::io::Cursor::new(data));
        d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut r = d.read_info().map_err(|e| e.to_string())?;
        let mut buf = vec![0; r.output_buffer_size().ok_or("too large")?];
        let i = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
        let rgba: Vec<u8> = match i.color_type {
            png::ColorType::Rgba => buf[..i.buffer_size()].to_vec(),
            png::ColorType::GrayscaleAlpha => buf[..i.buffer_size()].as_chunks::<2>().0.iter().flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
            _ => return Err("unexpected colours".into()),
        };
        Ok(Image::new(i.width, i.height, &rgba))
    }

    /// Brightness 0..1 of one dot, counted from the top left; 0 where the picture is clear.
    pub fn bright(&self, x: i64, y: i64) -> f32 {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return 0.0;
        }
        let c = unpack(self.dots[(y as u32 * self.w + x as u32) as usize]);
        c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
    }
}

/// A Gaussian of `SOFT` dots.
fn blur(a: &[f32], w: usize, h: usize) -> Vec<f32> {
    let k: Vec<f32> = (-4i32..=4).map(|i| (-(i * i) as f32 / (2.0 * SOFT * SOFT)).exp()).collect();
    let sum: f32 = k.iter().sum();
    let pass = |src: &[f32], step: usize, len: usize, lines: usize, stride: usize| {
        let mut out = vec![0.0; src.len()];
        for l in 0..lines {
            for i in 0..len {
                let mut v = 0.0;
                for (n, k) in k.iter().enumerate() {
                    let j = i as i64 + n as i64 - 4;
                    if j >= 0 && (j as usize) < len {
                        v += src[l * stride + j as usize * step] * k;
                    }
                }
                out[l * stride + i * step] = v / sum;
            }
        }
        out
    };
    let once = pass(a, 1, w, h, w);
    pass(&once, w, h, w, 1)
}

/// Half the size, every new dot the mean of what it covers.
fn half(d: &[[f32; 4]], w: u32, h: u32) -> (Vec<[f32; 4]>, u32, u32) {
    let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
    let get = |x: u32, y: u32| d[(y.min(h - 1) * w + x.min(w - 1)) as usize];
    let mut out = Vec::with_capacity((nw * nh) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let q = [get(2 * x, 2 * y), get(2 * x + 1, 2 * y), get(2 * x, 2 * y + 1), get(2 * x + 1, 2 * y + 1)];
            out.push(std::array::from_fn(|k| q.iter().map(|q| q[k]).sum::<f32>() * 0.25));
        }
    }
    (out, nw, nh)
}

/// The folder next to a scene, and the pictures already taken from it.
#[derive(Debug, Default)]
pub struct Shelf {
    pub dir: PathBuf,
    seen: Mutex<HashMap<String, Seen>>,
    folders: Mutex<HashMap<String, (Instant, Names)>>,
}

#[derive(Debug)]
struct Seen {
    /// When we last looked whether the file has changed.
    asked: Instant,
    time: Option<SystemTime>,
    image: Result<Arc<Image>, String>,
}

/// A clip asks for the same pictures thousands of times a second, and asking the disk
/// takes longer than drawing. This often is often enough to notice a new one.
const AGAIN: Duration = Duration::from_millis(300);

type Names = Result<Arc<Vec<String>>, String>;

impl Shelf {
    pub fn new(dir: impl Into<PathBuf>) -> Shelf {
        Shelf { dir: dir.into(), ..Shelf::default() }
    }

    /// The picture in a file. A changed file is read again.
    pub fn get(&self, name: &str) -> Result<Arc<Image>, String> {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = seen.get(name)
            && s.asked.elapsed() < AGAIN
        {
            return s.image.clone();
        }
        let path = self.dir.join(name);
        let time = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if let Some(s) = seen.get_mut(name)
            && s.time == time
        {
            s.asked = Instant::now();
            return s.image.clone();
        }
        let image = self.read(&path, name).map(Arc::new);
        seen.insert(name.into(), Seen { asked: Instant::now(), time, image: image.clone() });
        image
    }

    /// The pictures in a folder in the order of their names, as paths from the scene.
    pub fn folder(&self, name: &str) -> Names {
        let mut folders = self.folders.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((asked, list)) = folders.get(name)
            && asked.elapsed() < AGAIN
        {
            return list.clone();
        }
        let list = self.list(name).map(Arc::new);
        folders.insert(name.into(), (Instant::now(), list.clone()));
        list
    }

    fn list(&self, name: &str) -> Result<Vec<String>, String> {
        let list = std::fs::read_dir(self.dir.join(name)).map_err(|_| tr!("такой папки рядом со сценой нет", "there is no such folder next to the scene"))?;
        let mut out: Vec<String> = list.flatten().map(|f| f.file_name().to_string_lossy().to_string()).filter(|f| f.ends_with(".png")).collect();
        out.sort();
        if out.is_empty() {
            return Err(tr!("в этой папке нет картинок .png", "there are no .png pictures in this folder"));
        }
        Ok(out.into_iter().map(|f| format!("{}/{f}", name.trim_end_matches('/'))).collect())
    }

    /// Put a picture on the shelf without a file.
    pub fn put(&self, name: &str, i: Image) {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).insert(name.into(), Seen { asked: Instant::now(), time: None, image: Ok(Arc::new(i)) });
    }

    fn read(&self, path: &Path, name: &str) -> Result<Image, String> {
        let data = std::fs::read(path).map_err(|e| {
            if e.kind() != std::io::ErrorKind::NotFound {
                return e.to_string();
            }
            let near = path.parent().unwrap_or(Path::new("."));
            let have: Vec<String> = std::fs::read_dir(near)
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| f.file_name().to_string_lossy().to_string())
                .filter(|f| f.ends_with(".png"))
                .collect();
            match crate::diag::closest(Path::new(name).file_name().unwrap_or_default().to_string_lossy().as_ref(), have.iter().map(|s| s.as_str())) {
                Some(k) => tr!("такого файла нет, может быть, `{}`?", "there is no such file; did you mean `{}`?", k),
                None => tr!("такого файла нет рядом со сценой", "there is no such file next to the scene"),
            }
        })?;
        if !data.starts_with(b"\x89PNG") {
            return Err(tr!("картинки берутся только из .png, пересохрани её", "pictures must be .png files, please save it as one"));
        }
        Image::png(&data)
    }
}
