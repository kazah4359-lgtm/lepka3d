//! One moment of a scene: every expression computed, every shape placed.

use crate::ast::Op;
use crate::diag::Span;
use glam::{Affine3A, Vec3};

/// What a surface looks like. Colours are linear light, not sRGB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat {
    pub color: Vec3,
    pub rough: f32,
    pub metal: f32,
    pub glow: f32,
}

impl Default for Mat {
    fn default() -> Self {
        Mat { color: Vec3::new(0.62, 0.58, 0.54), rough: 0.65, metal: 0.0, glow: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum PrimKind {
    /// p = radius
    Ball = 0,
    /// p = radii
    Egg = 1,
    /// p = half sizes, rounding
    Box = 2,
    /// p = radius, half height, rounding
    Tube = 3,
    /// p = bottom radius, top radius, half height, rounding
    Cone = 4,
    /// p = ring radius, thickness radius
    Ring = 5,
    /// p = bottom radius, top radius, length; starts at the origin, goes up Y
    Limb = 6,
    /// outline pushed along Z; p = half depth, rounding
    Slab = 7,
    /// outline turned around Y; p = _, rounding
    Lathe = 8,
}

#[derive(Clone, Debug)]
pub struct PrimDef {
    pub kind: PrimKind,
    pub p: [f32; 4],
    /// Closed outline, for slab and lathe.
    pub outline: Vec<[f32; 2]>,
}

#[derive(Clone, Debug)]
pub enum What {
    Prim(PrimDef),
    Group(Vec<u32>),
}

/// A placed shape. Its children come before it in `World::nodes`.
#[derive(Clone, Debug)]
pub struct Item {
    pub op: Op,
    /// Width of the soft seam with what was there before it.
    pub soft: f32,
    /// Own space to the parent's space.
    pub place: Affine3A,
    /// The smallest stretch in `place`.
    pub scale: f32,
    pub what: What,
    pub round: f32,
    pub shell: f32,
    pub bump: [f32; 2],
    /// Degrees per unit.
    pub twist: f32,
    pub bend: f32,
    pub mat: Mat,
    pub label: Option<String>,
    pub kind: String,
    /// The statement in the scene text.
    pub span: Span,
    pub parent: Option<u32>,
    /// Built by the engine (a segment of a rope, a letter's stroke), not written by hand.
    pub inner: bool,
    /// The parent is `clay`: its parts are meant to be one lump.
    pub lump: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub from: Vec3,
    pub look: Vec3,
    /// Focal length for a 36 mm wide film: 24 is wide, 50 is natural, 100 is a portrait.
    pub lens: f32,
}

impl Camera {
    /// Right, up and forward, and the half-width of the picture at distance 1.
    pub fn basis(&self) -> (Vec3, Vec3, Vec3, f32) {
        let f = (self.look - self.from).try_normalize().unwrap_or(Vec3::NEG_Z);
        let up = if f.y.abs() > 0.999 { Vec3::NEG_Z * f.y.signum() } else { Vec3::Y };
        let r = f.cross(up).normalize();
        (r, r.cross(f), f, 18.0 / self.lens.max(1.0))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Sun {
    /// Unit vector towards the sun.
    pub dir: Vec3,
    /// Colour times power.
    pub light: Vec3,
    /// Tangent of the sun's angular radius: 0 is a hard shadow.
    pub soft: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Lamp {
    pub at: Vec3,
    pub light: Vec3,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Ground {
    pub color: Vec3,
    pub rough: f32,
    pub y: f32,
}

#[derive(Clone, Debug)]
pub struct KnobInfo {
    pub name: String,
    pub title: Option<String>,
    pub min: f64,
    pub max: f64,
    pub value: f64,
    /// Where the default is written, when it is a plain number.
    pub value_span: Option<Span>,
}

#[derive(Clone, Debug)]
pub struct World {
    pub items: Vec<Item>,
    pub roots: Vec<u32>,
    pub camera: Option<Camera>,
    pub sky_top: Vec3,
    pub sky_bottom: Vec3,
    pub sun: Sun,
    pub lamps: Vec<Lamp>,
    pub ground: Option<Ground>,
    pub length: f64,
    pub fps: f64,
    pub knobs: Vec<KnobInfo>,
}

impl World {
    /// The nearest thing a person wrote by hand, for an item the engine may have built.
    pub fn written(&self, mut i: u32) -> u32 {
        while self.items[i as usize].inner {
            match self.items[i as usize].parent {
                Some(p) => i = p,
                None => break,
            }
        }
        i
    }

    /// From the outermost item down to `i`.
    pub fn path(&self, i: u32) -> Vec<u32> {
        let mut out = vec![i];
        while let Some(p) = self.items[out[out.len() - 1] as usize].parent {
            out.push(p);
        }
        out.reverse();
        out
    }

    pub fn name(&self, i: u32) -> String {
        let it = &self.items[i as usize];
        it.label.clone().unwrap_or_else(|| it.kind.clone())
    }

    /// Own space of item `i` to the world, ignoring twist and bend.
    pub fn to_world(&self, i: u32) -> Affine3A {
        let mut m = self.items[i as usize].place;
        let mut at = self.items[i as usize].parent;
        while let Some(p) = at {
            m = self.items[p as usize].place * m;
            at = self.items[p as usize].parent;
        }
        m
    }
}

pub fn srgb_to_linear(c: [u8; 3]) -> Vec3 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    Vec3::new(f(c[0]), f(c[1]), f(c[2]))
}

pub fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.0031308 { v.max(0.0) * 12.92 } else { 1.055 * v.min(1.0).powf(1.0 / 2.4) - 0.055 }
}
