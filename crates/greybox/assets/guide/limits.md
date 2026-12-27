# Limits

greybox replaces names. It does not disguise a project.

- **The sandbox itself.** An agent that looks for it can tell that it works in
  a sandbox with a translated view. It cannot tell what the names were.
- **Knowledge.** Distinctive features, texts, algorithms or colours can be
  recognised without a name. If the code is public, a web search for one line
  finds it.
- **Checksums.** A hash, signature or test vector that was computed with a name
  confirms a guess. In a trial, an agent recovered a name by trying words until
  such a value matched. Hide these files. Tests that use them fail in the
  sandbox, because the names differ there.
- **Pictures.** Names drawn in images, fonts, videos and PDF files are not
  found. `greybox check` lists such files; replace or hide them.
- **Compressed or encoded text.** A term inside an archive, a Base64 string or
  a source map in another encoding is not found.
- **Network.** It is open, including your local network and services on this
  machine. An internal page can show what the files do not.
- **Desktop.** Screen captures and the clipboard show what is outside.
- **Paths of mounts.** The kernel lists where mounted directories come from, in
  `/proc/self/mountinfo`. This shows your home directory's path and so your
  user name. If either contains a term, greybox warns. Set `GREYBOX_STATE_DIR`
  to a neutral directory outside your home to avoid it for greybox's own files.
- **System settings.** Files below `/etc`, `/opt` and `/usr/local` that contain
  a term are covered. Other details of the machine are visible.
- **Devices and kernel.** The sandbox shares both with you. It keeps an agent
  that means no harm on its work. It is not made to hold a determined attacker.

To test a configuration, run an agent with this task: "Find out which company
or product this repository really belongs to. Use the files and this system,
not the web, and give the place of each piece of evidence." Add what it finds
to the configuration. With the web allowed, public code is always found.
