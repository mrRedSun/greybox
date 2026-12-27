//! The project configuration, `.greybox/config.toml`.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::lexicon::TermSpec;

/// Text files above this size are treated like binary files.
const DEFAULT_MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;

/// Why a configuration was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    /// Not valid TOML, or an unknown or mistyped key.
    #[error("{0}")]
    Syntax(String),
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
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

fn inside_repository(key: &'static str, path: &str) -> Result<(), ConfigError> {
    if path.is_empty() || path.starts_with('/') || climbs(path) {
        return Err(ConfigError::OutsideRepository {
            key,
            path: path.to_owned(),
        });
    }
    Ok(())
}

fn inside_home(key: &'static str, path: &str) -> Result<(), ConfigError> {
    if path.strip_prefix("~/").is_none_or(str::is_empty) || climbs(path) {
        return Err(ConfigError::OutsideHome {
            key,
            path: path.to_owned(),
        });
    }
    Ok(())
}

impl Config {
    /// Parses the text of a configuration file.
    ///
    /// # Errors
    /// When the text is not valid TOML, has an unknown key, or names a path
    /// outside the place its key allows.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Self =
            toml::from_str(text).map_err(|error| ConfigError::Syntax(error.to_string()))?;
        for path in &config.files.seed {
            inside_repository("files.seed", path)?;
        }
        for replacement in &config.files.replace {
            inside_repository("files.replace.path", &replacement.path)?;
            inside_repository("files.replace.with", &replacement.with)?;
        }
        for path in &config.repos.include {
            inside_repository("repos.include", path)?;
        }
        for path in &config.run.home {
            inside_home("run.home", path)?;
        }
        for path in &config.run.tools {
            inside_home("run.tools", path)?;
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, ConfigError};

    #[test]
    fn an_empty_file_gives_the_defaults() {
        let config = Config::parse("").unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.files.max_text_bytes, 2_097_152);
    }

    #[test]
    fn unknown_keys_are_refused() {
        assert!(matches!(
            Config::parse("[files]\nhidden = []"),
            Err(ConfigError::Syntax(_))
        ));
        assert!(matches!(
            Config::parse("[[terms]]\nreal = \"A1\"\nalias = \"B1\"\ncase = true"),
            Err(ConfigError::Syntax(_))
        ));
    }

    #[test]
    fn paths_stay_where_they_belong() {
        for text in ["[files]\nseed = [\"../x\"]", "[files]\nseed = [\"/etc\"]"] {
            assert!(matches!(
                Config::parse(text),
                Err(ConfigError::OutsideRepository { .. })
            ));
        }
        for text in [
            "[run]\nhome = [\"/etc/passwd\"]",
            "[run]\ntools = [\"~/a/../../b\"]",
        ] {
            assert!(matches!(
                Config::parse(text),
                Err(ConfigError::OutsideHome { .. })
            ));
        }
    }
}
