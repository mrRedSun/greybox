//! Creates the configuration and installs the skill.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::out::{Block, Tone, bright, say, show};
use crate::project::CONFIG_FILE;

const CONFIG_TEMPLATE: &str = include_str!("../assets/config.toml");
const SKILL: &str = include_str!("../assets/SKILL.md");
const SKILL_FILE: &str = ".agents/skills/greybox/SKILL.md";
const CLAUDE_LINK: &str = ".claude/skills/greybox";
const CLAUDE_TARGET: &str = "../../.agents/skills/greybox";

fn git_line(directory: &Path, arguments: &[&str]) -> Option<String> {
    let output = Command::new("git").arg("-C").arg(directory).args(arguments).output().ok()?;
    let line = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !line.is_empty()).then_some(line)
}

/// Names that probably identify the project: its directory, and the owner and
/// name in the address of its remote.
fn suggestions(root: &Path) -> BTreeSet<String> {
    let remote = git_line(root, &["remote", "get-url", "origin"]).unwrap_or_default();
    let address = remote.trim_end_matches('/').trim_end_matches(".git").to_owned();
    let from_remote = address.rsplit(['/', ':']).take(2).map(str::to_owned);
    root.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .into_iter()
        .chain(from_remote)
        .filter(|name| name.chars().count() > 2)
        .collect()
}

fn write_new(file: &Path, text: &str) -> Result<bool> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    match std::fs::File::create_new(file) {
        Ok(mut created) => {
            std::io::Write::write_all(&mut created, text.as_bytes())
                .with_context(|| format!("cannot write {}", file.display()))?;
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error).with_context(|| format!("cannot create {}", file.display())),
    }
}

fn install_skill(root: &Path) -> Result<()> {
    let file = root.join(SKILL_FILE);
    if !write_new(&file, SKILL)? {
        std::fs::write(&file, SKILL)
            .with_context(|| format!("cannot update {}", file.display()))?;
    }
    say(Tone::Good.marked(&format!("Installed {SKILL_FILE}")));
    let link = root.join(CLAUDE_LINK);
    let reached = link.canonicalize().ok();
    if reached.is_some() && reached == file.parent().and_then(|skill| skill.canonicalize().ok()) {
        return Ok(());
    }
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    match std::os::unix::fs::symlink(CLAUDE_TARGET, &link) {
        Ok(()) => say(Tone::Good.marked(&format!("Linked {CLAUDE_LINK}"))),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            say(Tone::Look.marked(&format!("Left {CLAUDE_LINK} as it is")));
        }
        Err(error) => {
            return Err(error).with_context(|| format!("cannot link {}", link.display()));
        }
    }
    Ok(())
}

/// Sets up the repository that contains `start`.
///
/// # Errors
/// When `start` does not exist or a file cannot be written.
pub fn init(start: &Path) -> Result<()> {
    if !start.is_dir() {
        bail!("{} is not a directory", start.display());
    }
    let root = git_line(start, &["rev-parse", "--show-toplevel"])
        .map_or_else(|| start.canonicalize(), |top| Ok(PathBuf::from(top)))?;
    let mut suggested = String::new();
    for name in suggestions(&root) {
        write!(suggested, "#\n# Found: {name:?}. Use the distinctive part of it as a term.\n")?;
    }
    if write_new(&root.join(CONFIG_FILE), &CONFIG_TEMPLATE.replace("{suggestions}\n", &suggested))?
    {
        say(Tone::Good.marked(&format!("Created {CONFIG_FILE}")));
    } else {
        say(Tone::Good.marked(&format!("Kept the existing {CONFIG_FILE}")));
    }
    install_skill(&root)?;
    let entry = ["[[terms]]", "real = \"Acme\""].map(bright).join("\n");
    show(&[Block::new(Tone::Plain, "Next")
        .advice(format!("Add an entry to {CONFIG_FILE} for each name to replace:\n{entry}"))
        .advice(format!(
            "Run {}. It proposes aliases and lists what is missing.",
            bright("greybox check")
        ))]);
    Ok(())
}
