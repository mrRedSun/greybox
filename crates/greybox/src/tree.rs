//! Repositories, nested repositories, and which paths belong to the sandbox alone.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, PoisonError, RwLock};

use anyhow::{Context, Result, bail};
use greybox_core::Curtain;
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder, gitconfig_excludes_path};

use crate::names::moved;
use crate::out::tell;

/// Where a path is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In the real checkout, translated.
    Shared,
    /// In the sandbox's own storage, because Git ignores it.
    Ignored,
    /// In the sandbox's own storage, because the real path is hidden.
    Hidden,
}

type Rules = Option<Arc<Gitignore>>;

/// Which version of the `.gitignore` files counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Version {
    /// As it was when the tree was opened, before the sandbox could edit it.
    First,
    Current,
}

/// One repository: the outermost one, a submodule, or a plain clone.
#[derive(Debug)]
struct Repository {
    /// Path relative to the outermost repository; empty for that one.
    prefix: PathBuf,
    /// `info/exclude` and the user's global ignore file, weakest first.
    general: Vec<Gitignore>,
    /// `.gitignore` files by directory, read when first needed.
    by_directory: RwLock<HashMap<PathBuf, Rules>>,
    /// The same as it was when the tree was opened.
    first: HashMap<PathBuf, Rules>,
}

/// The visible structure of a checkout.
#[derive(Debug)]
pub struct Tree {
    root: PathBuf,
    curtain: Curtain,
    /// Deepest first, so that the first match is the innermost.
    repositories: Vec<Repository>,
    /// Paths that stay shared although an ignore rule matches them: tracked
    /// files, nested repositories, files made before the rule, and the
    /// directories above all of these.
    pinned: RwLock<HashSet<PathBuf>>,
    /// The user's files that were hidden or ignored when they were first seen.
    /// They stay out of sight when the sandbox changes the rules or renames a
    /// directory above them.
    concealed: RwLock<HashMap<PathBuf, Place>>,
}

fn git(directory: &Path, arguments: &[&str]) -> Result<Option<Vec<u8>>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(arguments)
        .output()
        .context("git could not be started")?;
    Ok(output.status.success().then_some(output.stdout))
}

fn path_from(bytes: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(bytes))
}

fn rules_from(file: &Path, base: &Path) -> Rules {
    if !file.is_file() {
        return None;
    }
    let mut builder = GitignoreBuilder::new(base);
    if let Some(error) = builder.add(file) {
        tell(format_args!("{}: {error}", file.display()));
    }
    builder.build().ok().map(Arc::new)
}

impl Repository {
    fn open(root: &Path, prefix: &Path) -> Result<(Self, Vec<PathBuf>)> {
        let directory = root.join(prefix);
        let mut general = Vec::new();
        let mut tracked = Vec::new();
        if directory.join(".git").exists() {
            let exclude = git(&directory, &["rev-parse", "--git-path", "info/exclude"])?
                .map(|bytes| directory.join(path_from(bytes.trim_ascii_end())));
            for file in [gitconfig_excludes_path(), exclude].into_iter().flatten() {
                general.extend(rules_from(&file, Path::new("")).as_deref().cloned());
            }
            let Some(list) = git(&directory, &["ls-files", "-z"])? else {
                bail!("git cannot list the files of {}", directory.display());
            };
            tracked = list
                .split(|byte| *byte == 0)
                .filter(|name| !name.is_empty())
                .map(|name| prefix.join(path_from(name)))
                .collect();
        }
        let repository = Self {
            prefix: prefix.to_owned(),
            general,
            by_directory: RwLock::default(),
            first: HashMap::new(),
        };
        Ok((repository, tracked))
    }

    fn rules(&self, root: &Path, directory: &Path, version: Version) -> Rules {
        if version == Version::First {
            return self.first.get(directory).cloned().flatten();
        }
        let known = self
            .by_directory
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(directory)
            .cloned();
        known.unwrap_or_else(|| {
            let rules = rules_from(&root.join(directory).join(".gitignore"), Path::new(""));
            self.by_directory
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(directory.to_owned(), rules.clone());
            rules
        })
    }

    /// Whether the rules match this path itself, leaving out its parents.
    fn matches(&self, root: &Path, path: &Path, is_directory: bool, version: Version) -> bool {
        let relative_to = |base: &Path| path.strip_prefix(base).ok().map(Path::to_owned);
        let decision = |rules: &Gitignore, base: &Path| {
            relative_to(base).and_then(|relative| match rules.matched(relative, is_directory) {
                Match::Ignore(_) => Some(true),
                Match::Whitelist(_) => Some(false),
                Match::None => None,
            })
        };
        let directories =
            path.ancestors().skip(1).take_while(|directory| directory.starts_with(&self.prefix));
        for directory in directories {
            if let Some(ignored) =
                self.rules(root, directory, version).and_then(|rules| decision(&rules, directory))
            {
                return ignored;
            }
        }
        self.general.iter().rev().find_map(|rules| decision(rules, &self.prefix)).unwrap_or(false)
    }
}

impl Tree {
    /// Reads the repository at `root` and finds the repositories inside it.
    ///
    /// # Errors
    /// When Git fails or a directory cannot be read.
    pub fn open(root: &Path, curtain: Curtain, include: &[String]) -> Result<Self> {
        let mut tree = Self {
            root: root.to_owned(),
            curtain,
            repositories: Vec::new(),
            pinned: RwLock::default(),
            concealed: RwLock::default(),
        };
        tree.add(Path::new(""))?;
        for path in include {
            let prefix = Path::new(path);
            if !root.join(prefix).join(".git").exists() {
                bail!("repos.include: {path:?} is not a repository");
            }
            tree.add(prefix)?;
        }
        tree.discover(Path::new(""))?;
        for repository in &mut tree.repositories {
            let rules = repository.by_directory.get_mut().unwrap_or_else(PoisonError::into_inner);
            repository.first.clone_from(rules);
        }
        Ok(tree)
    }

    fn add(&mut self, prefix: &Path) -> Result<()> {
        if self.repositories.iter().any(|known| known.prefix == prefix) {
            return Ok(());
        }
        let (repository, tracked) = Repository::open(&self.root, prefix)?;
        self.repositories.push(repository);
        self.repositories.sort_by_key(|known| std::cmp::Reverse(known.prefix.components().count()));
        self.pin(prefix);
        for path in tracked {
            self.pin(&path);
        }
        Ok(())
    }

    fn discover(&mut self, directory: &Path) -> Result<()> {
        let absolute = self.root.join(directory);
        // Remembered even if nothing here needs the rules yet.
        if let Some(repository) = self.repository_of(directory) {
            repository.rules(&self.root, directory, Version::Current);
        }
        let entries = std::fs::read_dir(&absolute)
            .with_context(|| format!("cannot read {}", absolute.display()))?;
        for entry in entries {
            let entry = entry?;
            let path = directory.join(entry.file_name());
            let is_directory = entry.file_type()?.is_dir();
            if is_directory
                && !self.curtain.hides(&path, true)
                && entry.path().join(".git").exists()
            {
                self.add(&path)?;
            }
            match self.place(&path, is_directory) {
                Place::Shared if is_directory => self.discover(&path)?,
                Place::Shared => {}
                place @ (Place::Hidden | Place::Ignored) => self.conceal(&path, place),
            }
        }
        Ok(())
    }

    /// The checkout this tree describes.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Repositories relative to the root, outermost first.
    pub fn prefixes(&self) -> Vec<&Path> {
        self.repositories.iter().rev().map(|repository| repository.prefix.as_path()).collect()
    }

    fn repository_of(&self, path: &Path) -> Option<&Repository> {
        self.repositories.iter().find(|repository| path.starts_with(&repository.prefix))
    }

    /// Decides where a path, relative to the root and with real names, is stored.
    pub fn place(&self, path: &Path, is_directory: bool) -> Place {
        if self.curtain.hides(path, is_directory) {
            return Place::Hidden;
        }
        if self.pinned.read().unwrap_or_else(PoisonError::into_inner).contains(path) {
            return Place::Shared;
        }
        if let Some(place) = self.concealed_place(path) {
            return place;
        }
        if self.is_ignored(path, is_directory, Version::Current) {
            Place::Ignored
        } else {
            Place::Shared
        }
    }

    fn is_ignored(&self, path: &Path, is_directory: bool, version: Version) -> bool {
        let Some(repository) = self.repository_of(path) else {
            return false;
        };
        let mut lineage: Vec<&Path> = path
            .ancestors()
            .take_while(|ancestor| {
                ancestor.starts_with(&repository.prefix) && *ancestor != repository.prefix
            })
            .collect();
        lineage.reverse();
        lineage.iter().any(|ancestor| {
            repository.matches(&self.root, ancestor, *ancestor != path || is_directory, version)
        })
    }

    fn concealed_place(&self, path: &Path) -> Option<Place> {
        let concealed = self.concealed.read().unwrap_or_else(PoisonError::into_inner);
        path.ancestors().find_map(|ancestor| concealed.get(ancestor)).copied()
    }

    /// Keeps a file of the user out of sight, unless only a rule that the
    /// sandbox made ignores it. That rule may be taken back.
    pub fn conceal_known(&self, path: &Path, place: Place, is_directory: bool) {
        if place == Place::Hidden || self.is_ignored(path, is_directory, Version::First) {
            self.conceal(path, place);
        }
    }

    fn conceal(&self, path: &Path, place: Place) {
        self.concealed
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_owned(), place);
    }

    /// Follows the rename of a shared path: what was out of sight stays so,
    /// and what was shared stays shared.
    pub fn renamed(&self, from: &Path, to: &Path) {
        let mut concealed = self.concealed.write().unwrap_or_else(PoisonError::into_inner);
        let below: Vec<_> = concealed
            .iter()
            .filter_map(|(path, place)| Some((moved(path, from, to)?, *place)))
            .collect();
        concealed.extend(below);
        drop(concealed);
        let mut pinned = self.pinned.write().unwrap_or_else(PoisonError::into_inner);
        let below: Vec<_> = pinned.iter().filter_map(|path| moved(path, from, to)).collect();
        pinned.extend(below);
        drop(pinned);
        self.pin(to);
    }

    /// Keeps a path shared, whatever the ignore rules say from now on.
    pub fn pin(&self, path: &Path) {
        let mut pinned = self.pinned.write().unwrap_or_else(PoisonError::into_inner);
        for ancestor in path.ancestors() {
            if !pinned.insert(ancestor.to_owned()) {
                break;
            }
        }
    }

    /// Forgets the ignore file of a directory, because it has changed.
    pub fn reload(&self, directory: &Path) {
        if let Some(repository) = self.repository_of(directory) {
            repository
                .by_directory
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(directory);
        }
    }
}
