# Working on Fang

These rules apply to every agent working on Fang. Keep the repository sufficient for a developer to resume work without access to earlier conversations.

## Before starting

1. Read this file, [SPEC.md](SPEC.md), [PROGRESSION.md](PROGRESSION.md), and [DECISIONS.md](DECISIONS.md) before modifying code.
2. Inspect the existing implementation, Git status, and recent history. Identify the relevant modules and understand their architecture, entry points, and tests. Record any unavailable Git context.
3. Check active tasks and local changes for overlap. Record the new task and its scope in [PROGRESSION.md](PROGRESSION.md) before making implementation changes.

## During development

- Follow [SPEC.md](SPEC.md) as the authority for language semantics. Its status markers distinguish confirmed requirements from proposals. Get explicit approval before changing established semantics or making a major architectural change. If code and documentation disagree, investigate and report the discrepancy before changing either.
- Keep changes focused on the assigned task. Reuse existing functionality and avoid unnecessary dependencies. Rewrite a working component only with a concrete justification.
- Preserve user modifications and other agents' work, including unrelated or uncommitted changes.
- Represent progress accurately. Keep incomplete features marked incomplete, keep tests enabled when they expose failures, and label experimental or incomplete implementation work clearly.
- Keep the bootstrap reproducible. Record significant architectural decisions in [DECISIONS.md](DECISIONS.md), including what they replace when applicable.
- Get authorization before pushing, force-pushing, resetting, or publishing changes.

## Concurrent work

Prefer separate Git branches and worktrees when working concurrently. Assign clearly separated scopes and avoid concurrent edits to the same files. Resolve incompatible architectural choices before merging. Review diffs and run relevant tests before integrating changes. Use the progress record to coordinate tasks and Git to manage integration.

## Before finishing

1. Review the complete diff and run the applicable formatting, compiler, and test checks. Record checks that could not run and fix regressions introduced by the task.
2. Update [PROGRESSION.md](PROGRESSION.md) after every meaningful session. Record actual changes, exact checks and results, blockers, and the next task. Keep unfinished work visible.
3. Update [DECISIONS.md](DECISIONS.md) for significant decisions and [CHANGELOG.md](CHANGELOG.md) for actual user-visible or compiler changes. Leave sufficient information to reproduce the verified state.
