//! Persistent headless `NIVO Core` daemon.
//!
//! Owns the system tray, native Win32 message loop & timers, Named Pipe IPC
//! server, `state.json` persistence, startup registry toggle, background Codex
//! workers, low-quota notifications, and on-demand UI process lifecycle —
//! without initializing `eframe`, `egui`, or OpenGL.

pub mod notifications;
pub mod runtime;
pub mod scheduler;
pub mod state;
pub mod tray;

pub use runtime::run;
