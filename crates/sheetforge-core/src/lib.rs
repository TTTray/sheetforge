//! SheetForge core: geometry, document model, import/export, plasma CAM, nesting and
//! post-processing. No UI code lives here, so it can be driven from the GUI, a CLI or tests.

pub mod api;
pub mod cam;
pub mod check;
pub mod curves;
pub mod doc;
pub mod edit;
pub mod export;
pub mod gcode;
pub mod generators;
pub mod geom;
pub mod import;
pub mod job;
pub mod library;
pub mod makers;
pub mod nest;
pub mod nodes;
pub mod post;
pub mod raster;
pub mod region;
pub mod script;
pub mod sim;
pub mod sketch;
pub mod sketch_ops;
mod sketch_more;
pub mod formula;
mod sketch_engine;
pub mod text;
pub mod tune;
pub mod control_auth;
pub mod util;

pub use doc::{Document, Id, Units};
pub use geom::{BBox, Contour, V2, Vertex, Xform, v2};
