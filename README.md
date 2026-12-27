# greybox

Run coding agents in a sandboxed view of a repository.

greybox gives an agent a live view of your checkout in which the names you
choose are replaced by neutral ones, and isolates it from the rest of your
machine. What the agent writes is saved in your real files at once, with the
real names restored.

```
your checkout                         the sandbox
src/AcmeClient.ts          <->        src/NorvClient.ts
https://api.acme.example   <->        https://api.north.example
.git, .env, your home                 not there
```

It is made to be operated by an agent: tell yours to "run this sandboxed", and
the installed skill explains the rest.

## Install

Linux, x86-64 or ARM64:

```sh
curl -fsSL https://raw.githubusercontent.com/mrRedSun/greybox/main/install.sh | sh
```

The script downloads the latest [release](https://github.com/mrRedSun/greybox/releases),
checks its checksum, and installs to `~/.local/bin`. Set `GREYBOX_VERSION` or
`GREYBOX_INSTALL_DIR` to choose otherwise. greybox uses `git`, `bubblewrap` and
`fuse3`, and `xdg-dbus-proxy` for GUI programs:

```sh
sudo apt install git bubblewrap fuse3 xdg-dbus-proxy
```

Ubuntu 24.04 and later do not let bubblewrap create a sandbox at first. greybox
then shows the command that allows it, which you run once.

macOS is [planned](https://github.com/mrRedSun/greybox/issues/5).

## Use

```sh
greybox init                       # creates .greybox/config.toml, installs the skill
$EDITOR .greybox/config.toml       # add your terms
greybox check                      # proves that everything translates back
greybox run -- <agent> "Fix the date parser in src/time.ts. ..."
greybox verify                     # reports changes, leftovers and leaks
```

```toml
[[terms]]
real = "Acme Cloud"     # also acme-cloud, acme_cloud, acmeCloud, ACME_CLOUD
alias = "Norva Peek"

[skills]
hide = ["deploy"]
```

`greybox guide` is the full manual, written for agents.

## What it does

- **Translates both ways, live**: contents, file names, link targets, the task
  and the agent's report. `check` proves for every file that it comes back
  unchanged before anything runs.
- **Hides** Git metadata, `.env` files, chosen skills and paths, and binary
  files that contain a name. Submodules and clones inside the repository are
  covered, each with its own ignore rules.
- **Keeps ignored files apart**: dependencies and build output live in the
  sandbox, at the speed of the disk, and never reach your checkout.
- **Isolates** with [bubblewrap](https://github.com/containers/bubblewrap),
  directly on your system: no container image, no virtual machine. The agent
  has a neutral user, host name and home, and no logins but those you lend it.
- **Leaves tools working**: network, display, sound and GPU, so that an agent
  can run and test GUI programs.

## What it does not do

It replaces names; it does not disguise what a product does, and names drawn in
images stay. The network is open. The walls keep a cooperative agent on its
work and are not made for a determined attacker. `greybox guide limits` has the
details.

## Development

`scripts/check.sh` runs format, lint, types and tests, as CI does. It needs
Linux with the packages above. The translation and the visibility rules are pure
functions in `crates/greybox-core`; everything that touches the system is in
`crates/greybox`.

To release, set the version in `Cargo.toml`, date the section in
`CHANGELOG.md`, and push a tag `v<version>`.

MIT licensed.
