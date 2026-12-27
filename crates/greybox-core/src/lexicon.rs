//! Reversible replacement of terms.

use std::collections::{HashMap, HashSet};

use aho_corasick::{AhoCorasick, MatchKind};
use serde::Deserialize;

use crate::forms;

/// One configured replacement.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TermSpec {
    /// The term as it appears in the real repository.
    pub real: String,
    /// What a sandbox shows in its place.
    pub alias: String,
    /// Match this spelling only. For short prefixes such as `acm_`, whose
    /// variants would hit unrelated words.
    #[serde(default)]
    pub exact: bool,
}

impl TermSpec {
    fn needles(&self) -> Vec<String> {
        if self.exact { Vec::new() } else { forms::needles(&self.real) }
    }

    fn pairs(&self) -> Vec<(String, String)> {
        if self.exact { Vec::new() } else { forms::paired(&self.real, &self.alias) }
    }

    /// Whether a text with this term in it would tell the term.
    fn occurs_in(&self, text: &str) -> bool {
        let lower = text.to_lowercase();
        text.contains(&self.real) || self.needles().iter().any(|needle| lower.contains(needle))
    }
}

/// Why a list of terms cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LexiconError {
    /// A term is too short or has characters that no file name can carry.
    #[error(
        "term {0:?} needs at least two letters or digits, and no '/', line break or control character"
    )]
    Unusable(String),
    /// Replacing the term would put a real term back.
    #[error("alias {alias:?} contains the real term {real:?}")]
    AliasRevealsReal {
        /// The offending alias.
        alias: String,
        /// The real term found in it.
        real: String,
    },
    /// Two terms map to one alias, so it could not be translated back.
    #[error("{first:?} and {second:?} share the alias {alias:?}")]
    SharedAlias {
        /// The first real term.
        first: String,
        /// The second real term.
        second: String,
        /// The alias both use.
        alias: String,
    },
    /// The same real term is listed twice.
    #[error("the real term {0:?} is listed twice")]
    Repeated(String),
    /// The search tables could not be built.
    #[error("the terms cannot be compiled: {0}")]
    Table(String),
}

/// What prevents a text from being shown and written back safely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictKind {
    /// The text already contains an alias, which would be written back as the real term.
    AliasPresent(String),
    /// A real term in a spelling that no mapping covers.
    Uncovered(String),
    /// The text changes in the round trip for another reason, such as overlapping terms.
    Irreversible,
}

/// A conflict and the line, counted from one, on which it occurs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// Line number, starting at one.
    pub line: usize,
    /// What is wrong there.
    pub kind: ConflictKind,
}

/// A compiled set of terms.
#[derive(Debug, Clone)]
pub struct Lexicon {
    reals: Vec<String>,
    aliases: Vec<String>,
    from_real: AhoCorasick,
    from_alias: AhoCorasick,
    any_real: AhoCorasick,
    like_real: AhoCorasick,
    like_alias: AhoCorasick,
}

fn usable(term: &str) -> bool {
    term.chars().filter(|character| character.is_alphanumeric()).count() >= 2
        && !term.chars().any(|character| character == '/' || character.is_control())
        && term.trim() == term
}

fn table(patterns: &[String]) -> Result<AhoCorasick, LexiconError> {
    AhoCorasick::builder()
        .match_kind(MatchKind::LeftmostLongest)
        .build(patterns)
        .map_err(|error| LexiconError::Table(error.to_string()))
}

/// Finds the core of exact terms, so `acm` for `acm_`, in any letter case.
fn cores<'a>(terms: impl Iterator<Item = &'a String>) -> Result<AhoCorasick, LexiconError> {
    let cores = terms.map(|term| term.trim_matches(|end: char| !end.is_alphanumeric()));
    AhoCorasick::builder()
        .ascii_case_insensitive(true)
        .match_kind(MatchKind::LeftmostLongest)
        .build(cores)
        .map_err(|error| LexiconError::Table(error.to_string()))
}

/// Occurrences of a core as a word of its own, joined to something by a hyphen
/// or an underscore.
fn joined(core: &AhoCorasick, text: &str) -> Vec<(usize, String)> {
    let joins = |side: Option<char>| matches!(side, Some('-' | '_'));
    let ends = |side: Option<char>| !side.is_some_and(char::is_alphanumeric);
    core.find_iter(text)
        .filter_map(|found| {
            let before = text.get(..found.start())?.chars().next_back();
            let after = text.get(found.end()..)?.chars().next();
            let whole = ends(before) && ends(after) && (joins(before) || joins(after));
            whole.then(|| {
                let sides = [before, after].map(|side| side.filter(|_| joins(side)));
                let [left, right] = sides.map(|side| side.map_or_default(String::from));
                let word = text.get(found.range()).unwrap_or_default();
                (line_at(text, found.start()), format!("{left}{word}{right}"))
            })
        })
        .collect()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn line_at(text: &str, offset: usize) -> usize {
    text.bytes().take(offset).filter(|byte| *byte == b'\n').count() + 1
}

fn validate(specs: &[TermSpec]) -> Result<(), LexiconError> {
    let mut reals = HashSet::new();
    let mut aliases: HashMap<String, &TermSpec> = HashMap::new();
    for spec in specs {
        for term in [&spec.real, &spec.alias] {
            if !usable(term) {
                return Err(LexiconError::Unusable(term.clone()));
            }
        }
        if !reals.insert(&spec.real) {
            return Err(LexiconError::Repeated(spec.real.clone()));
        }
        if let Some(other) = aliases.insert(spec.alias.to_lowercase(), spec)
            && other.real.to_lowercase() != spec.real.to_lowercase()
        {
            return Err(LexiconError::SharedAlias {
                first: other.real.clone(),
                second: spec.real.clone(),
                alias: spec.alias.clone(),
            });
        }
    }
    for spec in specs {
        if let Some(other) = specs.iter().find(|other| other.occurs_in(&spec.alias)) {
            return Err(LexiconError::AliasRevealsReal {
                alias: spec.alias.clone(),
                real: other.real.clone(),
            });
        }
    }
    Ok(())
}

impl Lexicon {
    /// Derives the spellings of each term and compiles the search tables.
    ///
    /// Spellings that would make two real forms share one alias are left out;
    /// [`Lexicon::audit`] reports a text that uses one of them.
    ///
    /// # Errors
    /// When a term is unusable or two terms contradict each other.
    pub fn compile(specs: &[TermSpec]) -> Result<Self, LexiconError> {
        validate(specs)?;
        let exact = specs.iter().map(|spec| (spec.real.clone(), spec.alias.clone()));
        let derived = specs.iter().flat_map(TermSpec::pairs);
        let mut seen_reals = HashSet::new();
        let mut seen_aliases = HashSet::new();
        let (reals, aliases): (Vec<String>, Vec<String>) = exact
            .chain(derived)
            .filter(|(real, alias)| {
                !seen_reals.contains(real)
                    && !seen_aliases.contains(alias)
                    && seen_reals.insert(real.clone())
                    && seen_aliases.insert(alias.clone())
            })
            .unzip();
        let needles: Vec<Vec<u8>> = specs
            .iter()
            .flat_map(TermSpec::needles)
            .flat_map(|needle| [utf16(&needle), needle.into_bytes()])
            .collect();
        let any_real = AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .match_kind(MatchKind::LeftmostLongest)
            .build(needles)
            .map_err(|error| LexiconError::Table(error.to_string()))?;
        Ok(Self {
            from_real: table(&reals)?,
            from_alias: table(&aliases)?,
            any_real,
            like_real: cores(specs.iter().filter(|spec| spec.exact).map(|spec| &spec.real))?,
            like_alias: cores(specs.iter().filter(|spec| spec.exact).map(|spec| &spec.alias))?,
            reals,
            aliases,
        })
    }

    /// Replaces real terms by their aliases.
    #[must_use]
    pub fn disguise(&self, text: &str) -> String {
        self.from_real.replace_all(text, &self.aliases)
    }

    /// Replaces aliases by their real terms.
    #[must_use]
    pub fn restore(&self, text: &str) -> String {
        self.from_alias.replace_all(text, &self.reals)
    }

    /// Like [`Lexicon::disguise`], for text that is not valid UTF-8 throughout.
    #[must_use]
    pub fn disguise_bytes(&self, text: &[u8]) -> Vec<u8> {
        self.from_real.replace_all_bytes(text, &self.aliases)
    }

    /// Like [`Lexicon::restore`], for text that is not valid UTF-8 throughout.
    #[must_use]
    pub fn restore_bytes(&self, text: &[u8]) -> Vec<u8> {
        self.from_alias.replace_all_bytes(text, &self.reals)
    }

    /// Finds a real term in any letter case, as UTF-8 or UTF-16.
    #[must_use]
    pub fn find_real(&self, bytes: &[u8]) -> Option<std::ops::Range<usize>> {
        self.any_real.find(bytes).map(|found| found.range())
    }

    /// Finds the aliases in a text, with their line numbers.
    #[must_use]
    pub fn find_aliases(&self, text: &str) -> Vec<(usize, String)> {
        self.from_alias
            .find_iter(text)
            .filter_map(|found| {
                text.get(found.range())
                    .map(|alias| (line_at(text, found.start()), alias.to_owned()))
            })
            .collect()
    }

    /// Finds what the sandbox would see of `text` that resembles an exact term
    /// without being covered by it, such as `ACM-` when only `acm_` is listed.
    #[must_use]
    pub fn near_reals(&self, text: &str) -> Vec<(usize, String)> {
        joined(&self.like_real, &self.disguise(text))
    }

    /// Finds what resembles the alias of an exact term in a real text, such as
    /// `nrt-` when the alias is `nrt_`.
    #[must_use]
    pub fn near_aliases(&self, text: &str) -> Vec<(usize, String)> {
        joined(&self.like_alias, text)
    }

    /// Finds real terms that continue as an ordinary word, such as `dysonern`.
    /// They arise when the sandbox writes a word that contains an alias.
    #[must_use]
    pub fn embedded_reals(&self, text: &str) -> Vec<(usize, String)> {
        let lower = |side: Option<char>| side.is_some_and(char::is_lowercase);
        self.from_real
            .find_iter(text)
            .filter_map(|found| {
                let before = text.get(..found.start())?;
                let after = text.get(found.end()..)?;
                let term = text.get(found.range())?;
                let continues = lower(term.chars().next_back()) && lower(after.chars().next());
                let follows = lower(term.chars().next()) && lower(before.chars().next_back());
                let end: String = after.chars().take_while(|next| next.is_lowercase()).collect();
                let start = before.trim_end_matches(char::is_lowercase).len();
                let start = if follows { before.get(start..)? } else { "" };
                let end = if continues { end.as_str() } else { "" };
                (continues || follows)
                    .then(|| (line_at(text, found.start()), format!("{start}{term}{end}")))
            })
            .collect()
    }

    /// Whether bytes contain an alias.
    #[must_use]
    pub fn contains_alias(&self, bytes: &[u8]) -> bool {
        self.from_alias.is_match(bytes)
    }

    /// Lists what prevents `text` from being shown and written back unchanged.
    /// An empty list means that `restore(disguise(text)) == text` and that the
    /// disguised text contains no real term in any letter case.
    #[must_use]
    pub fn audit(&self, text: &str) -> Vec<Conflict> {
        let shown = self.disguise(text);
        let mut conflicts: Vec<Conflict> = self
            .any_real
            .find_iter(shown.as_bytes())
            .map(|found| Conflict {
                line: line_at(&shown, found.start()),
                kind: ConflictKind::Uncovered(
                    shown.get(found.range()).unwrap_or_default().to_owned(),
                ),
            })
            .collect();
        let back = self.restore(&shown);
        if back != text {
            let present = self.find_aliases(text);
            if present.is_empty() {
                let same = back.bytes().zip(text.bytes()).take_while(|(a, b)| a == b).count();
                conflicts
                    .push(Conflict { line: line_at(text, same), kind: ConflictKind::Irreversible });
            }
            conflicts.extend(
                present.into_iter().map(|(line, alias)| Conflict {
                    line,
                    kind: ConflictKind::AliasPresent(alias),
                }),
            );
        }
        conflicts
    }
}
