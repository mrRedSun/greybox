# greybox: overview

greybox runs a coding agent on a repository in which names you choose are
replaced by neutral ones. The agent works in a live view of your checkout: what
it writes is saved in your real files at once, with the real names restored.

You, the agent that reads this, are the supervisor. You prepare the mapping,
write the task, start the other agent, and review its work. The other agent
cannot ask you anything, and its view has no Git history.

greybox replaces names. It does not isolate: the agent runs with your rights,
your home directory, your tools and your logins. See `greybox guide limits`.

## Procedure

1. `greybox init` creates `.greybox/config.toml` and installs the skill.
2. Add the terms to the configuration: every name that identifies the project,
   its owner, its products and its hosts. See `greybox guide config`.
3. `greybox check` translates every file there and back. Settle each problem
   until it says "Ready". Look at the images it lists.
4. Start from a clean state: commit or stash your own changes, or use a
   separate Git worktree, so that the review shows only the agent's work.
5. Write a complete task. See `greybox guide brief`.
6. `greybox run -- <agent command> "<task>"`. See `greybox guide run`.
7. `greybox verify`, then review the changes and run the project's checks. See
   `greybox guide verify`.

## Words used here

- **term**: a real name. **alias**: what the sandbox shows in its place.
- **view**: the translated repository, live in both directions.
- **sandbox**: a view together with the files that exist only there, such as
  dependencies and build output. It is not a security boundary.

## What the view shows

| Path | In the view |
|---|---|
| Text files up to `max_text_bytes` | Translated, in both directions |
| Binary and larger files without a term | As they are |
| Binary and larger files with a term | Hidden |
| `.git`, `.greybox`, `.env*`, the greybox skill, what you hide | Hidden |
| Files that Git ignores | Not mirrored; the sandbox has its own |
| Submodules and clones inside the repository | Like the rest, each with its own ignore rules |

What was hidden or ignored at the start stays out of reach, also when the agent
changes `.gitignore`. A hidden path can still be written to. The file then exists only in the
sandbox, and `greybox verify` lists it.

Chapters: config, run, brief, verify, desktop, limits, troubleshooting.
`greybox guide --all` prints everything.
