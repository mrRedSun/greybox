//! Login files of an agent, lent to the sandbox home.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::out::tell;
use crate::project::Project;

#[derive(Debug)]
struct Lent {
    outside: PathBuf,
    inside: PathBuf,
    content: Vec<u8>,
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

fn place(target: &Path, content: &[u8], permissions: std::fs::Permissions) -> Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(".greybox-new");
    let temporary = target.with_file_name(name);
    std::fs::write(&temporary, content)?;
    std::fs::set_permissions(&temporary, permissions)?;
    std::fs::rename(&temporary, target)
        .with_context(|| format!("cannot replace {}", target.display()))
}

impl Logins {
    /// Copies the files of `run.home` into the sandbox home.
    ///
    /// # Errors
    /// When a file cannot be read or written.
    pub fn lend(project: &Project, home: &Path, sandbox_home: &Path) -> Result<Self> {
        let mut lent = Vec::new();
        for path in project
            .config
            .run
            .home
            .iter()
            .filter_map(|path| path.strip_prefix("~/"))
        {
            if !home.join(path).exists() {
                tell(format_args!("run.home: ~/{path} does not exist, skipped"));
                continue;
            }
            for outside in files_below(&home.join(path))? {
                let content = std::fs::read(&outside)
                    .with_context(|| format!("cannot read {}", outside.display()))?;
                if project.lexicon.find_real(&content).is_some() {
                    tell(format_args!(
                        "run.home: {} contains a real term, which the agent can read",
                        outside.display()
                    ));
                }
                let inside = sandbox_home.join(outside.strip_prefix(home)?);
                place(
                    &inside,
                    &content,
                    std::fs::metadata(&outside)?.permissions(),
                )?;
                lent.push(Lent {
                    outside,
                    inside,
                    content,
                });
            }
        }
        Ok(Self(lent))
    }

    /// Copies back what the agent renewed, unless the original has changed
    /// too. Many services accept a renewed login only in its newest form.
    ///
    /// # Errors
    /// When a file cannot be written.
    pub fn give_back(self) -> Result<()> {
        for Lent {
            outside,
            inside,
            content,
        } in self.0
        {
            let Ok(renewed) = std::fs::read(&inside) else {
                continue;
            };
            if renewed != content && std::fs::read(&outside).is_ok_and(|now| now == content) {
                let mode = std::fs::metadata(&outside)?.permissions().mode();
                place(&outside, &renewed, std::fs::Permissions::from_mode(mode))?;
            }
        }
        Ok(())
    }
}
