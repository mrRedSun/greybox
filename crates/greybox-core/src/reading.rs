//! Reads a configuration piece by piece, so that one error does not hide others.

use std::ops::Range;

use serde::Deserialize;
use serde::de::{DeserializeOwned, IntoDeserializer};
use toml::Spanned;
use toml::de::{DeArray, DeTable, DeValue, Error};

use crate::config::{Config, ConfigError};
use crate::lexicon::TermSpec;

const SECTIONS: &str = "expected [[terms]], [files], [skills], [repos] or [run]";
const BRACKETS: &str = "write [[terms]], with double brackets, above each term";
/// What the parser says about the second of two `[terms]`.
const DUPLICATE: &str = "duplicate key";

/// Settings of `[run]` that asked for parts of the user's system, when an agent
/// did not have all of it. Every configuration made by then lists them.
const GRANTED: [&str; 4] = ["home", "tools", "expose", "env"];

/// A term as written, where anything can be missing.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Draft {
    real: Option<String>,
    alias: Option<String>,
    exact: bool,
}

struct Reader<'a> {
    text: &'a str,
    errors: Vec<ConfigError>,
}

fn single<'a>(
    key: &Spanned<std::borrow::Cow<'a, str>>,
    value: Spanned<DeValue<'a>>,
) -> DeTable<'a> {
    let mut table = DeTable::new();
    table.insert(key.clone(), value);
    table
}

/// The entry of a table, with one piece for each element of a list.
fn pieces<'a>(
    key: &Spanned<std::borrow::Cow<'a, str>>,
    value: &Spanned<DeValue<'a>>,
) -> Vec<DeTable<'a>> {
    match value.get_ref() {
        DeValue::Array(elements) if !elements.is_empty() => elements
            .iter()
            .map(|element| {
                let mut list = DeArray::new();
                list.push(element.clone());
                single(key, Spanned::new(element.span(), DeValue::Array(list)))
            })
            .collect(),
        DeValue::Array(_)
        | DeValue::String(_)
        | DeValue::Integer(_)
        | DeValue::Float(_)
        | DeValue::Boolean(_)
        | DeValue::Datetime(_)
        | DeValue::Table(_) => vec![single(key, value.clone())],
    }
}

fn parse<T: DeserializeOwned>(table: DeTable<'_>, span: Range<usize>) -> Result<T, Error> {
    T::deserialize(Spanned::new(span, table).into_deserializer())
}

impl Reader<'_> {
    fn line(&self, offset: usize) -> usize {
        self.text.bytes().take(offset).filter(|byte| *byte == b'\n').count() + 1
    }

    fn complain(&mut self, offset: usize, message: impl Into<String>) {
        let line = self.line(offset);
        let error = ConfigError::Syntax { line, message: message.into() };
        if !self.errors.contains(&error) {
            self.errors.push(error);
        }
    }

    fn complain_about(&mut self, error: &Error, span: &Range<usize>) {
        let plain = error
            .message()
            .replace("expected a sequence", "expected a list in square brackets")
            .replace("invalid basic string, expected `\"`", "the closing quote is missing");
        self.complain(error.span().map_or(span.start, |span| span.start), plain);
    }

    /// Reads the entries that are right, and complains about each other one.
    fn table<T: DeserializeOwned + Default>(&mut self, value: &Spanned<DeValue<'_>>) -> T {
        let DeValue::Table(table) = value.get_ref() else {
            self.complain(value.span().start, "expected a section in single brackets");
            return T::default();
        };
        let mut sound = DeTable::new();
        for (key, value) in table {
            let failures: Vec<Error> = pieces(key, value)
                .into_iter()
                .filter_map(|piece| parse::<T>(piece, key.span()).err())
                .collect();
            for error in &failures {
                self.complain_about(error, &key.span());
            }
            if failures.is_empty() {
                sound.insert(key.clone(), value.clone());
            }
        }
        parse(sound, value.span()).unwrap_or_else(|error| {
            self.complain_about(&error, &value.span());
            T::default()
        })
    }

    /// Reads one term. After an error of the syntax inside it, a key may only
    /// seem to be missing.
    fn term(&mut self, value: &Spanned<DeValue<'_>>, is_intact: bool) -> Option<TermSpec> {
        let DeValue::Table(table) = value.get_ref() else {
            self.complain(value.span().start, BRACKETS);
            return None;
        };
        let start = value.span().start;
        if is_intact && !table.contains_key("real") {
            self.complain(start, "this term has no `real`");
        }
        let Draft { real, alias, exact } = self.table(value);
        let real = real?;
        if is_intact && !table.contains_key("alias") {
            let line = self.line(start);
            self.errors.push(ConfigError::NoAlias { line, real: real.clone() });
        }
        Some(TermSpec { real, alias: alias?, exact })
    }

    fn terms(&mut self, terms: &DeArray<'_>, syntax: &[Error]) -> Vec<TermSpec> {
        let starts = terms.iter().skip(1).map(|term| term.span().start);
        let ends: Vec<usize> = starts.chain([self.text.len()]).collect();
        terms
            .iter()
            .zip(ends)
            .filter_map(|(term, end)| {
                let extent = term.span().start..=end;
                let mut errors = syntax.iter().filter_map(Error::span);
                self.term(term, !errors.any(|error| extent.contains(&error.start)))
            })
            .collect()
    }

    /// Points at each `[terms]` that lacks its second pair of brackets.
    fn explain_brackets(&mut self, key: &Range<usize>) {
        self.errors.retain(
            |error| !matches!(error, ConfigError::Syntax { message, .. } if message == DUPLICATE),
        );
        let mut offset = 0;
        let mut headers = Vec::new();
        for line in self.text.split_inclusive('\n') {
            if line.trim_start().starts_with("[terms]") {
                headers.push(offset);
            }
            offset += line.len();
        }
        if headers.is_empty() {
            headers.push(key.start);
        }
        for header in headers {
            self.complain(header, BRACKETS);
        }
    }
}

pub(crate) fn read(text: &str) -> (Config, Vec<ConfigError>) {
    let (document, syntax) = DeTable::parse_recoverable(text);
    let mut reader = Reader { text, errors: Vec::new() };
    for error in &syntax {
        reader.complain_about(error, &(0..0));
    }
    let mut config = Config::default();
    for (key, value) in document.get_ref() {
        match (key.get_ref().as_ref(), value.get_ref()) {
            ("terms", DeValue::Array(terms)) => config.terms = reader.terms(terms, &syntax),
            ("terms", _) => reader.explain_brackets(&key.span()),
            ("files", _) => config.files = reader.table(value),
            ("skills", _) => config.skills = reader.table(value),
            ("repos", _) => config.repos = reader.table(value),
            ("run", _) => {
                let mut value = value.clone();
                if let DeValue::Table(table) = value.get_mut() {
                    for key in GRANTED {
                        table.remove(key);
                    }
                }
                config.run = reader.table(&value);
            }
            (unknown, _) => {
                reader
                    .complain(key.span().start, format!("unknown section `{unknown}`, {SECTIONS}"));
            }
        }
    }
    let line = |error: &ConfigError| match error {
        ConfigError::Syntax { line, .. } | ConfigError::NoAlias { line, .. } => *line,
        ConfigError::OutsideRepository { .. } => usize::MAX,
    };
    reader.errors.sort_by_key(line);
    (config, reader.errors)
}
