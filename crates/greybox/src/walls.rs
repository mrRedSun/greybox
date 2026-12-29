//! How a program starts in the view: with the user's own system and home
//! directory, and with two changes to what is mounted. The real checkout is
//! covered, and ignored directories bypass the view.

use std::ffi::{OsStr, OsString};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::names::Location;
use crate::project::Project;
use crate::state::State;

const NAMESPACE_HELP: &str = "bubblewrap may not create namespaces on this system.
On Ubuntu 24.04 and later, allow it once with an AppArmor profile:

  printf '%s\\n' 'abi <abi/4.0>,' 'include <tunables/global>' \\
    'profile bwrap /usr/bin/bwrap flags=(unconfined) { userns, }' |
    sudo tee /etc/apparmor.d/bwrap && sudo apparmor_parser -r /etc/apparmor.d/bwrap

Elsewhere, see `greybox guide troubleshooting`.";

/// Everything as it is outside, except that the program sees only its own
/// processes. They all end with it, so that none keeps the view busy.
const SAME_SYSTEM: [&str; 6] = ["--dev-bind", "/", "/", "--unshare-pid", "--proc", "/proc"];

/// A program ready to start in the view.
#[derive(Debug)]
pub struct Walls {
    /// The bubblewrap command.
    pub command: Command,
    /// Has to stay open until bubblewrap has read it.
    _arguments: std::fs::File,
}

/// Fails with advice when bubblewrap cannot work here.
fn try_bubblewrap() -> Result<()> {
    let output = Command::new("bwrap").args(SAME_SYSTEM).arg("true").stdin(Stdio::null()).output();
    match output {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => {
            let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if message.contains("uid map") || message.contains("namespace") {
                bail!("{message}\n{NAMESPACE_HELP}");
            }
            bail!("bubblewrap does not work here: {message}")
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            bail!("bubblewrap is not installed; install the package `bubblewrap`")
        }
        Err(error) => Err(error).context("cannot start bwrap"),
    }
}

/// Finds a program the way a shell does.
pub fn find_program(name: &str) -> Result<PathBuf> {
    let known = std::env::var_os("PATH").unwrap_or_default();
    let found = if name.contains('/') {
        std::path::absolute(name).ok().filter(|path| path.is_file())
    } else {
        std::env::split_paths(&known).map(|path| path.join(name)).find(|path| path.is_file())
    };
    found.with_context(|| format!("the program {name:?} is not installed"))
}

/// Bubblewrap shows its own command line in the list of processes, and the
/// path of the checkout is on it. So the arguments travel through a file.
fn pass_arguments(arguments: &[OsString], state: &State) -> Result<std::fs::File> {
    let path = state.directory().join("arguments");
    let mut file =
        std::fs::File::options().read(true).write(true).create(true).truncate(true).open(&path)?;
    for argument in arguments {
        file.write_all(argument.as_bytes())?;
        file.write_all(&[0])?;
    }
    file.seek(SeekFrom::Start(0))?;
    std::fs::remove_file(path)?;
    rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::empty())?;
    Ok(file)
}

/// The user's variables that lead into the checkout, leading into the view.
/// Names elsewhere are left alone, since they belong to real paths.
fn redirected(project: &Project, location: &Location) -> Vec<(OsString, String)> {
    let Some(root) = location.real.to_str() else {
        return Vec::new();
    };
    std::env::vars_os()
        .filter_map(|(name, value)| {
            let value = value.to_str().filter(|value| value.contains(root))?;
            let parts = value.split(':').map(|part| {
                if part.contains(root) {
                    location.disguise(&project.lexicon, part)
                } else {
                    part.to_owned()
                }
            });
            Some((name, parts.collect::<Vec<_>>().join(":")))
        })
        .collect()
}

/// Prepares `program` to start in the view, which is mounted at
/// `location.shown`. `direct` lists directories that bypass it.
///
/// # Errors
/// When bubblewrap cannot be used or its arguments cannot be passed.
pub fn build(
    project: &Project,
    state: &State,
    location: &Location,
    direct: &[PathBuf],
    program: (&Path, &[String]),
) -> Result<Walls> {
    let (program, program_arguments) = program;
    try_bubblewrap()?;
    let mut arguments: Vec<OsString> = SAME_SYSTEM.map(OsString::from).to_vec();
    let mut add = |parts: &[&OsStr]| arguments.extend(parts.iter().map(|part| (*part).to_owned()));
    add(&["--die-with-parent".as_ref()]);
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        add(&["--new-session".as_ref()]);
    }
    add(&["--tmpfs".as_ref(), location.real.as_ref()]);
    for directory in direct {
        let (stored, shown) = (state.private().join(directory), location.shown.join(directory));
        add(&["--bind".as_ref(), stored.as_ref(), shown.as_ref()]);
    }
    add(&["--chdir".as_ref(), location.shown.as_ref()]);

    let program = if program.starts_with(&location.real) {
        location
            .shown_target(&project.lexicon, program)
            .with_context(|| format!("{} is hidden in the view", program.display()))?
    } else {
        program.to_owned()
    };
    let file = pass_arguments(&arguments, state)?;
    let descriptor = std::os::fd::AsRawFd::as_raw_fd(&file).to_string();
    let mut command = Command::new("bwrap");
    command.args(["--args", &descriptor, "--"]).arg(program).args(program_arguments);
    command.envs(redirected(project, location));
    for (name, value) in &project.config.run.set {
        command.env(name, project.lexicon.disguise(value));
    }
    Ok(Walls { command, _arguments: file })
}
