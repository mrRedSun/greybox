//! Proof that the mapping can be reversed for the whole repository.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use greybox_core::{Conflict, ConflictKind, alias_candidates};

use crate::advice::{self, Stage, free_aliases, proposals, words};
use crate::content::{Inspection, inspect};
use crate::faults::{Fault, Faulty};
use crate::out::{Block, Tone, bright, faint, harmless, say, show};
use crate::places::{Extent, Spot, shortened};
use crate::project::{CONFIG_FILE, Entry, Project};

/// Formats whose text a search cannot see, because it is drawn or compressed.
const REVIEW_BY_EYE: [&str; 18] = [
    "png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "icns", "bmp", "pdf", "mp4", "webm", "mov",
    "zip", "gz", "tgz", "jar", "docx",
];

/// Something that has to be settled before a sandbox can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Where it is.
    pub spot: Spot,
    /// What it is.
    pub problem: Problem,
}

/// What prevents a file from being shown and written back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// In its text.
    Text(ConflictKind),
    /// In its name.
    Name(ConflictKind),
    /// It would get the same name as this one.
    SameName(PathBuf),
    /// Its name is not valid UTF-8.
    NameNotText,
    /// `files.replace` lists it, but it does not exist.
    NothingToReplace,
}

impl Finding {
    fn named(path: &Path, problem: Problem) -> Self {
        Self { spot: Spot { path: path.to_owned(), line: None }, problem }
    }

    fn is_taken_alias(&self) -> bool {
        matches!(
            self.problem,
            Problem::Text(ConflictKind::AliasPresent(_))
                | Problem::Name(ConflictKind::AliasPresent(_))
        )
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
    pub similar: Vec<(Spot, String)>,
    /// Number of translated text files.
    pub text_files: usize,
}

fn name_findings(project: &Project, entry: &Entry) -> Vec<Finding> {
    let finding = |problem| Finding::named(&entry.path, problem);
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
            let spot = |line| Spot { path: path.to_owned(), line: Some(line) };
            let similar = project.lexicon.near_reals(&text);
            report.similar.extend(similar.into_iter().map(|(line, found)| (spot(line), found)));
            let conflicts = project.lexicon.audit(&text);
            report.findings.extend(conflicts.into_iter().map(|Conflict { line, kind }| Finding {
                spot: spot(line),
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
            let other = seen.insert(shown, &entry.path)?;
            Some(Finding::named(&entry.path, Problem::SameName(other.to_owned())))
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
        .map(|path| Finding::named(path, Problem::NothingToReplace))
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

fn spots(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|path| harmless(&path.display().to_string())).collect()
}

fn overview(project: &Project, report: &Report) -> String {
    let root = project.tree.root();
    let name = root.file_name().unwrap_or(root.as_os_str()).display();
    let nested: Vec<String> = project
        .tree
        .prefixes()
        .iter()
        .filter(|prefix| !prefix.as_os_str().is_empty())
        .map(|prefix| prefix.display().to_string())
        .collect();
    let repositories = match nested.len() {
        0 => "1 repository".to_owned(),
        count => format!("{} repositories (with {})", count + 1, nested.join(", ")),
    };
    faint(format_args!("{name} · {} text files · {repositories}", report.text_files))
}

/// What does not prevent a start, but should be known.
fn remarks(report: &Report, extent: Extent) -> Vec<Block> {
    let list = |paths| shortened(spots(paths).into_iter(), extent, "files");
    let hidden = Block::new(Tone::Look, "Hidden: a name is in these files, which are not text")
        .lines(list(&report.hidden))
        .advice("If the agent needs one, show a substitute with files.replace.");
    let review = Block::new(Tone::Look, "Look at these yourself: they may show a name")
        .lines(list(&report.review))
        .advice("Hide what tells a name with files.hide, or show a substitute with files.replace.");
    let similar = Block::new(Tone::Look, "Shown unchanged, but similar to an exact term")
        .lines(shortened(words(&report.similar, extent).into_iter(), extent, "words"))
        .advice("Add those that tell something as terms of their own.");
    [
        (!report.hidden.is_empty(), hidden),
        (!report.review.is_empty(), review),
        (!report.similar.is_empty(), similar),
    ]
    .into_iter()
    .filter_map(|(applies, block)| applies.then_some(block))
    .collect()
}

/// Prints a report for people and agents.
///
/// # Errors
/// When a file cannot be read.
pub fn print(project: &Project, report: &Report, extent: Extent) -> Result<()> {
    say(overview(project, report));
    let problems = advice::blocks(project, &report.findings, Stage::Before, extent)?;
    show(&remarks(report, extent));
    show(&problems);
    show(&[if problems.is_empty() {
        Block::new(Tone::Good, "Ready: every file translates back to its original")
            .advice(format!("Next: {}", bright("greybox run -- <agent> \"your task\"")))
    } else {
        let what = if problems.len() == 1 { "problem" } else { "problems" };
        Block::new(Tone::Plain, format!("{} {what} to settle", problems.len()))
            .advice(format!("Then run {} again.", bright("greybox check")))
    }]);
    Ok(())
}

/// Prints what is wrong with a configuration, and which aliases of its other
/// terms are taken. Nothing else can be said before all terms are known.
///
/// # Errors
/// When a file cannot be read.
pub fn print_faults(faulty: &Faulty, extent: Extent) -> Result<()> {
    say(faint(CONFIG_FILE));
    let reals = faulty.faults.iter().filter_map(Fault::needs_alias).map(str::to_owned).collect();
    let (introduction, aliases) = if let Some(project) = &faulty.readable {
        ("Not used here", free_aliases(project, &faulty.terms, &reals)?)
    } else {
        let some = |real: &String| {
            let candidates = alias_candidates(&faulty.terms, real);
            (real.clone(), candidates.into_iter().take(3).collect())
        };
        ("For example", reals.iter().map(some).collect())
    };
    let blocks: Vec<Block> = faulty
        .faults
        .iter()
        .map(|fault| fault.block(|real| proposals(introduction, aliases.get(real))))
        .collect();
    show(&blocks);
    if let Some(project) = &faulty.readable {
        let mut findings = check(project)?.findings;
        findings.retain(Finding::is_taken_alias);
        show(&advice::blocks(project, &findings, Stage::Before, extent)?);
    }
    show(&[Block::new(Tone::Plain, "Correct the configuration first").advice(format!(
        "Then run {} again. It looks at the spellings once the terms are right.",
        bright("greybox check")
    ))]);
    Ok(())
}
