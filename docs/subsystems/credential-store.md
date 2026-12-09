---
title: Credential store and account identity
type: subsystem
created: 2026-12-01
updated: 2026-12-09
sources:
  - code: src/agy_store.rs
  - code: src/commands/add.rs
  - code: tests/agy_store.rs
verified_at: 5c6aff6
---

# Credential store and account identity

agy and the Antigravity desktop app share one login: a JSON blob in the Windows Credential
Manager generic credential `gemini:antigravity` (`src/agy_store.rs:8`). Switching accounts
means replacing that blob with a saved copy. Saved copies live at
`<data dir>/profiles/<alias>/credentials.json`, byte for byte as agy wrote them.

## Backends

`backend_from_env` (`src/agy_store.rs:108`) picks where the live blob is read and written:

- Windows Credential Manager, target `gemini:antigravity` (default).
- A plain file, when `PAPER_AGY_SWITCH_CREDENTIAL_FILE` is set (`src/agy_store.rs:10`).
  agy only falls back to a file when the keyring times out; tests use this backend too.

## The blob and who it belongs to

The blob is `{"token":{access_token,token_type,refresh_token,expiry,expires_in},"auth_method":"consumer",...}`.
What names the account changed with agy versions (see [[agy-protocol]]):

| agy | account field |
|---|---|
| up to 1.5.12 | `id_token`: a Google JWT carrying `sub` and `email` |
| 1.5.20 | `id_token_email` (plain email) plus `writer_id`; no `id_token` |

`identity_of` (`src/agy_store.rs:128`) reads the email from the JWT when `id_token` is
present, and falls back to `id_token_email`. `same_account` (`src/agy_store.rs:141`)
compares `sub` only when both sides have one, otherwise the email, case-insensitively.
So a new-format live blob (email only) still matches an old-format saved profile.

> ⚠️ Identity is the only link between the live login and a profile. If `identity_of`
> returns no email for a format agy starts writing, nothing errors: `doctor` says
> "not signed in", `list` loses its `*` marker, `switch_to` stops saving the live login
> back into its profile, and `login` cannot match an existing profile. This is exactly
> what agy 1.5.20 caused (fixed in 0.1.6). After every agy update, run `doctor` and check
> the "Live login" line before trusting anything else.

> ⚠️ Never rebuild or normalise a blob on the way into the live store. agy owns the
> format and tolerates older blobs (1.5.20 still signs in with an `id_token`-only blob,
> checked 2026-12-01), but unknown fields such as `writer_id` must survive untouched.
> `apply_refresh` (`src/agy_store.rs:149`) edits only the `token` fields and `id_token`,
> and keeps every other key and the key order.

## Switching

`switch_to` (`src/agy_store.rs:201`):

1. reads the target profile and the live blob;
2. if the live blob is already the target account, saves the fresh live bytes into that
   profile and returns `AlreadyActive` without writing the live store;
3. otherwise saves the live bytes into whichever profile matches the live identity
   (`alias_for`), so the newest refresh token is not lost; when no profile matches, it
   writes the live bytes verbatim to a new file under `<data dir>/recovered/`
   (`store_recovered_blob`), named by UTC timestamp plus a counter, never by account, and
   never over an earlier file. A failed recovery write aborts the switch before the live
   store is touched. The path comes back as `Switched { recovered }`, and
   `announce_switch` (`src/commands/profile.rs:13`) tells the user where it is;
4. writes the target blob and reads it back. On a mismatch it writes the previous live
   blob back and reads again: the error says `previous login restored` or
   `could not restore the previous login`. With no previous live blob it only reports the
   failure, with no further write.

> ⚠️ Step 3 has to happen before step 4. agy rotates refresh tokens, and the live blob
> is the only copy of the newest one. Overwriting it first loses that account's login.

> ⚠️ A file in `recovered/` holds a live refresh token in plain JSON, exactly like a
> profile's `credentials.json`. Nothing deletes these files. No command makes a recovered
> login live again; to keep it, copy the file to `profiles/<alias>/credentials.json`,
> then remove the recovered file.

> ⚠️ A running agy process keeps the account it started with and writes it back into the
> live store when it refreshes (about hourly), undoing a switch. Callers take
> `profile::lock_live_auth()` around live-store writes; `AgyStore` itself does not,
> because that lock lives in the global data dir, and tests use temporary stores
> (`src/agy_store.rs:183`).

## Adding a profile without touching the live login

`add` (`src/commands/add.rs`) runs the Google OAuth flow itself and writes a blob with
both `id_token` and `id_token_email` (`src/commands/add.rs:92`, `src/commands/add.rs:143`),
so old and new agy both read the account.

> ⚠️ `tests/agy_add.rs` asserts the exact bytes of that blob, field order included. A
> change to `Blob` in `src/commands/add.rs` needs that assertion updated deliberately.
