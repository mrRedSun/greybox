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

/// The outcome of reading a configuration.
#[derive(Debug)]
pub enum Draft {
    /// It can be used.
    Ready(Project),
    /// It has to be corrected.
    Faulty {
        /// All problems, one line each.
        problems: Vec<String>,
        /// The project with the terms that are right, if only terms are wrong.
        readable: Option<Project>,
    },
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
    let start = start.canonicalize().with_context(|| format!("cannot open {}", start.display()))?;
    match start.ancestors().find(|directory| directory.join(CONFIG_FILE).is_file()) {
        Some(root) => Ok(root.to_owned()),
        None => bail!(
            "no {CONFIG_FILE} in {} or above it; run `greybox init` in the repository",
            start.display()
        ),
    }
}

impl Project {
    /// Loads the project that contains `start`, or says everything that is
    /// wrong with its configuration.
    ///
    /// # Errors
    /// When the configuration is missing, or a file cannot be read.
    pub fn draft(start: &Path) -> Result<Draft> {
        let root = find_root(start)?;
        let file = root.join(CONFIG_FILE);
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("cannot read {}", file.display()))?;
        let (config, errors) = Config::read(&text);
        let mut problems: Vec<String> = errors.iter().map(ToString::to_string).collect();
        if config.terms.is_empty() && problems.is_empty() {
            problems.push("there are no [[terms]] yet; see `greybox guide config`".to_owned());
        }
        let strangers =
            config.repos.include.iter().filter(|path| !root.join(path).join(".git").exists());
        problems
            .extend(strangers.map(|path| format!("repos.include: {path:?} is not a repository")));
        let curtain = Curtain::new(&config);
        let curtain = curtain
            .map_err(|errors| problems.extend(errors.iter().map(ToString::to_string)))
            .ok()
            // Without all rules, hidden files would be searched as well.
            .filter(|_| problems.is_empty());
        let lexicon = Lexicon::compile(&config.terms).or_else(|errors| {
            problems.extend(errors.iter().map(ToString::to_string));
            Lexicon::compile(&Lexicon::sound(&config.terms))
        });
        let project = match (curtain, lexicon) {
            (Some(curtain), Ok(lexicon)) => {
                let tree = Tree::open(&root, curtain, &config.repos.include)?;
                Some(Self { config, lexicon, tree })
            }
            (None, _) | (_, Err(_)) => None,
        };
        Ok(match project {
            Some(project) if problems.is_empty() => Draft::Ready(project),
            readable => Draft::Faulty { problems, readable },
        })
    }

    /// Loads the project that contains `start`.
    ///
    /// # Errors
    /// When the configuration is missing or has a problem. All are named.
    pub fn load(start: &Path) -> Result<Self> {
        match Self::draft(start)? {
            Draft::Ready(project) => Ok(project),
            Draft::Faulty { problems, .. } => {
                bail!("{CONFIG_FILE} has to be corrected:\n  {}", problems.join("\n  "))
            }
        }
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
                found.push(Entry { path, is_file: kind.is_file() });
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(found)
    }
}
