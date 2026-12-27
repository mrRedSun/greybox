//! The decisions behind greybox, as pure functions over values.
//!
//! [`Lexicon`] translates text both ways and proves that a text survives the
//! round trip. [`Config`] is the parsed project configuration. [`Curtain`]
//! decides which paths and contents a sandbox may see.

mod config;
mod curtain;
mod forms;
mod lexicon;
mod reading;

pub use config::{Config, ConfigError, Files, Replacement, Repos, Run, Skills};
pub use curtain::{Content, Curtain, CurtainError, classify};
pub use lexicon::{Conflict, ConflictKind, Lexicon, LexiconError, TermSpec};
