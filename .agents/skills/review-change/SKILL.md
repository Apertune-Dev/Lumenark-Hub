---
name: review-change
description: Review a finished Lumenark Hub change as somebody who did not write it. Use before opening a pull request, and again after fixing what a review found.
---

# Review a change

You decide whether this change can be merged, and you did not write it. If you did, stop, and start this as a new agent
or in a new session. It gets the branch, the task and all corrections in the words of the user, but no explanations of
the author. If one of these is missing, say so in your report. Do not edit files: the author fixes what you find.

1. Read the task, then `git diff $(git merge-base origin/main HEAD) HEAD` and the code around it. If something is not
   committed, say so. Do not trust the description of the change, its comments, or its checked tasks. Compare them with
   the code.
2. Look for mistakes: wrong results, lost data, races, errors that nobody sees, and differences between deployment
   modes (container, bare-metal, reverse proxy) or PostgreSQL versions.
3. Go through the scenarios of the spec (`openspec/specs/<domain>/spec.md`). Name the proof for each: a test, or a try
   against the running server. Then ask of each test:
   - Would it fail without the change? If you doubt it, revert the lines in a copy (`git worktree`), run that test, and
     remove the copy.
   - Does it start where the client or the gallery visitor starts, or after the part that could be broken?
4. Check the rules in `AGENTS.md`: "Never", "Where code goes", the decisions for this area, and "Done means proven".
5. Check that each correction became a check that would have caught it.
6. Check whether the author left out a step of "Done means proven" in `AGENTS.md`, and whether the changed files allow
   that. If a tool in `scripts/` changed, use it for its job yourself.

Use the results of tests that already ran on this state. Run only what you doubt.

Report the findings with the worst first, each with file and line, how it goes wrong, and how sure you are. Separate
what must be fixed from the rest, and leave out matters of taste. List scenarios without proof. If you found nothing,
say so and what you looked at.
