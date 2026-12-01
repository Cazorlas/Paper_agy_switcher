# paper-agy-switch -- documentation

Google Antigravity (agy CLI and desktop) account switcher: saves several Google logins, shows each account's quota, and swaps the shared login.

This directory is a wiki maintained by an LLM: linked markdown pages, nothing outside the
repository. The rules are in [`CLAUDE.md`](CLAUDE.md).

## Start here

This wiki grows as work touches new areas (`docs-mode: grow` in [`CLAUDE.md`](CLAUDE.md)).

1. [[agy-protocol]] -- how agy talks to Cloud Code, which quota comes back, where the login lives
2. [[credential-store]] -- the shared login blob, account identity, and how switching works

---

## concepts

(none yet)

## architecture

(none yet)

## subsystems

- [[credential-store]] -- live login in `gemini:antigravity`, saved profiles, identity across agy versions, switch order

## decisions

(none yet)

## reference

- [[agy-protocol]] -- Cloud Code hosts, calls, user agents and the quota response (lives at `docs/agy-protocol.md`, linked from the README)

## operations

(none yet)

## history

(none yet)

---

## Using this wiki

```
/docs-sync     right after a deploy or release -- reads only what changed since verified_at
/docs-lint     integrity check (orphans, broken links, broken sources, stale, unverified)
/docs-query    ask the docs. If it is not there, the answer says so
/docs-status   commits not yet reflected, stale pages, recent work
```

Every page carries `verified_at`, the commit it was checked against. Change code, run
`/docs-sync`.
