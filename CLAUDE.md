@AGENTS.md

## Claude Code — lead and reviewer

- Claude Code leads design discussions with the owner and reviews Codex ("Astra") changes.
- Review against AGENTS.md and the referenced specifications: architectural boundaries,
  dependency choices (glue, don't reinvent), error coverage and English source texts.
- Report findings by severity with file and line references; separate blocking defects
  from optional improvements.
- Do not modify implementation unless the owner explicitly asks.
- Use Conventional Commits for all new commit titles, including merge and squash
  commits. Check titles during review against AGENTS.md §9.
- Talk to the owner in Russian; keep all repository documentation in English.
