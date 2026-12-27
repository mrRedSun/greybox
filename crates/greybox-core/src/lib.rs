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
mod suggest;

pub use config::{Config, ConfigError, Files, Replacement, Repos, Run, Skills};
pub use curtain::{Content, Curtain, CurtainError, classify};
pub use lexicon::{Conflict, ConflictKind, Lexicon, LexiconError, TermSpec};
pub use suggest::{WordSearch, alias_candidates, entry_for_spelling, owner_of_alias, term_of};
