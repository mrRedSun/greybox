//! Where something occurs, in few lines.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::out::{bright, faint, harmless};

/// A place in the repository.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
    /// Path relative to the root.
    pub path: PathBuf,
    /// Line number, or `None` for the name of the file.
    pub line: Option<usize>,
}

/// How much of a long list is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extent {
    /// Every place.
    Everything,
    /// The first ones and the number of the others.
    Summary,
}

impl From<bool> for Extent {
    fn from(all: bool) -> Self {
        if all { Self::Everything } else { Self::Summary }
    }
}

const MOST_FILES: usize = 8;
const MOST_RANGES: usize = 6;

/// Joins neighbouring numbers: 1, 2, 3 and 7 are `1-3` and `7`.
fn ranges(lines: &BTreeSet<usize>) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &line in lines {
        match ranges.last_mut() {
            Some((_, last)) if *last + 1 == line => *last = line,
            Some(_) | None => ranges.push((line, line)),
        }
    }
    ranges
}

fn numbers(lines: &BTreeSet<usize>, extent: Extent) -> String {
    let ranges = ranges(lines);
    let shown = match extent {
        Extent::Everything => ranges.len(),
        Extent::Summary => MOST_RANGES,
    };
    let mut text: Vec<String> = ranges
        .iter()
        .take(shown)
        .map(
            |(first, last)| {
                if first == last { first.to_string() } else { format!("{first}-{last}") }
            },
        )
        .collect();
    let left: usize = ranges.iter().skip(shown).map(|(first, last)| last - first + 1).sum();
    if left > 0 {
        text.push(format!("and {left} more lines"));
    }
    text.join(", ")
}

/// One line for each file, with the numbers of its lines.
pub fn listed<'a>(places: impl IntoIterator<Item = &'a Spot>, extent: Extent) -> Vec<String> {
    let mut files: BTreeMap<&Path, (bool, BTreeSet<usize>)> = BTreeMap::new();
    for place in places {
        let (named, lines) = files.entry(&place.path).or_default();
        match place.line {
            Some(line) => {
                lines.insert(line);
            }
            None => *named = true,
        }
    }
    let shown = files.iter().map(|(path, (named, lines))| {
        let path = harmless(&path.display().to_string());
        match (named, lines.is_empty()) {
            (_, true) => format!("{path} {}", faint("(file name)")),
            (false, false) => format!("{path}:{}", bright(numbers(lines, extent))),
            (true, false) => {
                format!("{path}:{} {}", bright(numbers(lines, extent)), faint("(and file name)"))
            }
        }
    });
    shortened(shown, extent, "files")
}

/// Leaves out the end of a long list, and says so.
pub fn shortened(
    lines: impl ExactSizeIterator<Item = String>,
    extent: Extent,
    what: &str,
) -> Vec<String> {
    let count = lines.len();
    // One line more is no longer than the remark about it.
    let most = match extent {
        Extent::Summary if count > MOST_FILES + 1 => MOST_FILES,
        Extent::Summary | Extent::Everything => count,
    };
    let left = (count > most)
        .then(|| faint(format_args!("... and {} more {what}; --all lists them", count - most)));
    lines.take(most).chain(left).collect()
}

#[cfg(test)]
mod tests {
    use super::{Extent, Spot, listed};

    fn plain(places: &[Spot], extent: Extent) -> Vec<String> {
        let lines = listed(places, extent);
        lines.iter().map(|line| anstream::adapter::strip_str(line).to_string()).collect()
    }

    fn place(path: &str, line: impl Into<Option<usize>>) -> Spot {
        Spot { path: path.into(), line: line.into() }
    }

    #[test]
    fn lines_of_one_file_are_joined() {
        let mut places: Vec<Spot> = (1..=35).map(|line| place("b.md", line)).collect();
        places.extend([place("b.md", 40), place("a.txt", None), place("c", None), place("c", 2)]);
        assert_eq!(
            plain(&places, Extent::Summary),
            ["a.txt (file name)", "b.md:1-35, 40", "c:2 (and file name)"]
        );
    }

    #[test]
    fn long_lists_say_what_they_leave_out() {
        let scattered: Vec<Spot> = (0..20).map(|line| place("a", line * 2 + 1)).collect();
        assert_eq!(plain(&scattered, Extent::Summary), ["a:1, 3, 5, 7, 9, 11, and 14 more lines"]);
        assert!(plain(&scattered, Extent::Everything).concat().ends_with(", 37, 39"));

        let many: Vec<Spot> = (10..30).map(|number| place(&format!("f{number}"), 1)).collect();
        let short = plain(&many, Extent::Summary);
        assert_eq!(
            (short.len(), short.last().unwrap().as_str()),
            (9, "... and 12 more files; --all lists them")
        );
        assert_eq!(plain(&many, Extent::Everything).len(), 20);
    }
}
