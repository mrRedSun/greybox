//! Login files of an agent, lent to the sandbox home.
//!
//! A renewed login often makes the old one invalid, so it has to find its way
//! back even when a run is killed. For each lent file, the state keeps a copy
//! of what was lent until the file has been returned.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::out::{Tone, tell};
use crate::project::Project;
use crate::state::State;

#[derive(Debug)]
struct Lent {
    /// The original.
    outside: PathBuf,
    /// The copy that the agent uses.
    inside: PathBuf,
    /// The content as it was lent.
    receipt: PathBuf,
}

/// Files that were copied in and may have to be copied back.
#[derive(Debug, Default)]
pub struct Logins(Vec<Lent>);

fn files_below(path: &Path) -> Result<Vec<PathBuf>> {
    if !path.is_dir() {
        return Ok(vec![path.to_owned()]);
    }
    let mut files = Vec::new();
    for entry in std::fs::read_dir(path)? {
        files.extend(files_below(&entry?.path())?);
    }
    Ok(files)
}

/// Replaces a file in one step. A secret is never readable for others, not
/// even for a moment.
fn place(target: &Path, content: &[u8], mode: u32) -> Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(".greybox-new");
    let temporary = target.with_file_name(name);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)
        .with_context(|| format!("cannot create {}", temporary.display()))?;
    file.write_all(content)?;
    file.sync_all()?;
    file.set_permissions(std::fs::Permissions::from_mode(mode))?;
    std::fs::rename(&temporary, target)
        .with_context(|| format!("cannot replace {}", target.display()))
}

fn is_json(content: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(content).is_ok()
}

/// Whether the agent's version is a renewed login, and not a file that was cut
/// off when the agent was stopped.
fn is_renewal(lent: &[u8], now: &[u8]) -> bool {
    now != lent && !now.trim_ascii().is_empty() && (is_json(now) || !is_json(lent))
}

impl Lent {
    /// Copies a renewed login back, unless the original has changed as well.
    fn give_back(&self) -> Result<()> {
        let (Ok(lent), Ok(now)) = (std::fs::read(&self.receipt), std::fs::read(&self.inside))
        else {
            return Ok(());
        };
        if is_renewal(&lent, &now)
            && std::fs::read(&self.outside).is_ok_and(|original| original == lent)
        {
            let mode = std::fs::metadata(&self.outside)?.permissions().mode();
            place(&self.outside, &now, mode & 0o7777)?;
        }
        std::fs::remove_file(&self.receipt)?;
        Ok(())
    }
}

fn user_home() -> Result<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")
}

/// Copies back what the agent renewed in a run that was killed.
///
/// # Errors
/// When a file cannot be read or written.
pub fn recover(state: &State) -> Result<()> {
    if !state.lent().is_dir() {
        return Ok(());
    }
    let home = user_home()?;
    for receipt in files_below(&state.lent())? {
        let relative = receipt.strip_prefix(state.lent())?;
        // Without the original there is nothing to renew.
        if let Ok(outside) = home.join(relative).canonicalize() {
            let inside = state.home().join(relative);
            Lent { outside, inside, receipt }.give_back()?;
        }
    }
    Ok(())
}

impl Logins {
    /// Copies the files of `run.home` into the sandbox home.
    ///
    /// # Errors
    /// When a file cannot be read or written.
    pub fn lend(project: &Project, state: &State) -> Result<Self> {
        recover(state)?;
        let home = user_home()?;
        let mut all = Vec::new();
        for path in project.config.run.home.iter().filter_map(|path| path.strip_prefix("~/")) {
            if !home.join(path).exists() {
                tell(Tone::Look, format_args!("run.home: ~/{path} does not exist, skipped"));
                continue;
            }
            for named in files_below(&home.join(path))? {
                let relative = named.strip_prefix(&home)?;
                let lent = Lent {
                    inside: state.home().join(relative),
                    receipt: state.lent().join(relative),
                    // A link stays a link; its target is what is renewed.
                    outside: named
                        .canonicalize()
                        .with_context(|| format!("cannot open {}", named.display()))?,
                };
                let content = std::fs::read(&lent.outside)
                    .with_context(|| format!("cannot read {}", named.display()))?;
                if project.lexicon.find_real(&content).is_some() {
                    tell(
                        Tone::Look,
                        format_args!(
                            "run.home: {} contains a real term, which the agent can read",
                            named.display()
                        ),
                    );
                }
                let mode = std::fs::metadata(&lent.outside)?.permissions().mode();
                // The receipt comes last: it says that the copy is complete.
                place(&lent.inside, &content, mode & 0o7777)?;
                place(&lent.receipt, &content, 0o600)?;
                all.push(lent);
            }
        }
        Ok(Self(all))
    }

    /// Copies back what the agent renewed.
    ///
    /// # Errors
    /// When a file cannot be written.
    pub fn give_back(self) -> Result<()> {
        self.0.iter().try_for_each(Lent::give_back)
    }
}

#[cfg(test)]
mod tests {
    use super::is_renewal;

    #[test]
    fn a_file_that_was_cut_off_is_no_renewal() {
        assert!(is_renewal(b"{\"t\": 1}", b"{\"t\": 2}"));
        assert!(is_renewal(b"old", b"new"));
        for broken in [b"".as_slice(), b"\n", b"{\"t\": 1}", b"{\"t\""] {
            assert!(!is_renewal(b"{\"t\": 1}", broken));
        }
    }
}
