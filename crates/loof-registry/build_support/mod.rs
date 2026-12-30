//! Build-time logic of `build.rs`, kept in a module so the tests (`tests/template_tests.rs`) run
//! the same code on small registries: the raw TOML shapes, the alias graph and its rules, and the
//! variation template.
#![allow(dead_code)]

pub mod graph;
pub mod raw;
pub mod summary;
pub mod template;
pub mod wording;
