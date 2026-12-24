<!--
stelint 0.9.0 wrote this file. Do not change it. `stelint update` writes
it again from the text of the installed stelint. Write the rules of this
project in stelint-project.md.
-->

# Commit messages that stelint checks

This file tells how to write a commit message that passes `stelint commit`.
`stelint-prose.md` gives the rules of the prose. The table `[commit]` of
`.stelint/config.toml` gives the rules of the commit messages of this
project. `stelint-project.md` can give more rules, for example the sections
of a message.

## The format

1. Write the commit title in the format `type(scope)!: subject`. Use a commit
   type of the rule `commit-title`. The commit scope is optional. Write `!`
   only if the change breaks an API.
2. Write the subject as an instruction without a full stop at its end, for
   example `add the commit rules`.
3. Keep the second line empty. Write the message body after it.
4. Write the message body with the rules of `stelint-prose.md`, sections
   "Words", "Sentences" and "Paragraphs and format".
5. If the table `[commit]` gives `required-sections`, write each of these
   headings in the message body.
6. Wrap each line of the message at the column limit of `line-width`.
7. Put the trailers in the last paragraph, one trailer on each line, for
   example `Refs: 12`. Do not write a trailer that the rule `commit-trailer`
   gives in `forbidden`.

## The terms

8. Use the terms of the project dictionaries and of the dictionaries of each
   staged file. `stelint dictionary resolve` gives the dictionaries of the
   files that `git diff --cached --name-only` gives.
9. If the commit adds a term, add it to a dictionary in the same commit.
   Then the commit message can use it.
10. Two dictionaries of the staged files can give the same term for two
    objects. Then use a different term that has one meaning in the two
    dictionaries.

## The check

11. Add the files of the commit to the git index first: `git add`.
12. Write the commit message to a file. Then run `stelint commit <file>`.
13. Correct each diagnostic with the level `error`. Run `stelint commit`
    again until it passes.
14. Commit with `git commit -F <file>`. If the git hook of stelint is
    installed, it checks the commit message again.
15. Do not use `git commit --no-verify`, because then the git hook does not
    check the commit message.
16. If `stelint commit` tells that git removes the Markdown headings, run
    `stelint git-hook install`. Then git keeps the headings.
