# Changelog

## 0.3.0 (2026-12-29)

- `greybox run` no longer isolates the agent. It has your home directory, tools, package caches, logins and environment, so that projects build. Only the real checkout is covered, and names are translated as before. Limit the agent with its own permission settings.
- `home`, `tools`, `expose` and `env` in `[run]` have no effect any more and can be deleted. `greybox clean` deletes the home directory that earlier versions kept for the agent.
- A new directory can be renamed to an ignored name. `cargo build` failed in a fresh checkout with "Invalid cross-device link".
- `xdg-dbus-proxy` is no longer needed.

## 0.2.1 (2026-12-28)

- The entry that `greybox check` proposes for a spelling settles it also when the alias is short, and together with the other proposals.
- Aliases for names without one are checked against the repository right away, and names such as "Österreich" get proposals too.
- Shortened lists mention `--all`.

## 0.2.0 (2026-12-28)

- The output is easier to read: one block for each problem, with colours on a terminal, the places by file, and what to do.
- `greybox check` proposes aliases that occur nowhere in the repository, and prints the finished entry for a spelling that is missing.
- You can list the real names alone at first, and `check` proposes the aliases.
- Errors of the configuration show the lines they are about.
- `check --all` and `verify --all` list every place.

## 0.1.2 (2026-12-28)

- When two terms collide in a text, `greybox check` names both, and shows what the text would become.

## 0.1.1 (2026-12-28)

- `greybox check` reports everything that is wrong at once, also in the configuration, with line numbers.
- `greybox check` also reports a missing file that `files.replace` should show.

## 0.1.0 (2026-12-27)

- `greybox run` starts any agent in an isolated, translated view of a repository; its edits reach the real files with the real names restored.
- `greybox init`, `check` and `verify` set up the mapping, prove that it can be reversed, and report leftovers and leaks after a run.
- Submodules and clones inside the repository work without configuration.
- GUI programs can use the desktop, and ignored files such as dependencies stay in the sandbox at full disk speed.
- `greybox guide` is a manual for agents, and `init` installs a matching skill.
