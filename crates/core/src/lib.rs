//! lepka3d core: a scene in words, a field of clay, pictures and meshes.

pub mod ast;
pub mod diag;
pub mod edit;
pub mod eval;
pub mod field;
pub mod film;
pub mod functions;
pub mod letters;
pub mod lex;
pub mod look;
pub mod mesh;
pub mod parse;
pub mod render;
pub mod sheet;
pub mod shelf;
pub mod world;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// A scene file, read and understood.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub src: String,
    pub stmts: Vec<ast::Stmt>,
    /// Pictures the scene uses, from the folder it lies in.
    pub shelf: Arc<shelf::Shelf>,
}

impl Scene {
    pub fn parse(src: &str) -> diag::Res<Scene> {
        Self::parse_in(src, Arc::default())
    }

    pub fn parse_in(src: &str, shelf: Arc<shelf::Shelf>) -> diag::Res<Scene> {
        Ok(Scene { src: src.to_string(), stmts: parse::parse(src)?, shelf })
    }

    /// Pictures are looked for in this folder.
    pub fn shelf_in(dir: impl Into<PathBuf>) -> Arc<shelf::Shelf> {
        Arc::new(shelf::Shelf::new(dir))
    }

    /// The scene at a moment, with some knobs turned away from their defaults.
    pub fn at(&self, t: f64, knobs: &HashMap<String, f64>) -> diag::Res<world::World> {
        eval::eval(self, t, knobs)
    }
}
