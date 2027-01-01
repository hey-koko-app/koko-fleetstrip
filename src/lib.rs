//! FleetStrip: a live status strip for your Mac and the machines around it.
//! Drives USB LCD bar panels such as the Thermalright Trofeo Vision 11.3".

pub mod app;
pub mod claude;
pub mod claude_tokens;
pub mod claude_usage;
pub mod codex;
pub mod codex_tokens;
pub mod codex_usage;
pub mod config;
pub mod desktop;
pub mod editor;
pub mod engine;
pub mod feeds;
pub mod fleet;
pub mod floating;
pub mod gallery;
#[cfg(target_os = "linux")]
pub mod headless;
pub mod i18n;
pub mod icon;
pub mod layout;
pub mod lunar;
pub mod media;
pub mod metrics;
pub mod output;
pub mod panel;
mod parts;
pub mod platform;
pub mod plugins;
pub mod render;
pub mod roam;
pub mod screens;
pub mod seasons;
pub mod settings_window;
#[cfg(unix)]
mod signals;
pub mod sky;
pub mod snapshot;
mod spans;
pub mod theme;
pub mod timefmt;
pub mod widgets;
pub mod zones;
