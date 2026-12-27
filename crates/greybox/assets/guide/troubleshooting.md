# Troubleshooting

**bubblewrap may not create namespaces.** Ubuntu 24.04 and later restrict them.
The message shows a profile that allows them for bubblewrap. It needs `sudo`,
so ask the user. In an LXC container, enable nesting.

**cannot mount.** Install `fuse3` and check that `/dev/fuse` exists. In an LXC
container, enable the FUSE feature.

**this sandbox is in use.** Another `run` or `mount` has it. Wait, or choose
another one with `--name`.

**Alias ... is already used here.** The repository uses that word itself, so it
could not be told apart from the translated name. Choose one of the proposed
aliases; they occur nowhere in the repository. `greybox check --all` lists every
place.

**Spelling ... is not covered.** Paste the proposed entry into the
configuration.

**... would not come back.** The alias of one term, together with the text beside
it, spells the alias of another term, and would come back as that one. Choose
another alias for the term that is named.

**... has no alias.** You can list the real names alone at first: `greybox check`
then proposes aliases for them.

**The agent says it is not logged in.** Name its login file in `run.home` or
its key in `run.env`. Look into the sandbox with
`greybox run -- bash -c 'ls -la ~'`.

**A program is not found inside.** Only toolchains in known places are shared
from your home directory. Name others in `run.tools`.

**A package with an alias in its name cannot be installed.** It comes from a
private registry. Copy the installed package in with `files.seed`.

**A file is missing in the view.** `greybox check` lists files that are hidden
because of a term. Others are ignored by Git, or hidden by default like `.env`.

**The view stayed mounted after a crash.** `fusermount3 -u <directory>`.
