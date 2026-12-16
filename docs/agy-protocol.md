---
title: agy / Cloud Code protocol notes
type: reference
created: 2026-10-22
updated: 2026-12-16
sources:
  - code: src/agy_api.rs
  - code: src/agy_store.rs
  - code: src/agy_usage.rs
  - code: src/cache.rs
verified_at: bef6432
---

# agy / Cloud Code protocol notes

What `paper-agy-switch` relies on when it reads quota. Captured from agy 1.4.4 (2026-10-22), re-checked against agy 1.5.12 (2026-11-19) and agy 1.5.20 (2026-12-01) by pointing
`CLOUD_CODE_URL` at a local recorder, then replaying the same calls with the same token.

## Hosts

| Host | Use |
|---|---|
| `https://daily-cloudcode-pa.googleapis.com` | what the agy CLI talks to |
| `https://cloudcode-pa.googleapis.com` (prod) | what the Antigravity IDE/desktop talks to |

agy reads the base from the `CLOUD_CODE_URL` environment variable when it is set. This tool honours
`PAPER_AGY_SWITCH_CLOUDCODE_URL` the same way, for both quota sources, and `PAPER_AGY_SWITCH_USER_AGENT`
overrides the user agent.

## Calls

All calls are `POST <base>/v1internal:<method>` with `Authorization: Bearer <access token>` and
`Content-Type: application/json`.

| Method | Body |
|---|---|
| `loadCodeAssist` | see below; the response carries `cloudaicompanionProject` and the tier |
| `fetchAvailableModels` | `{"project": <project>}`, or `{}` when there is no project |
| `retrieveUserQuotaSummary` | `{"project": <project>}`, or `{}` when there is no project |

### agy CLI (`[quota] source = "cli"`, default)

- User agent: `antigravity/cli/<agy version> (aidev_client; os_type=<windows|darwin|linux>; arch=<amd64|arm64>; cl=1031873201; auth_method=consumer)`. The `cl` value is the changelist of the fallback agy version (1.5.20; 1.5.12 sent `cl=1024904911`, 1.4.4 sent `cl=1003595037`), so an older agy on PATH now sends a newer `cl`; the daily host accepted all of them.
  `<agy version>` comes from `agy --version` on PATH (cached per process); it falls back to `1.5.20`.
- `loadCodeAssist` body, exactly: `{"metadata":{"ideType":"ANTIGRAVITY"}}`.
- Daily host only. There is no fallback to prod, because prod would silently return the IDE quota.
- A network error or 5xx from `loadCodeAssist` or `fetchAvailableModels` on the last (here, only) host is retried twice, after 200 ms and 600 ms. `retrieveUserQuotaSummary` is not retried.

### Antigravity IDE (`[quota] source = "ide"`)

- User agent: `antigravity/1.20.5 windows/amd64`. Antigravity desktop 2.15.0 still ships the same language server (built 2026-09-18), so this was not re-captured; it still returned quota on 2026-11-19.
- `loadCodeAssist` body: `{"metadata":{"ideName":"antigravity","ideType":"ANTIGRAVITY","ideVersion":"1.20.5","pluginVersion":"<this tool>","platform":"WINDOWS_AMD64","updateChannel":"stable","pluginType":"GEMINI"},"mode":"FULL_ELIGIBILITY_CHECK"}`.
- Prod host first, then daily on a network error, 404 or 5xx (a 429 stops at once).

## `retrieveUserQuotaSummary` response

```json
{"groups":[{"displayName":"Gemini","buckets":[
  {"bucketId":"...","window":"WEEKLY","remainingFraction":0.075,"resetTime":"2026-10-25T00:00:00Z","description":"..."}
]}]}
```

`remainingFraction` is 0..1 (the tool shows it as a percentage). Windows seen: weekly and 5-hour, per group.
A `resetTime` before 2000-01-01 (e.g. `1970-01-01T00:00:00Z`, which `agy usage --json` can report for a window that has not started) is read as no reset time. A model with no `remainingFraction` counts as exhausted only when its `resetTime` is a real one.

## Rate limits (429)

A 429 from any route stops the fetch, with no fallback to another host. The `Retry-After` header, when it is whole seconds, sets a per-account cooldown in `cache.json` (`cooldowns`, keyed like the quota entry). The cooldown lasts that many seconds clamped to 60..3600, or 300 s when the header is missing or an HTTP-date. During the cooldown, quota reads for that account make no network call, even with `--force` or from `auto`. They return the last cached reading whatever its age, or the error "rate limited; retry after <n>s" when there is none. A successful fetch clears the cooldown.

## CLI quota differs from IDE quota

Same account, same token:

| Query | Gemini weekly | Gemini 5h | Claude/GPT weekly | Claude/GPT 5h |
|---|---|---|---|---|
| daily host + CLI user agent (matches `agy -p /usage`) | 0.075 | 0.419 | 0.252 | 1 |
| prod host, any user agent (IDE/desktop quota) | 0.982 | 1 | - | - |
| daily host + IDE user agent | Claude/GPT group only | | | |

So the host (and the CLI user agent on daily) decides which quota comes back. A tool that queries prod shows the
IDE numbers, not what the agy CLI will actually enforce.

## Credentials

- Windows Credential Manager target `gemini:antigravity` (generic credential) holds the login JSON.
  Switching accounts replaces that entry.
- The login JSON is `{"token":{access_token,token_type,refresh_token,expiry,expires_in},"auth_method":"consumer",...}`.
  Up to agy 1.5.12 the account is named by `id_token` (a Google JWT carrying `sub` and `email`). agy 1.5.20
  writes no `id_token`; it writes `id_token_email` (the plain email) and `writer_id` instead, both optional
  (`omitempty`). agy 1.5.20 still signs in with an older blob that has only `id_token` (checked 2026-12-01), so
  this tool reads the email from either field and writes both when `add` creates a profile.
- agy uses a credential file instead of the keyring only when the keyring times out. This tool can read and write
  that file store only when `PAPER_AGY_SWITCH_CREDENTIAL_FILE` points at it; `doctor` names the store in use.
