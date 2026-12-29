# Configuration: .greybox/config.toml

Commit this file if everyone who can read the repository may know the mapping.
It is always hidden from the sandbox. Unknown keys are errors.

## Terms

    [[terms]]
    real = "Acme Cloud"
    alias = "Norva Peek"

One entry covers letter case and separators: `Acme Cloud`, `acme-cloud`,
`acme_cloud`, `acmeCloud`, `AcmeCloud`, `ACME_CLOUD`, `acme.cloud`,
`acmecloud`. It applies to contents, file and directory names, link targets,
the task, and the repository's own path.

    [[terms]]
    real = "acm_"
    alias = "nrt_"
    exact = true

With `exact = true`, a term covers this spelling only. Use it for abbreviations
and for odd spellings that `check` reports, such as `ACMEcloud`. Each form needs
an entry: `acm_`, `acm-` and `ACM_` are three terms. List all forms that the
language of the project suggests, even if only one occurs now: an agent turns
`nrt-pro` into `test_nrt_pro` when it needs an identifier. `check` and `verify`
point out forms that are not covered.

How to choose terms:

- List every identifying name: company, product, internal code names, the
  organisation on the code host, domains, package scopes, bundle identifiers.
  Search README, package manifests, licence headers and CI files.
- Then look for abbreviations, which are easy to miss: prefixes of tokens
  (`acm_live_`), CSS variables (`--ac-`), environment variables, error codes,
  database tables, HTTP headers. Enter them as exact terms.
- Look at logos as code, too: an SVG path or a component named after the
  picture tells what the name was. Hide or replace such files.
- Use the distinctive part alone: `Acme`, not `acme-billing-service`. It then
  covers all names that are built with it.
- Terms are matched inside longer words. A short term such as `art` also hits
  `start`; use a longer or an exact form.

You can leave out the aliases at first. `greybox check` then proposes some that
occur nowhere in the repository and fit the rules below.

How to choose aliases:

- As many words as the term. Otherwise some spellings of the term would share
  one alias; `check` reports those that occur.
- Found nowhere in the repository, not even inside other words.
- An invented name, not a word of any language. The agent uses ordinary words
  as such: with the alias `North`, its "northern" comes back as a real name with
  "ern" at the end.
- As long as the term, if possible. Formatters align code by width.
- Plausible for the kind of project, and without a resemblance to the term. The
  pattern "title, colour, noun" for an owner of the same pattern is a hint.
- With the same first letter as the term. Formatters sort imports by name, and
  an alias from another part of the alphabet makes a formatter move lines
  that are right in the real files.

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
  sandbox cannot write to it. Use a plausible picture: an empty one shows that
  something was taken out. A file that the build needs has to be replaced, not
  hidden.

## Skills

    [skills]
    hide = ["deploy", "jira"]

Leaves out the directories `skills/deploy` and `skills/jira` at any depth. Hide
skills that name the company or that the agent should not use.

## Nested repositories

Submodules and plain clones are found without configuration, also when the
outer repository ignores the clone's directory. A clone that lies deeper inside
an ignored directory has to be named:

    [repos]
    include = ["external/tools/scanner"]

## Run

    [run]
    set = { CI = "1" }
    direct_ignored = true

- `set` sets environment variables, with names replaced in the values. All
  others are passed on as they are.
- `direct_ignored` is explained in `greybox guide run`.
