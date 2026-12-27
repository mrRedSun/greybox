# GUI programs

Programs started in the sandbox use your real display, sound and GPU. X11 and
Wayland are both passed on if the session that starts `greybox run` has them: the
variables `DISPLAY` or `WAYLAND_DISPLAY` and `XDG_RUNTIME_DIR` must be set. Over
SSH they are usually missing; set them to those of the desktop session.
Tested on GNOME with X11; a Wayland session has not been tested yet.

- A browser starts with an empty profile, without your logins. Browsers that
  are installed as Snap or Flatpak packages cannot start inside; use a normal
  package, or one that the test tool downloads.
- The browser's own sandbox may refuse to start inside this one. Then pass
  `--no-sandbox` to Chromium.
- The session bus is filtered. Notifications, portals, accessibility and
  screenshots work. The password store and the service manager do not. This
  needs the package `xdg-dbus-proxy`.
- Without a display, start one in the sandbox: `xvfb-run -a <program>`.

Keep in mind that a capture of the whole screen shows what else is open, and
that the clipboard is shared. Close or move what should not be seen, or use
`xvfb-run`, which has a screen of its own.
