//! The manual.

use clap::ValueEnum;

use crate::out::{chapter, say};

/// A chapter of the manual.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Topic {
    /// What greybox does, and the whole procedure on one page
    Overview,
    /// Every setting, and how to choose terms
    Config,
    /// Starting agents, login files, tools, several sandboxes
    Run,
    /// Writing a task for an agent that knows nothing else
    Brief,
    /// Reviewing the work afterwards
    Verify,
    /// GUI programs, browsers and screenshots
    Desktop,
    /// What stays visible in spite of everything
    Limits,
    /// Messages and what to do about them
    Troubleshooting,
}

impl Topic {
    fn text(self) -> &'static str {
        match self {
            Self::Overview => include_str!("../assets/guide/overview.md"),
            Self::Config => include_str!("../assets/guide/config.md"),
            Self::Run => include_str!("../assets/guide/run.md"),
            Self::Brief => include_str!("../assets/guide/brief.md"),
            Self::Verify => include_str!("../assets/guide/verify.md"),
            Self::Desktop => include_str!("../assets/guide/desktop.md"),
            Self::Limits => include_str!("../assets/guide/limits.md"),
            Self::Troubleshooting => include_str!("../assets/guide/troubleshooting.md"),
        }
    }
}

/// Prints one chapter, or all of them.
pub fn print(topic: Option<Topic>, all: bool) {
    if all {
        for topic in Topic::value_variants() {
            say(chapter(topic.text()));
            say("");
        }
    } else {
        say(chapter(topic.unwrap_or(Topic::Overview).text()));
    }
}
