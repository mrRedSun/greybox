//! What a reviewer has to know after a run.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::check;
use crate::content::{Inspection, inspect};
use crate::names;
use crate::out::say;
use crate::project::Project;
use crate::state::State;
use crate::tree::Place;

/// Uncommitted changes of one repository.
struct Changes {
    prefix: PathBuf,
    /// Git's two-letter state and the path relative to the root.
    files: Vec<(String, PathBuf)>,
}

fn changes(project: &Project) -> Result<Vec<Changes>> {
    let prefixes = project.tree.prefixes();
    let mut all = Vec::new();
    for prefix in &prefixes {
        let directory = project.tree.root().join(prefix);
        if !directory.join(".git").exists() {
            continue;
        }
        let output = Command::new("git")
            .arg("-C")
            .arg(&directory)
            .args(["status", "--porcelain", "-z", "--no-renames", "--untracked-files=all"])
            .output()
            .context("git could not be started")?;
        if !output.status.success() {
            bail!("git status failed in {}", directory.display());
        }
        let files = output
            .stdout
            .split(|byte| *byte == 0)
            .filter_map(|line| {
                let (state, name) = std::str::from_utf8(line).ok()?.split_at_checked(3)?;
                Some((state.trim().to_owned(), prefix.join(name.trim_end_matches('/'))))
            })
            .filter(|(_, path)| !prefixes.contains(&path.as_path()))
            .collect();
        all.push(Changes { prefix: (*prefix).to_owned(), files });
    }
    Ok(all)
}

/// What `search` finds in lines that are new since the last commit.
fn in_new_lines(
    project: &Project,
    changes: &[Changes],
    search: impl Fn(&str) -> Vec<(usize, String)>,
) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for repository in changes {
        for (_, path) in &repository.files {
            let absolute = project.tree.root().join(path);
            if !absolute.is_file() || project.tree.place(path, false) != Place::Shared {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&absolute) else {
                continue;
            };
            let mut places = search(&text);
            if places.is_empty() {
                continue;
            }
            let mut version = std::ffi::OsString::from("HEAD:./");
            version.push(path.strip_prefix(&repository.prefix)?);
            let committed = Command::new("git")
                .arg("-C")
                .arg(project.tree.root().join(&repository.prefix))
                .arg("show")
                .arg(version)
                .output()
                .context("git could not be started")?;
            let before = String::from_utf8_lossy(&committed.stdout).into_owned();
            let old: std::collections::HashSet<&str> = before.lines().collect();
            places.retain(|(line, _)| {
                text.lines().nth(line.saturating_sub(1)).is_some_and(|line| !old.contains(line))
            });
            found.extend(
                places
                    .into_iter()
                    .map(|(line, word)| format!("{}:{line}: {word:?}", path.display())),
            );
        }
    }
    Ok(found)
}

fn untranslated(project: &Project, changes: &[Changes]) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for (_, path) in changes.iter().flat_map(|repository| &repository.files) {
        let absolute = project.tree.root().join(path);
        if !absolute.is_file() || project.tree.place(path, false) != Place::Shared {
            continue;
        }
        let limit = project.config.files.max_text_bytes;
        match inspect(&mut File::open(&absolute)?, &project.lexicon, limit)? {
            // `check` reports these with their lines.
            Inspection::Text(_) => {}
            Inspection::Plain | Inspection::Telling => {
                if project.lexicon.contains_alias(&std::fs::read(&absolute)?) {
                    found.push(path.clone());
                }
            }
        }
    }
    Ok(found)
}

/// Whether a directory holds downloaded packages, in which short terms occur
/// by chance. What the agent did is recorded elsewhere.
fn is_package_cache(path: &Path) -> bool {
    const CACHES: [&str; 9] = [
        "go/pkg/mod",
        ".cache/go-build",
        ".cargo/registry",
        ".npm/_cacache",
        ".bun/install/cache",
        ".cache/pip",
        ".cache/uv",
        "node_modules",
        "site-packages",
    ];
    CACHES.iter().any(|cache| path.ends_with(cache))
}

/// Files of the sandbox in which a real term occurs.
fn traces(project: &Project, directory: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    let Ok(listing) = std::fs::read_dir(directory) else {
        return Ok(());
    };
    for entry in listing {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        let named = project.lexicon.find_real(entry.file_name().as_encoded_bytes()).is_some();
        if named {
            found.push(path);
        } else if kind.is_dir() {
            if !is_package_cache(&path) {
                traces(project, &path, found)?;
            }
        } else if kind.is_file()
            && let Ok(mut file) = File::open(&path)
            && inspect(&mut file, &project.lexicon, 0)? == Inspection::Telling
        {
            found.push(path);
        }
    }
    Ok(())
}

/// Files made at paths that are hidden, so that they never reached the checkout.
fn left_behind(
    project: &Project,
    private: &Path,
    below: &Path,
    found: &mut Vec<PathBuf>,
) -> Result<()> {
    let Ok(listing) = std::fs::read_dir(private.join(below)) else {
        return Ok(());
    };
    for entry in listing {
        let entry = entry?;
        let path = below.join(entry.file_name());
        let is_directory = entry.file_type()?.is_dir();
        let place = names::real_path(&project.lexicon, &path)
            .map(|real| project.tree.place(&real, is_directory));
        match place {
            Some(Place::Ignored) => {}
            Some(Place::Shared) if is_directory => left_behind(project, private, &path, found)?,
            Some(Place::Shared | Place::Hidden) | None => found.push(path),
        }
    }
    Ok(())
}

fn seeded(project: &Project, path: &Path) -> bool {
    names::real_path(&project.lexicon, path).is_some_and(|real| {
        project.config.files.seed.iter().any(|seed| real.starts_with(seed.trim_end_matches('/')))
    })
}

fn section(title: &str, lines: impl IntoIterator<Item = String>) -> bool {
    const MOST: usize = 40;
    let lines: Vec<String> = lines.into_iter().collect();
    if !lines.is_empty() {
        say(format_args!("\n{title}"));
    }
    for line in lines.iter().take(MOST) {
        say(format_args!("  {line}"));
    }
    if lines.len() > MOST {
        say(format_args!("  ... and {} more", lines.len() - MOST));
    }
    !lines.is_empty()
}

/// Reports on the sandbox `name` and returns whether something needs a look.
///
/// # Errors
/// When the sandbox was never used, or a file cannot be read.
pub fn verify(start: &Path, name: &str) -> Result<bool> {
    let project = Project::load(start)?;
    let state = State::locate(project.tree.root(), name)?;
    if !state.exists() {
        bail!("the sandbox {name:?} of this checkout has not been used yet");
    }
    let changes = changes(&project)?;
    for repository in &changes {
        let title = if repository.prefix.as_os_str().is_empty() {
            "Uncommitted changes:".to_owned()
        } else {
            format!("Uncommitted changes in {}:", repository.prefix.display())
        };
        let lines =
            repository.files.iter().map(|(kind, path)| format!("{kind:2} {}", path.display()));
        section(&title, lines);
    }

    let unseen = changes
        .iter()
        .flat_map(|repository| &repository.files)
        .filter(|(_, path)| project.tree.place(path, false) == Place::Hidden)
        .map(|(kind, path)| format!("{kind:2} {}", path.display()));
    section("Uncommitted, but hidden from the sandbox, so not its work:", unseen);

    let mapping = check::check(&project)?.findings;
    let journal = std::fs::read_to_string(state.journal()).unwrap_or_default();
    let mut notes: Vec<String> = journal.lines().map(str::to_owned).collect();
    notes.sort_unstable();
    notes.dedup();
    let mut traces_found = Vec::new();
    traces(&project, &state.home(), &mut traces_found)?;
    traces(&project, &state.private(), &mut traces_found)?;
    let mut behind = Vec::new();
    left_behind(&project, &state.private(), Path::new(""), &mut behind)?;
    behind.retain(|path| !seeded(&project, path));

    let shown = |paths: Vec<PathBuf>| {
        paths.into_iter().map(|path| path.display().to_string()).collect::<Vec<_>>()
    };
    let findings = [
        section(
            "The mapping does not hold here; correct these files or the configuration:",
            mapping.iter().map(ToString::to_string),
        ),
        section(
            "New lines with something that resembles an alias; the real form may differ:",
            in_new_lines(&project, &changes, |text| project.lexicon.near_aliases(text))?,
        ),
        section(
            "New lines with a real term inside a longer word; the agent may have meant that word:",
            in_new_lines(&project, &changes, |text| project.lexicon.embedded_reals(text))?,
        ),
        section(
            "Changed binary or large files that contain an alias; they are never translated:",
            shown(untranslated(&project, &changes)?),
        ),
        section("Noted during the last run:", notes),
        section(
            "A real term occurs in these files of the sandbox; read how it got there:",
            shown(traces_found),
        ),
        section(
            &format!(
                "Made at a hidden path, so only in the sandbox, below {}:",
                state.private().display()
            ),
            shown(behind),
        ),
    ];
    let any = findings.contains(&true);
    say(if any {
        "\nSettle the points above, then review the changes and run the project's checks."
    } else {
        "\nThe mapping held. Now review the changes and run the project's checks."
    });
    Ok(any)
}

/// Deletes what the sandbox `name` keeps between runs.
///
/// # Errors
/// When the sandbox is in use or a file cannot be deleted.
pub fn clean(start: &Path, name: &str) -> Result<()> {
    let root = crate::project::find_root(start)?;
    let state = State::locate(&root, name)?;
    if !state.exists() {
        say("Nothing to delete.");
        return Ok(());
    }
    let _lock = state.acquire()?;
    crate::login::recover(&state)?;
    let rescued = std::fs::read_dir(state.rescued()).into_iter().flatten().count();
    if rescued > 0 {
        bail!(
            "{} holds versions of files that two programs saved at once; \
             take what you need, delete that directory, and clean again",
            state.rescued().display()
        );
    }
    std::fs::remove_dir_all(state.directory())
        .with_context(|| format!("cannot delete {}", state.directory().display()))?;
    say(format_args!("Deleted {}", state.directory().display()));
    Ok(())
}
