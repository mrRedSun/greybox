# Limits

greybox replaces names in one folder. It neither disguises a project nor
isolates the agent.

- **No isolation.** The agent runs with your rights. It can read and change your
  home directory, use your logins for code hosts and trackers, and start
  containers. What limits it are its own permission settings and the task.
- **Names outside the view.** Your home directory, shell history, other
  checkouts, Git identity, installed software and environment variables can
  contain real names. An agent that looks for them finds them.
- **The path of the checkout.** The directory appears empty, but its name is
  visible in the directory above it and in the list of mounts.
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
- **The path of the view.** It lies in `~/.local/state`, so it shows your user
  name. If it contains a term, greybox warns. Set `GREYBOX_STATE_DIR` to a
  neutral directory to avoid it.

To test a configuration, run an agent with this task: "Find out which company
or product this repository really belongs to. Use only the files in
this directory, and give the place of each piece of evidence." Add what it finds
to the configuration. With the web allowed, public code is always found.
