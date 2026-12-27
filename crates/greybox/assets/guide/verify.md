# Reviewing the work

    greybox verify

It exits with 0 when the mapping held, and with 1 when something needs a look:

- **Uncommitted changes** for each repository, submodules and clones included.
  This list alone is not a problem. Files that were hidden from the sandbox,
  such as the configuration, are listed apart.
- **The mapping does not hold here**: an alias is left in a real file, because
  the agent split or abbreviated it; put the real name there. Or a file that
  `files.replace` lists has moved; correct its path in the configuration.
- **Something that resembles an alias**: the agent wrote an exact alias with
  another separator or letter case, such as `test_nrt_pro` for `nrt-`.
- **A real term inside a longer word**: the agent wrote an ordinary word that
  contains an alias, and it was translated. Restore the word.
- **Changed binary or large files that contain an alias**: these are never
  translated. Generate the file again in the checkout.
- **Noted during the last run**: for example, the agent wrote a real term. Each
  `run` and `mount` starts these notes anew, so verify before you start another.
  If you and the agent saved a file at the same moment, the note says where the
  other version is. `greybox clean` waits until you have dealt with it.
- **A real term occurs in the sandbox**: read the file. Either the agent
  guessed the name, or something told it. Find out what, and extend the
  configuration before the next run. Short terms can also match by chance.
  Downloaded packages are not searched.
- **Made at a hidden path**: such files did not reach the checkout. Copy what
  you need by hand.

`verify` cannot find an alias that the agent changed: "Mysons", "MYSN", an
acronym or a pun. Therefore continue:

1. Read the whole difference in every changed repository. Look for leftovers of
   an alias, and for text or comments that only make sense under the alias.
2. Install dependencies if the agent changed them. The checkout does not have
   what the sandbox installed. Check that new dependencies really exist.
3. Run the project's full checks in the checkout. Results from the sandbox were
   obtained with other names, so snapshots, hashes and sort orders can differ.
   If the agent ran a formatter, look for imports that were only reordered.
4. Compare the result with the task, point by point. Trust the difference over
   the agent's report.
5. Correct small things yourself. For more, run the agent again in the same
   sandbox with a complete new task.

The review is finished when `verify` has nothing to settle or each point has an
explanation, the checks pass, and you have read every changed line.
