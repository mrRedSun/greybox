//! Spellings of one term: letter case and word separators.

const SEPARATORS: [&str; 5] = ["", " ", "-", "_", "."];

/// Splits a term into words at separators and at lower-to-upper case changes.
fn words(term: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for character in term.chars() {
        let separator = matches!(character, ' ' | '-' | '_' | '.');
        if separator || (previous_lower && character.is_uppercase()) {
            words.push(std::mem::take(&mut current));
        }
        if !separator {
            current.push(character);
        }
        previous_lower = character.is_lowercase();
    }
    words.push(current);
    words.retain(|word| !word.is_empty());
    words
}

fn capitalized(word: &str) -> String {
    let mut characters = word.chars();
    characters.next().map_or_else(String::new, |first| {
        first
            .to_uppercase()
            .chain(characters.flat_map(char::to_lowercase))
            .collect()
    })
}

fn lowered(words: &[String]) -> Vec<String> {
    words.iter().map(|word| word.to_lowercase()).collect()
}

fn first_then_rest(
    words: &[String],
    first: fn(&str) -> String,
    rest: fn(&str) -> String,
) -> Vec<String> {
    words
        .iter()
        .enumerate()
        .map(|(position, word)| {
            if position == 0 {
                first(word)
            } else {
                rest(word)
            }
        })
        .collect()
}

/// Every derived spelling, in an order that is the same for every term, so
/// that spelling `n` of a real term corresponds to spelling `n` of its alias.
fn spellings(term: &str) -> Vec<String> {
    let words = words(term);
    let lower = lowered(&words);
    let upper: Vec<String> = words.iter().map(|word| word.to_uppercase()).collect();
    let title: Vec<String> = words.iter().map(|word| capitalized(word)).collect();
    let camel = first_then_rest(&words, str::to_lowercase, capitalized);
    let sentence = first_then_rest(&words, capitalized, str::to_lowercase);

    let mut all = vec![term.to_owned()];
    for separator in SEPARATORS {
        for style in [&title, &lower, &upper, &sentence, &camel] {
            all.push(style.join(separator));
        }
    }
    all
}

/// Pairs each spelling of `real` with the matching spelling of `alias`.
pub(crate) fn paired(real: &str, alias: &str) -> Vec<(String, String)> {
    spellings(real).into_iter().zip(spellings(alias)).collect()
}

/// Lower-case spellings with every separator, for searches that ignore case.
pub(crate) fn needles(term: &str) -> Vec<String> {
    let lower = lowered(&words(term));
    let mut needles: Vec<String> = SEPARATORS
        .iter()
        .map(|separator| lower.join(separator))
        .collect();
    needles.push(term.to_lowercase());
    needles.sort_unstable();
    needles.dedup();
    needles
}

#[cfg(test)]
mod tests {
    use super::{needles, paired};

    fn alias_of(real: &str, alias: &str, spelling: &str) -> Option<String> {
        paired(real, alias)
            .into_iter()
            .find_map(|(from, to)| (from == spelling).then_some(to))
    }

    #[test]
    fn one_word_keeps_its_letter_case() {
        for (spelling, expected) in [("Dyson", "Myson"), ("dyson", "myson"), ("DYSON", "MYSON")] {
            assert_eq!(
                alias_of("Dyson", "Myson", spelling).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn several_words_keep_case_and_separator() {
        for (spelling, expected) in [
            ("acme-cloud", "north-peak"),
            ("ACME_CLOUD", "NORTH_PEAK"),
            ("acmeCloud", "northPeak"),
            ("AcmeCloud", "NorthPeak"),
            ("acme.cloud", "north.peak"),
            ("Acme cloud", "North peak"),
        ] {
            assert_eq!(
                alias_of("Acme Cloud", "North Peak", spelling).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn needles_cover_each_separator_once() {
        assert_eq!(needles("Dyson"), ["dyson"]);
        assert_eq!(
            needles("acmeCloud"),
            [
                "acme cloud",
                "acme-cloud",
                "acme.cloud",
                "acme_cloud",
                "acmecloud"
            ]
        );
    }
}
