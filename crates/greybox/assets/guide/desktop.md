# GUI programs

Programs started in the view use your display, sound, GPU and session as they
are. Over SSH, the variables `DISPLAY` or `WAYLAND_DISPLAY` and
`XDG_RUNTIME_DIR` are usually missing; set them to those of the desktop session.

- Browsers use your own profile, with your logins. Have the agent start one with
  a new profile, or use the one that the test tool downloads.
- Browsers that are installed as Snap or Flatpak packages may not start; use a
  normal package.
- If the browser's own sandbox refuses to start, pass `--no-sandbox` to
  Chromium.
- Without a display, start one: `xvfb-run -a <program>`.

Keep in mind that a capture of the whole screen shows what else is open, and
that the clipboard is shared. Close or move what should not be seen, or use
`xvfb-run`, which has a screen of its own.
