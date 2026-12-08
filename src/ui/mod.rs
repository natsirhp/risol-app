//! The egui front end. Everything GUI-specific lives under this module; the
//! document model and editing logic come from the `flowdraft` library.

mod app;
mod backstage;
mod canvas;
mod commands;
mod icons;
mod looks;
mod process_ui;
mod panels;
mod panes;
mod ribbon;
mod rulers;
mod selftest;
mod risol_icons;
mod stencils;
mod taskbar;
mod theme;
mod titlebar;
mod view;

pub use app::DiagramApp;
pub use taskbar::set_app_user_model_id;
