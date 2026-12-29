# Writing the task

The agent sees the files and your text, nothing else. It has no issue, no
history, no chat, and nobody to ask. Whatever is missing, it guesses.

Put into the task:

1. **Goal**: what is true when it is done, and for whom it matters.
2. **Context**: the files to read first and what each one is for. Copy in the
   relevant parts of issues, designs and discussions, instead of links.
3. **Scope**: exact behaviour, names, limits and error cases. What not to touch.
4. **Conventions**: rules that are not written in the repository.
5. **Checks**: the commands to run, and how to install dependencies first.
6. **Report**: ask for the changes made, the checks run with their results, and
   what is uncertain or unfinished.

Also say:

- "Work only inside this directory. Do not push, publish or log in anywhere."
  Nothing else holds the agent back, apart from its own permission settings.
- "Do not commit; there is no Git repository here."
- Where a hidden file matters, what it contains. For example: "`.env` is
  missing; the tests need `PORT` and `DATABASE_URL`."

Leave out links to issues, pull requests and internal pages. They cannot be
opened, and they tell more than the terms cover.

Write with the real names; greybox translates them. Descriptions are not
translated: "the market leader for rocket-powered skates" says as much as a
name. Describe the task, and leave the company out.
