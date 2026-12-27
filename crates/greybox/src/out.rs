//! Output that survives a reader who has gone, as in `greybox check | head`.

use std::fmt::Display;
use std::io::Write;

/// Prints a line on standard output. Nobody is left to tell when it fails.
pub fn say(line: impl Display) {
    writeln!(std::io::stdout(), "{line}").unwrap_or_default();
}

/// Prints a message about the run itself on standard error.
pub fn tell(line: impl Display) {
    writeln!(std::io::stderr(), "greybox: {line}").unwrap_or_default();
}
