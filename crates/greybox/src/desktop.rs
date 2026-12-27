//! Access to the user's display, sound and session bus.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::out::tell;

/// Services of the session bus that GUI programs and their tests need. The
/// password store and the service manager are left out on purpose: the latter
/// could start programs outside the sandbox.
const BUS_SERVICES: [&str; 6] = [
    "org.freedesktop.Notifications",
    "org.freedesktop.portal.*",
    "org.a11y.Bus",
    "org.gnome.Shell.Screenshot",
    "org.kde.KWin.ScreenShot2",
    "org.freedesktop.ScreenSaver",
];

const RUNTIME_SOCKETS: [&str; 4] = ["pipewire-0", "pipewire-0-manager", "pulse", "at-spi"];

/// What a sandbox needs to reach the desktop.
#[derive(Debug, Default)]
pub struct Desktop {
    /// Paths to share: outside, inside.
    pub binds: Vec<(PathBuf, PathBuf)>,
    /// Variables to set.
    pub variables: Vec<(&'static str, OsString)>,
    proxy: Option<Child>,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        if let Some(proxy) = &mut self.proxy
            && let Err(error) = proxy.kill().and_then(|()| proxy.wait())
        {
            tell(format_args!("the session bus proxy did not end: {error}"));
        }
    }
}

fn field<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, after) = rest.split_first_chunk::<2>()?;
    let (value, after) = after.split_at_checked(u16::from_be_bytes(*length).into())?;
    *rest = after;
    Some(value)
}

/// Rewrites X11 credentials so that they hold for any host name, since the
/// sandbox has its own. `None` when the file is malformed.
fn for_any_host(mut credentials: &[u8]) -> Option<Vec<u8>> {
    const ANY_HOST: [u8; 2] = [0xff, 0xff];
    let mut rewritten = Vec::new();
    while !credentials.is_empty() {
        let (_, after) = credentials.split_first_chunk::<2>()?;
        credentials = after;
        field(&mut credentials)?;
        rewritten.extend(ANY_HOST);
        rewritten.extend([0, 0]);
        for _ in 0..3 {
            let value = field(&mut credentials)?;
            rewritten.extend(u16::try_from(value.len()).ok()?.to_be_bytes());
            rewritten.extend(value);
        }
    }
    Some(rewritten)
}

fn variable(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

fn start_bus_proxy(address: &OsString, socket: &Path) -> Result<Option<Child>> {
    if socket.exists() {
        std::fs::remove_file(socket)?;
    }
    let spawned = Command::new("xdg-dbus-proxy")
        .arg(address)
        .arg(socket)
        .arg("--filter")
        .args(BUS_SERVICES.map(|name| format!("--talk={name}")))
        .stdin(Stdio::null())
        .spawn();
    let mut proxy = match spawned {
        Ok(proxy) => proxy,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            tell("xdg-dbus-proxy is not installed, so GUI programs get no session bus");
            return Ok(None);
        }
        Err(error) => return Err(error).context("cannot start xdg-dbus-proxy"),
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    while !socket.exists() {
        if proxy.try_wait()?.is_some() || Instant::now() > deadline {
            tell("the session bus cannot be reached, so GUI programs get none");
            proxy.kill().and_then(|()| proxy.wait())?;
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(Some(proxy))
}

impl Desktop {
    /// Collects what the current session offers. `scratch` is a directory of
    /// the sandbox's state, `runtime` its runtime directory inside.
    ///
    /// # Errors
    /// When a file in `scratch` cannot be written.
    pub fn find(scratch: &Path, runtime: &Path) -> Result<Self> {
        let mut desktop = Self::default();
        if let Some(display) = variable("DISPLAY") {
            let sockets = Path::new("/tmp/.X11-unix");
            if sockets.is_dir() {
                desktop.binds.push((sockets.into(), sockets.into()));
            }
            desktop.variables.push(("DISPLAY", display));
            let credentials = variable("XAUTHORITY")
                .map(PathBuf::from)
                .or_else(|| variable("HOME").map(|home| Path::new(&home).join(".Xauthority")))
                .and_then(|file| std::fs::read(file).ok())
                .and_then(|bytes| for_any_host(&bytes));
            if let Some(credentials) = credentials {
                let copy = scratch.join("xauthority");
                std::fs::write(&copy, credentials)?;
                let inside = runtime.join("xauthority");
                desktop
                    .variables
                    .push(("XAUTHORITY", inside.clone().into()));
                desktop.binds.push((copy, inside));
            }
        }
        let Some(outside) = variable("XDG_RUNTIME_DIR").map(PathBuf::from) else {
            return Ok(desktop);
        };
        let wayland = variable("WAYLAND_DISPLAY");
        for name in RUNTIME_SOCKETS
            .iter()
            .map(OsString::from)
            .chain(wayland.clone())
        {
            let socket = outside.join(&name);
            if socket.exists() {
                desktop.binds.push((socket, runtime.join(name)));
            }
        }
        if let Some(display) = wayland {
            desktop.variables.push(("WAYLAND_DISPLAY", display));
        }
        for name in ["XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP"] {
            desktop
                .variables
                .extend(variable(name).map(|value| (name, value)));
        }
        if let Some(address) = variable("DBUS_SESSION_BUS_ADDRESS") {
            let socket = scratch.join("bus");
            desktop.proxy = start_bus_proxy(&address, &socket)?;
            if desktop.proxy.is_some() {
                let inside = runtime.join("bus");
                let mut address = OsString::from("unix:path=");
                address.push(&inside);
                desktop
                    .variables
                    .push(("DBUS_SESSION_BUS_ADDRESS", address));
                desktop.binds.push((socket, inside));
            }
        }
        Ok(desktop)
    }
}

#[cfg(test)]
mod tests {
    use super::for_any_host;

    #[test]
    fn credentials_lose_their_host_name() {
        let entry = b"\x01\x00\x00\x03box\x00\x011\x00\x02MI\x00\x02ab";
        let rewritten = b"\xff\xff\x00\x00\x00\x011\x00\x02MI\x00\x02ab";
        let two = [entry.as_slice(), entry].concat();
        assert_eq!(
            for_any_host(&two).unwrap(),
            [rewritten.as_slice(), rewritten].concat()
        );
        assert_eq!(for_any_host(&entry[..9]), None);
    }
}
