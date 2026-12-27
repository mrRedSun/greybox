//! What a sandbox keeps between runs, outside the repository.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, bail};

use crate::out::{Tone, tell};

/// The directories of one sandbox.
#[derive(Debug, Clone)]
pub struct State {
    directory: PathBuf,
}

/// Keeps a sandbox to one process. The lock ends with the process.
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

/// FNV-1a: a stable name for the directory that does not tell the repository.
fn digest(parts: [&[u8]; 2]) -> u64 {
    parts
        .into_iter()
        .flat_map(|part| part.iter().chain(&[0]))
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

fn create(directory: &Path) -> Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .with_context(|| format!("cannot create {}", directory.display()))
}

fn base() -> Result<PathBuf> {
    let variable = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    if let Some(chosen) = variable("GREYBOX_STATE_DIR") {
        return std::path::absolute(chosen).context("GREYBOX_STATE_DIR is not usable");
    }
    let state = variable("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| variable("HOME").map(|home| Path::new(&home).join(".local/state")));
    match state {
        // The kernel shows this path inside the sandbox, so it is neutral.
        Some(state) => Ok(state.join("workspaces")),
        None => bail!("neither HOME nor GREYBOX_STATE_DIR is set"),
    }
}

impl State {
    /// Locates the sandbox `name` of the repository at `root`.
    ///
    /// # Errors
    /// When no state directory is known.
    pub fn locate(root: &Path, name: &str) -> Result<Self> {
        let digest = digest([root.as_os_str().as_bytes(), name.as_bytes()]);
        Ok(Self { directory: base()?.join(format!("{digest:016x}")) })
    }

    /// Creates the directories and takes the lock.
    ///
    /// # Errors
    /// When the sandbox is in use or a directory cannot be created.
    pub fn acquire(&self) -> Result<Lock> {
        create(&self.directory)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(self.directory.join("lock"))
            .context("cannot open the lock file")?;
        match file.try_lock() {
            Ok(()) => {
                crate::view::release_stale(&self.view())?;
                for directory in [self.private(), self.home(), self.view()] {
                    create(&directory)?;
                }
                Ok(Lock { _file: file })
            }
            Err(TryLockError::WouldBlock) => bail!(
                "this sandbox is in use; wait for it to end, or start another one with --name"
            ),
            Err(TryLockError::Error(error)) => Err(error).context("cannot lock the sandbox"),
        }
    }

    /// Whether the sandbox has been used.
    pub fn exists(&self) -> bool {
        self.directory.is_dir()
    }

    /// The directory that holds everything.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Files that exist only in the sandbox, at the paths it uses.
    pub fn private(&self) -> PathBuf {
        self.directory.join("private")
    }

    /// The home directory inside the sandbox.
    pub fn home(&self) -> PathBuf {
        self.directory.join("home")
    }

    /// Copies of login files as they were lent, until they are returned.
    pub fn lent(&self) -> PathBuf {
        self.directory.join("lent")
    }

    /// Versions of files that two programs saved at the same moment.
    pub fn rescued(&self) -> PathBuf {
        self.directory.join("rescued")
    }

    /// Where the view is mounted for `greybox run`.
    pub fn view(&self) -> PathBuf {
        self.directory.join("view")
    }

    /// Creates the directory for files that are written anew for each run.
    ///
    /// # Errors
    /// When it cannot be created.
    pub fn scratch(&self) -> Result<PathBuf> {
        let directory = self.directory.join("scratch");
        create(&directory)?;
        Ok(directory)
    }

    /// The list of events that `greybox verify` reports.
    pub fn journal(&self) -> PathBuf {
        self.directory.join("journal")
    }
}

/// Records what a review has to know.
#[derive(Debug)]
pub struct Journal {
    file: Mutex<File>,
}

impl Journal {
    /// Starts an empty journal.
    ///
    /// # Errors
    /// When the file cannot be created.
    pub fn start(path: &Path) -> Result<Self> {
        let file =
            File::create(path).with_context(|| format!("cannot create {}", path.display()))?;
        Ok(Self { file: Mutex::new(file) })
    }

    /// Adds a line.
    pub fn note(&self, line: &str) {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = writeln!(file, "{line}") {
            tell(Tone::Look, format_args!("cannot write the journal ({error}): {line}"));
        }
    }
}
