# Work log

Append-only. Newest entries at the bottom.

---

## [2026-12-01] setup | docs/ wiki scaffolded

- Categories: concepts - architecture - subsystems - decisions - reference - operations - history
- Baseline commit: `5c6aff6`
- Created: `docs/{CLAUDE,index,log}.md`, `raw/`, 4 `.claude/commands/docs-*`,
  and `.claude/scripts/docs-lint.py`

- Started in grow mode (`--lite`): one page written from the code just changed,
  [[credential-store]] (`src/agy_store.rs`, `src/commands/add.rs`), after the agy 1.5.20
  `id_token_email` fix in `5c6aff6`. The existing `docs/agy-protocol.md` stays where the
  README links it and is listed in the index; nothing was moved.

## [2026-12-16] update | quota reset placeholder and 429 cooldown

- [[agy-protocol]]: resets before 2000 read as none; transient retry on the last host;
  new "Rate limits (429)" section (Retry-After cooldown, stale cache while cooling down).
  Ideas taken from agent-router (MIT), no code copied.
