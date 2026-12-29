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

Tell the agent to use its own process instead of a background server, if it has
one: a server that already runs can open the real checkout.

## Permissions

The agent can do whatever you can: change your home directory, use your logins,
push, publish. greybox does not hold it back. Nobody is there to answer
questions either, so choose settings of the agent that need none and still limit
it, such as a list of allowed commands, or its own sandbox with write access to
the working directory. Switch its checks off only if the user agrees.

## What the agent has

- The view as its working directory. The path ends with the translated name of
  the repository.
- Your home directory, environment variables, programs, toolchains, package
  caches, logins, network and desktop, as they are.

Three things differ from your own terminal. The real checkout appears empty at its
own path, so that the agent does not leave the view by accident. Variables that
lead into the checkout, such as `PATH` entries, lead into the view instead. And
the agent sees only processes of its own, which all end with it.

`sudo` and other programs that change the user do not work. The view has no
`.git`. The agent can create a repository with `git init`; that stays in the
sandbox.

The agent reads its usual settings from your home directory, including general
instructions and histories. If these mention real names, start it with other
settings, for example through a variable in `run.set`.

## Dependencies and build output

What Git ignores belongs to the sandbox alone, and is kept between runs.
Ignored directories that exist in your checkout, or that an earlier run made,
bypass the view and work at the speed of the disk. They start empty: let the
agent install dependencies, or copy them in with `files.seed`.

Such a directory can be emptied but not deleted. `rm -rf node_modules` reports
"Device or resource busy" after deleting the content. Set
`direct_ignored = false` if a tool insists on deleting it.

A directory that the first run creates goes through the view until the next run.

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

Each name is a sandbox of its own, with its own ignored files. All
sandboxes of one checkout edit the same source files, so give agents that work
at the same time a Git worktree each. `greybox clean --name second` deletes a
sandbox; your checkout is not touched.

## Only the folder

`greybox mount [directory]` shows the view until Ctrl-C, for programs that
cannot be started by greybox. The real checkout is not covered then, and ignored
directories do not have the full speed of the disk.
