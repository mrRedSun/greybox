//! What people and agents read. Colours show on a terminal only, and a reader
//! who has gone does no harm, as in `greybox check | head`.

use std::fmt::{Display, Write as _};
use std::io::Write as _;

use anstyle::{AnsiColor, Style};
use clap::builder::Styles;

const BOLD: Style = Style::new().bold();
const DIM: Style = Style::new().dimmed();
const RED: Style = AnsiColor::Red.on_default().bold();
const YELLOW: Style = AnsiColor::Yellow.on_default().bold();
const GREEN: Style = AnsiColor::Green.on_default().bold();
const CYAN: Style = AnsiColor::Cyan.on_default();

/// The colours of `--help`.
pub const HELP: Styles = Styles::styled()
    .header(BOLD.underline())
    .usage(BOLD.underline())
    .literal(AnsiColor::Cyan.on_default().bold())
    .placeholder(CYAN)
    .error(RED)
    .valid(GREEN)
    .invalid(YELLOW);

/// How serious a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// In order, or done.
    Good,
    /// Worth a look.
    Look,
    /// Has to be settled.
    Bad,
    /// Only information.
    Plain,
}

impl Tone {
    const fn style(self) -> Style {
        match self {
            Self::Good => GREEN,
            Self::Look => YELLOW,
            Self::Bad => RED,
            Self::Plain => BOLD,
        }
    }

    /// Text in the colour of this tone.
    pub fn colored(self, text: impl Display) -> String {
        styled(self.style(), text)
    }

    /// A title with the sign of this tone before it.
    pub fn marked(self, title: &str) -> String {
        let mark = match self {
            Self::Good => "✓ ",
            Self::Look => "! ",
            Self::Bad => "✗ ",
            Self::Plain => "",
        };
        self.colored(format_args!("{mark}{title}"))
    }
}

fn styled(style: Style, text: impl Display) -> String {
    format!("{style}{}{style:#}", harmless(&text.to_string()))
}

/// Text from files and file names, without what a terminal would obey.
pub fn harmless(text: &str) -> String {
    text.chars().map(|letter| if letter.is_control() { '\u{fffd}' } else { letter }).collect()
}

/// A name, path or number that stands out in a sentence.
pub fn bright(text: impl Display) -> String {
    styled(CYAN, text)
}

/// Something that matters less.
pub fn faint(text: impl Display) -> String {
    styled(DIM, text)
}

/// One matter: a title, the places it is about, and what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    tone: Tone,
    title: String,
    lines: Vec<String>,
    advice: Vec<String>,
}

impl Block {
    /// Starts a block with its title.
    pub fn new(tone: Tone, title: impl Display) -> Self {
        Self { tone, title: title.to_string(), lines: Vec::new(), advice: Vec::new() }
    }

    /// Adds what the title is about.
    pub fn lines(mut self, lines: impl IntoIterator<Item = String>) -> Self {
        self.lines.extend(lines);
        self
    }

    /// Adds something to do. Further lines of the text are kept as they are.
    pub fn advice(mut self, advice: impl Into<String>) -> Self {
        self.advice.push(advice.into());
        self
    }

    /// Whether there is anything to say below the title.
    pub fn has_lines(&self) -> bool {
        !self.lines.is_empty()
    }

    /// Whether the block says that something is in order.
    pub fn is_good(&self) -> bool {
        self.tone == Tone::Good
    }

    fn text(&self) -> String {
        let mut text = self.tone.marked(&self.title);
        for line in &self.lines {
            write!(text, "\n    {line}").unwrap_or_default();
        }
        for advice in &self.advice {
            let arrow = styled(CYAN, "→");
            write!(text, "\n    {arrow} {}", advice.replace('\n', "\n      ")).unwrap_or_default();
        }
        text
    }
}

/// Prints blocks with a blank line before each.
pub fn show(blocks: &[Block]) {
    for block in blocks {
        say(format_args!("\n{}", block.text()));
    }
}

/// Prints a line on standard output. Nobody is left to tell when it fails.
pub fn say(line: impl Display) {
    writeln!(anstream::stdout(), "{line}").unwrap_or_default();
}

/// Prints a message about the run itself on standard error, where it may
/// stand between the lines of another program.
pub fn tell(tone: Tone, line: impl Display) {
    let name = styled(DIM, "greybox:");
    let mark = tone.marked("");
    writeln!(anstream::stderr(), "{name} {mark}{line}").unwrap_or_default();
}

/// Marks the headings and examples of a chapter of the manual.
pub fn chapter(text: &str) -> String {
    let line = |line: &str| {
        if line.starts_with('#') {
            format!("{GREEN}{line}{GREEN:#}")
        } else if line.starts_with("    ") {
            format!("{CYAN}{line}{CYAN:#}")
        } else {
            line.to_owned()
        }
    };
    text.lines().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::{Block, Tone, chapter, faint};

    fn plain(text: &str) -> String {
        anstream::adapter::strip_str(text).to_string()
    }

    #[test]
    fn a_block_without_colours_keeps_its_order() {
        let block = Block::new(Tone::Bad, "Title")
            .lines(["a:1".to_owned(), faint("b")])
            .advice("Do this:\nx = 1")
            .advice("Or that.");
        assert_eq!(
            plain(&block.text()),
            "✗ Title\n    a:1\n    b\n    → Do this:\n      x = 1\n    → Or that."
        );
    }

    #[test]
    fn a_file_name_cannot_steer_the_terminal() {
        let text = Block::new(Tone::Look, "\u{1b}[2Jx").lines([faint("\u{1b}]0;t\u{7}")]).text();
        assert!(!text.contains("\u{1b}[2J") && !text.contains("\u{1b}]"), "{text:?}");
    }

    #[test]
    fn a_chapter_keeps_its_text() {
        let text = "# Title\n\ntext\n    code\n";
        assert_eq!(plain(&chapter(text)), text.trim_end());
    }
}
