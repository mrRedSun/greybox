//! Everything that happens before a view is mounted.

use std::collections::BTreeSet;
use std::fs::File;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use fuser::BackgroundSession;

use crate::check;
use crate::content::{Inspection, inspect};
use crate::names::{self, Location};
use crate::out::{Tone, bright, say, tell};
use crate::places::Extent;
use crate::project::Project;
use crate::state::{Journal, Lock, State};
use crate::tree::Place;
use crate::view::{self, View};

/// A checked project and its sandbox, locked for this process.
#[derive(Debug)]
pub struct Prepared {
    /// The project.
    pub project: Project,
    /// Its sandbox.
    pub state: State,
    lock: Lock,
}

/// A mounted view. It is unmounted when this is dropped.
#[derive(Debug)]
pub struct Mounted {
    session: Option<BackgroundSession>,
    view: Arc<View>,
    _lock: Lock,
}

impl Mounted {
    /// Saves open files and unmounts.
    ///
    /// # Errors
    /// When the view cannot be unmounted.
    pub fn end(mut self) -> Result<()> {
        self.view.save_all();
        let ended = self.session.take().map_or(Ok(()), BackgroundSession::umount_and_join);
        ended
            .inspect_err(|_| {
                // A program still uses the view. The mount goes with this process.
                self.view.save_all();
            })
            .context("a program still uses the view; what it had written was saved")
    }
}

impl Prepared {
    /// Loads and checks the project, takes the sandbox `name`, and copies in
    /// the ignored files it asks for.
    ///
    /// # Errors
    /// When the check has findings or the sandbox is in use.
    pub fn new(start: &Path, name: &str) -> Result<Self> {
        let project = Project::load(start)?;
        let report = check::check(&project)?;
        if !report.findings.is_empty() {
            check::print(&project, &report, Extent::Summary)?;
            bail!("the mapping is not safe to use yet; see the problems above");
        }
        let state = State::locate(project.tree.root(), name)?;
        let lock = state.acquire()?;
        let prepared = Self { project, state, lock };
        std::fs::create_dir_all(prepared.shown_root())?;
        prepared.seed()?;
        Ok(prepared)
    }

    fn seed(&self) -> Result<()> {
        for path in &self.project.config.files.seed {
            let real = Path::new(path.trim_end_matches('/'));
            let source = self.project.tree.root().join(real);
            let Ok(metadata) = source.symlink_metadata() else {
                tell(Tone::Look, format_args!("files.seed: {path} does not exist, skipped"));
                continue;
            };
            if self.project.tree.place(real, metadata.is_dir()) == Place::Shared {
                bail!("files.seed: {path} is not ignored by Git, so it is visible anyway");
            }
            let shown: Option<PathBuf> =
                real.iter().map(|name| names::shown_name(&self.project.lexicon, name)).collect();
            let Some(shown) = shown else {
                bail!("files.seed: {path} has a name that cannot be translated");
            };
            let target = self.state.private().join(shown);
            if target.symlink_metadata().is_ok() {
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            self.copy(&source, &target)
                .with_context(|| format!("files.seed: cannot copy {path}"))?;
        }
        Ok(())
    }

    fn copy(&self, source: &Path, target: &Path) -> Result<()> {
        let lexicon = &self.project.lexicon;
        let skipped =
            || tell(Tone::Look, format_args!("files.seed: {} left out", source.display()));
        let metadata = source.symlink_metadata()?;
        if metadata.is_dir() {
            std::fs::create_dir(target)?;
            for entry in std::fs::read_dir(source)? {
                let entry = entry?;
                match names::shown_name(lexicon, &entry.file_name()) {
                    Some(name) if name != ".git" => self.copy(&entry.path(), &target.join(name))?,
                    Some(_) => {}
                    None => skipped(),
                }
            }
        } else if metadata.is_symlink() {
            let location =
                Location { real: self.project.tree.root().to_owned(), shown: self.shown_root() };
            match location.shown_target(lexicon, &source.read_link()?) {
                Some(link) => symlink(link, target)?,
                None => skipped(),
            }
        } else if metadata.is_file() {
            let limit = self.project.config.files.max_text_bytes;
            match inspect(&mut File::open(source)?, lexicon, limit)? {
                Inspection::Text(real) => {
                    let shown = lexicon.disguise_bytes(&real);
                    if lexicon.find_real(&shown).is_some() {
                        skipped();
                        return Ok(());
                    }
                    std::fs::write(target, shown)?;
                    std::fs::set_permissions(target, metadata.permissions())?;
                }
                Inspection::Plain => {
                    std::fs::copy(source, target)?;
                }
                Inspection::Telling => skipped(),
            }
        }
        Ok(())
    }

    /// Ignored directories, by the names the sandbox uses: those of the
    /// checkout, made empty here, and those of earlier runs.
    ///
    /// # Errors
    /// When a directory cannot be read or created.
    pub fn ignored_directories(&self) -> Result<Vec<PathBuf>> {
        let mut found = BTreeSet::new();
        let private = self.state.private();
        let mut open = vec![PathBuf::new()];
        while let Some(shown) = open.pop() {
            let Some(real) = names::real_path(&self.project.lexicon, &shown) else {
                continue;
            };
            let mut children = BTreeSet::new();
            for directory in [self.project.tree.root().join(&real), private.join(&shown)] {
                let own = directory.starts_with(&private);
                for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
                    if !entry.file_type()?.is_dir() {
                        continue;
                    }
                    let name = if own {
                        entry.file_name().into_string().ok()
                    } else {
                        names::shown_name(&self.project.lexicon, &entry.file_name())
                    };
                    children.extend(name.map(|name| shown.join(name)));
                }
            }
            for child in children {
                let place = names::real_path(&self.project.lexicon, &child)
                    .map(|real| self.project.tree.place(&real, true));
                match place {
                    Some(Place::Shared) => open.push(child),
                    Some(Place::Ignored) => {
                        std::fs::create_dir_all(private.join(&child))?;
                        found.insert(child);
                    }
                    Some(Place::Hidden) | None => {}
                }
            }
        }
        Ok(found.into_iter().collect())
    }

    /// Where the view is mounted, unless the user chooses another place.
    /// Tools name a project after its directory, so this has the shown name.
    pub fn shown_root(&self) -> PathBuf {
        let name = self
            .project
            .tree
            .root()
            .file_name()
            .and_then(|name| names::shown_name(&self.project.lexicon, name));
        self.state.view().join(name.as_deref().unwrap_or("project"))
    }

    /// Mounts the view at `target`, to be used at the path `shown`.
    ///
    /// # Errors
    /// When FUSE is not available.
    pub fn mount(self, target: &Path, shown: PathBuf) -> Result<Mounted> {
        let journal = Journal::start(&self.state.journal())?;
        let location = Location { real: self.project.tree.root().to_owned(), shown };
        let view = Arc::new(View::new(self.project, location, &self.state, journal));
        let session = view::mount(&view, target)?;
        Ok(Mounted { session: Some(session), view, _lock: self.lock })
    }
}

/// Mounts the view for other programs, until the process is interrupted.
///
/// # Errors
/// When the sandbox cannot be prepared or mounted.
pub fn mount_until_stopped(start: &Path, name: &str, target: Option<&Path>) -> Result<()> {
    let mut signals = signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGHUP,
    ])?;
    let prepared = Prepared::new(start, name)?;
    let target = match target {
        Some(target) => target
            .canonicalize()
            .with_context(|| format!("the mount point {} must exist", target.display()))?,
        None => prepared.shown_root(),
    };
    if target.starts_with(prepared.project.tree.root()) {
        bail!("the mount point must lie outside the repository");
    }
    let mounted = prepared.mount(&target, target.clone())?;
    say(Tone::Good.marked(&format!("Mounted at {}", target.display())));
    say(format_args!(
        "    The real checkout stays readable at its own path. Stop with {}.",
        bright("Ctrl-C")
    ));
    signals.forever().next();
    mounted.end()
}
