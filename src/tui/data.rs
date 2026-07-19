//! Shim: the Snapshot read-model was lifted to `crate::snapshot` in P3a so
//! the GUI shares it. The TUI keeps importing `super::data::Snapshot`.

pub use crate::snapshot::Snapshot;
