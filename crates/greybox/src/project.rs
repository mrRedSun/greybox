//! A configured repository: its settings, terms and visible files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use greybox_core::{Config, Curtain, Lexicon};

use crate::tree::{Place, Tree};

/// The configuration file, relative to the repository.
pub const CONFIG_FILE: &str = ".greybox/config.toml";

/// Everything known about the repository before a sandbox starts.
#[derive(Debug)]
pub struct Project {
    /// Parsed settings.
    pub config: Config,
    /// Compiled terms.
    pub lexicon: Lexicon,
    /// Files and nested repositories.
    pub tree: Tree,
}

/// A shared path and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Path relative to the root, with real names.
    pub path: PathBuf,
    /// Whether it is a regular file, and not a directory or link.
    pub is_file: bool,
}

/// Finds the configured repository that contains `start`.
///
/// # Errors
/// When no directory from `start` upwards has a configuration.
pub fn find_root(start: &Path) -> Result<PathBuf> {
    let start = start
        .canonicalize()
        .with_context(|| format!("cannot open {}", start.display()))?;
    match start
        .ancestors()
        .find(|directory| directory.join(CONFIG_FILE).is_file())
    {
        Some(root) => Ok(root.to_owned()),
        None => bail!(
            "no {CONFIG_FILE} in {} or above it; run `greybox init` in the repository",
            start.display()
        ),
    }
}

impl Project {
    /// Loads the project that contains `start`.
    ///
    /// # Errors
    /// When the configuration is missing or invalid, or has no terms.
    pub fn load(start: &Path) -> Result<Self> {
        let root = find_root(start)?;
        let file = root.join(CONFIG_FILE);
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("cannot read {}", file.display()))?;
        let config = Config::parse(&text).with_context(|| format!("in {}", file.display()))?;
        if config.terms.is_empty() {
            bail!(
                "{} has no [[terms]] yet; see `greybox guide config`",
                file.display()
            );
        }
        let lexicon = Lexicon::compile(&config.terms)?;
        let tree = Tree::open(&root, Curtain::new(&config)?, &config.repos.include)?;
        Ok(Self {
            config,
            lexicon,
            tree,
        })
    }

    /// Lists all shared paths, sorted.
    ///
    /// # Errors
    /// When a directory cannot be read.
    pub fn entries(&self) -> Result<Vec<Entry>> {
        let mut found = Vec::new();
        let mut open = vec![PathBuf::new()];
        while let Some(directory) = open.pop() {
            let absolute = self.tree.root().join(&directory);
            let listing = std::fs::read_dir(&absolute)
                .with_context(|| format!("cannot read {}", absolute.display()))?;
            for entry in listing {
                let entry = entry?;
                let kind = entry.file_type()?;
                let path = directory.join(entry.file_name());
                if self.tree.place(&path, kind.is_dir()) != Place::Shared {
                    continue;
                }
                if kind.is_dir() {
                    open.push(path.clone());
                }
                found.push(Entry {
                    path,
                    is_file: kind.is_file(),
                });
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(found)
    }
}
