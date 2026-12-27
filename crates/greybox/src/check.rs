//! Proof that the mapping can be reversed for the whole repository.

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use greybox_core::{Conflict, ConflictKind};

use crate::content::{Inspection, inspect};
use crate::out::say;
use crate::project::{Entry, Project};

/// Formats whose text a search cannot see, because it is drawn or compressed.
const REVIEW_BY_EYE: [&str; 18] = [
    "png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "icns", "bmp", "pdf", "mp4", "webm", "mov",
    "zip", "gz", "tgz", "jar", "docx",
];

/// Something that has to be settled before a sandbox can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    path: PathBuf,
    line: Option<usize>,
    problem: Problem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Problem {
    Text(ConflictKind),
    Name(ConflictKind),
    SameName(PathBuf),
    NameNotText,
    NothingToReplace,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path.display())?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }
        let (place, kind) = match &self.problem {
            Problem::Text(kind) => ("", kind),
            Problem::Name(kind) => ("file name: ", kind),
            Problem::SameName(other) => {
                return write!(f, ": gets the same name as {}", other.display());
            }
            Problem::NothingToReplace => {
                return write!(f, ": listed in files.replace, but it does not exist");
            }
            Problem::NameNotText => return write!(f, ": the file name is not valid UTF-8"),
        };
        match kind {
            ConflictKind::AliasPresent(alias) => {
                write!(f, ": {place}already contains the alias {alias:?}")
            }
            ConflictKind::Uncovered(found) => {
                write!(f, ": {place}the spelling {found:?} is not covered")
            }
            ConflictKind::Irreversible => {
                write!(f, ": {place}does not translate back to the original; terms overlap here")
            }
        }
    }
}

/// The outcome of a check.
#[derive(Debug, Default)]
pub struct Report {
    /// Problems that prevent a start.
    pub findings: Vec<Finding>,
    /// Files left out because they contain a term but cannot be translated.
    pub hidden: Vec<PathBuf>,
    /// Visible files whose content only a person or a vision model can judge.
    pub review: Vec<PathBuf>,
    /// Places that resemble an exact term but are shown unchanged.
    pub similar: Vec<String>,
    /// Number of translated text files.
    pub text_files: usize,
}

fn name_findings(project: &Project, entry: &Entry) -> Vec<Finding> {
    let finding = |problem| Finding { path: entry.path.clone(), line: None, problem };
    let Some(name) = entry.path.file_name() else {
        return Vec::new();
    };
    name.to_str().map_or_else(
        || vec![finding(Problem::NameNotText)],
        |name| {
            let conflicts = project.lexicon.audit(name);
            conflicts.into_iter().map(|conflict| finding(Problem::Name(conflict.kind))).collect()
        },
    )
}

fn check_file(project: &Project, path: &Path, report: &mut Report) -> Result<()> {
    let absolute = project.tree.root().join(path);
    let replaced = |path: &Path| {
        project.config.files.replace.iter().any(|replacement| Path::new(&replacement.path) == path)
    };
    if replaced(path) {
        return Ok(());
    }
    let inspection = File::open(&absolute)
        .and_then(|mut file| {
            inspect(&mut file, &project.lexicon, project.config.files.max_text_bytes)
        })
        .with_context(|| format!("cannot read {}", absolute.display()))?;
    match inspection {
        Inspection::Text(text) => {
            let text = String::from_utf8_lossy(&text);
            report.text_files += 1;
            report.similar.extend(
                project
                    .lexicon
                    .near_reals(&text)
                    .into_iter()
                    .map(|(line, found)| format!("{}:{line}: {found:?}", path.display())),
            );
            let conflicts = project.lexicon.audit(&text);
            report.findings.extend(conflicts.into_iter().map(|Conflict { line, kind }| Finding {
                path: path.to_owned(),
                line: Some(line),
                problem: Problem::Text(kind),
            }));
        }
        Inspection::Telling => report.hidden.push(path.to_owned()),
        Inspection::Plain => {
            let extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase);
            if extension.is_some_and(|name| REVIEW_BY_EYE.contains(&name.as_str())) {
                report.review.push(path.to_owned());
            }
        }
    }
    Ok(())
}

fn check_entries(project: &Project, entries: &[Entry]) -> Result<Report> {
    let mut report = Report::default();
    for entry in entries {
        report.findings.extend(name_findings(project, entry));
        if entry.is_file {
            check_file(project, &entry.path, &mut report)?;
        }
    }
    Ok(report)
}

fn same_names(project: &Project, entries: &[Entry]) -> Vec<Finding> {
    let mut seen: HashMap<String, &Path> = HashMap::new();
    entries
        .iter()
        .filter_map(|entry| {
            let shown = project.lexicon.disguise(entry.path.to_str()?);
            seen.insert(shown, &entry.path).map(|other| Finding {
                path: entry.path.clone(),
                line: None,
                problem: Problem::SameName(other.to_owned()),
            })
        })
        .collect()
}

/// A file that moved away from its stand-in would be shown as it is, and one
/// whose stand-in is missing could not be read.
fn lost_stand_ins(project: &Project) -> Vec<Finding> {
    let paths = project
        .config
        .files
        .replace
        .iter()
        .flat_map(|replacement| [&replacement.path, &replacement.with])
        .map(Path::new);
    paths
        .filter(|path| project.tree.root().join(path).symlink_metadata().is_err())
        .map(|path| Finding {
            path: path.to_owned(),
            line: None,
            problem: Problem::NothingToReplace,
        })
        .collect()
}

/// Translates every visible file and name there and back.
///
/// # Errors
/// When a file cannot be read.
pub fn check(project: &Project) -> Result<Report> {
    let entries = project.entries()?;
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(8);
    let share = entries.len().div_ceil(threads).max(1);
    let parts: Vec<Result<Report>> = std::thread::scope(|scope| {
        let workers: Vec<_> = entries
            .chunks(share)
            .map(|chunk| scope.spawn(move || check_entries(project, chunk)))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect()
    });
    let mut total = Report { findings: lost_stand_ins(project), ..Report::default() };
    total.findings.extend(same_names(project, &entries));
    for part in parts {
        let part = part?;
        total.findings.extend(part.findings);
        total.hidden.extend(part.hidden);
        total.review.extend(part.review);
        total.similar.extend(part.similar);
        total.text_files += part.text_files;
    }
    Ok(total)
}

fn print_list(title: &str, lines: &[String]) {
    const MOST: usize = 40;
    if !lines.is_empty() {
        say(format_args!("\n{title}"));
    }
    for line in lines.iter().take(MOST) {
        say(format_args!("  {line}"));
    }
    if lines.len() > MOST {
        say(format_args!("  ... and {} more", lines.len() - MOST));
    }
}

fn names(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|path| path.display().to_string()).collect()
}

/// Prints a report for people and agents.
pub fn print(project: &Project, report: &Report) {
    const MOST: usize = 100;
    let repositories = project.tree.prefixes();
    say(format_args!(
        "{} text files in {} {}",
        report.text_files,
        repositories.len(),
        if repositories.len() == 1 { "repository" } else { "repositories" }
    ));
    for prefix in repositories.iter().filter(|prefix| !prefix.as_os_str().is_empty()) {
        say(format_args!("  nested repository: {}", prefix.display()));
    }
    print_list(
        "Hidden, because they contain a term but cannot be translated:",
        &names(&report.hidden),
    );
    print_list(
        "Visible, but only a look can tell whether they show a brand:",
        &names(&report.review),
    );
    if report.review.is_empty() {
        say("
No images or archives to look at.");
    }
    print_list(
        "Shown unchanged, but similar to an exact term; add those that tell something:",
        &report.similar,
    );
    if report.findings.is_empty() {
        say(format_args!(
            "\nReady: every file translates back to its original. Names that no term covers stay visible."
        ));
        return;
    }
    say(format_args!(
        "\n{} problems. Choose another alias, add a spelling as its own term with exact = true, \
         or hide the file, in {}:",
        report.findings.len(),
        crate::project::CONFIG_FILE
    ));
    for finding in report.findings.iter().take(MOST) {
        say(format_args!("  {finding}"));
    }
    if report.findings.len() > MOST {
        say(format_args!("  ... and {} more", report.findings.len() - MOST));
    }
}
