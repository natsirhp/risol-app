//! FlowDraft core: the diagram document model and everything that works on
//! it without a GUI - editing with undo/redo, connector routing, JSON files,
//! and SVG/PNG export. The egui front end lives in the binary (`src/ui`), so a
//! different GUI can be put on top of this library later.

pub mod assay;
pub mod blocklook;
pub mod brand;
pub mod check;
pub mod cli;
pub mod contract;
pub mod control;
pub mod data_prep;
pub mod drawing;
pub mod editor;
pub mod example;
pub mod export;
pub mod fake_engine;
pub mod flowsheet;
pub mod geometry;
pub mod history;
pub mod io;
pub mod mcp;
pub mod model;
pub mod process;
pub mod reports;
pub mod routing;
pub mod solver_run;
pub mod stencil;
pub mod tools;
pub mod unitset;
pub mod units;

pub use editor::Editor;
pub use model::Document;
