//! `lepka`: the command line. Everything an agent needs works without a screen.

mod bench;
mod gpu;
mod movie;
mod window;

use lepka_core::diag::Diag;
use lepka_core::field::{Body, Field};
use lepka_core::render::{Picture, SIDES, Stage, cells_for};
use lepka_core::world::{Camera, World};
use lepka_core::{Scene, look, tr};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub const GUIDE: &str = include_str!("../../../docs/LANGUAGE.md");
const SKILL: &str = include_str!("../../../.claude/skills/lepka/SKILL.md");
const STARTER: &str = include_str!("../../../examples/starter.lepka");

type Done = Result<(), String>;

/// Print, and don't mind when the reader has had enough (`lepka guide | head`).
fn say(s: &str) {
    use std::io::Write;
    let _ = std::io::stdout().write_all(s.as_bytes());
}

fn main() -> ExitCode {
    let lang = std::env::var("LEPKA_LANG").ok().or_else(sys_locale::get_locale).unwrap_or_default();
    lepka_core::diag::set_russian(lang.to_lowercase().starts_with("ru"));
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", e.trim_end());
            ExitCode::FAILURE
        }
    }
}

fn help() -> String {
    tr!(
        "lepka: 3D-движок, с которым разговаривают

  lepka new кот                    начать новую сцену (и научить Claude Code языку в этой папке)
  lepka view кот.lepka             живое окно: крути, тащи части, говори, что сделать
  lepka look кот.lepka             лист картинок со всех сторон и отчёт словами
  lepka shot кот.lepka             одна картинка
  lepka movie кот.lepka            ролик: .mp4 (нужен ffmpeg) или .png с движением
  lepka mesh кот.lepka -o кот.glb  сетка: .glb, .obj или .stl
  lepka check кот.lepka            только ошибки и замечания
  lepka bench                      замерить, как быстро этот компьютер делает ролики
  lepka guide                      весь язык сцен

  -o файл          куда записать
  --time 1.5       момент в секундах
  --size 1280x720  размер картинки
  --fine 64        честный свет, 64 луча на точку (без числа 48)
  --from front     вид: front, right, back, left, top, corner или x,y,z
  --focus голова   показать крупно одну часть (для look: стороны только её)
  --set рост=1.2   повернуть ручку
  --part 2-3.5     только эти секунды ролика
  --sharp          ролик без размытия того, что движется
  --clear          без фона: прозрачный .png, а ролик в .mov (ProRes 4444) или в папку картинок (-o кадры/)
  --light свет.mp4 вместе с --clear: свет (light, spark, hoop, ореол) отдельным файлом на чёрном,
                   его накладывают в режиме «сложение» (add)
  --cpu, --card    рисовать процессором или видеокартой (сам берёт карту, если она есть)
  --detail 256     для сетки: сколько шагов по самой длинной стороне
  --mm 10          для .stl: сколько миллиметров в единице
",
        "lepka: a 3D engine you talk to

  lepka new cat                    start a scene (and teach Claude Code the language in this folder)
  lepka view cat.lepka             the live window: turn, drag parts, say what to do
  lepka look cat.lepka             a sheet of pictures from every side and a report in words
  lepka shot cat.lepka             one picture
  lepka movie cat.lepka            a clip: .mp4 (needs ffmpeg) or an animated .png
  lepka mesh cat.lepka -o cat.glb  a mesh: .glb, .obj or .stl
  lepka check cat.lepka            only mistakes and remarks
  lepka bench                      measure how fast this computer makes clips
  lepka guide                      the whole scene language

  -o file          where to write
  --time 1.5       the moment, in seconds
  --size 1280x720  picture size
  --fine 64        real light, 64 rays per dot (48 without a number)
  --from front     view: front, right, back, left, top, corner or x,y,z
  --focus head     show one part up close (with look: the sides of it alone)
  --set height=1.2 turn a knob
  --part 2-3.5     only these seconds of the clip
  --sharp          a clip without motion blur
  --clear          nothing behind the scene: a see-through .png, and for clips a .mov (ProRes 4444)
                   or a folder of pictures (-o frames/)
  --light light.mp4  with --clear: the light (light, spark, hoop, halo) in a file of its own, on
                   black, to lay it over by adding
  --cpu, --card    draw with the processor or the graphics card (takes a real card by itself)
  --detail 256     for a mesh: steps along the longest side
  --mm 10          for .stl: millimetres in one unit
"
    )
}

#[derive(Clone, Default)]
pub struct Opts {
    pub files: Vec<String>,
    pub out: Option<PathBuf>,
    pub time: f64,
    pub size: Option<(u32, u32)>,
    pub fine: Option<u32>,
    pub from: Option<glam::Vec3>,
    pub focus: Option<String>,
    pub knobs: HashMap<String, f64>,
    pub detail: u32,
    pub mm: f32,
    pub fps: Option<f64>,
    /// Blur what moves, in clips.
    pub blur: bool,
    /// Draw with the graphics card or without it; by default with a real one.
    pub card: Option<bool>,
    /// Nothing behind the scene: the picture is see-through there.
    pub clear: bool,
    /// Where the light goes when it is kept apart from the rest.
    pub light: Option<PathBuf>,
    /// Only this part of the clip, in seconds.
    pub part: Option<(f64, f64)>,
}

fn options(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts { detail: 256, mm: 10.0, blur: true, ..Default::default() };
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        i += 1;
        if !a.starts_with('-') || a == "-" {
            o.files.push(a.into());
            continue;
        }
        match a {
            "--sharp" => o.blur = false,
            "--card" => o.card = Some(true),
            "--cpu" => o.card = Some(false),
            "--clear" => o.clear = true,
            _ => {}
        }
        if matches!(a, "--sharp" | "--card" | "--cpu" | "--clear") {
            continue;
        }
        if a == "--fine" {
            let n = args.get(i).and_then(|v| v.parse().ok());
            i += usize::from(n.is_some());
            o.fine = Some(n.unwrap_or(48).clamp(1, 4096));
            continue;
        }
        let v = args.get(i).ok_or_else(|| tr!("после {} нужно значение", "{} needs a value", a))?;
        i += 1;
        let bad = || tr!("не понимаю {} {}", "cannot read {} {}", a, v);
        let num = || v.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(bad);
        match a {
            "-o" | "--out" => o.out = Some(v.into()),
            "--light" => (o.light, o.clear) = (Some(v.into()), true),
            "--time" | "-t" => o.time = num()?,
            "--fps" => o.fps = Some(num()?.clamp(1.0, 120.0)),
            "--detail" => o.detail = num()?.clamp(16.0, 2048.0) as u32,
            "--mm" => o.mm = num()?.max(1e-6) as f32,
            "--focus" => o.focus = Some(v.clone()),
            "--size" => {
                let (w, h) = v.split_once(['x', 'х', '*']).ok_or_else(bad)?;
                let side = |s: &str| s.parse::<u32>().ok().filter(|v| (8..=8192).contains(v)).ok_or_else(bad);
                o.size = Some((side(w)?, side(h)?));
            }
            "--from" => {
                o.from = Some(match SIDES.iter().find(|s| s.0 == v) {
                    Some(s) => s.1,
                    None => {
                        let p: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                        match p[..] {
                            [x, y, z] if x.abs() + y.abs() + z.abs() > 0.0 => glam::Vec3::new(x, y, z),
                            _ => return Err(bad()),
                        }
                    }
                })
            }
            "--part" => {
                let (a, b) = v.split_once('-').ok_or_else(bad)?;
                let side = |s: &str| s.trim().parse::<f64>().ok().filter(|v| *v >= 0.0).ok_or_else(bad);
                o.part = Some((side(a)?, side(b)?));
            }
            "--set" => {
                let (k, n) = v.split_once('=').ok_or_else(bad)?;
                o.knobs.insert(k.trim().into(), n.trim().parse().map_err(|_| bad())?);
            }
            _ => return Err(tr!("нет такого ключа: {}\n\n{}", "no such option: {}\n\n{}", a, help())),
        }
    }
    Ok(o)
}

/// A scene read from a file, with a way to print what is wrong with it.
pub struct Opened {
    pub path: PathBuf,
    pub scene: Scene,
}

impl Opened {
    fn read(path: &Path) -> Result<Opened, String> {
        let src = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let scene = Scene::parse_in(&src, Scene::shelf_in(path.parent().unwrap_or(Path::new("")))).map_err(|d| d.show(&path.display().to_string(), &src))?;
        Ok(Opened { path: path.into(), scene })
    }
    pub fn told(&self, d: &Diag) -> String {
        d.show(&self.path.display().to_string(), &self.scene.src)
    }
    pub fn at(&self, t: f64, knobs: &HashMap<String, f64>) -> Result<World, String> {
        self.scene.at(t, knobs).map_err(|d| self.told(&d))
    }
}

fn run() -> Done {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        say(&help());
        return Ok(());
    };
    let rest = || options(&args[1..]);
    match cmd.as_str() {
        "help" | "-h" | "--help" => say(&help()),
        "version" | "--version" | "-V" => println!("lepka {}", env!("CARGO_PKG_VERSION")),
        "guide" => say(GUIDE),
        "new" => new(&rest()?)?,
        "check" => check(&rest()?, false)?,
        "look" => check(&rest()?, true)?,
        "view" => match &rest()?.files[..] {
            [f] => window::run(Path::new(f))?,
            _ => return Err(tr!("какой файл? например: lepka view кот.lepka", "which file? for example: lepka view cat.lepka")),
        },
        "shot" => shot(&rest()?)?,
        "bench" => bench::bench(&rest()?)?,
        "movie" => movie::movie(&open(&rest()?)?, &rest()?)?,
        "mesh" => mesh(&rest()?)?,
        _ => return Err(tr!("нет такой команды: {}\n\n{}", "no such command: {}\n\n{}", cmd, help())),
    }
    Ok(())
}

fn open(o: &Opts) -> Result<Opened, String> {
    match &o.files[..] {
        [f] => {
            let s = Opened::read(Path::new(f))?;
            // a mistyped knob would otherwise go unnoticed
            let known = s.at(0.0, &HashMap::new())?.knobs;
            for k in o.knobs.keys() {
                if !known.iter().any(|i| i.name == *k) {
                    let names: Vec<&str> = known.iter().map(|k| k.name.as_str()).collect();
                    return Err(tr!("в сцене нет ручки `{}`, есть: {}", "the scene has no knob `{}`; it has: {}", k, names.join(", ")));
                }
            }
            Ok(s)
        }
        [] => Err(tr!("какой файл? например: lepka look кот.lepka", "which file? for example: lepka look cat.lepka")),
        _ => Err(tr!("за раз можно открыть один файл", "one file at a time, please")),
    }
}

/// `cat.lepka` gives `cat.png` and so on, next to the scene.
pub fn out_path(s: &Opened, o: &Opts, ext: &str) -> PathBuf {
    o.out.clone().unwrap_or_else(|| s.path.with_extension(ext))
}

pub fn save(path: &Path, data: &[u8]) -> Done {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("{}", tr!("Записал {}", "Wrote {}", path.display()));
    Ok(())
}

fn new(o: &Opts) -> Done {
    let [name] = &o.files[..] else {
        return Err(tr!("как назвать сцену? например: lepka new кот", "what is the scene called? for example: lepka new cat"));
    };
    let path = Path::new(name).with_extension("lepka");
    if path.exists() {
        return Err(tr!("{} уже есть, не трогаю", "{} already exists, leaving it alone", path.display()));
    }
    save(&path, STARTER.as_bytes())?;
    let skill = path.parent().unwrap_or(Path::new("")).join(".claude/skills/lepka/SKILL.md");
    if !skill.exists() {
        save(&skill, SKILL.as_bytes())?;
    }
    println!(
        "{}",
        tr!(
            "\nДальше: запусти claude в этой папке и скажи, что сделать из {}.",
            "\nNext: run claude in this folder and say what to turn {} into.",
            path.display()
        )
    );
    Ok(())
}

fn check(o: &Opts, pictures: bool) -> Done {
    let s = open(o)?;
    let r = look::report(&s.scene, o.time, &o.knobs).map_err(|d| s.told(&d))?;
    say(&r.text(&s.path.display().to_string(), &s.scene.src));
    // a mistake may wait in the middle of the clip
    let len = s.at(0.0, &o.knobs)?.length;
    for k in 1..24 {
        let t = len * k as f64 / 24.0;
        s.at(t, &o.knobs).map_err(|e| tr!("в момент {:.2} с:\n{}", "at {:.2} s:\n{}", t, e))?;
    }
    if pictures {
        let only = if o.focus.is_some() { focus(&s, &Stage::new(s.at(o.time, &o.knobs)?, 32), o)? } else { None };
        let p = look::sheet(&s.scene, o.time, &o.knobs, only).map_err(|d| s.told(&d))?;
        save(&out_path(&s, o, "look.png"), &p.png())?;
    }
    Ok(())
}

/// The part named with `--focus`.
fn focus(s: &Opened, stage: &Stage, o: &Opts) -> Result<Option<u32>, String> {
    let Some(name) = &o.focus else { return Ok(None) };
    match look::find(stage, name) {
        Some(i) => Ok(Some(i)),
        None => Err(tr!("в {} нет части с именем `{}`", "{} has no part called `{}`", s.path.display(), name)),
    }
}

/// The camera asked for on the command line, or the scene's own.
pub fn camera(s: &Opened, stage: &Stage, o: &Opts, aspect: f32) -> Result<Camera, String> {
    if let Some(item) = focus(s, stage, o)? {
        return Ok(match o.from {
            Some(from) => Stage::with(stage.world.clone(), Field::of(&stage.world, &[item], None), 8).fit(from, aspect),
            None => look::close_up(stage, item, aspect),
        });
    }
    Ok(o.from.map_or_else(|| stage.camera(aspect), |f| stage.fit(f, aspect)))
}

pub fn draw(stage: &Stage, cam: &Camera, (w, h): (u32, u32), fine: Option<u32>, seed: u32) -> Picture {
    match fine {
        Some(rays) => stage.fine(cam, w, h, rays, seed),
        None => stage.draft(cam, w, h, 2),
    }
}

fn shot(o: &Opts) -> Done {
    let s = open(o)?;
    let mut size = (0, 0);
    let mut draw_on = |pass: &movie::Pass| -> Result<Vec<[u8; 3]>, String> {
        let mut world = s.at(o.time, &o.knobs)?;
        pass.set(&mut world);
        let cells = cells_for(&world, false);
        let stage = Stage::new(world, cells);
        size = movie::size_of(o, &stage.world, (1280, 720));
        let cam = camera(&s, &stage, o, size.0 as f32 / size.1 as f32)?;
        Ok(draw(&stage, &cam, size, o.fine, 1).rgb)
    };
    let (frame, light) = movie::join(movie::Pass::of(o).iter().map(&mut draw_on).collect::<Result<_, _>>()?);
    movie::warn_light(&s, o, 0.0);
    save(&out_path(&s, o, "png"), &frame.png(size))?;
    if let (Some(path), Some(l)) = (&o.light, light) {
        save(path, &l.png(size))?;
    }
    Ok(())
}

fn mesh(o: &Opts) -> Done {
    let s = open(o)?;
    let world = s.at(o.time, &o.knobs)?;
    let body = Body::new(Field::new(&world), 32);
    let m = lepka_core::mesh::mesh(&body, o.detail.div_ceil(32));
    if m.tris.is_empty() {
        return Err(tr!("в сцене нет ни одной фигуры", "there are no shapes in the scene"));
    }
    let path = out_path(&s, o, "glb");
    let data = match path.extension().and_then(|e| e.to_str()) {
        Some("glb") => m.glb(),
        Some("obj") => m.obj().into_bytes(),
        Some("stl") => m.stl(o.mm),
        _ => return Err(tr!("сетка бывает .glb, .obj и .stl", "a mesh can be .glb, .obj or .stl")),
    };
    save(&path, &data)?;
    let h = m.health();
    println!(
        "{}",
        tr!("Треугольников: {}, отдельных кусков: {}, объём {:.3}.", "Triangles: {}, separate pieces: {}, volume {:.3}.", m.tris.len(), h.pieces, h.volume)
    );
    if h.open > 0 {
        println!("{}", tr!("Сетка не замкнута: {} рёбер с дырами. Попробуй другое --detail.", "The mesh is not closed: {} open edges. Try another --detail.", h.open));
    }
    Ok(())
}
