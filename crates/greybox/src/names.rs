//! Translation of paths and of texts that mention the repository's location.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use greybox_core::Lexicon;

/// The new path of something inside a renamed directory, or of the renamed
/// path itself.
pub fn moved(path: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    // Joining an empty rest would add a slash.
    path.strip_prefix(old).ok().map(|rest| new.iter().chain(rest).collect())
}

/// Translates one file name to its real form. `None` when the name has no
/// real form that would be shown as this name again.
fn real_name(lexicon: &Lexicon, shown: &OsStr) -> Option<String> {
    let shown = shown.to_str()?;
    let real = lexicon.restore(shown);
    (lexicon.disguise(&real) == shown && lexicon.find_real(shown.as_bytes()).is_none())
        .then_some(real)
}

/// Translates a relative path of the view to the real one.
pub fn real_path(lexicon: &Lexicon, shown: &Path) -> Option<PathBuf> {
    shown.iter().map(|name| real_name(lexicon, name)).collect()
}

/// The name a real file is shown under, or `None` when it has to stay hidden.
pub fn shown_name(lexicon: &Lexicon, real: &OsStr) -> Option<String> {
    let real = real.to_str()?;
    let shown = lexicon.disguise(real);
    (lexicon.restore(&shown) == real && lexicon.find_real(shown.as_bytes()).is_none())
        .then_some(shown)
}

/// The real location of a repository and the one its sandbox uses.
#[derive(Debug, Clone)]
pub struct Location {
    /// The real checkout.
    pub real: PathBuf,
    /// The path inside the sandbox.
    pub shown: PathBuf,
}

fn replace_path(text: &str, from: &Path, to: &Path) -> String {
    match (from.to_str(), to.to_str()) {
        (Some(from), Some(to)) => text.replace(from, to),
        (None, _) | (_, None) => text.to_owned(),
    }
}

impl Location {
    /// Translates text for the sandbox, including the repository's path.
    pub fn disguise(&self, lexicon: &Lexicon, text: &str) -> String {
        lexicon.disguise(&replace_path(text, &self.real, &self.shown))
    }

    /// Translates text from the sandbox, including the repository's path.
    pub fn restore(&self, lexicon: &Lexicon, text: &str) -> String {
        lexicon.restore(&replace_path(text, &self.shown, &self.real))
    }

    /// Translates a link target for the sandbox.
    pub fn shown_target(&self, lexicon: &Lexicon, target: &Path) -> Option<PathBuf> {
        let shown = match target.strip_prefix(&self.real) {
            Ok(inside) => self.shown.join(lexicon.disguise(inside.to_str()?)),
            Err(_) => PathBuf::from(lexicon.disguise(target.to_str()?)),
        };
        lexicon.find_real(shown.as_os_str().as_encoded_bytes()).is_none().then_some(shown)
    }

    /// Translates a link target from the sandbox.
    pub fn real_target(&self, lexicon: &Lexicon, target: &Path) -> Option<PathBuf> {
        Some(match target.strip_prefix(&self.shown) {
            Ok(inside) => self.real.join(lexicon.restore(inside.to_str()?)),
            Err(_) => PathBuf::from(lexicon.restore(target.to_str()?)),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use greybox_core::{Lexicon, TermSpec};

    use super::{Location, real_path};

    fn lexicon() -> Lexicon {
        Lexicon::compile(&[TermSpec { real: "Dyson".into(), alias: "Myson".into(), exact: false }])
            .unwrap()
    }

    #[test]
    fn a_name_with_a_real_term_has_no_real_form() {
        assert_eq!(real_path(&lexicon(), Path::new("a/myson.c")).unwrap(), Path::new("a/dyson.c"));
        assert_eq!(real_path(&lexicon(), Path::new("a/dyson.c")), None);
    }

    #[test]
    fn the_location_is_translated_both_ways() {
        let location = Location { real: "/home/me/dyson".into(), shown: "/work/myson".into() };
        let real = "fix /home/me/dyson/src/Dyson.c";
        let shown = "fix /work/myson/src/Myson.c";
        assert_eq!(location.disguise(&lexicon(), real), shown);
        assert_eq!(location.restore(&lexicon(), shown), real);
        let target = location.shown_target(&lexicon(), Path::new("/home/me/dyson/dyson.txt"));
        assert_eq!(target.unwrap(), Path::new("/work/myson/myson.txt"));
    }
}
