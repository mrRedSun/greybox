//! `greybox run`: an agent in the view, from its task to its report.

use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use greybox_core::Lexicon;
use rustix::process::{Pid, Signal};

use crate::names::Location;
use crate::out::{Tone, bright, tell};
use crate::session::Prepared;
use crate::walls;

/// Translates a stream line by line; terms never contain a line break.
fn translate(
    from: impl Read,
    mut to: impl Write,
    translation: impl Fn(&str) -> String,
) -> std::io::Result<()> {
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    while from.read_until(b'\n', &mut line)? > 0 {
        match std::str::from_utf8(&line) {
            Ok(text) => to.write_all(translation(text).as_bytes())?,
            Err(_) => to.write_all(&line)?,
        }
        to.flush()?;
        line.clear();
    }
    Ok(())
}

fn translated_arguments(
    arguments: &[String],
    location: &Location,
    lexicon: &Lexicon,
) -> Result<Vec<String>> {
    arguments
        .iter()
        .map(|argument| {
            let shown = location.disguise(lexicon, argument);
            match lexicon.find_real(shown.as_bytes()).and_then(|found| shown.get(found)) {
                Some(found) => bail!(
                    "the task contains {found:?}, a spelling that no term covers; \
                     rewrite it or add it to the configuration"
                ),
                None => Ok(shown),
            }
        })
        .collect()
}

/// Waits for the agent and passes on requests to stop.
fn wait(child: &mut Child, with_terminal: bool) -> Result<ExitStatus> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let mut signals = signal_hook::iterator::Signals::new([SIGINT, SIGTERM, SIGHUP])?;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        for signal in signals.pending() {
            // A terminal sends Ctrl-C to the agent as well.
            if (signal != SIGINT || !with_terminal)
                && let Some(process) = i32::try_from(child.id()).ok().and_then(Pid::from_raw)
            {
                rustix::process::kill_process(process, Signal::TERM)?;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn exit_code(status: ExitStatus) -> u8 {
    let code = status.code().or_else(|| status.signal().map(|signal| 128 + signal));
    code.and_then(|code| u8::try_from(code).ok()).unwrap_or(1)
}

/// Where each stream goes: to the terminal as it is, or through translation.
struct Streams {
    input: bool,
    output: bool,
    errors: bool,
}

impl Streams {
    fn find() -> Self {
        Self {
            input: !std::io::stdin().is_terminal(),
            output: !std::io::stdout().is_terminal(),
            errors: !std::io::stderr().is_terminal(),
        }
    }
}

fn stream(translated: bool) -> Stdio {
    if translated { Stdio::piped() } else { Stdio::inherit() }
}

fn converse(
    child: &mut Child,
    location: &Location,
    lexicon: &Arc<Lexicon>,
    with_terminal: bool,
) -> Result<ExitStatus> {
    if let Some(input) = child.stdin.take() {
        let (location, lexicon) = (location.clone(), Arc::clone(lexicon));
        // Not joined: the caller may keep its end open after the agent is done.
        std::thread::spawn(move || {
            translate(std::io::stdin(), input, |text| location.disguise(&lexicon, text))
        });
    }
    let restore = |text: &str| location.restore(lexicon, text);
    let (output, errors) = (child.stdout.take(), child.stderr.take());
    std::thread::scope(|scope| {
        if let Some(output) = output {
            scope.spawn(move || translate(output, std::io::stdout(), restore));
        }
        if let Some(errors) = errors {
            scope.spawn(move || translate(errors, std::io::stderr(), restore));
        }
        wait(child, with_terminal)
    })
}

/// Runs `command` in the view of the sandbox `name` and returns its exit code.
///
/// # Errors
/// When the sandbox cannot be prepared, or the program does not start.
pub fn run(start: &Path, name: &str, command: &[String]) -> Result<u8> {
    let Some((program, arguments)) = command.split_first() else {
        bail!("no command given");
    };
    let program = walls::find_program(program)?;
    let prepared = Prepared::new(start, name)?;
    let shown = prepared.shown_root();
    let location = Location { real: prepared.project.tree.root().to_owned(), shown: shown.clone() };
    let lexicon = Arc::new(prepared.project.lexicon.clone());
    let arguments = translated_arguments(arguments, &location, &lexicon)?;
    let direct = if prepared.project.config.run.direct_ignored {
        prepared.ignored_directories()?
    } else {
        Vec::new()
    };
    let mut walls = walls::build(
        &prepared.project,
        &prepared.state,
        &location,
        &direct,
        (&program, &arguments),
    )?;
    if lexicon.find_real(shown.as_os_str().as_bytes()).is_some() {
        tell(
            Tone::Look,
            format_args!(
                "the view is at {}, and the agent sees the real term in this path; \
                 set GREYBOX_STATE_DIR to a neutral directory",
                shown.display()
            ),
        );
    }
    let mounted = prepared.mount(&shown, shown.clone())?;

    let streams = Streams::find();
    let mut child = walls
        .command
        .stdin(stream(streams.input))
        .stdout(stream(streams.output))
        .stderr(stream(streams.errors))
        .spawn()
        .context("cannot start bubblewrap")?;
    let status = converse(&mut child, &location, &lexicon, !streams.input);
    drop(walls);
    mounted.end()?;
    let code = exit_code(status?);
    let tone = if code == 0 { Tone::Good } else { Tone::Bad };
    let review = bright("greybox verify");
    tell(tone, format_args!("the program ended with {code}; review its work with {review}"));
    Ok(code)
}
