//! The isolated environment, as arguments for bubblewrap.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use greybox_core::Lexicon;

use crate::desktop::Desktop;
use crate::out::tell;
use crate::project::Project;
use crate::state::State;

/// The home directory inside.
pub const HOME: &str = "/home/dev";
const USER: &str = "dev";
const HOST_NAME: &str = "workstation";

/// Toolchains that are shared read-only when they exist in the home directory.
const TOOLCHAINS: [&str; 7] = [
    ".cargo/bin",
    ".rustup",
    ".nvm",
    ".bun/bin",
    ".deno/bin",
    ".volta",
    ".local/share/mise",
];

/// Variables that are passed on as they are.
const VARIABLES: [&str; 6] = ["TERM", "COLORTERM", "LANG", "LC_ALL", "TZ", "NO_COLOR"];

const NAMESPACE_HELP: &str = "bubblewrap may not create namespaces on this system.
On Ubuntu 24.04 and later, allow it once with an AppArmor profile:

  printf '%s\\n' 'abi <abi/4.0>,' 'include <tunables/global>' \\
    'profile bwrap /usr/bin/bwrap flags=(unconfined) { userns, }' |
    sudo tee /etc/apparmor.d/bwrap && sudo apparmor_parser -r /etc/apparmor.d/bwrap

Elsewhere, see `greybox guide troubleshooting`.";

/// A program ready to start inside the sandbox.
#[derive(Debug)]
pub struct Walls {
    /// The bubblewrap command.
    pub command: Command,
    /// Keeps the desktop connection alive while the program runs.
    _desktop: Desktop,
    /// Has to stay open until bubblewrap has read it.
    _arguments: std::fs::File,
}

#[derive(Debug)]
struct Arguments<'a> {
    list: Vec<OsString>,
    lexicon: &'a Lexicon,
}

impl Arguments<'_> {
    fn add<const N: usize>(&mut self, parts: [&OsStr; N]) {
        self.list.extend(parts.map(OsStr::to_owned));
    }

    fn read_only(&mut self, outside: &Path, inside: &Path) {
        self.add(["--ro-bind".as_ref(), outside.as_ref(), inside.as_ref()]);
    }

    fn writable(&mut self, outside: &Path, inside: &Path) {
        self.add(["--bind".as_ref(), outside.as_ref(), inside.as_ref()]);
    }

    fn empty(&mut self, inside: &Path) {
        self.add(["--tmpfs".as_ref(), inside.as_ref()]);
    }

    /// Hides what was found in `outside`, which is shared as `inside`.
    fn conceal(&mut self, outside: &Path, inside: &Path, found: &[Telling]) -> Result<()> {
        let place = |path: &Path| path.strip_prefix(outside).map(|rest| inside.join(rest));
        let parents: BTreeSet<&Path> = found
            .iter()
            .filter_map(|telling| match telling {
                Telling::Name(path) => path.parent(),
                Telling::Content(_) => None,
            })
            .collect();
        // A name can only be hidden by building its directory anew. Sorted, a
        // directory comes before those inside it.
        for parent in parents {
            self.empty(&place(parent)?);
            for entry in std::fs::read_dir(parent)?.flatten() {
                let path = entry.path();
                if tells_name(self.lexicon, &path) {
                    continue;
                }
                if path.is_symlink() {
                    let target = std::fs::read_link(&path)?;
                    self.add([
                        "--symlink".as_ref(),
                        target.as_ref(),
                        place(&path)?.as_ref(),
                    ]);
                } else {
                    self.read_only(&path, &place(&path)?);
                }
            }
        }
        for telling in found {
            if let Telling::Content(path) = telling {
                self.read_only(Path::new("/dev/null"), &place(path)?);
            }
        }
        Ok(())
    }
}

/// Something outside the repository that would give a term away.
#[derive(Debug)]
enum Telling {
    /// By its own name, or as a link by the name of its target.
    Name(PathBuf),
    Content(PathBuf),
}

/// Whether a name has a real term, or is that of this program, whose public
/// description says what it does.
fn tells_name(lexicon: &Lexicon, path: &Path) -> bool {
    let tells = |name: &OsStr| {
        lexicon.find_real(name.as_bytes()).is_some()
            || name.to_str().is_some_and(|name| name.contains("greybox"))
    };
    path.file_name().is_some_and(tells)
        || std::fs::read_link(path).is_ok_and(|target| tells(target.as_os_str()))
}

/// Fails with advice when bubblewrap cannot work here.
fn try_bubblewrap(lexicon: &Lexicon) -> Result<()> {
    let mut arguments = Arguments {
        list: Vec::new(),
        lexicon,
    };
    arguments.add(["--unshare-user", "--unshare-pid"].map(OsStr::new));
    programs(&mut arguments)?;
    let output = Command::new("bwrap")
        .args(&arguments.list)
        .arg("/usr/bin/true")
        .stdin(Stdio::null())
        .output();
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

/// Finds paths below `directory` whose name, or content if `contents` is set,
/// would give a term away. Nothing below a found directory is reported again.
fn telling(directory: &Path, depth: usize, contents: bool, lexicon: &Lexicon) -> Vec<Telling> {
    const LARGEST: u64 = 1 << 20;
    // What cannot be read here cannot be read in the sandbox either.
    let Ok(listing) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    listing
        .flatten()
        .flat_map(|entry| {
            let path = entry.path();
            if tells_name(lexicon, &path) {
                return vec![Telling::Name(path)];
            }
            let Ok(kind) = entry.file_type() else {
                return Vec::new();
            };
            if kind.is_dir() && depth > 0 {
                return telling(&path, depth - 1, contents, lexicon);
            }
            let holds = contents
                && kind.is_file()
                && entry.metadata().is_ok_and(|found| found.len() <= LARGEST)
                && std::fs::read(&path).is_ok_and(|bytes| lexicon.find_real(&bytes).is_some());
            if holds {
                vec![Telling::Content(path)]
            } else {
                Vec::new()
            }
        })
        .collect()
}

/// Shares the system's programs and libraries.
fn programs(arguments: &mut Arguments<'_>) -> Result<()> {
    arguments.read_only(Path::new("/usr"), Path::new("/usr"));
    for path in ["/bin", "/sbin", "/lib", "/lib32", "/lib64"].map(Path::new) {
        if path.is_symlink() {
            let target = std::fs::read_link(path)?;
            arguments.add(["--symlink".as_ref(), target.as_ref(), path.as_ref()]);
        } else if path.is_dir() {
            arguments.read_only(path, path);
        }
    }
    arguments.add(["--proc", "/proc"].map(OsStr::new));
    Ok(())
}

fn system(arguments: &mut Arguments<'_>, lexicon: &Lexicon) -> Result<()> {
    /// Where installed software shows its name, and how deep to look.
    const SOFTWARE: [(&str, usize); 7] = [
        ("/usr/bin", 0),
        ("/usr/lib", 0),
        ("/usr/libexec", 0),
        ("/usr/share", 1),
        ("/usr/local", 4),
        ("/opt", 2),
        ("/snap", 0),
    ];
    programs(arguments)?;
    for path in ["/etc", "/opt", "/sys", "/snap"].map(Path::new) {
        if path.is_dir() {
            arguments.read_only(path, path);
        }
    }
    arguments.add(["--dev-bind", "/dev", "/dev"].map(OsStr::new));
    for path in ["/tmp", "/run", "/var/tmp"] {
        arguments.empty(Path::new(path));
    }
    let packages = Path::new("/var/lib/dpkg");
    if packages.is_dir() && telling(packages, 1, false, lexicon).is_empty() {
        arguments.read_only(packages, packages);
    }
    let fonts = Path::new("/var/cache/fontconfig");
    if fonts.is_dir() {
        arguments.read_only(fonts, fonts);
    }
    let settings = Path::new("/etc");
    arguments.conceal(settings, settings, &telling(settings, 12, true, lexicon))?;
    for (directory, depth) in SOFTWARE {
        let directory = Path::new(directory);
        // A link such as /usr/lib64 is covered through its target.
        if !directory.is_symlink() {
            arguments.conceal(
                directory,
                directory,
                &telling(directory, depth, false, lexicon),
            )?;
        }
    }
    // Often a link into /run, which is empty inside.
    if let Ok(resolver) = Path::new("/etc/resolv.conf").canonicalize()
        && !resolver.starts_with("/etc")
    {
        arguments.read_only(&resolver, &resolver);
    }
    Ok(())
}

/// Accounts and host names that say nothing about the user.
fn identity(
    arguments: &mut Arguments<'_>,
    scratch: &Path,
    lexicon: &Lexicon,
    ids: (u32, u32),
) -> Result<()> {
    const FIRST_PERSON: u32 = 1000;
    const NOBODY: u32 = 65534;
    let (user, group) = ids;
    let accounts = |file: &str, own: String| -> Result<String> {
        let text = std::fs::read_to_string(file).with_context(|| format!("cannot read {file}"))?;
        let services = text.lines().filter(|line| {
            let id = line.split(':').nth(2).and_then(|id| id.parse::<u32>().ok());
            id.is_some_and(|id| (id < FIRST_PERSON || id == NOBODY) && id != user && id != group)
        });
        // The members of a group are people.
        let services = services.map(|line| match file {
            "/etc/group" => {
                line.rsplit_once(':')
                    .map_or(line, |(kept, _)| kept)
                    .to_owned()
                    + ":"
            }
            _ => line.to_owned(),
        });
        Ok(services.chain([own]).map(|line| line + "\n").collect())
    };
    let own_name = rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .into_owned();
    let hosts: String = std::fs::read_to_string("/etc/hosts")
        .unwrap_or_default()
        .lines()
        .filter(|line| {
            lexicon.find_real(line.as_bytes()).is_none()
                && !line.split_whitespace().skip(1).any(|name| {
                    name == own_name || name.split('.').next() == Some(own_name.as_str())
                })
        })
        .map(|line| format!("{line}\n"))
        .chain([format!("127.0.1.1 {HOST_NAME}\n")])
        .collect();
    let files = [
        (
            "passwd",
            accounts(
                "/etc/passwd",
                format!("{USER}:x:{user}:{group}::{HOME}:/bin/bash"),
            )?,
        ),
        (
            "group",
            accounts("/etc/group", format!("{USER}:x:{group}:"))?,
        ),
        ("hosts", hosts),
        ("hostname", format!("{HOST_NAME}\n")),
        ("gitconfig", String::new()),
    ];
    for (name, text) in files {
        let inside = Path::new("/etc").join(name);
        if inside.exists() {
            let copy = scratch.join(name);
            std::fs::write(&copy, text)?;
            arguments.read_only(&copy, &inside);
        }
    }
    Ok(())
}

/// Shares toolchains and the agent's own program. Returns the search path.
fn tools(
    arguments: &mut Arguments<'_>,
    project: &Project,
    home: &Path,
    program: &Path,
) -> Result<Vec<PathBuf>> {
    let configured = project
        .config
        .run
        .tools
        .iter()
        .filter_map(|path| path.strip_prefix("~/"));
    let mut shared: Vec<&Path> = Vec::new();
    for tool in configured
        .chain(TOOLCHAINS)
        .map(|path| Path::new(path.trim_end_matches('/')))
    {
        let outside = home.join(tool);
        if outside.exists() && !shared.iter().any(|known| tool.starts_with(known)) {
            arguments.read_only(&outside, &Path::new(HOME).join(tool));
            let found = telling(&outside, 6, false, &project.lexicon);
            arguments.conceal(&outside, &Path::new(HOME).join(tool), &found)?;
            shared.push(tool);
        }
    }
    if let Ok(inside) = program.strip_prefix(home)
        && !shared.iter().any(|tool| inside.starts_with(tool))
        && let Ok(file) = program.canonicalize()
    {
        arguments.read_only(&file, &Path::new(HOME).join(inside));
    }
    let known = std::env::var_os("PATH").unwrap_or_default();
    Ok(std::env::split_paths(&known)
        .filter_map(|directory| match directory.strip_prefix(home) {
            Ok(inside) => {
                let used = shared.iter().any(|tool| inside.starts_with(tool))
                    || program.parent() == Some(&directory);
                used.then(|| Path::new(HOME).join(inside))
            }
            Err(_) => ["/usr", "/bin", "/sbin", "/opt", "/snap"]
                .iter()
                .any(|system| directory.starts_with(system))
                .then_some(directory),
        })
        .chain([Path::new(HOME).join(".local/bin")])
        .collect())
}

/// Finds a program the way a shell does.
pub fn find_program(name: &str) -> Result<PathBuf> {
    let known = std::env::var_os("PATH").unwrap_or_default();
    let found = if name.contains('/') {
        std::path::absolute(name).ok().filter(|path| path.is_file())
    } else {
        std::env::split_paths(&known)
            .map(|path| path.join(name))
            .find(|path| path.is_file())
    };
    found.with_context(|| format!("the program {name:?} is not installed"))
}

/// Bubblewrap shows its own command line inside, so the arguments travel
/// through a file that only it can read.
fn pass_arguments(arguments: &Arguments<'_>, scratch: &Path) -> Result<std::fs::File> {
    let path = scratch.join("arguments");
    let mut file = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)?;
    for argument in &arguments.list {
        file.write_all(argument.as_bytes())?;
        file.write_all(&[0])?;
    }
    file.seek(SeekFrom::Start(0))?;
    std::fs::remove_file(path)?;
    rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::empty())?;
    Ok(file)
}

/// Builds the sandbox around `program`. `view` is the mounted view, `shown`
/// its path inside, and `direct` lists directories that bypass it.
///
/// # Errors
/// When bubblewrap cannot be used or a file cannot be prepared.
pub fn build(
    project: &Project,
    state: &State,
    shown: &Path,
    direct: &[PathBuf],
    program: (&Path, &[String]),
) -> Result<Walls> {
    let (program, program_arguments) = program;
    let lexicon = &project.lexicon;
    try_bubblewrap(lexicon)?;
    let home = PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?);
    let scratch = state.scratch()?;
    let own = |id: u32| if id == 0 { 1000 } else { id };
    let ids = (
        own(rustix::process::getuid().as_raw()),
        own(rustix::process::getgid().as_raw()),
    );
    let runtime = PathBuf::from(format!("/run/user/{}", ids.0));

    let mut arguments = Arguments {
        list: Vec::new(),
        lexicon,
    };
    arguments.add(["--unshare-user", "--unshare-pid", "--unshare-uts"].map(OsStr::new));
    arguments.add(["--unshare-cgroup-try", "--die-with-parent"].map(OsStr::new));
    arguments.add(["--hostname", HOST_NAME].map(OsStr::new));
    for (option, id) in [("--uid", ids.0), ("--gid", ids.1)] {
        arguments.add([option.as_ref(), id.to_string().as_ref()]);
    }
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        arguments.add(["--new-session".as_ref()]);
    }
    system(&mut arguments, lexicon)?;
    identity(&mut arguments, &scratch, lexicon, ids)?;
    arguments.writable(&state.home(), Path::new(HOME));
    let search = tools(&mut arguments, project, &home, program)?;
    arguments.add(["--perms", "0700", "--dir"].map(OsStr::new));
    arguments.add([runtime.as_ref()]);

    let desktop = Desktop::find(&scratch, &runtime)?;
    for (outside, inside) in &desktop.binds {
        arguments.writable(outside, inside);
    }
    for path in project.config.run.expose.iter().map(Path::new) {
        if !path.is_absolute() || lexicon.find_real(path.as_os_str().as_bytes()).is_some() {
            bail!(
                "run.expose: {} must be absolute and free of real terms",
                path.display()
            );
        }
        arguments.writable(path, path);
    }
    arguments.writable(&state.view(), shown);
    for directory in direct {
        arguments.writable(&state.private().join(directory), &shown.join(directory));
    }
    arguments.add(["--chdir".as_ref(), shown.as_ref()]);

    let inside_program = program.strip_prefix(&home).map_or_else(
        |_| program.to_owned(),
        |inside| Path::new(HOME).join(inside),
    );
    for path in [state.directory(), &home] {
        if lexicon.find_real(path.as_os_str().as_bytes()).is_some() {
            tell(format_args!(
                "{} contains a real term, and the kernel's list of mounts shows it inside; \
                 see `greybox guide limits`",
                path.display()
            ));
        }
    }

    let file = pass_arguments(&arguments, &scratch)?;
    let descriptor = std::os::fd::AsRawFd::as_raw_fd(&file).to_string();
    let mut command = Command::new("bwrap");
    command
        .args(["--args", &descriptor, "--"])
        .arg(inside_program)
        .args(program_arguments);
    command.env_clear();
    command.envs(
        VARIABLES
            .iter()
            .filter_map(|name| Some((*name, std::env::var_os(name)?))),
    );
    command.envs(desktop.variables.iter().map(|(name, value)| (*name, value)));
    command.env("PATH", std::env::join_paths(search)?);
    command.envs([
        ("HOME", HOME),
        ("USER", USER),
        ("LOGNAME", USER),
        ("SHELL", "/bin/bash"),
    ]);
    command.env("XDG_RUNTIME_DIR", &runtime);
    for name in &project.config.run.env {
        match std::env::var(name) {
            Ok(value) => {
                command.env(name, lexicon.disguise(&value));
            }
            Err(_) => tell(format_args!("run.env: {name} is not set")),
        }
    }
    for (name, value) in &project.config.run.set {
        command.env(name, lexicon.disguise(value));
    }
    Ok(Walls {
        command,
        _desktop: desktop,
        _arguments: file,
    })
}
