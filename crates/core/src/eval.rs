//! Statements plus a moment in time give a `World`.

use crate::ast::*;
use crate::diag::{Diag, Res, Span, closest};
use crate::parse::{FLAT, KINDS, PROPS, SETTINGS};
use crate::tr;
use crate::world::*;
use glam::{Affine3A, DVec3, EulerRot, Quat, Vec2, Vec3};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

const MAX_ITEMS: usize = 40_000;
const MAX_STEPS: u32 = 4_000_000;
const SUN_POWER: f32 = 1.5;

#[derive(Clone, Debug)]
enum Value<'a> {
    Num(f64),
    Vec(DVec3),
    Color(Vec3),
    Mat(Mat),
    Str(String),
    List(Rc<Vec<Value<'a>>>),
    Func { params: &'a [String], body: &'a Expr, level: usize },
    Shape { params: &'a [(String, Option<Expr>)], body: &'a [Stmt], level: usize },
}

impl Value<'_> {
    fn what(&self) -> String {
        match self {
            Value::Num(_) => tr!("число", "a number"),
            Value::Vec(_) => tr!("точка", "a point"),
            Value::Color(_) => tr!("цвет", "a colour"),
            Value::Mat(_) => tr!("материал", "a material"),
            Value::Str(_) => tr!("строка", "a string"),
            Value::List(_) => tr!("список", "a list"),
            Value::Func { .. } => tr!("функция", "a function"),
            Value::Shape { .. } => tr!("фигура", "a shape"),
        }
    }
}

/// What the surroundings hand down to a shape.
#[derive(Clone, Copy)]
struct Ctx {
    mat: Mat,
    soft: f64,
    lump: bool,
    /// Not inside any block: only there `layer` makes sense.
    top: bool,
}

struct Eval<'a> {
    vars: Vec<(&'a str, Value<'a>)>,
    /// Where each scope starts in `vars`.
    scopes: Vec<usize>,
    knob_values: &'a HashMap<String, f64>,
    world: World,
    shelf: &'a crate::shelf::Shelf,
    /// Folders with pictures and what lies in them.
    folders: HashMap<String, std::sync::Arc<Vec<String>>>,
    /// Where the pictures used so far are among those of the world.
    taken: HashMap<String, u32>,
    t: f64,
    steps: u32,
    calls: u32,
}

/// Compute the scene at time `t` (seconds). `knobs` overrides the defaults written in the file.
pub fn eval(scene: &crate::Scene, t: f64, knobs: &HashMap<String, f64>) -> Res<World> {
    let stmts = &scene.stmts[..];
    let mut length = 4.0;
    for s in stmts {
        if let Stmt::Setting { name, args, .. } = s
            && name == "length"
            && let Some(v) = args.first().and_then(|a| a.value.literal())
        {
            length = v.max(0.01);
        }
    }
    let world = World {
        items: Vec::new(),
        roots: Vec::new(),
        camera: None,
        sky_top: srgb_to_linear([0xdf, 0xe9, 0xf5]),
        sky_bottom: srgb_to_linear([0xf6, 0xf1, 0xea]),
        sun: Sun { dir: Vec3::new(-0.5, 0.9, 0.7).normalize(), light: Vec3::new(1.0, 0.95, 0.87) * SUN_POWER, soft: 0.08 },
        lamps: Vec::new(),
        ground: Some(Ground { color: srgb_to_linear([0xe9, 0xe2, 0xd8]), rough: 0.9, y: 0.0 }),
        length,
        fps: 30.0,
        knobs: Vec::new(),
        finish: Finish::default(),
        pictures: Vec::new(),
    };
    let mut e = Eval { vars: Vec::new(), scopes: vec![0], knob_values: knobs, world, shelf: &scene.shelf, folders: HashMap::new(), taken: HashMap::new(), t, steps: 0, calls: 0 };
    for (n, v) in [
        ("t", t),
        ("loop", t / length),
        ("pi", std::f64::consts::PI),
        ("on", 1.0),
        ("off", 0.0),
    ] {
        e.vars.push((n, Value::Num(v)));
    }
    let ctx = Ctx { mat: Mat::default(), soft: 0.0, lump: false, top: true };
    let roots = e.body(stmts, ctx, true)?;
    e.world.roots = roots;
    let mut world = e.world;
    for i in 0..world.items.len() as u32 {
        if let What::Group(kids) = world.items[i as usize].what.clone() {
            for k in kids {
                world.items[k as usize].parent = Some(i);
            }
        }
    }
    Ok(world)
}

type Named<'a> = Vec<Option<(Value<'a>, Span)>>;

impl<'a> Eval<'a> {
    fn body(&mut self, stmts: &'a [Stmt], ctx: Ctx, top: bool) -> Res<Vec<u32>> {
        let level = self.scopes.len() - 1;
        // shapes can be used above the place where they are described
        for s in stmts {
            if let Stmt::Shape { name, params, body, .. } = s {
                self.vars.push((name, Value::Shape { params, body, level }));
            }
        }
        let mut out = Vec::new();
        for s in stmts {
            self.stmt(s, ctx, top, &mut out)?;
        }
        Ok(out)
    }

    fn scoped(&mut self, stmts: &'a [Stmt], ctx: Ctx, bind: Vec<(&'a str, Value<'a>)>) -> Res<Vec<u32>> {
        let start = self.vars.len();
        self.scopes.push(start);
        self.vars.extend(bind);
        let r = self.body(stmts, ctx, false);
        self.scopes.pop();
        self.vars.truncate(start);
        r
    }

    /// Run `f` as if it stood in the scope `level`: it sees that scope and the ones around it.
    fn at_level<T>(&mut self, level: usize, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let cut = self.scopes.get(level + 1).copied().unwrap_or(self.vars.len());
        let vars = self.vars.split_off(cut);
        let scopes = self.scopes.split_off((level + 1).min(self.scopes.len()));
        let r = f(self);
        self.vars.truncate(cut);
        self.vars.extend(vars);
        self.scopes.extend(scopes);
        r
    }

    fn stmt(&mut self, s: &'a Stmt, ctx: Ctx, top: bool, out: &mut Vec<u32>) -> Res<()> {
        match s {
            Stmt::Shape { .. } => {}
            Stmt::Let { name, params, value } => {
                let v = match params {
                    Some(params) => Value::Func { params, body: value, level: self.scopes.len() - 1 },
                    None => self.expr(value)?,
                };
                self.vars.push((name, v));
            }
            Stmt::Knob { name, value, min, max, title, span } => {
                if !top {
                    return Err(Diag::new(*span, tr!("ручки ставятся только на верхнем уровне файла", "knobs belong at the top level of the file")));
                }
                let (lo, hi) = (self.num(min)?, self.num(max)?);
                if hi <= lo {
                    return Err(Diag::new(*span, tr!("нижний предел ручки должен быть меньше верхнего", "the knob's lower limit must be below the upper one")));
                }
                let default = self.num(value)?;
                let v = self.knob_values.get(name).copied().unwrap_or(default).clamp(lo, hi);
                self.world.knobs.push(KnobInfo {
                    name: name.clone(),
                    title: title.clone(),
                    min: lo,
                    max: hi,
                    value: v,
                    value_span: value.literal().map(|_| value.span()),
                });
                self.vars.push((name, Value::Num(v)));
            }
            Stmt::For { var, from, to, body, span } => {
                let (a, b) = (self.num(from)?.round() as i64, self.num(to)?.round() as i64);
                if b - a > MAX_ITEMS as i64 {
                    return Err(Diag::new(*span, tr!("цикл на {} повторов: это слишком много", "{} repeats is too many", b - a)));
                }
                for i in a..b {
                    let kids = self.scoped(body, ctx, vec![(var, Value::Num(i as f64))])?;
                    out.extend(kids);
                }
            }
            Stmt::If { cond, yes, no } => {
                let body = if self.num(cond)? != 0.0 { yes } else { no };
                let kids = self.scoped(body, ctx, Vec::new())?;
                out.extend(kids);
            }
            Stmt::Setting { name, args, span } => {
                if !top {
                    return Err(Diag::new(*span, tr!("`{}` ставится только на верхнем уровне файла", "`{}` belongs at the top level of the file", name)));
                }
                self.setting(name, args, *span)?;
            }
            Stmt::Node(n) => self.node(n, ctx, out)?,
        }
        Ok(())
    }

    fn setting(&mut self, name: &str, args: &'a [Arg], span: Span) -> Res<()> {
        match name {
            "camera" => {
                let a = self.named(name, args, &["from", "look", "lens"], 1, span)?;
                let from = self.vec_of(&a[0], Vec3::ZERO)?;
                let look = self.vec_of(&a[1], Vec3::Y)?;
                let lens = self.num_of(&a[2], 45.0)? as f32;
                self.world.camera = Some(Camera { from, look, lens: lens.clamp(5.0, 1000.0) });
            }
            "sky" => {
                let a = self.named(name, args, &["top", "bottom", "power"], 1, span)?;
                let p = self.num_of(&a[2], 1.0)? as f32;
                let top = self.color_of(&a[0], Vec3::ONE)?;
                self.world.sky_top = top * p;
                self.world.sky_bottom = self.color_of(&a[1], top)? * p;
            }
            "sun" => {
                let a = self.named(name, args, &["from", "color", "power", "soft"], 1, span)?;
                let dir = self.vec_of(&a[0], Vec3::Y)?;
                let color = self.color_of(&a[1], Vec3::new(1.0, 0.94, 0.85))?;
                let power = self.num_of(&a[2], SUN_POWER as f64)? as f32;
                let soft = self.num_of(&a[3], 0.08)? as f32;
                self.world.sun = Sun {
                    dir: dir.try_normalize().unwrap_or(Vec3::Y),
                    light: color * power.max(0.0),
                    soft: soft.clamp(0.0, 1.0),
                };
            }
            "lamp" => {
                let a = self.named(name, args, &["at", "color", "power", "radius"], 1, span)?;
                let at = self.vec_of(&a[0], Vec3::Y)?;
                let color = self.color_of(&a[1], Vec3::ONE)?;
                let power = self.num_of(&a[2], 2.0)? as f32;
                let radius = self.num_of(&a[3], 0.15)? as f32;
                if self.world.lamps.len() == 8 {
                    return Err(Diag::new(span, tr!("ламп может быть не больше восьми", "there can be at most eight lamps")));
                }
                self.world.lamps.push(Lamp { at, light: color * power.max(0.0), radius: radius.max(0.001) });
            }
            "ground" => {
                let a = self.named(name, args, &["color", "rough", "y"], 1, span)?;
                if matches!(a[0], Some((Value::Num(0.0), _))) {
                    self.world.ground = None;
                } else {
                    let color = self.color_of(&a[0], Vec3::ONE)?;
                    let rough = self.num_of(&a[1], 0.9)? as f32;
                    let y = self.num_of(&a[2], 0.0)? as f32;
                    self.world.ground = Some(Ground { color, rough: rough.clamp(0.03, 1.0), y });
                }
            }
            "length" => {
                let a = self.named(name, args, &["seconds"], 1, span)?;
                let v = self.num_of(&a[0], 4.0)?;
                if v <= 0.0 {
                    return Err(Diag::new(span, tr!("длина ролика должна быть больше нуля", "the length must be above zero")));
                }
                self.world.length = v;
            }
            "screen" => {
                let a = self.named(name, args, &["w", "h", "far"], 2, span)?;
                let (w, h) = (self.num_of(&a[0], 0.0)?, self.num_of(&a[1], 0.0)?);
                if !(8.0..=8192.0).contains(&w) || !(8.0..=8192.0).contains(&h) {
                    return Err(Diag::help(span, tr!("размер экрана от 8 до 8192 точек", "a screen is 8 to 8192 dots"), "screen(480, 1520)".into()));
                }
                let (w, h) = (w.round(), h.round());
                // the plane z = 0 fills the picture exactly, dot for dot
                let far = (self.num_of(&a[2], 2.0)?.clamp(0.3, 20.0) * w.max(h)) as f32;
                let look = Vec3::new(w as f32 * 0.5, h as f32 * 0.5, 0.0);
                self.world.camera = Some(Camera { from: look + Vec3::Z * far, look, lens: 36.0 * far / w as f32 });
                self.world.finish.size = Some((w as u32, h as u32));
                self.world.ground = None;
            }
            "shake" => {
                let a = self.named(name, args, &["by", "zoom", "turn"], 1, span)?;
                let by = self.vec_of(&a[0], Vec3::ZERO)?.truncate();
                let zoom = self.num_of(&a[1], 1.0)?.clamp(0.05, 20.0) as f32;
                self.world.finish.shake = Shake { by, zoom, turn: self.num_of(&a[2], 0.0)? as f32 };
            }
            "shock" | "ripple" => {
                let names = if name == "shock" { ["at", "r", "width", "push"] } else { ["at", "r", "strength", "turns"] };
                let a = self.named(name, args, &names, 2, span)?;
                let (at, r) = (self.vec_of(&a[0], Vec3::ZERO)?, self.num_of(&a[1], 0.0)? as f32);
                let (x, y) = (&a[2], &a[3]);
                let wave = if name == "shock" {
                    Wave { at, r, width: self.num_of(x, r as f64 * 0.1)? as f32, push: self.num_of(y, r as f64 * 0.03)? as f32, water: None }
                } else {
                    let strong = self.num_of(x, 1.0)? as f32;
                    // small waves are about a fifth of the bowl long
                    Wave { at, r, width: r * 0.18, push: r * 0.06 * strong, water: Some(self.num_of(y, 0.0)? as f32) }
                };
                if r <= 0.0 || wave.push == 0.0 {
                    return Ok(());
                }
                if self.world.finish.waves.len() == WAVES {
                    return Err(Diag::new(span, tr!("волн может быть не больше {}", "there can be at most {} waves", WAVES)));
                }
                self.world.finish.waves.push(wave);
            }
            "halo" => {
                let a = self.named(name, args, &["strength", "size"], 1, span)?;
                self.world.finish.halo = self.num_of(&a[0], 1.0)?.max(0.0) as f32;
                self.world.finish.halo_size = self.num_of(&a[1], 0.2)?.clamp(0.005, 1.0) as f32;
            }
            "shutter" => {
                let a = self.named(name, args, &["share"], 1, span)?;
                self.world.finish.shutter = self.num_of(&a[0], 0.5)?.clamp(0.0, 1.0) as f32;
            }
            _ => {
                let a = self.named(name, args, &["fps"], 1, span)?;
                self.world.fps = self.num_of(&a[0], 30.0)?.clamp(1.0, 120.0);
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- shapes

    fn node(&mut self, n: &'a Node, ctx: Ctx, out: &mut Vec<u32>) -> Res<()> {
        let mut mat = ctx.mat;
        let (mut at, mut turn, mut pivot) = (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        let mut size = Vec3::ONE;
        let mut soft = ctx.soft;
        let (mut round, mut shell, mut twist, mut bend) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut bump = [0.0f32; 2];
        let mut mirror = None;
        let mut air = Air::default();
        let (mut tint, mut bright, mut blur, mut layer) = (None, 1.0f32, 0.0f32, None);
        let flat = FLAT.contains(&n.kind.as_str());
        for p in &n.props {
            let sp = p.value.span();
            match p.name.as_str() {
                "at" => at = self.vec3(&p.value)?,
                "turn" => turn = self.vec3(&p.value)?,
                "pivot" => pivot = self.vec3(&p.value)?,
                "size" => {
                    size = match self.expr(&p.value)? {
                        Value::Num(v) => Vec3::splat(v as f32),
                        Value::Vec(v) => v.as_vec3(),
                        v => return Err(self.wrong(sp, &tr!("число или точка", "a number or a point"), &v)),
                    }
                }
                "soft" => soft = self.num(&p.value)?.max(0.0),
                "color" => {
                    match self.expr(&p.value)? {
                        Value::Color(c) => mat.color = c,
                        Value::Mat(m) => mat = m,
                        v => return Err(self.wrong(sp, &tr!("цвет или mat(...)", "a colour or mat(...)"), &v)),
                    }
                    tint = Some(mat.color);
                }
                "opacity" => air.opacity = self.num(&p.value)?.clamp(0.0, 1.0) as f32,
                "bright" => bright = self.num(&p.value)?.max(0.0) as f32,
                "blur" => {
                    if !matches!(n.kind.as_str(), "picture" | "card") {
                        return Err(Diag::new(p.span, tr!("`blur` бывает у picture и card, у `{}` его нет", "`blur` is for picture and card, `{}` has none", n.kind)));
                    }
                    blur = self.num(&p.value)?.max(0.0) as f32;
                }
                "layer" => layer = Some((self.num(&p.value)? as f32, p.span)),
                "shadow" => {
                    let v = match self.expr(&p.value)? {
                        Value::Vec(v) => [v.x, v.y, v.z, 0.5],
                        Value::List(l) if l.len() == 4 || l.len() == 3 => {
                            let mut out = [0.0, 0.0, 0.0, 0.5];
                            for (o, v) in out.iter_mut().zip(l.iter()) {
                                *o = self.as_num(v, sp)?;
                            }
                            out
                        }
                        _ => return Err(Diag::help(sp, tr!("тень задаётся тремя или четырьмя числами", "a shadow is three or four numbers"), tr!("shadow [вправо, вверх, размытие, темнота]: shadow [6, -12, 8, 0.5]", "shadow [right, up, blur, darkness]: shadow [6, -12, 8, 0.5]"))),
                    }
                    .map(|v| v as f32);
                    air.shadow = Some(Shadow { by: Vec2::new(v[0], v[1]), blur: v[2].max(0.0), dark: v[3].clamp(0.0, 1.0) });
                }
                "shine" => match self.expr(&p.value)? {
                    Value::Num(v) => air.shine = [v as f32, 0.07, 0.9],
                    Value::Vec(v) => air.shine = [v.x as f32, v.y as f32, v.z as f32],
                    v => return Err(self.wrong(sp, &tr!("место блика 0..1 или (место, ширина, сила)", "the place of the band 0..1 or (place, width, strength)"), &v)),
                },
                "rough" => mat.rough = self.num(&p.value)?.clamp(0.03, 1.0) as f32,
                "metal" => mat.metal = self.num(&p.value)?.clamp(0.0, 1.0) as f32,
                "glow" => mat.glow = self.num(&p.value)?.max(0.0) as f32,
                "clear" => mat.clear = self.num(&p.value)?.clamp(0.0, 1.0) as f32,
                "round" => round = self.num(&p.value)? as f32,
                "shell" => shell = self.num(&p.value)?.max(0.0) as f32,
                "twist" => twist = self.num(&p.value)? as f32,
                "bend" if n.kind != "arm" => bend = self.num(&p.value)? as f32,
                "bend" => {
                    return Err(Diag::help(
                        p.span,
                        tr!("у arm сгиб задаётся в скобках", "an arm's bend goes inside the brackets"),
                        "arm(a, b, 1.2, 0.1, bend=(0, 0, 1))".into(),
                    ));
                }
                "bump" => match self.expr(&p.value)? {
                    Value::Num(v) => bump = [v as f32, 4.0],
                    Value::Vec(v) => bump = [v.x as f32, v.y as f32],
                    v => return Err(self.wrong(sp, &tr!("(высота, частота)", "(height, frequency)"), &v)),
                },
                "mirror" => {
                    mirror = match &p.value {
                        Expr::Var(s, _) if s == "x" => Some(Vec3::new(-1.0, 1.0, 1.0)),
                        Expr::Var(s, _) if s == "y" => Some(Vec3::new(1.0, -1.0, 1.0)),
                        Expr::Var(s, _) if s == "z" => Some(Vec3::new(1.0, 1.0, -1.0)),
                        _ => return Err(Diag::new(sp, tr!("после mirror пишется x, y или z", "mirror takes x, y or z"))),
                    }
                }
                _ => {
                    if self.num(&p.value)? <= 0.0 {
                        return Ok(());
                    }
                }
            }
        }
        for (v, what) in [(at, "at"), (turn, "turn"), (size, "size"), (pivot, "pivot")] {
            if !v.is_finite() {
                let sp = n.props.iter().find(|p| p.name == what).map_or(n.span, |p| p.span);
                return Err(Diag::new(sp, tr!("здесь получилось не число (деление на ноль?)", "this is not a finite number (division by zero?)")));
            }
        }
        // something shrunk to nothing is simply not there
        if size.min_element() <= 1e-5 {
            if size.min_element() < -1e-5 {
                let sp = n.props.iter().find(|p| p.name == "size").map_or(n.span, |p| p.span);
                return Err(Diag::help(sp, tr!("размер меньше нуля", "the size is below zero"), tr!("для отражения есть mirror x", "to flip a shape use mirror x")));
            }
            return Ok(());
        }

        let first = self.world.items.len();
        let inner = Ctx { mat, soft: 0.0, lump: false, top: false };
        if let Some(wrong) = n.props.iter().find(|p| flat && matches!(p.name.as_str(), "soft" | "shell" | "bump" | "twist" | "bend" | "rough" | "metal" | "clear")) {
            return Err(Diag::new(wrong.span, tr!("`{}` не бывает у плоских вещей ({})", "flat things ({1}) have no `{0}`", wrong.name, FLAT.join(", "))));
        }
        if flat && n.op != Op::Add {
            return Err(Diag::new(n.span, tr!("cut, keep и paint действуют только на глину, `{}` к ней не липнет", "cut, keep and paint work on clay only, `{}` is not clay", n.kind)));
        }
        let what = match self.build(n, inner, &mut round)? {
            Some(w) => w,
            None => {
                self.world.items.truncate(first);
                return Ok(());
            }
        };
        let q = Quat::from_euler(EulerRot::ZYX, turn.z.to_radians(), turn.y.to_radians(), turn.x.to_radians());
        let place = Affine3A::from_translation(at + pivot)
            * Affine3A::from_quat(q)
            * Affine3A::from_translation(-pivot)
            * Affine3A::from_scale(size);
        let mut place = place;
        let mut scale = size.min_element();
        if let Some((z, sp)) = layer {
            let Some(cam) = self.world.camera.filter(|_| ctx.top) else {
                return Err(Diag::help(
                    sp,
                    tr!("`layer` ставится у фигур верхнего уровня, после screen(...) или camera(...)", "`layer` goes on top-level shapes, after screen(...) or camera(...)"),
                    tr!("внутри группы ближе и дальше двигают через at (x, y, z)", "inside a group use at (x, y, z) to bring things closer"),
                ));
            };
            // nearer to the camera, and as much smaller: on the screen it stays where it was
            let far = cam.from.distance(cam.look);
            let k = 1.0 - (z / far).min(0.98);
            place = Affine3A::from_translation(cam.from) * Affine3A::from_scale(Vec3::splat(k)) * Affine3A::from_translation(-cam.from) * place;
            scale *= k;
        }
        let mut what = what;
        if let What::Flat(f) = &mut what {
            if f.kind == FlatKind::Picture {
                (f.tint, f.p) = (tint, bright);
                f.seed = blur;
            }
            if f.kind == FlatKind::Card {
                f.p = std::mem::take(&mut round);
                f.seed = blur;
            }
        }
        let item = Item {
            op: n.op,
            soft: soft as f32,
            place,
            scale,
            what,
            round,
            shell,
            bump,
            twist,
            bend,
            mat,
            air,
            label: n.label.clone(),
            kind: n.kind.clone(),
            span: n.span,
            parent: None,
            inner: false,
            lump: ctx.lump,
        };
        if let Some(m) = mirror {
            let twin_what = self.copy(&item.what);
            let mut twin = item.clone();
            twin.what = twin_what;
            twin.place = Affine3A::from_scale(m) * place;
            twin.op = Op::Add;
            twin.soft = 0.0;
            twin.lump = false;
            let mut one = item.clone();
            one.op = Op::Add;
            one.soft = 0.0;
            one.lump = false;
            let kids = vec![self.push(one, n.span)?, self.push(twin, n.span)?];
            let both = Item {
                place: Affine3A::IDENTITY,
                scale: 1.0,
                what: What::Group(kids),
                round: 0.0,
                shell: 0.0,
                bump: [0.0; 2],
                twist: 0.0,
                bend: 0.0,
                air: Air::default(),
                ..item
            };
            out.push(self.push(both, n.span)?);
        } else {
            out.push(self.push(item, n.span)?);
        }
        Ok(())
    }

    fn push(&mut self, item: Item, span: Span) -> Res<u32> {
        if self.world.items.len() >= MAX_ITEMS {
            return Err(Diag::new(span, tr!("в сцене больше {} фигур", "the scene has more than {} shapes", MAX_ITEMS)));
        }
        self.world.items.push(item);
        Ok(self.world.items.len() as u32 - 1)
    }

    fn copy(&mut self, what: &What) -> What {
        match what {
            What::Prim(p) => What::Prim(p.clone()),
            What::Flat(f) => What::Flat(*f),
            What::Group(kids) => What::Group(
                kids.iter()
                    .map(|k| {
                        let mut it = self.world.items[*k as usize].clone();
                        it.what = self.copy(&it.what);
                        self.world.items.push(it);
                        self.world.items.len() as u32 - 1
                    })
                    .collect(),
            ),
        }
    }

    /// The shape itself. `None` when it has no size at this moment.
    fn build(&mut self, n: &'a Node, ctx: Ctx, round: &mut f32) -> Res<Option<What>> {
        let kind = n.kind.as_str();
        let sp = n.kind_span;
        if n.body.is_some() && KINDS.contains(&kind) && !matches!(kind, "group" | "clay" | "pool") {
            return Err(Diag::help(
                sp,
                tr!("у `{}` не может быть блока {{ }}", "`{}` cannot have a {{ }} block", kind),
                tr!("вместе фигуры собирают group {{ }} и clay(0.2) {{ }}", "use group {{ }} or clay(0.2) {{ }} to put shapes together"),
            ));
        }
        let prim = |kind, p: [f64; 4]| {
            Ok(Some(What::Prim(PrimDef { kind, p: p.map(|v| v as f32), outline: Vec::new() })))
        };
        const GONE: f64 = 1e-5;
        match kind {
            "group" | "clay" => {
                let mut soft = 0.0;
                if kind == "clay" {
                    let a = self.named(kind, &n.args, &["soft"], 0, sp)?;
                    soft = self.num_of(&a[0], 0.15)?.max(0.0);
                } else {
                    self.named(kind, &n.args, &[], 0, sp)?;
                }
                let Some(body) = &n.body else {
                    return Err(Diag::new(sp, tr!("после `{}` нужен блок {{ }}", "`{}` needs a {{ }} block", kind)));
                };
                let kids = self.scoped(body, Ctx { soft, lump: kind == "clay", ..ctx }, Vec::new())?;
                Ok((!kids.is_empty()).then_some(What::Group(kids)))
            }
            "ball" => {
                let a = self.named(kind, &n.args, &["r"], 1, sp)?;
                let r = self.num_of(&a[0], 1.0)?;
                if r <= GONE { Ok(None) } else { prim(PrimKind::Ball, [r, 0.0, 0.0, 0.0]) }
            }
            "egg" | "box" => {
                let names: &[&str] = if kind == "egg" { &["rx", "ry", "rz"] } else { &["w", "h", "d"] };
                let a = self.named(kind, &n.args, names, 1, sp)?;
                let v = match &a[0] {
                    Some((Value::Vec(v), _)) => *v,
                    _ => {
                        let x = self.num_of(&a[0], 1.0)?;
                        let y = self.num_of(&a[1], x)?;
                        DVec3::new(x, y, self.num_of(&a[2], x)?)
                    }
                };
                if v.min_element() <= GONE {
                    return Ok(None);
                }
                if kind == "egg" {
                    return prim(PrimKind::Egg, [v.x, v.y, v.z, 0.0]);
                }
                let h = v * 0.5;
                let r = take(round, h.min_element());
                prim(PrimKind::Box, [h.x, h.y, h.z, r])
            }
            "tube" => {
                let a = self.named(kind, &n.args, &["r", "h"], 2, sp)?;
                let (r, h) = (self.num_of(&a[0], 1.0)?, self.num_of(&a[1], 1.0)? * 0.5);
                if r.min(h) <= GONE {
                    return Ok(None);
                }
                let e = take(round, r.min(h));
                prim(PrimKind::Tube, [r, h, e, 0.0])
            }
            "cone" => {
                let a = self.named(kind, &n.args, &["r1", "r2", "h"], 3, sp)?;
                let (r1, r2) = (self.num_of(&a[0], 1.0)?.max(0.0), self.num_of(&a[1], 0.0)?.max(0.0));
                let h = self.num_of(&a[2], 1.0)? * 0.5;
                if r1.max(r2).min(h) <= GONE {
                    return Ok(None);
                }
                // rounding shrinks the cone first, so it must leave something of it
                let e = take(round, r1.max(r2).min(h) * 0.45);
                prim(PrimKind::Cone, [r1, r2, h, e])
            }
            "ring" => {
                let a = self.named(kind, &n.args, &["r", "thick"], 2, sp)?;
                let (r, w) = (self.num_of(&a[0], 1.0)?, self.num_of(&a[1], 0.2)?);
                if r.min(w) <= GONE { Ok(None) } else { prim(PrimKind::Ring, [r, w, 0.0, 0.0]) }
            }
            "limb" => {
                let a = self.named(kind, &n.args, &["a", "b", "r1", "r2"], 3, sp)?;
                let (p, q) = (self.vec_of(&a[0], Vec3::ZERO)?, self.vec_of(&a[1], Vec3::Y)?);
                let r1 = self.num_of(&a[2], 0.1)?;
                let r2 = self.num_of(&a[3], r1)?;
                if r1.max(r2) <= GONE {
                    return Ok(None);
                }
                let k = self.limb(p, q, r1 as f32, r2 as f32, ctx.mat, n)?;
                Ok(Some(What::Group(vec![k])))
            }
            "rope" => {
                let a = self.named(kind, &n.args, &["points", "r1", "r2"], 2, sp)?;
                let pts = self.points(&a[0], sp)?;
                let r1 = self.num_of(&a[1], 0.1)? as f32;
                let r2 = self.num_of(&a[2], r1 as f64)? as f32;
                if pts.len() < 2 {
                    return Err(Diag::new(sp, tr!("верёвке нужно хотя бы две точки", "a rope needs at least two points")));
                }
                if r1.max(r2) as f64 <= GONE {
                    return Ok(None);
                }
                let line = smooth_line(&pts, false, 6);
                let len: f32 = line.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>().max(1e-6);
                let mut kids = Vec::new();
                let mut done = 0.0;
                for w in line.windows(2) {
                    let next = done + w[0].distance(w[1]);
                    let r = |s: f32| (r1 + (r2 - r1) * s / len).max(1e-4);
                    kids.push(self.limb(w[0], w[1], r(done), r(next), ctx.mat, n)?);
                    done = next;
                }
                Ok(Some(What::Group(kids)))
            }
            "arm" => {
                let a = self.named(kind, &n.args, &["a", "b", "len", "r1", "r2", "bend"], 4, sp)?;
                let (p, q) = (self.vec_of(&a[0], Vec3::ZERO)?, self.vec_of(&a[1], Vec3::Y)?);
                let len = self.num_of(&a[2], 1.0)? as f32;
                let r1 = self.num_of(&a[3], 0.1)? as f32;
                let r2 = self.num_of(&a[4], r1 as f64)? as f32;
                let dir = self.vec_of(&a[5], Vec3::Z)?;
                if r1.max(r2) as f64 <= GONE {
                    return Ok(None);
                }
                let m = elbow(p, q, len, dir);
                let rm = (r1 + r2) * 0.5;
                let kids = vec![
                    self.limb(p, m, r1.max(1e-4), rm, ctx.mat, n)?,
                    self.limb(m, q, rm, r2.max(1e-4), ctx.mat, n)?,
                ];
                Ok(Some(What::Group(kids)))
            }
            "slab" | "lathe" => {
                let names: &[&str] = if kind == "slab" { &["points", "h"] } else { &["points"] };
                let a = self.named(kind, &n.args, names, names.len(), sp)?;
                let pts = self.points(&a[0], sp)?;
                if pts.len() < 3 {
                    return Err(Diag::new(sp, tr!("контуру нужно хотя бы три точки", "an outline needs at least three points")));
                }
                if pts.len() > 512 {
                    return Err(Diag::new(sp, tr!("в контуре больше 512 точек", "the outline has more than 512 points")));
                }
                let mut p = [0.0f32; 4];
                if kind == "slab" {
                    let h = self.num_of(&a[1], 1.0)? * 0.5;
                    if h <= GONE {
                        return Ok(None);
                    }
                    p = [h as f32, take(round, h) as f32, 0.0, 0.0];
                } else {
                    if pts.iter().any(|p| p.x < 0.0) {
                        return Err(Diag::help(
                            sp,
                            tr!("контур для lathe заходит за ось", "the lathe outline crosses the axis"),
                            tr!("первое число каждой точки это радиус, он не бывает меньше нуля", "the first number of each point is a radius and cannot be negative"),
                        ));
                    }
                    p[1] = take(round, 1e9) as f32;
                }
                let outline = pts.iter().map(|p| [p.x, p.y]).collect();
                let kind = if kind == "slab" { PrimKind::Slab } else { PrimKind::Lathe };
                Ok(Some(What::Prim(PrimDef { kind, p, outline })))
            }
            "word" => {
                let a = self.named(kind, &n.args, &["text", "h", "thick"], 2, sp)?;
                let text = match &a[0] {
                    Some((Value::Str(s), _)) => s.clone(),
                    Some((Value::Num(v), _)) => format!("{v}"),
                    Some((v, s)) => return Err(self.wrong(*s, &tr!("текст в кавычках", "text in quotes"), v)),
                    None => String::new(),
                };
                let h = self.num_of(&a[1], 1.0)? as f32;
                let r = self.num_of(&a[2], h as f64 * 0.12)? as f32;
                if h.min(r) as f64 <= GONE {
                    return Ok(None);
                }
                // the letter's outer edge is `h` tall, whatever its thickness
                let k = (h - 2.0 * r).max(h * 0.2);
                let (lines, unknown) = crate::letters::strokes(&text, 2.0 * r / k + 0.14);
                if let Some(c) = unknown {
                    return Err(Diag::help(
                        sp,
                        tr!("не умею лепить символ «{}»", "I cannot shape the character `{}`", c),
                        tr!("есть русские и латинские буквы, цифры и {}", "there are Latin and Russian letters, digits and {}", crate::letters::signs()),
                    ));
                }
                let mut kids = Vec::new();
                for line in lines {
                    for w in line.windows(2) {
                        let p = |q: [f32; 2]| Vec3::new(q[0] * k, q[1] * k + r, 0.0);
                        kids.push(self.limb(p(w[0]), p(w[1]), r, r, ctx.mat, n)?);
                    }
                }
                Ok((!kids.is_empty()).then_some(What::Group(kids)))
            }
            "picture" => {
                let a = self.named(kind, &n.args, &["file", "w", "h", "frame"], 1, sp)?;
                let frame = a[3].is_some().then(|| self.num_of(&a[3], 0.0)).transpose()?;
                let tex = self.picture(&a[0], frame)?;
                let img = &self.world.pictures[tex as usize];
                let (iw, ih) = (img.w as f64, img.h as f64);
                // on a screen a picture is as large as it is; elsewhere one unit tall
                let own = if self.world.finish.size.is_some() { (iw, ih) } else { (iw / ih, 1.0) };
                let (w, h) = match (&a[1], &a[2]) {
                    (None, None) => own,
                    (Some(_), None) => {
                        let w = self.num_of(&a[1], 1.0)?;
                        (w, w * ih / iw)
                    }
                    (None, Some(_)) => {
                        let h = self.num_of(&a[2], 1.0)?;
                        (h * iw / ih, h)
                    }
                    _ => (self.num_of(&a[1], 1.0)?, self.num_of(&a[2], 1.0)?),
                };
                flat_def(FlatKind::Picture, w, h, 1.0, 0.0, tex)
            }
            "card" => {
                let a = self.named(kind, &n.args, &["w", "h"], 1, sp)?;
                let w = self.num_of(&a[0], 1.0)?;
                flat_def(FlatKind::Card, w, self.num_of(&a[1], w)?, 0.0, 0.0, 0)
            }
            "puff" => {
                let a = self.named(kind, &n.args, &["r", "seed"], 1, sp)?;
                let r = self.num_of(&a[0], 1.0)? * 2.0;
                flat_def(FlatKind::Puff, r, r, 0.0, self.num_of(&a[1], 0.0)?, 0)
            }
            "steam" => {
                let a = self.named(kind, &n.args, &["w", "h", "turns", "seed"], 2, sp)?;
                let (w, h) = (self.num_of(&a[0], 1.0)?, self.num_of(&a[1], 1.0)?);
                let turns = self.num_of(&a[2], self.t / self.world.length)?;
                flat_def(FlatKind::Steam, w, h, turns - turns.floor(), self.num_of(&a[3], 0.0)?, self.shown(crate::shelf::Image::steam()))
            }
            "pool" => {
                let a = self.named(kind, &n.args, &["r", "t", "file", "seed"], 2, sp)?;
                let (r, t) = (self.num_of(&a[0], 1.0)?, self.num_of(&a[1], 0.0)?);
                let over = if a[2].is_some() { self.picture(&a[2], None)? } else { NO_PICTURE };
                let t = if (0.0..crate::sheet::POOL_LONG as f64).contains(&t) { t } else { -1.0 };
                let w = 2.0 * r * crate::sheet::POOL_REACH as f64;
                let mut what = flat_def(FlatKind::Pool, w, w, t, self.num_of(&a[3], 0.0)?, self.shown(crate::shelf::Image::splash()))?;
                if let Some(What::Flat(f)) = &mut what {
                    f.over = over;
                    f.tint = n.props.iter().any(|p| p.name == "color").then_some(ctx.mat.color);
                }
                let (Some(What::Flat(f)), Some(body)) = (&what, &n.body) else { return Ok(what) };
                // what swims in it stays whole: the liquid carries it, but does not bend it
                let (f, splash) = (*f, self.world.pictures[f.tex as usize].clone());
                let kids = self.scoped(body, ctx, Vec::new())?;
                for &k in &kids {
                    let it = &mut self.world.items[k as usize];
                    let own = Vec3::from(it.place.translation);
                    let s = crate::sheet::swim(&splash, f.p, f.seed, own.truncate() / r as f32);
                    let to = own + (s.by * r as f32).extend(0.0);
                    it.place = Affine3A::from_translation(to) * Affine3A::from_quat(s.turn) * Affine3A::from_scale(Vec3::splat(s.size)) * Affine3A::from_translation(-own) * it.place;
                    it.scale *= s.size;
                    it.air.opacity *= s.seen;
                }
                let liquid = Item {
                    op: Op::Add,
                    soft: 0.0,
                    place: Affine3A::IDENTITY,
                    scale: 1.0,
                    what: What::Flat(f),
                    round: 0.0,
                    shell: 0.0,
                    bump: [0.0; 2],
                    twist: 0.0,
                    bend: 0.0,
                    mat: ctx.mat,
                    air: Air::default(),
                    label: None,
                    kind: kind.into(),
                    span: n.span,
                    parent: None,
                    inner: true,
                    lump: false,
                };
                let mut all = vec![self.push(liquid, n.span)?];
                all.extend(kids);
                Ok(Some(What::Group(all)))
            }
            "light" | "spark" => {
                let a = self.named(kind, &n.args, &["r"], 1, sp)?;
                let r = self.num_of(&a[0], 1.0)? * 2.0;
                flat_def(if kind == "light" { FlatKind::Light } else { FlatKind::Spark }, r, r, 0.0, 0.0, 0)
            }
            "hoop" => {
                let a = self.named(kind, &n.args, &["r", "thick"], 1, sp)?;
                let r = self.num_of(&a[0], 1.0)?;
                let thick = self.num_of(&a[1], r * 0.05)?.max(1e-4);
                // room for the light around the line
                let r = if r <= 0.0 { 0.0 } else { (r + 2.0 * thick) * 2.0 };
                flat_def(FlatKind::Hoop, r, r, thick, 0.0, 0)
            }
            _ => {
                let Some(Value::Shape { params, body, level }) = self.look_up(kind).cloned() else {
                    let known: Vec<&str> = KINDS
                        .iter()
                        .copied()
                        .chain(SETTINGS.iter().copied())
                        .chain(self.vars.iter().filter(|(_, v)| matches!(v, Value::Shape { .. })).map(|(n, _)| *n))
                        .collect();
                    let help = match closest(kind, known.iter().copied()) {
                        Some(k) => tr!("может быть, `{}`?", "did you mean `{}`?", k),
                        None if PROPS.contains(&kind) => tr!("свойства пишутся после фигуры", "properties go after a shape"),
                        None => tr!("есть: {}. Свою фигуру описывают так: shape имя(...) {{ }}", "there are: {}. Describe your own with: shape name(...) {{ }}", KINDS.join(", ")),
                    };
                    return Err(Diag::help(sp, tr!("нет такой фигуры: `{}`", "no such shape: `{}`", kind), help));
                };
                if n.body.is_some() {
                    return Err(Diag::new(sp, tr!("у своей фигуры блок {{ }} пишется там, где она описана", "a shape's {{ }} block goes where the shape is described")));
                }
                let names: Vec<&str> = params.iter().map(|p| p.0.as_str()).collect();
                let need = params.iter().filter(|p| p.1.is_none()).count();
                let vals = self.named(kind, &n.args, &names, 0, sp)?;
                self.calls += 1;
                if self.calls > 24 {
                    return Err(Diag::new(sp, tr!("фигура `{}` вызывает сама себя без конца", "the shape `{}` calls itself without end", kind)));
                }
                let mut bind = Vec::new();
                for ((name, default), v) in params.iter().zip(vals) {
                    let v = match (v, default) {
                        (Some((v, _)), _) => v,
                        (None, Some(d)) => self.at_level(level, |e| e.expr(d))?,
                        (None, None) => {
                            return Err(Diag::help(
                                sp,
                                tr!("у `{}` не задан `{}`", "`{}` is missing `{}`", kind, name),
                                tr!("нужно значений: {} ({})", "it needs {} values: ({})", need, names.join(", ")),
                            ));
                        }
                    };
                    bind.push((name.as_str(), v));
                }
                let kids = self.at_level(level, |e| e.scoped(body, ctx, bind))?;
                self.calls -= 1;
                Ok((!kids.is_empty()).then_some(What::Group(kids)))
            }
        }
    }

    /// A picture file by its name: which of the world's pictures it is.
    /// `frame` picks one of the pictures when the name is that of a folder.
    fn picture(&mut self, v: &Option<(Value<'a>, Span)>, frame: Option<f64>) -> Res<u32> {
        let Some((Value::Str(name), sp)) = v else {
            let s = v.as_ref().map_or(Span { start: 0, end: 0 }, |v| v.1);
            return Err(Diag::help(s, tr!("здесь нужно имя файла в кавычках", "expected a file name in quotes"), "picture(\"soup.png\")".into()));
        };
        let mut name: &str = name;
        let list;
        if name.ends_with('/') || frame.is_some() {
            if !self.folders.contains_key(name) {
                let list = self.shelf.folder(name).map_err(|e| Diag::help(*sp, tr!("не открылась папка {}", "cannot open the folder {}", name), e))?;
                self.folders.insert(name.into(), list);
            }
            list = self.folders[name].clone();
            name = &list[(frame.unwrap_or(0.0).floor() as i64).rem_euclid(list.len() as i64) as usize];
        }
        if let Some(i) = self.taken.get(name) {
            return Ok(*i);
        }
        let img = self.shelf.get(name).map_err(|e| Diag::help(*sp, tr!("не открылась картинка {}", "cannot open the picture {}", name), e))?;
        let i = self.shown(img);
        self.taken.insert(name.into(), i);
        Ok(i)
    }

    /// The place of a picture among those of the scene.
    fn shown(&mut self, img: Arc<crate::shelf::Image>) -> u32 {
        if let Some(i) = self.world.pictures.iter().position(|p| Arc::ptr_eq(p, &img)) {
            return i as u32;
        }
        self.world.pictures.push(img);
        self.world.pictures.len() as u32 - 1
    }

    /// A segment from `a` to `b` as an inner item.
    fn limb(&mut self, a: Vec3, b: Vec3, r1: f32, r2: f32, mat: Mat, n: &Node) -> Res<u32> {
        if !(a.is_finite() && b.is_finite()) {
            return Err(Diag::new(n.span, tr!("точка получилась не числом (деление на ноль?)", "a point is not a finite number (division by zero?)")));
        }
        let d = b - a;
        let len = d.length();
        let q = if len > 1e-6 { Quat::from_rotation_arc(Vec3::Y, d / len) } else { Quat::IDENTITY };
        let item = Item {
            op: Op::Add,
            soft: 0.0,
            place: Affine3A::from_rotation_translation(q, a),
            scale: 1.0,
            what: What::Prim(PrimDef { kind: PrimKind::Limb, p: [r1.max(0.0), r2.max(0.0), len, 0.0], outline: Vec::new() }),
            round: 0.0,
            shell: 0.0,
            bump: [0.0; 2],
            twist: 0.0,
            bend: 0.0,
            mat,
            air: Air::default(),
            label: None,
            kind: n.kind.clone(),
            span: n.span,
            parent: None,
            inner: true,
            lump: false,
        };
        self.push(item, n.span)
    }

    fn points(&mut self, v: &Option<(Value<'a>, Span)>, sp: Span) -> Res<Vec<Vec3>> {
        let Some((Value::List(items), sp)) = v else {
            let s = v.as_ref().map_or(sp, |v| v.1);
            return Err(Diag::help(s, tr!("здесь нужен список точек", "expected a list of points"), "[(0, 0), (1, 0), (1, 2)]".into()));
        };
        items
            .iter()
            .map(|p| match p {
                Value::Vec(v) if v.is_finite() => Ok(v.as_vec3()),
                v => Err(self.wrong(*sp, &tr!("точка", "a point"), v)),
            })
            .collect()
    }

    // ----------------------------------------------------------------- values

    fn look_up(&self, name: &str) -> Option<&Value<'a>> {
        self.vars.iter().rev().find(|(n, _)| *n == name).map(|(_, v)| v)
    }

    fn wrong(&self, sp: Span, want: &str, got: &Value) -> Box<Diag> {
        Diag::new(sp, tr!("здесь нужно: {}, а получилось: {}", "expected {}, got {}", want, got.what()))
    }

    fn num(&mut self, e: &'a Expr) -> Res<f64> {
        let v = self.expr(e)?;
        self.as_num(&v, e.span())
    }

    fn as_num(&self, v: &Value, sp: Span) -> Res<f64> {
        match v {
            Value::Num(v) if v.is_finite() => Ok(*v),
            Value::Num(_) => Err(Diag::new(sp, tr!("здесь получилось не число (деление на ноль?)", "this is not a finite number (division by zero?)"))),
            v => Err(self.wrong(sp, &tr!("число", "a number"), v)),
        }
    }

    fn vec3(&mut self, e: &'a Expr) -> Res<Vec3> {
        match self.expr(e)? {
            Value::Vec(v) => Ok(v.as_vec3()),
            v => Err(Diag::help(
                e.span(),
                tr!("здесь нужна точка, а получилось: {}", "expected a point, got {}", v.what()),
                tr!("точка пишется как (x, y, z)", "write a point as (x, y, z)"),
            )),
        }
    }

    fn num_of(&self, v: &Option<(Value, Span)>, default: f64) -> Res<f64> {
        v.as_ref().map_or(Ok(default), |(v, s)| self.as_num(v, *s))
    }

    fn vec_of(&self, v: &Option<(Value, Span)>, default: Vec3) -> Res<Vec3> {
        match v {
            None => Ok(default),
            Some((Value::Vec(v), _)) => Ok(v.as_vec3()),
            Some((v, s)) => Err(self.wrong(*s, &tr!("точка (x, y, z)", "a point (x, y, z)"), v)),
        }
    }

    fn color_of(&self, v: &Option<(Value, Span)>, default: Vec3) -> Res<Vec3> {
        match v {
            None => Ok(default),
            Some((Value::Color(c), _)) => Ok(*c),
            Some((Value::Mat(m), _)) => Ok(m.color),
            Some((v, s)) => Err(self.wrong(*s, &tr!("цвет", "a colour"), v)),
        }
    }

    /// Match arguments with parameter names. Order first, `name=value` anywhere.
    fn named(&mut self, what: &str, args: &'a [Arg], names: &[&str], need: usize, sp: Span) -> Res<Named<'a>> {
        let mut out: Named<'a> = vec![None; names.len()];
        let usage = || format!("{what}({})", names.join(", "));
        for (i, a) in args.iter().enumerate() {
            let slot = match &a.name {
                Some((n, s)) => names.iter().position(|k| k == n).ok_or_else(|| {
                    Diag::help(*s, tr!("у `{}` нет параметра `{}`", "`{}` has no parameter `{}`", what, n), usage())
                })?,
                None => i,
            };
            if slot >= names.len() {
                return Err(Diag::help(a.value.span(), tr!("лишнее значение у `{}`", "too many values for `{}`", what), usage()));
            }
            out[slot] = Some((self.expr(&a.value)?, a.value.span()));
        }
        // a point in the first place stands for the numbers it holds
        if need > 0 && out.iter().take(need).any(|v| v.is_none()) {
            return Err(Diag::help(sp, tr!("у `{}` не хватает значений", "`{}` needs more values", what), usage()));
        }
        Ok(out)
    }

    fn expr(&mut self, e: &'a Expr) -> Res<Value<'a>> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(Diag::new(e.span(), tr!("сцена считается слишком долго", "the scene takes too long to compute")));
        }
        Ok(match e {
            Expr::Num(v, _) => Value::Num(*v),
            Expr::Color(c, _) => Value::Color(srgb_to_linear(*c)),
            Expr::Str(s, _) => Value::Str(s.clone()),
            Expr::Var(n, s) => match self.look_up(n) {
                Some(v) => v.clone(),
                None => {
                    let help = match closest(n, self.vars.iter().map(|v| v.0)) {
                        Some(k) => tr!("может быть, `{}`?", "did you mean `{}`?", k),
                        None => tr!("имя задают так: let {} = ...", "give it a value first: let {} = ...", n),
                    };
                    return Err(Diag::help(*s, tr!("имя `{}` нигде не задано", "`{}` is not defined", n), help));
                }
            },
            Expr::Vec(items, _) => {
                let mut v = DVec3::ZERO;
                for (i, it) in items.iter().enumerate() {
                    // infinities are reported where the point is used
                    let n = self.expr(it)?;
                    v[i] = match n {
                        Value::Num(n) => n,
                        n => return Err(self.wrong(it.span(), &tr!("число", "a number"), &n)),
                    };
                }
                Value::Vec(v)
            }
            Expr::List(items, _) => {
                let mut v = Vec::with_capacity(items.len());
                for it in items {
                    v.push(self.expr(it)?);
                }
                Value::List(Rc::new(v))
            }
            Expr::Neg(a, s) => match self.expr(a)? {
                Value::Num(v) => Value::Num(-v),
                Value::Vec(v) => Value::Vec(-v),
                v => return Err(self.wrong(*s, &tr!("число или точка", "a number or a point"), &v)),
            },
            Expr::Part(a, k, s) => match self.expr(a)? {
                Value::Vec(v) => Value::Num(v[*k as usize]),
                v => return Err(self.wrong(*s, &tr!("точка", "a point"), &v)),
            },
            Expr::Bin(op, a, b, s) => {
                let (a, b) = (self.expr(a)?, self.expr(b)?);
                self.binary(op, a, b, *s)?
            }
            Expr::Call(n, args, s) => self.call(n, args, *s)?,
        })
    }

    fn binary(&self, op: &str, a: Value<'a>, b: Value<'a>, s: Span) -> Res<Value<'a>> {
        use Value::*;
        Ok(match (op, a, b) {
            (op, Num(a), Num(b)) => Num(match op {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "/" => a / b,
                "%" => a.rem_euclid(b),
                "^" => a.powf(b),
                "==" => f64::from(a == b),
                "!=" => f64::from(a != b),
                "&&" => f64::from(a != 0.0 && b != 0.0),
                "||" => f64::from(a != 0.0 || b != 0.0),
                "<" => f64::from(a < b),
                ">" => f64::from(a > b),
                "<=" => f64::from(a <= b),
                _ => f64::from(a >= b),
            }),
            ("+", Vec(a), Vec(b)) => Vec(a + b),
            ("-", Vec(a), Vec(b)) => Vec(a - b),
            ("*", Vec(a), Vec(b)) => Vec(a * b),
            ("*", Vec(a), Num(b)) | ("*", Num(b), Vec(a)) => Vec(a * b),
            ("/", Vec(a), Num(b)) => Vec(a / b),
            ("*", Color(a), Num(b)) | ("*", Num(b), Color(a)) => Color(a * b as f32),
            (op, a, b) => {
                return Err(Diag::new(
                    s,
                    tr!("нельзя посчитать: {} {} {}", "cannot compute {} {} {}", a.what(), op, b.what()),
                ));
            }
        })
    }

    fn call(&mut self, name: &'a str, args: &'a [Arg], s: Span) -> Res<Value<'a>> {
        if let Some(Value::Func { params, body, level }) = self.look_up(name).cloned() {
            let names: Vec<&str> = params.iter().map(|p| p.as_str()).collect();
            let vals = self.named(name, args, &names, names.len(), s)?;
            self.calls += 1;
            if self.calls > 60 {
                return Err(Diag::new(s, tr!("функция `{}` вызывает сама себя без конца", "the function `{}` calls itself without end", name)));
            }
            let r = self.at_level(level, |e| {
                let start = e.vars.len();
                e.scopes.push(start);
                e.vars.extend(names.iter().zip(vals).map(|(n, v)| (*n, v.unwrap().0)));
                let r = e.expr(body);
                e.scopes.pop();
                r
            });
            self.calls -= 1;
            return r;
        }
        if name == "mat" {
            let a = self.named(name, args, &["color", "rough", "metal", "glow", "clear"], 1, s)?;
            return Ok(Value::Mat(Mat {
                color: self.color_of(&a[0], Vec3::ONE)?,
                rough: self.num_of(&a[1], 0.65)?.clamp(0.03, 1.0) as f32,
                metal: self.num_of(&a[2], 0.0)?.clamp(0.0, 1.0) as f32,
                glow: self.num_of(&a[3], 0.0)?.max(0.0) as f32,
                clear: self.num_of(&a[4], 0.0)?.clamp(0.0, 1.0) as f32,
            }));
        }
        if name == "after" {
            let a = self.named(name, args, &["moment"], 1, s)?;
            // round the clip: what begins near its end goes on at its start
            let len = self.world.length;
            return Ok(Value::Num((self.t - self.num_of(&a[0], 0.0)? + len * 0.5).rem_euclid(len) - len * 0.5));
        }
        if name == "pixel" {
            let a = self.named(name, args, &["file", "x", "y"], 3, s)?;
            let (x, y) = (self.num_of(&a[1], 0.0)?, self.num_of(&a[2], 0.0)?);
            let k = self.picture(&a[0], None)?;
            return Ok(Value::Num(self.world.pictures[k as usize].bright(x.floor() as i64, y.floor() as i64) as f64));
        }
        let mut v = Vec::with_capacity(args.len());
        for a in args {
            if let Some((n, sp)) = &a.name {
                return Err(Diag::new(*sp, tr!("функция `{}` принимает значения по порядку, без `{}=`", "`{}` takes its values in order, without `{}=`", name, n)));
            }
            v.push(self.expr(&a.value)?);
        }
        crate::functions::call(name, &v.iter().map(simple).collect::<Vec<_>>()).map(back).map_err(|e| {
            use crate::functions::Fail::*;
            match e {
                Unknown => {
                    let known = crate::functions::NAMES.iter().copied().chain(["mat", "after", "pixel"]).chain(
                        self.vars.iter().filter(|(_, v)| matches!(v, Value::Func { .. })).map(|(n, _)| *n),
                    );
                    let help = match closest(name, known) {
                        Some(k) => tr!("может быть, `{}`?", "did you mean `{}`?", k),
                        None if KINDS.contains(&name) => tr!("`{}` это фигура, а не значение", "`{}` is a shape, not a value", name),
                        None => tr!("есть: {}", "there are: {}", crate::functions::NAMES.join(", ")),
                    };
                    Diag::help(s, tr!("нет такой функции: `{}`", "no such function: `{}`", name), help)
                }
                Usage(u) => Diag::help(s, tr!("не те значения у `{}`", "wrong values for `{}`", name), u.into()),
            }
        })
    }
}

fn flat_def(kind: FlatKind, w: f64, h: f64, p: f64, seed: f64, tex: u32) -> Res<Option<What>> {
    if w.min(h) <= 1e-5 {
        return Ok(None);
    }
    Ok(Some(What::Flat(FlatDef { kind, half: Vec2::new(w as f32, h as f32) * 0.5, p: p as f32, seed: seed as f32, tex, over: NO_PICTURE, tint: None })))
}

/// Rounding that keeps the size: the part takes the value, the outer property is used up.
fn take(round: &mut f32, most: f64) -> f64 {
    let r = (*round as f64).clamp(0.0, most);
    *round = 0.0;
    r
}

fn simple(v: &Value) -> crate::functions::V {
    use crate::functions::V;
    match v {
        Value::Num(v) => V::Num(*v),
        Value::Vec(v) => V::Vec(*v),
        Value::Color(c) => V::Color(*c),
        Value::List(l) => V::List(l.iter().map(simple).collect()),
        Value::Str(s) => V::Str(s.clone()),
        _ => V::Other,
    }
}

fn back<'a>(v: crate::functions::V) -> Value<'a> {
    use crate::functions::V;
    match v {
        V::Num(v) => Value::Num(v),
        V::Vec(v) => Value::Vec(v),
        V::Color(c) => Value::Color(c),
        V::List(l) => Value::List(Rc::new(l.into_iter().map(back).collect())),
        V::Str(s) => Value::Str(s),
        V::Other => Value::Num(0.0),
    }
}

/// The middle joint of a two-part arm of total length `len` from `a` to `b`,
/// bent towards `dir`. When `b` is out of reach the arm stretches.
pub fn elbow(a: Vec3, b: Vec3, len: f32, dir: Vec3) -> Vec3 {
    let d = b - a;
    let dist = d.length();
    let mid = (a + b) * 0.5;
    let half = len.max(0.0) * 0.5;
    let lift = (half * half - dist * dist * 0.25).max(0.0).sqrt();
    let along = d.try_normalize().unwrap_or(Vec3::Y);
    let side = dir - along * dir.dot(along);
    let side = side.try_normalize().unwrap_or_else(|| along.any_orthonormal_vector());
    mid + side * lift
}

/// A smooth line through the points (centripetal Catmull-Rom).
pub fn smooth_line(p: &[Vec3], closed: bool, steps: usize) -> Vec<Vec3> {
    let n = p.len();
    if n < 3 {
        return p.to_vec();
    }
    let get = |i: isize| -> Vec3 {
        if closed {
            p[i.rem_euclid(n as isize) as usize]
        } else if i < 0 {
            p[0] * 2.0 - p[1]
        } else if i as usize >= n {
            p[n - 1] * 2.0 - p[n - 2]
        } else {
            p[i as usize]
        }
    };
    let spans = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(spans * steps + 1);
    for s in 0..spans as isize {
        let (a, b, c, d) = (get(s - 1), get(s), get(s + 1), get(s + 2));
        let gap = |p: Vec3, q: Vec3| p.distance(q).sqrt().max(1e-4);
        let (t1, t2, t3) = (gap(a, b), gap(b, c), gap(c, d));
        let m1 = ((b - a) / t1 - (c - a) / (t1 + t2) + (c - b) / t2) * t2;
        let m2 = ((c - b) / t2 - (d - b) / (t2 + t3) + (d - c) / t3) * t2;
        for k in 0..steps {
            let u = k as f32 / steps as f32;
            let (u2, u3) = (u * u, u * u * u);
            out.push(
                b * (2.0 * u3 - 3.0 * u2 + 1.0)
                    + m1 * (u3 - 2.0 * u2 + u)
                    + c * (3.0 * u2 - 2.0 * u3)
                    + m2 * (u3 - u2),
            );
        }
    }
    if !closed {
        out.push(p[n - 1]);
    }
    out
}
