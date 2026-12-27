//! What a sandbox may see.

use std::ffi::OsStr;
use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::config::Config;

/// Names that stay hidden whatever the configuration says.
const ALWAYS_HIDDEN: [&str; 5] = [".git", ".greybox", ".hg", ".svn", ".jj"];

/// Hidden unless the configuration brings them back with a `!` pattern.
const HIDDEN_BY_DEFAULT: [&str; 6] = [
    ".env",
    ".env.*",
    "!.env.example",
    "!.env.sample",
    "!.env.template",
    "**/skills/greybox",
];

/// Why the visibility rules could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("pattern {pattern:?}: {reason}")]
pub struct CurtainError {
    /// The pattern as configured.
    pub pattern: String,
    /// What is wrong with it.
    pub reason: String,
}

/// Decides which paths are hidden.
#[derive(Debug, Clone)]
pub struct Curtain {
    patterns: Gitignore,
}

impl Curtain {
    /// Compiles the visibility rules of a configuration.
    ///
    /// # Errors
    /// When a pattern is malformed.
    pub fn new(config: &Config) -> Result<Self, CurtainError> {
        let skills = config
            .skills
            .hide
            .iter()
            .map(|name| format!("**/skills/{name}"));
        let patterns = HIDDEN_BY_DEFAULT
            .iter()
            .map(|pattern| (*pattern).to_owned())
            .chain(skills)
            .chain(config.files.hide.iter().cloned());
        let mut builder = GitignoreBuilder::new("");
        for pattern in patterns {
            let failed = |error: ignore::Error| CurtainError {
                pattern: pattern.clone(),
                reason: error.to_string(),
            };
            builder.add_line(None, &pattern).map_err(failed)?;
        }
        let patterns = builder.build().map_err(|error| CurtainError {
            pattern: String::new(),
            reason: error.to_string(),
        })?;
        Ok(Self { patterns })
    }

    /// Whether a path, relative to the outermost repository, is hidden by
    /// itself or through a directory above it.
    #[must_use]
    pub fn hides(&self, path: &Path, is_directory: bool) -> bool {
        let always = path.components().any(|part| {
            ALWAYS_HIDDEN
                .iter()
                .any(|name| part.as_os_str() == OsStr::new(name))
        });
        always
            || (!path.as_os_str().is_empty()
                && !path.has_root()
                && self
                    .patterns
                    .matched_path_or_any_parents(path, is_directory)
                    .is_ignore())
    }
}

/// How a file's content is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content<'a> {
    /// Translated in both directions.
    Text(&'a str),
    /// Shown unchanged, or hidden when it contains a real term.
    Opaque,
}

/// Decides whether bytes are text that can be translated.
#[must_use]
pub fn classify(bytes: &[u8], max_text_bytes: u64) -> Content<'_> {
    let small = u64::try_from(bytes.len()).is_ok_and(|length| length <= max_text_bytes);
    if !small || bytes.contains(&0) {
        return Content::Opaque;
    }
    std::str::from_utf8(bytes).map_or(Content::Opaque, Content::Text)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Content, Curtain, classify};
    use crate::config::Config;

    fn curtain(text: &str) -> Curtain {
        Curtain::new(&Config::parse(text).unwrap()).unwrap()
    }

    #[test]
    fn repository_metadata_is_hidden_at_every_depth() {
        let curtain = curtain("[files]\nhide = [\"!.git\"]");
        for path in [
            ".git",
            ".git/config",
            "lib/sub/.git",
            ".greybox/config.toml",
        ] {
            assert!(curtain.hides(Path::new(path), false), "{path}");
        }
        assert!(!curtain.hides(Path::new(".gitignore"), false));
        assert!(!curtain.hides(Path::new(""), true));
    }

    #[test]
    fn secrets_are_hidden_until_the_configuration_says_otherwise() {
        assert!(curtain("").hides(Path::new("web/.env.local"), false));
        assert!(!curtain("").hides(Path::new(".env.example"), false));
        assert!(!curtain("[files]\nhide = [\"!.env\"]").hides(Path::new(".env"), false));
    }

    #[test]
    fn skills_are_hidden_by_name() {
        let curtain = curtain("[skills]\nhide = [\"deploy\"]");
        assert!(curtain.hides(Path::new(".agents/skills/deploy/SKILL.md"), false));
        assert!(curtain.hides(Path::new(".claude/skills/greybox"), false));
        assert!(!curtain.hides(Path::new(".agents/skills/review"), true));
    }

    #[test]
    fn only_small_valid_text_is_translated() {
        assert_eq!(classify(b"abc", 3), Content::Text("abc"));
        assert_eq!(classify(b"abcd", 3), Content::Opaque);
        assert_eq!(classify(b"a\0b", 9), Content::Opaque);
        assert_eq!(classify(b"\xff\xfe", 9), Content::Opaque);
    }
}
