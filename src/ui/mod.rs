//! 展示层：全部在主线程。只读引擎发来的 UiUpdate，不直接碰采集器。

mod app;
mod dash_draw;
mod desktop;
mod panel;
pub mod preview;
mod theme;

pub use app::{post_update, run};
