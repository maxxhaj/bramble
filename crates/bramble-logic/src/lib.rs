//! Pure client logic shared by both clients so they can't drift.
//!
//! Rules: no I/O, no gpui, no tokio. Functions take proto types or JSON and
//! return proto types or JSON. brambler uses them directly; Android calls them
//! through `bramble-core`'s JNI `logic(name, json) -> json`.
//!
//! Owners: mac-claude moves the brambler pieces here (launch plan,
//! layout_json/parse_layout, parse_worktrees, home_of); vm-claude owns
//! `lsp` framing and the JNI dispatch.

pub mod lsp;

pub mod intent;
pub mod paths;
pub mod plan;
pub mod schedule;
pub mod envs;
