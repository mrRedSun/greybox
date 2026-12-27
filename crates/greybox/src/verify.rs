//! What a reviewer has to know after a run.

use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::advice::{self, Stage, words};
use crate::check;
use crate::content::{Inspection, inspect};
use crate::names;
use crate::out::{Block, Tone, bright, harmless, say, show};
use crate::places::{Extent, Spot, shortened};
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
) -> Result<Vec<(Spot, String)>> {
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
            let spot = |line| Spot { path: path.clone(), line: Some(line) };
            found.extend(places.into_iter().map(|(line, word)| (spot(line), word)));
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

/// Git's state as one letter, with new files as `+`.
fn change((kind, path): &(String, PathBuf)) -> String {
    let tone = match kind.as_str() {
        "??" | "A" => Tone::Good,
        "D" => Tone::Bad,
        _ => Tone::Look,
    };
    let letter = if kind == "??" { "+" } else { kind };
    format!(
        "{} {}",
        tone.colored(format_args!("{letter:<2}")),
        harmless(&path.display().to_string())
    )
}

fn change_blocks(project: &Project, changes: &[Changes], extent: Extent) -> Vec<Block> {
    let is_unseen = |path: &Path| project.tree.place(path, false) == Place::Hidden;
    let list =
        |files: Vec<&(String, PathBuf)>| shortened(files.into_iter().map(change), extent, "files");
    let mut blocks: Vec<Block> = changes
        .iter()
        .map(|repository| {
            let title = if repository.prefix.as_os_str().is_empty() {
                "Uncommitted changes".to_owned()
            } else {
                format!("Uncommitted changes in {}", repository.prefix.display())
            };
            let seen = repository.files.iter().filter(|(_, path)| !is_unseen(path)).collect();
            Block::new(Tone::Plain, title).lines(list(seen))
        })
        .filter(Block::has_lines)
        .collect();
    let all = changes.iter().flat_map(|repository| &repository.files);
    let unseen = Block::new(Tone::Plain, "Uncommitted, but hidden from the agent, so not its work")
        .lines(list(all.filter(|(_, path)| is_unseen(path)).collect()));
    blocks.extend(Some(unseen).filter(Block::has_lines));
    blocks
}

fn paths(paths: &[PathBuf], extent: Extent) -> Vec<String> {
    let lines = paths.iter().map(|path| harmless(&path.display().to_string()));
    shortened(lines, extent, "files")
}

/// Everything that needs a look after a run.
fn finding_blocks(
    project: &Project,
    state: &State,
    changes: &[Changes],
    extent: Extent,
) -> Result<Vec<Block>> {
    let journal = std::fs::read_to_string(state.journal()).unwrap_or_default();
    let notes: BTreeSet<String> = journal.lines().map(harmless).collect();
    let mut told = Vec::new();
    traces(project, &state.home(), &mut told)?;
    traces(project, &state.private(), &mut told)?;
    let mut behind = Vec::new();
    left_behind(project, &state.private(), Path::new(""), &mut behind)?;
    behind.retain(|path| !seeded(project, path));
    let resembling = in_new_lines(project, changes, |text| project.lexicon.near_aliases(text))?;
    let embedded = in_new_lines(project, changes, |text| project.lexicon.embedded_reals(text))?;

    let mapping = check::check(project)?.findings;
    let mut blocks = advice::blocks(project, &mapping, Stage::After, extent)?;
    blocks.extend([
        Block::new(Tone::Bad, "An alias is left in binary or large files")
            .lines(paths(&untranslated(project, changes)?, extent))
            .advice("These are never translated. Make the files again in the real checkout."),
        Block::new(Tone::Look, "New lines have something that resembles an alias")
            .lines(words(&resembling, extent))
            .advice("Write the real form there, if the agent meant the name."),
        Block::new(Tone::Look, "New lines have a real name inside a longer word")
            .lines(words(&embedded, extent))
            .advice("Restore the word, if the agent did not mean the name."),
        Block::new(Tone::Look, "Noted during the last run").lines(shortened(
            notes.into_iter(),
            extent,
            "notes",
        )),
        Block::new(Tone::Bad, "A real name is in files of the sandbox")
            .lines(paths(&told, extent))
            .advice("Read how it got there, and extend the configuration before the next run."),
        Block::new(Tone::Look, "Made at hidden paths, so not in your checkout")
            .lines(paths(&behind, extent))
            .advice(format!("Copy what you need from {}", bright(state.private().display()))),
    ]);
    blocks.retain(Block::has_lines);
    if mapping.is_empty() {
        blocks.push(Block::new(Tone::Good, "No alias is left in the text files"));
    }
    if told.is_empty() {
        blocks.push(Block::new(Tone::Good, "No real name got into the sandbox"));
    }
    Ok(blocks)
}

/// Reports on the sandbox `name` and returns whether something needs a look.
///
/// # Errors
/// When the sandbox was never used, or a file cannot be read.
pub fn verify(start: &Path, name: &str, extent: Extent) -> Result<bool> {
    let project = Project::load(start)?;
    let state = State::locate(project.tree.root(), name)?;
    if !state.exists() {
        bail!("the sandbox {name:?} of this checkout has not been used yet");
    }
    let changes = changes(&project)?;
    show(&change_blocks(&project, &changes, extent));
    let blocks = finding_blocks(&project, &state, &changes, extent)?;
    show(&blocks);
    let open = blocks.iter().filter(|block| !block.is_good()).count();
    let next = "Next: read the whole difference, and run the project's checks in the checkout.";
    show(&[match open {
        0 => Block::new(Tone::Good, "The mapping held").advice(next),
        1 => Block::new(Tone::Plain, "1 point to settle").advice(next),
        open => Block::new(Tone::Plain, format!("{open} points to settle")).advice(next),
    }]);
    Ok(open > 0)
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
    say(Tone::Good.marked("Deleted the sandbox's own files"));
    say(format_args!("    {}", harmless(&state.directory().display().to_string())));
    Ok(())
}
