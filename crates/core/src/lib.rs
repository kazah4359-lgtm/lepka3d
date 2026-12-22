//! lepka3d core: a scene in words, a field of clay, pictures and meshes.

pub mod ast;
pub mod diag;
pub mod edit;
pub mod eval;
pub mod field;
pub mod functions;
pub mod letters;
pub mod lex;
pub mod look;
pub mod mesh;
pub mod parse;
pub mod render;
pub mod world;

use std::collections::HashMap;

/// A scene file, read and understood.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub src: String,
    pub stmts: Vec<ast::Stmt>,
}

impl Scene {
    pub fn parse(src: &str) -> diag::Res<Scene> {
        Ok(Scene { src: src.to_string(), stmts: parse::parse(src)? })
    }

    /// The scene at a moment, with some knobs turned away from their defaults.
    pub fn at(&self, t: f64, knobs: &HashMap<String, f64>) -> diag::Res<world::World> {
        eval::eval(&self.stmts, t, knobs)
    }
}
