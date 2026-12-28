//! CatPod: a tray runner that moves with your system load, and instant file search.

pub mod core;
pub mod game;
pub mod history;
pub mod icons;
pub mod svgpath;
pub mod update;
#[cfg(windows)]
pub mod win;
