---
name: greybox
description: Run another agent on a translated view of this repository, with project names replaced and Git metadata hidden. Use when asked to run, delegate or test something "sandboxed", "in greybox" or "in the sandbox", and to set up or review such a run.
---

# Run an agent in a translated view

You are the supervisor: you prepare, brief, start and review. The agent sees a
live, translated view of this checkout; its edits land in the real files with
the real names restored. It cannot ask questions. It is not isolated: it runs
with the user's rights, home directory and logins.

`greybox guide <topic>` is the manual. Read the topic named in a step before
you do that step for the first time.

1. **Map.** Without `.greybox/config.toml`, run `greybox init`. Read
   `greybox guide config`, then list every name that identifies the project,
   its owner, products and hosts. Ask the user to confirm the terms and aliases
   the first time. Done when `greybox check` says "Ready", each image and each
   similar spelling it lists is settled, and a search for every name you listed
   finds only covered spellings.
2. **Clear the ground.** Commit or stash unrelated changes, in submodules and
   nested clones too, or work in a Git worktree. The files of greybox itself may
   stay uncommitted. Done when nothing else is, or you have written down what was
   there.
3. **Brief.** Read `greybox guide brief`. Write the whole task into a file
   outside the repository: goal, context copied from issues, scope, checks,
   report. Done when someone with only the files and this text could finish it.
4. **Run.** Read `greybox guide run`. Choose permission settings of the agent
   that work without questions and limit it to its directory. Ask the user before
   you switch its permission checks off. Set a time limit:
   `timeout 30m greybox run -- <agent command> "$(cat task.md)"`. Its report comes back with the
   real names.
5. **Review.** Read `greybox guide verify`. Run `greybox verify`, read every
   changed line, and run the project's checks in the real checkout. Done when
   each finding is settled or explained and the checks pass.
6. **Report.** Tell the user what changed, what you corrected, the results of
   the checks, and any sign that the agent recognised the project.

The mapping stays between you and the user: the task says what to do, and leaves
out that names were replaced.
