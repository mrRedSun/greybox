//! What to do about the findings of a check.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use anyhow::{Context, Result};
use greybox_core::{
    ConflictKind, TermSpec, WordSearch, alias_candidates, entry_for_spelling, owner_of_alias,
    term_of,
};

use crate::check::{Finding, Problem};
use crate::out::{Block, Tone, bright, harmless};
use crate::places::{Extent, Spot, listed};
use crate::project::{CONFIG_FILE, Project};

/// When the findings are looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Before a run, when the configuration can still change.
    Before,
    /// After a run, when an agent has worked with the aliases.
    After,
}

/// One matter that a single change settles, wherever it occurs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Matter {
    /// The alias of the term `real` occurs in the repository.
    Taken {
        alias: String,
        real: String,
    },
    Uncovered(String),
    Collision {
        text: String,
        shown: String,
        alias: String,
        real: String,
    },
    SameName(PathBuf),
    NameNotText,
    NothingToReplace,
}

fn matter(project: &Project, problem: &Problem) -> Matter {
    let kind = match problem {
        Problem::Text(kind) | Problem::Name(kind) => kind,
        Problem::SameName(other) => return Matter::SameName(other.clone()),
        Problem::NameNotText => return Matter::NameNotText,
        Problem::NothingToReplace => return Matter::NothingToReplace,
    };
    match kind.clone() {
        ConflictKind::AliasPresent(found) => match owner_of_alias(&project.config.terms, &found) {
            Some(term) => Matter::Taken { alias: term.alias.clone(), real: term.real.clone() },
            None => Matter::Taken { real: project.lexicon.restore(&found), alias: found },
        },
        ConflictKind::Uncovered(found) => Matter::Uncovered(found),
        ConflictKind::Collision { text, shown, alias, real } => {
            Matter::Collision { text, shown, alias, real }
        }
    }
}

/// Up to three aliases for each term that occur nowhere in the repository.
///
/// # Errors
/// When a file cannot be read.
pub fn free_aliases(
    project: &Project,
    terms: &[TermSpec],
    reals: &BTreeSet<String>,
) -> Result<HashMap<String, Vec<String>>> {
    let candidates: Vec<(&String, Vec<String>)> =
        reals.iter().map(|real| (real, alias_candidates(terms, real))).collect();
    let mut used = BTreeSet::new();
    if !reals.is_empty() {
        let search = WordSearch::new(candidates.iter().flat_map(|(_, aliases)| aliases));
        let root = project.tree.root();
        used.extend(search.used_in(root.as_os_str().as_encoded_bytes()));
        for entry in project.entries()? {
            used.extend(search.used_in(entry.path.as_os_str().as_encoded_bytes()));
            let file = root.join(&entry.path);
            let limit = project.config.files.max_text_bytes;
            if entry.is_file && file.metadata().is_ok_and(|metadata| metadata.len() <= limit) {
                let content = std::fs::read(&file)
                    .with_context(|| format!("cannot read {}", file.display()))?;
                used.extend(search.used_in(&content));
            }
        }
    }
    let free = |aliases: Vec<String>| {
        aliases.into_iter().filter(|alias| WordSearch::is_free(alias, &used)).take(3).collect()
    };
    Ok(candidates.into_iter().map(|(real, aliases)| (real.clone(), free(aliases))).collect())
}

/// A list of proposals, as the end of a sentence.
pub fn proposals(introduction: &str, aliases: Option<&Vec<String>>) -> String {
    aliases.filter(|aliases| !aliases.is_empty()).map_or_else(String::new, |aliases| {
        let aliases: Vec<String> = aliases.iter().map(bright).collect();
        format!(" {introduction}: {}", aliases.join(", "))
    })
}

fn entry(term: &TermSpec) -> String {
    let exact = if term.exact { "\nexact = true" } else { "" };
    format!("[[terms]]\nreal = {:?}\nalias = {:?}{exact}", term.real, term.alias)
}

fn times(count: usize) -> String {
    if count == 1 { "once".to_owned() } else { format!("{count} times") }
}

struct Adviser<'a> {
    project: &'a Project,
    stage: Stage,
    free: HashMap<String, Vec<String>>,
    /// The missing entries by spelling. They fit together.
    entries: HashMap<String, TermSpec>,
}

/// The terms as they are after the first proposals for aliases were accepted.
fn renamed(terms: &[TermSpec], free: &HashMap<String, Vec<String>>) -> Vec<TermSpec> {
    let alias = |term: &TermSpec| free.get(&term.real).and_then(|aliases| aliases.first()).cloned();
    terms
        .iter()
        .map(|term| TermSpec {
            alias: alias(term).unwrap_or_else(|| term.alias.clone()),
            ..term.clone()
        })
        .collect()
}

/// An entry for each spelling. Each one takes the others into account.
fn entries<'a>(
    mut terms: Vec<TermSpec>,
    spellings: impl Iterator<Item = &'a String>,
) -> HashMap<String, TermSpec> {
    let mut made = HashMap::new();
    for spelling in spellings {
        if let Some(entry) = entry_for_spelling(&terms, spelling) {
            terms.push(entry.clone());
            made.insert(spelling.clone(), entry);
        }
    }
    made
}

impl Adviser<'_> {
    fn another_alias(&self, real: &str) -> String {
        let proposals = proposals("Not used here", self.free.get(real));
        format!("Choose another alias for {}.{proposals}", bright(format_args!("{real:?}")))
    }

    fn block(&self, matter: &Matter, count: usize) -> Block {
        const HIDE: &str = "Or hide the file with files.hide, if the agent does not need it.";
        let bad = |title: String| Block::new(Tone::Bad, title);
        match matter {
            Matter::Taken { alias, real } => match self.stage {
                Stage::Before => {
                    bad(format!("Alias {alias:?} is already used here, {}", times(count)))
                        .advice(self.another_alias(real))
                        .advice(HIDE)
                }
                Stage::After => bad(format!("Alias {alias:?} is left in real files")).advice(
                    format!("Put the real name there: {}", bright(format_args!("{real:?}"))),
                ),
            },
            Matter::Uncovered(found) => {
                let block = bad(format!("Spelling {found:?} is not covered, {}", times(count)));
                match self.entries.get(found) {
                    Some(term) => block
                        .advice(format!("Add to {CONFIG_FILE}:\n{}", bright_lines(&entry(term)))),
                    None => block.advice("Add it as a term of its own, with exact = true."),
                }
            }
            Matter::Collision { text, shown, alias, real } => {
                let owner = term_of(&self.project.config.terms, real);
                let real = owner.map_or(real, |term| &term.real);
                bad(format!("{text:?} would not come back"))
                    .lines([format!(
                        "It would become {}, and {} is the alias of {}.",
                        bright(format_args!("{shown:?}")),
                        bright(format_args!("{alias:?}")),
                        bright(format_args!("{real:?}"))
                    )])
                    .advice(self.another_alias(real))
            }
            Matter::SameName(other) => {
                bad(format!("Two files would get the same name as {}", other.display()))
                    .advice("Choose another alias, or hide one of them with files.hide.")
            }
            Matter::NameNotText => bad("File names are not valid UTF-8".to_owned())
                .advice("Rename the files, or hide them with files.hide."),
            Matter::NothingToReplace => {
                bad("files.replace names files that do not exist".to_owned())
                    .advice(format!("Correct their paths in {CONFIG_FILE}, or delete the entry."))
            }
        }
    }
}

fn bright_lines(text: &str) -> String {
    text.lines().map(bright).collect::<Vec<_>>().join("\n")
}

/// One block for each matter, with all its places and what to do.
///
/// # Errors
/// When a file cannot be read.
pub fn blocks(
    project: &Project,
    findings: &[Finding],
    stage: Stage,
    extent: Extent,
) -> Result<Vec<Block>> {
    let mut matters: BTreeMap<Matter, Vec<Spot>> = BTreeMap::new();
    for finding in findings {
        let spots = matters.entry(matter(project, &finding.problem)).or_default();
        spots.push(finding.spot.clone());
    }
    let in_need = matters.keys().filter_map(|matter| match matter {
        Matter::Taken { real, .. } if stage == Stage::Before => Some(real.clone()),
        Matter::Collision { real, .. } => {
            Some(term_of(&project.config.terms, real).map_or(real, |term| &term.real).clone())
        }
        Matter::Taken { .. }
        | Matter::Uncovered(_)
        | Matter::SameName(_)
        | Matter::NameNotText
        | Matter::NothingToReplace => None,
    });
    let free = free_aliases(project, &project.config.terms, &in_need.collect())?;
    let spellings = matters.keys().filter_map(|matter| match matter {
        Matter::Uncovered(found) => Some(found),
        Matter::Taken { .. }
        | Matter::Collision { .. }
        | Matter::SameName(_)
        | Matter::NameNotText
        | Matter::NothingToReplace => None,
    });
    let entries = entries(renamed(&project.config.terms, &free), spellings);
    let adviser = Adviser { project, stage, free, entries };
    Ok(matters
        .iter()
        .map(|(matter, spots)| adviser.block(matter, spots.len()).lines(listed(spots, extent)))
        .collect())
}

/// Words that were found, each with its places.
pub fn words(found: &[(Spot, String)], extent: Extent) -> Vec<String> {
    let mut words: BTreeMap<&str, Vec<&Spot>> = BTreeMap::new();
    for (spot, word) in found {
        words.entry(word).or_default().push(spot);
    }
    let line = |(word, spots): (&str, Vec<&Spot>)| {
        let places = listed(spots, extent).join("; ");
        format!("{} in {places}", bright(format_args!("{:?}", harmless(word))))
    };
    words.into_iter().map(line).collect()
}
