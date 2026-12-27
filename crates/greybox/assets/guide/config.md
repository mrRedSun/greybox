# Configuration: .greybox/config.toml

Commit this file if everyone who can read the repository may know the mapping.
It is always hidden from the sandbox. Unknown keys are errors.

## Terms

    [[terms]]
    real = "Acme Cloud"
    alias = "North Peak"

One entry covers letter case and separators: `Acme Cloud`, `acme-cloud`,
`acme_cloud`, `acmeCloud`, `AcmeCloud`, `ACME_CLOUD`, `acme.cloud`,
`acmecloud`. It applies to contents, file and directory names, link targets,
the task, and the repository's own path.

How to choose:

- List every identifying name: company, product, internal code names, the
  organisation on the code host, domains, package scopes, bundle identifiers.
  Search README, package manifests, licence headers and CI files.
- Give the alias as many words as the term. Otherwise some spellings of the
  term would share one alias; `check` reports those that occur.
- Choose an alias that occurs nowhere in the repository, not even inside other
  words, and that sounds ordinary for the kind of project.
- Terms are matched inside longer words. A short term such as `art` also hits
  `start`; use a longer form instead.
- An odd spelling such as `ACMEcloud` needs an entry of its own.

## Files

    [files]
    max_text_bytes = 2097152
    hide = ["docs/press/", "*.sketch", "!.env.test"]
    seed = [".env", "node_modules/@acme"]

    [[files.replace]]
    path = "web/logo.png"
    with = ".greybox/assets/logo.png"

- `hide` uses `.gitignore` syntax, relative to the repository. `!` shows a path
  that is hidden by default.
- `seed` names ignored files the project needs. They are copied into the
  sandbox once, with names replaced. Use it for local settings, and for
  packages from a private registry, which cannot be installed under an alias.
  Seeding `.env` gives the agent the secrets in it; prefer test values.
- `replace` shows another file in place of one that cannot be translated. The
  sandbox cannot write to it.

## Skills

    [skills]
    hide = ["deploy", "jira"]

Leaves out the directories `skills/deploy` and `skills/jira` at any depth. Hide
skills that name the company or need systems the sandbox cannot reach.

## Nested repositories

Submodules and plain clones are found without configuration, also when the
outer repository ignores the clone's directory. A clone that lies deeper inside
an ignored directory has to be named:

    [repos]
    include = ["external/tools/scanner"]

## Run

    [run]
    home = ["~/.agent/auth.json"]
    tools = ["~/.local/share/agent"]
    expose = ["/srv/fixtures"]
    env = ["AGENT_API_KEY"]
    set = { CI = "1" }
    direct_ignored = true

See `greybox guide run`.
