//! What is wrong with a configuration, with the lines it is about.

use greybox_core::{ConfigError, CurtainError, LexiconError, TermSpec};

use crate::out::{Block, Tone, bright, faint, harmless};
use crate::project::Project;

/// A configuration that has to be corrected.
#[derive(Debug)]
pub struct Faulty {
    /// Everything that is wrong.
    pub faults: Vec<Fault>,
    /// The terms that could be read.
    pub terms: Vec<TermSpec>,
    /// The project with the terms that are right, if only terms are wrong.
    pub readable: Option<Project>,
}

/// What helps against a fault.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Remedy {
    /// The title says it all.
    Evident,
    Advice(String),
    /// An alias for this term.
    Alias(String),
}

/// One thing that is wrong, and the lines of the file that show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    title: String,
    lines: Vec<(usize, String)>,
    remedy: Remedy,
}

/// The lines with these numbers. The header of an entry comes with the entry.
fn numbered(text: &str, wanted: &[usize]) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut inside = false;
    for (number, line) in (1..).zip(text.lines()) {
        let is_header = line.trim_start().starts_with('[');
        inside = (inside && !is_header && !line.trim().is_empty())
            || (is_header && wanted.contains(&number));
        if inside || wanted.contains(&number) {
            found.push((number, line.to_owned()));
        }
    }
    found
}

/// The numbers of the lines that have one of these values in quotes.
fn quoting(text: &str, values: &[&str]) -> Vec<usize> {
    let quoted: Vec<String> =
        values.iter().flat_map(|value| [format!("{value:?}"), format!("'{value}'")]).collect();
    (1..)
        .zip(text.lines())
        .filter(|(_, line)| !line.trim_start().starts_with('#'))
        .filter(|(_, line)| quoted.iter().any(|value| line.contains(value)))
        .map(|(number, _)| number)
        .collect()
}

impl Fault {
    fn new(text: &str, title: impl Into<String>, lines: &[usize], remedy: Remedy) -> Self {
        Self { title: title.into(), lines: numbered(text, lines), remedy }
    }

    /// A configuration without a single term.
    pub fn no_terms() -> Self {
        let example = ["[[terms]]", "real = \"Acme\"", "alias = \"Avro\""].map(bright).join("\n");
        let advice = format!("Add an entry for each name to replace:\n{example}");
        Self {
            title: "There are no [[terms]] yet".to_owned(),
            lines: Vec::new(),
            remedy: Remedy::Advice(advice),
        }
    }

    /// An entry of `repos.include` without a repository.
    pub fn no_repository(text: &str, path: &str) -> Self {
        let advice = "Name the directory that has .git in it.".to_owned();
        let title = format!("repos.include: {path:?} is not a repository");
        Self::new(text, title, &quoting(text, &[path]), Remedy::Advice(advice))
    }

    /// An error in the structure of the file.
    pub fn of_config(text: &str, error: &ConfigError) -> Self {
        match error {
            ConfigError::Syntax { line, message } => {
                Self::new(text, message, &[*line], Remedy::Evident)
            }
            ConfigError::NoAlias { line, real } => Self::new(
                text,
                format!("{real:?} has no alias"),
                &[*line],
                Remedy::Alias(real.clone()),
            ),
            ConfigError::OutsideRepository { path, .. } | ConfigError::OutsideHome { path, .. } => {
                Self::new(text, error.to_string(), &quoting(text, &[path]), Remedy::Evident)
            }
        }
    }

    /// Terms that cannot be used, or not together.
    pub fn of_term(text: &str, terms: &[TermSpec], error: &LexiconError) -> Self {
        let title = error.to_string();
        match error {
            LexiconError::Unusable(term) => {
                Self::new(text, title, &quoting(text, &[term]), Remedy::Evident)
            }
            LexiconError::AliasRevealsReal { alias, .. } => {
                let owner = terms.iter().find(|term| term.alias == *alias);
                let remedy = owner.map_or(Remedy::Evident, |term| Remedy::Alias(term.real.clone()));
                Self::new(text, title, &quoting(text, &[alias]), remedy)
            }
            LexiconError::SharedAlias { first, second, alias } => {
                let lines = quoting(text, &[first, second, alias]);
                Self::new(text, title, &lines, Remedy::Alias(second.clone()))
            }
            LexiconError::Repeated(real) => {
                let advice = "Delete one of the entries.".to_owned();
                Self::new(text, title, &quoting(text, &[real]), Remedy::Advice(advice))
            }
            LexiconError::Table(_) => Self::new(text, title, &[], Remedy::Evident),
        }
    }

    /// A pattern that cannot be read.
    pub fn of_pattern(text: &str, error: &CurtainError) -> Self {
        let lines = quoting(text, &[&error.pattern]);
        Self::new(text, error.to_string(), &lines, Remedy::Evident)
    }

    /// The term for which an alias has to be found.
    pub fn needs_alias(&self) -> Option<&str> {
        match &self.remedy {
            Remedy::Alias(real) => Some(real),
            Remedy::Evident | Remedy::Advice(_) => None,
        }
    }

    /// The fault in one line.
    pub fn summary(&self) -> String {
        let line =
            self.lines.first().map_or_else(String::new, |(line, _)| format!("line {line}: "));
        format!("{line}{}", harmless(&self.title))
    }

    /// The fault with its lines. `proposals` lists aliases for a term.
    pub fn block(&self, proposals: impl Fn(&str) -> String) -> Block {
        let first = self.title.split_whitespace().next().unwrap_or_default();
        let mut letters = self.title.chars();
        // A title can start with a key, such as `files.seed`.
        let title: String = if first.contains('.') {
            self.title.clone()
        } else {
            letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
        };
        let lines = self.lines.iter().map(|(number, line)| {
            format!("{} {}", faint(format_args!("{number:>3} │")), harmless(line))
        });
        let block = Block::new(Tone::Bad, title).lines(lines);
        match &self.remedy {
            Remedy::Evident => block,
            Remedy::Advice(advice) => block.advice(advice.clone()),
            Remedy::Alias(real) => block.advice(format!(
                "Choose an alias for {}.{}",
                bright(format_args!("{real:?}")),
                proposals(real)
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use greybox_core::{ConfigError, LexiconError};

    use super::Fault;

    const TEXT: &str = "\
# \"Norv\" in a comment
[[terms]]
real = \"Acme\"
alias = \"Norv\"

[[terms]]
real = \"Rocket\"
alias = 'Norv'

[[terms]]
real = \"Other\"
";

    fn numbers(fault: &Fault) -> Vec<usize> {
        fault.lines.iter().map(|(number, _)| *number).collect()
    }

    #[test]
    fn a_conflict_shows_the_lines_of_both_terms() {
        let error = LexiconError::SharedAlias {
            first: "Acme".into(),
            second: "Rocket".into(),
            alias: "Norv".into(),
        };
        let fault = Fault::of_term(TEXT, &[], &error);
        assert_eq!(numbers(&fault), [3, 4, 7, 8]);
        assert_eq!(fault.needs_alias(), Some("Rocket"));
    }

    #[test]
    fn a_missing_alias_shows_the_entry() {
        let error = ConfigError::NoAlias { line: 10, real: "Other".into() };
        let fault = Fault::of_config(TEXT, &error);
        assert_eq!(numbers(&fault), [10, 11]);
        assert_eq!(fault.summary(), "line 10: \"Other\" has no alias");
    }
}
