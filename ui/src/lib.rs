//! crabsim's UI logic, in plain Rust with no Bevy types, so it can be tested without a window.
//! The binary in `main.rs` draws what this works out, with Bevy and egui.

pub mod agents;
pub mod attributes;
pub mod badges;
mod behind;
pub mod camera;
pub mod chat;
pub mod code_window;
pub mod decisions;
pub mod dock;
pub mod editing;
pub mod fetch;
pub mod flaws;
pub mod groups;
pub mod help;
pub mod history;
pub mod inspector;
pub mod keys;
pub mod libraries;
pub mod logo;
pub mod markdown;
pub mod marks;
pub mod observer;
pub mod pace;
pub mod palette;
pub mod paths;
pub mod rail;
pub mod performance;
pub mod runs;
pub mod scenarios;
pub mod shared_libraries;
pub mod status;
pub mod stored;
pub mod theme;
pub mod view;
pub mod window_bar;
pub mod workspace;
