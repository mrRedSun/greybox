//! Proposals for the configuration: unused aliases and missing entries.

use std::collections::BTreeSet;

use aho_corasick::AhoCorasick;

use crate::forms::{needles, words};
use crate::lexicon::{Lexicon, TermSpec, problems};

/// How many aliases are tried for one term.
const ATTEMPTS: u64 = 24;

/// Letters that rarely form a word of a language, or an unfortunate one.
const VOWELS: &[u8] = b"aeiou";
const MIDDLE: &[u8] = b"bdklrvz";
const LAST: &[u8] = b"dklnrvx";

fn pick(letters: &[u8], number: u64) -> char {
    let count = u64::try_from(letters.len()).unwrap_or(1).max(1);
    let position = usize::try_from(number % count).unwrap_or_default();
    letters.get(position).copied().map_or('v', char::from)
}

/// An invented word with the first letter and about the length of `word`.
fn invented(word: &str, attempt: u64) -> String {
    let seed = word.bytes().fold(0xcbf2_9ce4_8422_2325_u64 ^ attempt, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let first = word.chars().next().filter(char::is_ascii_alphabetic).unwrap_or('v');
    let length = word.chars().count().clamp(4, 9);
    let mut made = String::from(first.to_ascii_lowercase());
    let mut state = seed;
    for position in 1..length {
        // A step of splitmix64, so that neighbouring attempts differ.
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let number = mixed ^ (mixed >> 27);
        let after_vowel = made.ends_with(['a', 'e', 'i', 'o', 'u']);
        made.push(match (after_vowel, position + 1 == length) {
            (true, true) => pick(LAST, number),
            (true, false) => pick(MIDDLE, number),
            (false, _) => pick(VOWELS, number),
        });
    }
    made
}

/// Gives `word` the letter case of `pattern`.
fn cased(word: &str, pattern: &str) -> String {
    let mut letters = pattern.chars().filter(|letter| letter.is_alphabetic());
    if pattern.chars().count() > 1 && letters.clone().all(char::is_uppercase) {
        return word.to_uppercase();
    }
    word.chars()
        .flat_map(|letter| {
            let upper = letters.next().is_some_and(char::is_uppercase);
            let changed: Vec<char> = if upper {
                letter.to_uppercase().collect()
            } else {
                letter.to_lowercase().collect()
            };
            changed
        })
        .collect()
}

/// Replaces the words of `text`, which are given in lower case, one by one,
/// and keeps what is between them. `None` if they are not all there.
fn exchanged(text: &str, old: &[String], new: &[String]) -> Option<String> {
    let mut made = String::new();
    let mut rest = text;
    for (old, new) in old.iter().zip(new) {
        // Positions only match if no letter changes its length.
        let lower = Some(rest.to_lowercase()).filter(|lower| lower.len() == rest.len());
        let start = lower.unwrap_or_else(|| rest.to_ascii_lowercase()).find(old.as_str())?;
        let word = rest.get(start..start + old.len())?;
        made.push_str(rest.get(..start)?);
        made.push_str(&cased(new, word));
        rest = rest.get(start + old.len()..)?;
    }
    (old.len() == new.len()).then(|| made + rest)
}

/// Whether the terms contradict each other no more than without `spec`.
fn adds_no_problem(others: &[TermSpec], spec: &TermSpec) -> bool {
    let known = problems(others);
    let all = [others, std::slice::from_ref(spec)].concat();
    problems(&all).iter().all(|problem| known.contains(problem))
}

fn lower_words(term: &str) -> Vec<String> {
    words(term).iter().map(|word| word.to_lowercase()).collect()
}

/// Invented aliases for `real` that fit the other terms. Whether they occur
/// in the repository is for the caller to find out, see [`WordSearch`].
#[must_use]
pub fn alias_candidates(specs: &[TermSpec], real: &str) -> Vec<String> {
    let others: Vec<TermSpec> = specs.iter().filter(|spec| spec.real != real).cloned().collect();
    let exact = specs.iter().any(|spec| spec.real == real && spec.exact);
    let old = lower_words(real);
    let clashes = |alias: &str| {
        let alias = alias.to_lowercase();
        others.iter().any(|other| {
            let other = other.alias.to_lowercase();
            other.contains(&alias) || alias.contains(&other)
        })
    };
    let mut found: Vec<String> = Vec::new();
    for attempt in 0..ATTEMPTS {
        let new: Vec<String> = old.iter().map(|word| invented(word, attempt)).collect();
        let Some(alias) = exchanged(real, &old, &new) else {
            continue;
        };
        let spec = TermSpec { real: real.to_owned(), alias: alias.clone(), exact };
        let fits = !clashes(&alias) && adds_no_problem(&others, &spec);
        if fits && !found.contains(&alias) {
            found.push(alias);
        }
    }
    found
}

/// An alias and its variants with one letter in the other case, for a spelling
/// whose own pattern does not fit into a shorter alias.
fn variants(alias: &str) -> impl Iterator<Item = String> + '_ {
    let other = |letter: char| -> Vec<char> {
        if letter.is_uppercase() {
            letter.to_lowercase().collect()
        } else {
            letter.to_uppercase().collect()
        }
    };
    let changed = move |position: usize| -> String {
        let letters = alias.chars().enumerate();
        letters
            .flat_map(|(at, letter)| if at == position { other(letter) } else { vec![letter] })
            .collect()
    };
    let last_first = (0..alias.chars().count()).rev();
    std::iter::once(alias.to_owned()).chain(last_first.map(changed))
}

/// The entry that covers a spelling `found` of one of the terms.
#[must_use]
pub fn entry_for_spelling(specs: &[TermSpec], found: &str) -> Option<TermSpec> {
    let term = term_of(specs, found)?;
    let (old, new) = (lower_words(&term.real), lower_words(&term.alias));
    let alias = exchanged(found, &old, &new)
        .or_else(|| exchanged(found, &[old.concat()], &[new.concat()]))?;
    // The entry must not take the alias of an ordinary spelling either.
    let ordinary: Vec<String> = specs.iter().flat_map(TermSpec::spellings).collect();
    let ordinary = ordinary.join("\n");
    let conflicts = |specs: &[TermSpec], text: &str| {
        let lexicon = Lexicon::compile(&Lexicon::sound(specs));
        lexicon.map_or(usize::MAX, |lexicon| lexicon.audit(text).len())
    };
    let known = conflicts(specs, &ordinary);
    variants(&alias)
        .map(|alias| TermSpec { real: found.to_owned(), alias, exact: true })
        .filter(|entry| adds_no_problem(specs, entry))
        .find(|entry| {
            let all = [specs, std::slice::from_ref(entry)].concat();
            conflicts(&all, found) == 0 && conflicts(&all, &ordinary) <= known
        })
}

fn is_spelling(term: &str, exact: bool, found: &str) -> bool {
    !exact && needles(term).contains(&found.to_lowercase())
}

/// The term of which `found` is a spelling.
#[must_use]
pub fn term_of<'a>(specs: &'a [TermSpec], found: &str) -> Option<&'a TermSpec> {
    let same = specs.iter().find(|spec| spec.real == found);
    same.or_else(|| specs.iter().find(|spec| is_spelling(&spec.real, spec.exact, found)))
}

/// The term whose alias has the spelling `found`.
#[must_use]
pub fn owner_of_alias<'a>(specs: &'a [TermSpec], found: &str) -> Option<&'a TermSpec> {
    let same = specs.iter().find(|spec| spec.alias == found);
    same.or_else(|| specs.iter().find(|spec| is_spelling(&spec.alias, spec.exact, found)))
}

/// Looks for the words of proposed aliases, in any letter case.
#[derive(Debug)]
pub struct WordSearch {
    table: Option<AhoCorasick>,
    words: Vec<String>,
}

impl WordSearch {
    /// Prepares a search for all words of `aliases`.
    #[must_use]
    pub fn new<'a>(aliases: impl IntoIterator<Item = &'a String>) -> Self {
        let words: BTreeSet<String> =
            aliases.into_iter().flat_map(|alias| lower_words(alias)).collect();
        let words: Vec<String> = words.into_iter().collect();
        // Without a table, every word counts as used.
        let table = AhoCorasick::builder().ascii_case_insensitive(true).build(&words).ok();
        Self { table, words }
    }

    /// The words that occur in `text`, also inside other words.
    #[must_use]
    pub fn used_in(&self, text: &[u8]) -> BTreeSet<String> {
        let Some(table) = &self.table else {
            return self.words.iter().cloned().collect();
        };
        table
            .find_overlapping_iter(text)
            .filter_map(|found| self.words.get(found.pattern().as_usize()).cloned())
            .collect()
    }

    /// Whether none of the words of `alias` is among the `used` ones.
    #[must_use]
    pub fn is_free(alias: &str, used: &BTreeSet<String>) -> bool {
        lower_words(alias).iter().all(|word| !used.contains(word))
    }
}

#[cfg(test)]
mod tests {
    use super::{WordSearch, alias_candidates, entry_for_spelling, owner_of_alias};
    use crate::lexicon::{Lexicon, TermSpec};

    fn spec(real: &str, alias: &str) -> TermSpec {
        TermSpec { real: real.into(), alias: alias.into(), exact: false }
    }

    #[test]
    fn proposed_aliases_look_like_the_term_and_are_accepted() {
        let terms = [spec("Acme Cloud", "Norv"), spec("Rocket", "Norv")];
        for real in
            ["Acme Cloud", "acme-billing", "ACME", "acmePay", "a1", "Größe", "Österreich", "ÄRZTE"]
        {
            let found = alias_candidates(&terms, real);
            assert!(found.len() > 5, "{real}: {found:?}");
            for alias in found {
                let others = terms.iter().filter(|term| term.real != real).cloned();
                let all: Vec<TermSpec> = others.take(1).chain([spec(real, &alias)]).collect();
                assert!(Lexicon::compile(&all).is_ok(), "{real} -> {alias}");
                assert_eq!(real.contains(' '), alias.contains(' '), "{alias}");
                assert_eq!(real.contains('-'), alias.contains('-'), "{alias}");
            }
        }
        let exact = [TermSpec { exact: true, ..spec("acm_", "nrt_") }];
        assert!(alias_candidates(&exact, "acm_").iter().all(|alias| alias.ends_with('_')));
    }

    #[test]
    fn a_proposed_entry_covers_the_spelling() {
        let terms = [spec("Acme Cloud", "Avro Plint"), spec("Rocketpay", "Ruv Extil")];
        for (found, alias) in [
            ("ACMEcloud", "AVROplint"),
            ("aCme-Cloud", "aVro-Plint"),
            ("acmeCLOUD", "avroPLINT"),
            ("RocketPay", "RuvextIl"),
        ] {
            let entry = entry_for_spelling(&terms, found).unwrap();
            assert_eq!((entry.alias.as_str(), entry.exact), (alias, true));
            let all = [terms.as_slice(), &[entry]].concat();
            assert_eq!(Lexicon::compile(&all).unwrap().audit(found), Vec::new());
        }
        assert_eq!(entry_for_spelling(&terms, "other"), None);
    }

    #[test]
    fn spellings_get_different_aliases_even_if_the_alias_is_short() {
        let mut terms = vec![spec("Rocketpay", "Norv")];
        let spellings = ["RocketPay", "ROCKETpay", "rocketPay", "RocketpaY"];
        for found in spellings {
            terms.push(entry_for_spelling(&terms, found).unwrap());
        }
        let text = format!("Rocketpay rocketpay ROCKETPAY {}", spellings.join(" "));
        assert_eq!(Lexicon::compile(&terms).unwrap().audit(&text), Vec::new());
    }

    #[test]
    fn an_alias_is_traced_to_its_term() {
        let terms = [spec("Acme Cloud", "Avro Plint"), spec("Rocketpay", "Ruvextil")];
        assert_eq!(owner_of_alias(&terms, "AVRO_PLINT"), terms.first());
        assert_eq!(owner_of_alias(&terms, "ruvextil"), terms.last());
        assert_eq!(owner_of_alias(&terms, "avro"), None);
    }

    #[test]
    fn words_in_use_are_found_inside_others() {
        let aliases = ["Avor Plid".to_owned(), "Azel".to_owned()];
        let used = WordSearch::new(&aliases).used_in(b"xPLIDx and more");
        assert!(!WordSearch::is_free("Avor Plid", &used));
        assert!(WordSearch::is_free("Azel", &used));
    }
}
