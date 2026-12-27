//! The project configuration, `.greybox/config.toml`.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::lexicon::TermSpec;
use crate::reading;

/// Text files above this size are treated like binary files.
const DEFAULT_MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;

/// Why a configuration was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    /// Not valid TOML, or an unknown, missing or mistyped key.
    #[error("line {line}: {message}")]
    Syntax {
        /// Line number, starting at one.
        line: usize,
        /// What is wrong there.
        message: String,
    },
    /// A term without an alias.
    #[error("line {line}: {real:?} has no alias")]
    NoAlias {
        /// Line number of the entry, starting at one.
        line: usize,
        /// The term.
        real: String,
    },
    /// A path that must stay inside the repository does not.
    #[error("{key}: {path:?} must be a relative path without '..'")]
    OutsideRepository {
        /// The configuration key.
        key: &'static str,
        /// The offending value.
        path: String,
    },
    /// A path must lie in the home directory.
    #[error("{key}: {path:?} must start with \"~/\" and contain no '..'")]
    OutsideHome {
        /// The configuration key.
        key: &'static str,
        /// The offending value.
        path: String,
    },
}

/// The parsed configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// Terms and their aliases.
    pub terms: Vec<TermSpec>,
    /// Which files are shown, hidden, replaced or copied in.
    pub files: Files,
    /// Agent skills that are left out.
    pub skills: Skills,
    /// Nested repositories.
    pub repos: Repos,
    /// Settings for `greybox run`.
    pub run: Run,
}

/// Settings about files.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Files {
    /// Largest text file that is translated.
    pub max_text_bytes: u64,
    /// Paths to leave out, in `.gitignore` syntax.
    pub hide: Vec<String>,
    /// Ignored files or directories to copy in once, with terms replaced.
    pub seed: Vec<String>,
    /// Files shown with the content of another file, read-only.
    pub replace: Vec<Replacement>,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            max_text_bytes: DEFAULT_MAX_TEXT_BYTES,
            hide: Vec::new(),
            seed: Vec::new(),
            replace: Vec::new(),
        }
    }
}

/// A stand-in for one file, such as a neutral logo.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    /// The file in the repository.
    pub path: String,
    /// The file whose content is shown, relative to the repository.
    pub with: String,
}

/// Settings about skills.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Skills {
    /// Names of skill directories to leave out, wherever they are.
    pub hide: Vec<String>,
}

/// Settings about nested repositories.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Repos {
    /// Clones to show that lie deeper inside an ignored directory.
    pub include: Vec<String>,
}

/// Settings for `greybox run`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Run {
    /// Agent login files, copied into the sandbox home and back when renewed.
    pub home: Vec<String>,
    /// Programs and toolchains in the home directory, shown read-only.
    pub tools: Vec<String>,
    /// Further absolute paths to share with the sandbox, writable.
    pub expose: Vec<String>,
    /// Names of environment variables to pass on.
    pub env: Vec<String>,
    /// Environment variables to set.
    pub set: BTreeMap<String, String>,
    /// Whether ignored directories bypass the translated view.
    pub direct_ignored: bool,
}

impl Default for Run {
    fn default() -> Self {
        Self {
            home: Vec::new(),
            tools: Vec::new(),
            expose: Vec::new(),
            env: Vec::new(),
            set: BTreeMap::new(),
            direct_ignored: true,
        }
    }
}

fn climbs(path: &str) -> bool {
    path.split('/').any(|part| part == "..")
}

fn is_inside_repository(path: &str) -> bool {
    !(path.is_empty() || path.starts_with('/') || climbs(path))
}

fn is_inside_home(path: &str) -> bool {
    path.strip_prefix("~/").is_some_and(|rest| !rest.is_empty()) && !climbs(path)
}

/// Paths that lie outside the place their key allows.
fn misplaced(config: &Config) -> Vec<ConfigError> {
    let replace = &config.files.replace;
    let in_repository = [
        ("files.seed", config.files.seed.iter().collect::<Vec<_>>()),
        ("files.replace.path", replace.iter().map(|replacement| &replacement.path).collect()),
        ("files.replace.with", replace.iter().map(|replacement| &replacement.with).collect()),
        ("repos.include", config.repos.include.iter().collect()),
    ];
    let in_home = [("run.home", &config.run.home), ("run.tools", &config.run.tools)];
    let outside_repository = in_repository.into_iter().flat_map(|(key, paths)| {
        paths
            .into_iter()
            .filter(|path| !is_inside_repository(path))
            .map(move |path| ConfigError::OutsideRepository { key, path: path.clone() })
    });
    let outside_home = in_home.into_iter().flat_map(|(key, paths)| {
        paths
            .iter()
            .filter(|path| !is_inside_home(path))
            .map(move |path| ConfigError::OutsideHome { key, path: path.clone() })
    });
    outside_repository.chain(outside_home).collect()
}

impl Config {
    /// Reads the text of a configuration file, together with everything that
    /// is wrong with it. The configuration then holds the parts that are right.
    #[must_use]
    pub fn read(text: &str) -> (Self, Vec<ConfigError>) {
        let (config, mut errors) = reading::read(text);
        errors.extend(misplaced(&config));
        (config, errors)
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, ConfigError};

    fn errors(text: &str) -> Vec<String> {
        Config::read(text).1.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn an_empty_file_gives_the_defaults() {
        let (config, errors) = Config::read("");
        assert_eq!((&config, errors), (&Config::default(), Vec::new()));
        assert_eq!(config.files.max_text_bytes, 2_097_152);
    }

    #[test]
    fn a_complete_file_is_read() {
        let (config, errors) = Config::read(
            "[[terms]]\nreal = \"A1\"\nalias = \"B1\"\n[[terms]]\nreal = \"a_\"\nalias = \"b_\"\n\
             exact = true\n[files]\nhide = [\"x\"]\n[[files.replace]]\npath = \"a\"\nwith = \"b\"\n\
             [run]\nset = { CI = \"1\" }\n",
        );
        assert_eq!(errors, Vec::new());
        assert_eq!(config.terms.len(), 2);
        assert!(config.terms.iter().any(|term| term.exact && term.alias == "b_"));
        assert_eq!((config.files.hide.len(), config.files.replace.len()), (1, 1));
        assert_eq!(config.run.set.len(), 1);
        assert!(config.run.direct_ignored);
    }

    #[test]
    fn every_error_is_reported_and_the_rest_is_kept() {
        let text = "\
[[terms]]
real = \"Acme\"
alias = \"Norv\"
case = true
sort = 1

[[terms]]
real = \"Other\"

[files]
hidden = []
hide = [\"docs\", 1, 2]
seed = [\"../x\", \"/etc\"]

[[files.replace]]
path = \"a\"

[run]
home = [\"/etc/passwd\"]

[extra]
";
        let found = errors(text);
        for expected in [
            "line 4: unknown field `case`",
            "line 5: unknown field `sort`",
            "line 7: \"Other\" has no alias",
            "line 11: unknown field `hidden`",
            "line 12: invalid type: integer `1`",
            "line 12: invalid type: integer `2`",
            "line 15: missing field `with`",
            "line 21: unknown section `extra`",
            "files.seed: \"../x\"",
            "files.seed: \"/etc\"",
            "run.home: \"/etc/passwd\"",
        ] {
            assert!(
                found.iter().any(|error| error.starts_with(expected)),
                "{expected}: {found:#?}"
            );
        }
        assert_eq!(found.len(), 11, "{found:#?}");
        assert_eq!(Config::read(text).0.terms.len(), 1);
    }

    #[test]
    fn single_brackets_are_explained() {
        for text in [
            "[terms]\nreal = \"A1\"\nalias = \"B1\"\n",
            "[terms]\nreal = \"A1\"\nalias = \"B1\"\n[terms]\nreal = \"A2\"\nalias = \"B2\"\n",
        ] {
            let found = errors(text);
            assert_eq!(found.len(), text.matches("[terms]").count(), "{found:#?}");
            assert!(found.iter().all(|error| error.contains("write [[terms]]")), "{found:#?}");
        }
    }

    #[test]
    fn errors_of_the_syntax_come_together() {
        let text = "[[terms]]\nreal = Acme\nalias = \"Norv\"\n\n[[terms]]\nreal = \"Other\nalias = \"Olt\"\n";
        let (_, found) = Config::read(text);
        let lines: Vec<usize> = found
            .iter()
            .filter_map(|error| match error {
                ConfigError::Syntax { line, .. } => Some(*line),
                ConfigError::NoAlias { .. }
                | ConfigError::OutsideRepository { .. }
                | ConfigError::OutsideHome { .. } => None,
            })
            .collect();
        assert_eq!(lines, [2, 6], "{found:#?}");
        assert!(errors(text).contains(&"line 6: the closing quote is missing".to_owned()));

        // A term without an error of its own is still looked at.
        let text = "[[terms]]\nreal = Acme\n\n[[terms]]\nreal = \"Other\"\n";
        let found = errors(text);
        assert!(found.contains(&"line 4: \"Other\" has no alias".to_owned()), "{found:#?}");
        assert_eq!(found.len(), 2, "{found:#?}");
    }

    #[test]
    fn paths_stay_where_they_belong() {
        for text in ["[repos]\ninclude = [\"\"]", "[run]\ntools = [\"~/a/../../b\"]"] {
            assert_eq!(errors(text).len(), 1, "{text}");
        }
    }
}
