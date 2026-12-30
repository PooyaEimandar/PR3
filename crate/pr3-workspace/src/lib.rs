//! The Programming ability's hands (docs RFC-004, Sec. 5): a copy of the folder the user
//! chose, the tools that read and change that copy, the changes the user reviews, and the
//! box in which the project's programs run.
//!
//! The model reaches only the copy. The user's own folder changes only in
//! [`Project::apply`] and [`Project::undo`], which no tool calls. Programs see a throwaway
//! duplicate of the copy, so they cannot change what the user reviews.

#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_macros))] // tests may assert (clippy.toml)

mod check;
mod copy;
mod diff;
mod language;
mod sandbox;
mod store;
mod tool;

pub use check::check;
pub use copy::{Change, Kind, Project};
pub use diff::{Hunk, Line, Mark};
pub use store::Workspaces;
pub use tool::tools;
