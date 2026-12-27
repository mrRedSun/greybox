# Changelog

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
