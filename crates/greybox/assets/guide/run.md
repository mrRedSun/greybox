# Running an agent

    greybox run -- <command> [arguments]
    greybox run -- agent --print "Fix the date parser in src/time.ts. ..."
    greybox run -- agent --print "$(cat task.md)"
    greybox run -- agent --print < task.md      # if the agent reads its input

- Arguments and piped input are translated on the way in, and piped output on
  the way out, so write the task with the real names. The path of the
  repository is translated too. An interactive terminal is left as it is.
- A task with a spelling that no term covers is refused.
- The exit code of the command is passed on.
- The command has no time limit. Set one with `timeout`, which ends the agent
  and unmounts the view. What was written until then stays:
  `timeout 30m greybox run -- ...`
- Many agents print nothing until they are done. `git status` in the checkout
  shows progress, since edits arrive at once.
- `greybox run -- cat README.md` shows the real names, because output is
  translated back. To see what the agent sees, use `greybox mount`.

The sandbox is the approval boundary, so start the agent in its mode without
permission questions; nobody is there to answer them. Tell the agent to use
its own process instead of a background server, if it has one: a server that
already runs is outside the sandbox.

## What the agent has

- The view at `/work/<repository>` as its working directory.
- A home directory of its own, `/home/dev`, which survives between runs.
- The system's programs, and the toolchains found in your home directory
  (Rust, Node with nvm, Bun, Deno, Volta, mise), read-only.
- Open network, display, sound and GPU.

It does not have your home directory, Git metadata, or logins for code hosts,
issue trackers and SSH. It can create a repository of its own with `git init`;
that stays in the sandbox.

## Logging the agent in

The sandbox home starts empty. Either pass a key with `run.env`, or name the
agent's login files in `run.home`:

    [run]
    home = ["~/.agent/auth.json"]

They are copied in at each start. If the agent renews them, they are copied
back, unless the originals changed meanwhile. Name single files: a whole
settings directory often holds histories and instructions that mention real
names. greybox warns about files that contain a term.

An agent that keeps its login in the system's password store needs a key or a
login of its own: run it once with `greybox run -- <agent>` and sign in there.
Some agents use a file instead when they believe to be in an SSH session.

Example that was tested, for the Antigravity CLI (`agy`):

    [run]
    home = [
      "~/.gemini/antigravity-cli/antigravity-oauth-token-unified",
      "~/.gemini/antigravity-cli/antigravity-oauth-token-unified-session",
      "~/.gemini/antigravity-cli/cache/onboarding.json",
      "~/.gemini/antigravity-cli/settings.json",
    ]
    set = { SSH_CONNECTION = "127.0.0.1 1 127.0.0.1 22" }

    greybox run -- agy --no-server --dangerously-skip-permissions \
      --print-timeout 30m --print "$(cat task.md)" </dev/null

A program below your home directory is available when it is the command itself
and a single file. If it consists of several files, or is to be called by
another program, name its directory in `run.tools`.

## Dependencies and build output

What Git ignores belongs to the sandbox alone, and is kept between runs.
Ignored directories that exist in your checkout, or that an earlier run made,
bypass the view and work at the speed of the disk. They start empty: let the
agent install dependencies, or copy them in with `files.seed`.

Such a directory can be emptied but not deleted. `rm -rf node_modules` reports
"Device or resource busy" after deleting the content. Set
`direct_ignored = false` if a tool insists on deleting it.

Measured on one server, in milliseconds for each small file: writing 0.04 on
the disk and 0.3 in the view, reading 0.02 on the disk and 0.3 in the view.

## Working at the same time

You and the agent can edit the same checkout. A change you save is seen at the
next access, and an append goes to the end of your version. If both rewrite the
same file, the last one wins, as with any two programs; if that happens within
the same second, `verify` says where the other version is kept. If you add an alias to a
file yourself, the sandbox can only read that file, and `verify` says so.

## Several at once

    greybox run --name second -- <command>

Each name is a sandbox of its own, with its own home and ignored files. All
sandboxes of one checkout edit the same source files, so give agents that work
at the same time a Git worktree each. `greybox clean --name second` deletes a
sandbox; your checkout is not touched.

## Only the folder

`greybox mount [directory]` shows the view until Ctrl-C, for programs that
cannot be started by greybox. There is no isolation: a program that uses it can
read everything you can.
