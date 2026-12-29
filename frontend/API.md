# Personal Blog Backend — API Documentation

> **Document version**: 0.2 (RESTful unification & security hardening, English only). Source of truth for design: [DESIGN.md](https://github.com/blog-rs/docs/blob/dev/backend/DESIGN.md).
> **Implementation status**: Every endpoint documented below is implemented in `backend/src/api/router.rs`, except
> `GET /groups` (§14), which exists only in the frontend mock server.
> **Machine-readable spec**: [`openapi.json`](https://github.com/blog-rs/blog-rs/blob/dev/backend/openapi.json) is generated from the **actual routes** by utoipa and served at
> `GET /openapi.json` (disabled in production unless dev mode is active). This document is the human-readable companion plus the cross-cutting conventions that the spec cannot express.
>
> All runtime output of this service — API responses, log lines, CLI output, OpenAPI text — is **English only**. No i18n layer is
> planned. Chinese appears only in source-code comments and in the internal design document.

---

## 1. Conventions

### 1.1 Basics

| Item | Value |
|---|---|
| Base path | `/api/v1` |
| Operational endpoints | `/healthz`, `/readyz`, `/robots.txt`, `/openapi.json` (**outside** `/api/v1`; `/openapi.json` returns `404` in `prod`) |
| Request content type | `application/json` (uploads: `multipart/form-data`) |
| Response content type | `application/json; charset=utf-8` |
| Error content type | `application/problem+json` |
| Character encoding | UTF-8 |
| Timestamps | Input: RFC 3339 **with an explicit offset** (e.g. `2026-10-11T15:42:00+08:00`). A bare local time such as `2026-10-11T15:42:00` is rejected — `422` in a JSON body, `400` in a query parameter — with the framework's plain-text message (§1.3) |

### 1.2 Success envelope

Every business endpoint returns the same envelope:

```json
{
  "data": {},
  "meta": {}
}
```

- `data`: a single object, an array, or `null`.
- `meta`: **always present** (`{}` when empty). List endpoints carry pagination data:

```json
{
  "data": [],
  "meta": {
    "page_size": 20,
    "next_cursor": "0000019a2b3c4d5e0192f3c1a0b2c3d4e5f60718293a4b5c",
    "has_more": true
  }
}
```

`next_cursor: null` means the last page has been reached. Cursors are opaque and their layout differs per endpoint (a
16-digit hex sort key followed by a 32-digit hex id, sometimes with a one-letter kind prefix or a `:` separator); pass
them back verbatim.

### 1.3 Errors (RFC 9457 Problem Details)

```json
{
  "type": "https://blog-backend.local/problems/validation-failed",
  "title": "Unprocessable Entity",
  "status": 422,
  "detail": "The request contains invalid fields; see `errors` for details",
  "errors": [
    { "field": "slug", "message": "must contain only lowercase letters, digits and hyphens (length 1-128)" }
  ]
}
```

`instance` is defined but never set, so it does not appear. `errors` is present on validation failures only;
`banned_until` and `ban_reason` on `account-banned` only.

**Security guarantees**

- Internal details (SQL errors, stack frames, filesystem paths) never appear in `detail`. The real cause is written to the
  server log only.
- The rejection reason for `403` is **not** echoed to the client (the body carries a fixed `detail`); it is written to the
  server log at debug level. Permission denials are counted in `blog_permission_denials_total` and logged at warn level
  with the user id, the permission label and the reason.
- **Permission denials return `404` `not-found`**, never `403`: an unauthorised caller cannot tell whether the resource
  exists. `403` is reserved for account-state and policy rejections (banned account, registration closed, unverified
  email, comments disabled, self-demotion / last-administrator protection). A banned account receives `403`
  `account-banned` with optional `banned_until` and `ban_reason` fields so the sign-in page can explain the ban.
- `<`, `>`, `&`, `U+2028` and `U+2029` are escaped as `\uXXXX` in every JSON response, so a JSON body can never break out
  when embedded into an HTML `<script>` context.

**Framework rejections are plain text.** Requests that never reach a handler are answered by the Axum extractor with a
`text/plain` body, not Problem Details: malformed JSON (`400`), valid JSON of the wrong shape (`422`), a missing
`Content-Type: application/json` (`415`), a body over `BLOG_HTTP_BODY_LIMIT_BYTES` (`413`; `POST /media` is the one
endpoint that maps this to Problem Details), an unparseable query string (`400`) and an unparseable path parameter
(`400`). Field values are validated by the handlers themselves and answered with `422 validation-failed` plus `errors`.

**Status code reference**

| Status | `type` suffix | Trigger |
|---|---|---|
| 400 | `bad-request` | Malformed request |
| 401 | `unauthorized` | Not authenticated; expired or invalid token; missing or wrong CSRF token |
| 403 | `forbidden` | Account-state or policy rejection (never a missing permission) |
| 404 | `not-found` | Missing **or not permitted** — the two are deliberately indistinguishable |
| 403 | `two-factor-enrollment-required` | 2FA is mandated by policy but no factor is enrolled yet |
| 403 | `email-verification-required` | Email verification is mandatory and the address is still unverified |
| 404 | `not-found` | Resource does not exist **or is not visible to the caller** (drafts return 404 to non-authors so their existence is not leaked) |
| 405 | `method-not-allowed` | Method not supported (response carries `Allow`; the `exploit_guard` middleware answers `TRACE` and `CONNECT` with the same `405` before routing, without `Allow`) |
| 409 | `conflict` | Concurrent conflict (e.g. two simultaneous bootstrap completions) |
| 410 | `gone` | Bootstrap already completed and no matching setup replay is available |
| 413 | `payload-too-large` | Body or image exceeds the limit |
| 415 | `unsupported-media-type` | Uploaded file type is not whitelisted, or magic bytes mismatch |
| 422 | `validation-failed` | Field validation failed; carries `errors` |
| 429 | `rate-limited` | Rate limit exceeded (response carries `Retry-After`) |
| 500 | `internal-error` | Server fault (details only in the server log) |
| 503 | `service-unavailable` | A dependency is not ready; or the site is not bootstrapped (every endpoint except the allowlist returns 503) |
| 504 | `gateway-timeout` | Request handling timed out (default 30s) |

### 1.4 Authentication

Cookie-based (see DESIGN section 10.10). Outside dev mode all writes require the two browser headers below, including login, setup and refresh. Authenticated writes also require the session cookie and CSRF header unless explicitly exempt.

| Requirement | Detail |
|---|---|
| Access token cookie | `HttpOnly; Secure; SameSite=Strict; Path=/`; lifetime ≤ 15 minutes (`BLOG_ACCESS_TTL_SECS`, default 900) |
| `X-CSRF-Token` header | Value read from the **JS-readable** CSRF cookie (double submit). The token is bound to the session (user + access-token id) and only its hash is stored in Valkey. Every refresh issues a new token, but the previous one is not deleted: it keeps working together with the access token it was issued with, until that token expires (at most 15 minutes). Sign-out deletes the binding at once |
| `Origin` or `Referer` | Must match `BLOG_PUBLIC_BASE_URL`. Referer is used only if Origin is absent. |
| `Sec-Fetch-Site: same-origin` | Required outside dev mode, including for command-line clients |

**Cookie names.** When cookies are `Secure` — the default everywhere except dev mode (`BLOG_COOKIE_SECURE`) — the names carry
a prefix that browsers enforce:

| Purpose | `Secure` on (default) | `Secure` off (dev) | Attributes |
|---|---|---|---|
| Access token | `__Host-access_token` | `access_token` | `HttpOnly; SameSite=Strict; Path=/` |
| CSRF token | `__Host-csrf_token` | `csrf_token` | **not** HttpOnly; `SameSite=Strict; Path=/` |
| Refresh token | `__Secure-refresh_token` | `refresh_token` | `HttpOnly; SameSite=Strict; Path=/api/v1/auth` |
| 2FA challenge | `__Secure-2fa_challenge` | `2fa_challenge` | `HttpOnly; SameSite=Strict; Path=/api/v1/auth`; 5 minutes |

`__Host-` makes the browser reject the cookie unless it is `Secure`, has `Path=/` and has no `Domain`, so a sibling
subdomain can neither forge nor overwrite a session cookie. The refresh and challenge cookies are limited to
`Path=/api/v1/auth` to keep them off every other request, which rules out `__Host-`; they get `__Secure-`, which at least
refuses non-HTTPS origins. A browser discards prefixed cookies that are not `Secure`, hence the unprefixed names in dev.

The server reads **only** the name that matches its configuration; the unprefixed name is never accepted as a fallback.
The unprefixed cookies are expired whenever prefixed ones are issued, so a browser that still holds the old names drops
them. The one-time cost of the rename is that sessions opened before the switch are signed out.

The refresh token cookie is scoped to `Path=/api/v1/auth` and is only sent on refresh requests.

> **Capability boundary (must be understood).** `Origin` and `Sec-Fetch-*` are set by browsers automatically and are absent from
> Postman/curl by default, so casual tool-based probing fails with `403`. However, a tool can set those headers by hand.
> This is therefore **not** a security boundary — it raises the bar and improves observability. The actual access control is
> the cookie plus the CSRF token plus the permission engine.

Protected endpoints are marked `🔒` below, together with the required permission.

### 1.5 Pagination

Paginated endpoints accept `page_size` (1–100) and `cursor`. Omitted sizes use `content.default_page_size` (initially 20). Valid requests above `content.max_page_size` (initially 100) are capped. The response reports the effective size in `meta.page_size`. Pass back `next_cursor` verbatim with the
same filters and ordering. Invalid cursors and out-of-range page sizes return `422`.
Endpoints with configurable ordering accept a whitelisted `sort` value. Pagination uses the ordered fields and the ID as a
tie-breaker when needed. Users, audit logs, media, and alerts accept only `sort=created_at:desc`; any other value returns
`422`. Alerts can be filtered by acknowledgement with `resolved`. Comments are ordered oldest first and are not
sortable. A `page_size` outside 1–100 returns `422`; the site default and cap (`content.default_page_size`,
`content.max_page_size`) are applied afterwards.

### 1.6 Idempotency

Liking an article with `PUT` twice returns `200`. The optional `Idempotency-Key` header applies to `POST /setup`,
`POST /articles`, and `POST /articles/{key}/comments`. Use one key of 1–128 ASCII letters, digits, or `-_.:` per new
operation, and keep the same key and request body when retrying. The first committed `201` result is available for 24 hours.
Validation, authorization, and transient failures do not consume a key.

Article and comment keys are scoped to the authenticated caller and operation. Reusing an active key with a different
body or comment target returns `409`. Authentication, CSRF, and creation permissions are checked on retries.
A completed setup only replays the same sanitized creation result for the same key and request fingerprint, then returns
`410` when the replay window expires. The replay record holds a server-keyed fingerprint and public account metadata.
Response timestamps are rendered in the effective timezone of each request.

### 1.7 Time zones (both representations)

Timestamps are stored in UTC. Responses that contain a timestamp include **both** representations:

| Field | Format | Example |
|---|---|---|
| `published_at` | UTC, RFC 3339 with `Z` | `2026-10-11T07:42:00Z` |
| `published_at_local` | Rendered in the effective zone, with offset | `2026-10-11T15:42:00+08:00` |
| `timezone` | IANA zone used for this rendering | `Asia/Shanghai` |

The effective zone comes from `X-Timezone`, the authenticated user's timezone, the site default, or `UTC`, in that order.
An unknown `X-Timezone` yields `422`. API responses carry `Vary: Cookie, X-Timezone`. For user objects, `timezone` holds
the stored profile preference and `render_timezone` identifies the zone used for the `*_local` fields.

Only the timestamp fields `acknowledged_at`, `completed_at`, `created_at`, `email_verified_at`, `expires_at`,
`last_login_at`, `publish_at`, `published_at` and `updated_at` (also inside nested `user` and `roles` objects) get a
`*_local` sibling; other timestamps, such as `ban.banned_at`, stay UTC. The site default is cached in-process for 30
seconds, so a change to `site.default_timezone` takes effect within that time. The middleware only runs under `/api/v1/`.

### 1.8 Rate limiting

By default the API counts each source IP over a fixed window shared by all instances in Valkey. A `429` response includes `Retry-After`.
The source IP is the connection peer unless `BLOG_TRUSTED_PROXIES` lists the proxy, in which case the rightmost
untrusted `X-Forwarded-For` hop is used.

| Endpoint | Limit |
|---|---|
| `POST /setup` | 5 requests/minute/IP; 10 invalid tokens lock the IP for 15 minutes |
| `POST /users` | 10 requests/minute/IP by the middleware; when registration is enabled the handler counts the same bucket again, so each request consumes two of the ten and the effective limit is 5 (registration itself is switched off by default and returns `403` when off) |
| `POST /auth/sessions` | 30 requests/minute/IP; failed logins are counted separately, see below |
| `POST /auth/2fa/challenges` | 30 requests/minute/IP; 5 attempts per challenge; 15 per 5 minutes per account |
| `POST /auth/2fa/email-codes` | 10 requests/minute/IP; 1 per 60 seconds and 5 per hour per account |
| `POST /auth/email-verifications` | 10 requests/minute/IP; 3 per hour per account |
| `PUT /auth/sessions/current`, `DELETE /auth/sessions/current`, `DELETE /auth/sessions`, `POST`/`PUT`/`DELETE /auth/2fa/totp`, `POST /auth/2fa/recovery-codes`, `PUT /auth/email-verifications` | 30 requests/minute/IP per route |
| `POST /articles/{key}/views` | 60 requests/minute/IP |
| `GET` and `HEAD` on `/media/{id}` | 120 requests/minute/IP across media |
| Any other write under `/api/v1/` | 60 requests/minute/IP |
| `GET` and `HEAD` on `/articles`, `/categories`, `/pages` (and their sub-paths) | 240 requests/minute/IP |

**Automated builds** can use a separate, finite read quota. Configure the same `BLOG_CI_TOKEN_SHA256` and
`BLOG_CI_READS_PER_MINUTE` on the gateway and API. The digest is the lowercase SHA-256 hex digest of the
64 ASCII hex characters in the random `BLOG_CI_TOKEN`, with no trailing newline. An empty digest disables this mode.
The default is 1,200 reads per minute and the range is 1–60,000. The gateway counts per process. The API counts
all clients of the same credential together in Valkey. Normal visitors and signed-in users, including `root`,
keep their existing limits. The gateway also checks blocked agents and request paths.

A build may send a single `X-Blog-CI-Token` header on sessionless `GET` requests to `/settings`, `/categories`,
`/articles`, `/articles/{key}`, `/pages` and `/pages/{slug}`. It grants only the public response and never creates
a user session. Requests with a wrong token, a cookie, an Authorization header, a write method or an unlisted
path are rejected with `403` and still count toward visitor limits. Exhausted budgets return `429`.
No credential is needed for ordinary public access. Keep the raw token on the build runner and use HTTPS.
Local tests may use plain HTTP on loopback.

**Failed logins** are counted at two levels for 15 minutes (`auth:fail:{username}` and `auth:fail:{username}:src:{ip}`):
10 failures for one account from one IP, or 50 for one account from any number of IPs, return `429` with
`Retry-After: 900`. Counting per account alone would let anyone who knows a username lock that account; counting per IP
alone would let a botnet keep guessing. A successful login clears both counters. The check runs before the database is
touched, and a username that does not match the username format is rejected without being counted.

An expired, exhausted, or already consumed 2FA challenge returns `401` and requires a new sign-in.

If Valkey is unavailable the limiter fails closed and the request is rejected with `500`.

---

## 2. Permission quick reference

Content permissions are stored **per user** as a JSONB matrix of hex bitmasks:

```json
{
  "post":    { "own": "F", "other": "1" },
  "comment": { "own": "F", "other": "1" }
}
```

Bit values: `1` read, `2` create, `4` update (publishing, archiving and scheduling count as update), `8` delete.
`own` applies to resources the actor created, `other` to everyone else's. Bits combine, e.g. `F` = read + create + update +
delete, `3` = read + create, `7` = read + create + update.

| Action | Requirement |
|---|---|
| Create an article | `post.own` has `2` |
| Update / publish / archive / schedule an article | `post.own` (own article) or `post.other` (someone else's) has `4` |
| Delete an article | `post.own` / `post.other` has `8` |
| Create a comment | `comment.own` has `2`; commenting on someone else's article needs `post.other` read (`1`); replying to someone else's comment needs `comment.other` read (`1`) |
| Delete a comment | `comment.own` or `comment.other` has `8` |
| Read unpublished articles | `post.own` read (1) for own articles, `post.other` update (4) for other authors, or admin |

`GET /users/me` returns the matrix plus `is_admin`. Users with `is_admin = true` bypass every content bit and own all
administration endpoints: user management, site settings, audit, alerts, pages, categories and content approval. For
media they may list and delete every file; listing and uploading also accept the `post.own` create bit, and a user may
always delete their own uploads. There are no `page:*`, `category:*`, `setting:*`, `like:*` or `bookmark:*` permissions.

**Admin invariants** (permission violations are `404`; the self/last-admin business rules are `403`; all write an audit
record): nobody can demote, ban or delete themselves;
the last active administrator cannot be demoted, banned or deleted; every access change is written to the audit log.

---

## 3. Operational endpoints

### `GET /healthz` ✅ implemented

Liveness probe. Does **not** touch any external dependency. Always `200`.

```json
{ "data": { "status": "ok" }, "meta": {} }
```

### `GET /readyz` ✅ implemented

Probes PostgreSQL and Valkey. Both reachable → `200`; otherwise → `503`.

```json
{
  "data": {
    "status": "ready",
    "dependencies": { "postgresql": "up", "valkey": "up" },
    "uptime_secs": 128
  },
  "meta": {}
}
```

When a dependency is down:

```json
{
  "type": "https://blog-backend.local/problems/not-ready",
  "title": "Service Unavailable",
  "status": 503,
  "detail": "The service is temporarily unavailable: dependency probe failed",
  "dependencies": { "postgresql": "up", "valkey": "down" }
}
```

### Private monitoring listeners

The public gateway and the application HTTP listener do not serve metrics. Set `BLOG_METRICS_BIND` on the
backend and `BLOG_GATEWAY_METRICS_BIND` on the gateway to listen on separate private ports. Both listeners
are disabled by default and have a dedicated `GET /metrics` endpoint in Prometheus text format.

Send one `Authorization: Bearer <BLOG_METRICS_TOKEN>` header. The backend also accepts a single
`X-Metrics-Token` header for existing clients. Missing, incorrect or ambiguous credentials return `401`.
The gateway always requires the token. The backend allows anonymous requests only on loopback, with an
additional explicit `BLOG_METRICS_ALLOW_UNAUTHENTICATED=true` required in production.

The [monitoring guide](../../monitoring/README.md) covers the independent dependency probes, traffic,
authentication, authorization, scheduled tasks, database pool, EOL snapshots, alerts and dashboard.

### `GET /robots.txt` ✅ implemented

Returns `User-agent: *\nDisallow: /\n` (`text/plain; charset=utf-8`). All non-feed backend responses also carry
`X-Robots-Tag: noindex, nofollow, noarchive, nosnippet, noimageindex` so search engines never index backend endpoints.
The backend also rejects requests identifying as `ClaudeBot`, `Claude-User`, `Claude-SearchBot`, `Claude-Web`
or `anthropic-ai` with HTTP 403, except for GET and HEAD requests to `/robots.txt`. In addition, all IP ranges
published in Anthropic's official crawler list (`https://claude.com/crawling/bots.json`), plus any extra
CIDRs/IPs configured via `BLOG_BLOCKED_IPS`, are unconditionally rejected with HTTP 403 across all endpoints
regardless of `User-Agent`. This applies even when the backend is reached directly.

### `GET /openapi.json` ✅ implemented

The OpenAPI 3.1 document, generated by utoipa from the same route definitions used at runtime. Served in non-production
environments (and dev mode); returns `404` in production to prevent automated schema enumeration.

---

## 4. Bootstrap

While the site is not bootstrapped, **every** endpoint except `/healthz`, `/readyz`, `/robots.txt`,
`/openapi.json`, `GET /api/v1/setup` and `POST /api/v1/setup` returns `503`.

### `GET /setup`

```json
{ "data": { "setup_completed": false, "setup_available": true }, "meta": {} }
```

### `POST /setup`

Creates the single site-wide `root` account. Requires the bootstrap token.

**Request**

```json
{
  "token": "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
  "username": "admin",
  "email": "admin@example.com",
  "password": "correct horse battery staple"
}
```

**Response** `201`

```json
{
  "data": { "user_id": "0192f3c1-...", "username": "admin", "group": "root" },
  "meta": {}
}
```

A missing or incorrect token returns `401`, and repeated failures can return `429`. The account is created with
`is_admin = true`, the full content matrix and a verified email address, and is validated by the same username, email
and password rules as registration. When two setup requests compete,
only one creates the root account. A losing request that reached the transaction returns `409`; after setup, requests
return `410` unless they qualify for the exact keyed replay described in §1.6.

**Obtaining the token** (two ways, see DESIGN section 9.3): read the file at `$BOOTSTRAP_TOKEN_FILE` (default
`./run/bootstrap-token`, mode `0600`), or take it from stdout at startup — it is printed on every rotation unless
`BOOTSTRAP_LOG_TOKEN=false`. It is 32 CSPRNG bytes in Base32, rotates every `BOOTSTRAP_ROTATE_SECS` (default 300)
seconds, and the previous value is invalidated immediately. The file is removed and rotation stops once setup completes.

---

## 5. Authentication & Sessions `/auth`

### `POST /users`

Public self-registration, governed by `registration.enabled` (default off). The default group is taken from
`registration.default_group` (`reader` or `member`).

**Request**

```json
{ "username": "alice", "email": "alice@example.com", "password": "a-long-enough-passphrase" }
```

**Response** `201`

```json
{ "data": { "user_id": "...", "group": "reader", "email_verification_required": false }, "meta": {} }
```

**Rules**: password 12 characters to 4096 bytes (UTF-8) plus a weak-password blocklist; username matches
`^[a-z0-9_-]{3,32}$` and is case-insensitively unique. If `registration.require_email_verification` is true **and** email delivery is configured, a
verification email is sent and `email_verification_required` is `true`; otherwise the address is marked verified
immediately.

### `POST /auth/sessions`

Creates a new session (log in).

**Request**: `{ "username": "alice", "password": "..." }`

**Case A — no 2FA required** `200`. Sets the access, refresh and CSRF cookies (names per §1.4 — prefixed when `Secure`):

```json
{
  "data": {
    "status": "authenticated",
    "user": { "id": "...", "username": "alice", "group": "reader" },
    "csrf_token": "...",
    "expires_in": 900
  },
  "meta": {}
}
```

**Case B — 2FA required** `200`. **No session cookies** are issued; only the 5-minute challenge cookie
(`__Secure-2fa_challenge`, `2fa_challenge` in dev):

```json
{ "data": { "status": "2fa_required", "challenge_id": "...", "methods": ["totp", "recovery_code"] }, "meta": {} }
```

**Case C — 2FA mandated but nothing enrolled** `200`:

```json
{ "data": { "status": "2fa_enrollment_required", "user": { "id": "..." } }, "meta": {} }
```

In this state the session may only call `POST`/`PUT`/`DELETE /auth/2fa/totp`, `PUT`/`DELETE /auth/sessions/current`,
`DELETE /auth/sessions`, `GET /users/me`, `POST /articles/{key}/views`, and `GET` on `/articles`, `/pages`,
`/categories`, `/settings` and `/media/{id}`; everything else returns `403 two-factor-enrollment-required`.

The policy is `BLOG_2FA_POLICY` (`off`, `admins` or `all`, default `admins`); `admins` applies to accounts with
`is_admin = true`. Group labels are display metadata and do **not** decide whether two-factor authentication is required.

**Security**: whether or not the account exists, a failed login returns the same body, and a password longer than 4096
bytes is rejected without being hashed:

```json
{
  "type": "https://blog-backend.local/problems/unauthorized",
  "title": "Unauthorized",
  "status": 401,
  "detail": "Invalid username or password"
}
```

### `PUT /auth/sessions/current`

Exchanges the refresh cookie (`__Secure-refresh_token`, `refresh_token` in dev) for a fresh session, and issues a new
CSRF token with it. **One-time rotation**: the old refresh token is invalidated immediately. If an already-used token is
presented again it is treated as a leak: **every session issued under the same session version — the successor included
— is revoked**, the user's session version is bumped so outstanding access tokens stop working, an `auth.refresh_reuse`
audit record is written, and the caller receives `401`. Concurrent use of the same token counts as replay. Sessions
created after a later sign-out-everywhere or password change are left alone. No CSRF token is required: the refresh
cookie is the credential, and it is scoped to `/api/v1/auth`.

Each refresh token records the `users.session_version` it was issued under. After a password change, global session deletion, or ban
bumps that version, presenting the old refresh token returns `401` (it is not treated as reuse, so it cannot revoke newer
sessions). A refresh token revoked by deleting the session is likewise rejected without triggering the reuse alarm.

### `DELETE /auth/sessions/current` 🔒

Revokes the current refresh token and clears all authentication cookies (`204 No Content`). The session's CSRF binding is
deleted, so state-changing calls fail at once with `401`; the stateless access token itself stays valid for read-only
calls until its short expiry. Use `DELETE /auth/sessions` or a password change when immediate access-token invalidation
is required.

### `DELETE /auth/sessions` 🔒

Revokes every session of the user ("sign out everywhere"), including already-issued access tokens: the user's session
version is incremented and refresh tokens are removed. The caller must authenticate again. The response is
`200 { "data": { "revoked_sessions": 2 }, "meta": {} }`; the caller's own cookies are cleared as well.

---

## 6. Two-factor authentication `/auth/2fa`

### `POST /auth/2fa/totp` 🔒

Requires `X-CSRF-Token`. Generates a pending TOTP secret (sealed at rest by the server, kept in Valkey for 10 minutes).
This response is the only time the plaintext secret is ever returned.

```json
{
  "data": {
    "secret": "JBSWY3DPEHPK3PXP",
    "otpauth_uri": "otpauth://totp/Blog:alice?secret=JBSWY3DPEHPK3PXP&issuer=Blog&algorithm=SHA1&digits=6&period=30",
    "issuer": "Blog",
    "account": "alice"
  },
  "meta": {}
}
```

### `PUT /auth/2fa/totp` 🔒

**Request**: `{ "code": "123456" }` — one valid TOTP code confirms enrolment. The code used here is not recorded as
spent, so it can still be used once for a sign-in or a management action inside its window.

**Response** `200`: 10 recovery codes of 16 Base32 characters, returned exactly once (only hashes are stored). The
`otpauth` issuer is the fixed string `Blog`.

```json
{ "data": { "enabled": true, "recovery_codes": ["JBSWY3DPEHPK3PXP", "..."] }, "meta": {} }
```

### `DELETE /auth/2fa/totp` 🔒

Requires the password plus a current TOTP or recovery code. A TOTP code is single-use: once it has been accepted
anywhere — sign-in, disable, or regenerate — the same code is refused for the rest of its window (see below). Accounts that the configured policy requires to use two-factor
authentication (the `admins` policy covers accounts with `is_admin = true`) **cannot** disable it → `403`. A wrong password
returns `401`; success returns `200 { "data": { "enabled": false }, "meta": {} }`, also when no factor was enrolled.

### `POST /auth/2fa/challenges`

Second stage. Uses the challenge cookie (`__Secure-2fa_challenge`, `2fa_challenge` in dev); an access token is not
required. `trust_device` is accepted and ignored — trusted devices are not stored.

**Request**: `{ "method": "totp", "code": "123456", "trust_device": false }`

**Response** `200`: sets the real session cookies. `method` may be `totp`, `email` or `recovery_code` (`email` cannot
succeed in this build, see below). A wrong code, a code that was already used, or an unknown method all return the same
`401 Invalid authentication code`. Every attempt uses up one of the challenge's 5 attempts, successful or not; after the
fifth the challenge is gone. A missing, expired, exhausted or already consumed challenge cookie returns `401`; the 16th
attempt against one account within 5 minutes returns `429` (and still costs that challenge an attempt).

**TOTP codes are single-use.** A code is accepted only if it is valid for the current 30-second step or the one before
or after it, and the server remembers the hash of each accepted code for 90 seconds (Valkey key
`auth:totp-used:{user_id}:{sha256(code)}`). A second use of the same code inside that window is rejected. Email codes
and recovery codes are single-use by construction; this puts TOTP on the same footing, so a code seen over the
shoulder, in a proxy log, or in a phishing page cannot be replayed.

### `POST /auth/2fa/email-codes`

**Not usable in this build.** `user_two_factor.email_enabled` defaults to `false` and no endpoint or migration ever sets
it, so for real accounts this endpoint always answers `403 Email verification is unavailable for this challenge`,
`email` never appears in the login `methods` list, and `method: "email"` can never verify. (The frontend mock server
does return success.) The rest of this paragraph describes the implemented path, which only runs for an account whose
flag is set in the database: the code is sent to the address of the account behind the pending challenge, **only when
email delivery is configured** (`503 Email delivery is not configured` otherwise) and only when that account has TOTP
confirmed and email 2FA enabled (`403` otherwise). The code is 6 digits, only its hash is stored in Valkey, and the TTL
is 5 minutes — it lives and dies with its challenge, which allows 5 attempts. A delivery failure returns
`503 Email delivery is unavailable`; the SMTP error itself is written to the server log only.

### `POST /auth/2fa/recovery-codes` 🔒

Regenerates recovery codes. Requires the password plus a current, not-yet-used TOTP or recovery code. All previous
recovery codes are invalidated, and a recovery code used here is consumed. Returns `400` when two-factor authentication
is not enabled.

**Request**: `{ "password": "...", "code": "123456" }`

---

## 7. Email verification `/auth/email-verifications`

### `PUT /auth/email-verifications`

**Request**: `{ "token": "..." }`. The token is 32 CSPRNG bytes; only its SHA-256 hash is stored, with a 24-hour TTL, and it
is single-use.

### `POST /auth/email-verifications` 🔒

Sends (or resends) a verification email. 3 per hour per account. Returns `503 Email delivery is not configured` when
email delivery is not configured, and `503 Email delivery is unavailable` when the mail server rejects the message
(the SMTP error goes to the server log only).

**Restrictions while unverified** (enforced): the user can sign in and read, but **cannot** create a comment, `PUT` a
like, `PUT` a bookmark, or publish an article (`PUT /articles/{id}/status` with `published`). Those endpoints return
`403` with `type=.../email-verification-required`. Removing a like or bookmark, archiving, scheduling, approving and
rejecting do not require a verified address. Accounts created while verification is off — and the bootstrap `root`
account — are marked verified at once.

---

## 8. Pages `/pages`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/pages` | Public for published pages; drafts: administrator | ✅ |
| POST | `/pages` | Administrator (CSRF) | ✅ |
| GET | `/pages/{slug}` | Public for published pages; drafts: administrator | ✅ |
| PATCH | `/pages/{slug}` | Administrator (CSRF) | ✅ |
| DELETE | `/pages/{slug}` | Administrator (CSRF) | ✅ |

**Page object**

```json
{
  "id": "0192f3c1-...",
  "slug": "about",
  "title": "About me",
  "content_md": "# About me\n\nOnly Markdown source is stored, never rendered HTML.",
  "status": "published",
  "published_at": "2026-10-11T07:42:00Z",
  "published_at_local": "2026-10-11T15:42:00+08:00",
  "timezone": "Asia/Shanghai",
  "author": { "id": "0192f3c1-...", "username": "admin", "display_name": "Site owner" },
  "created_at": "2026-10-01T02:00:00Z",
  "updated_at": "2026-10-11T07:42:00Z"
}
```

`GET /pages` supports `page_size`, `cursor`, and `status`. Published pages come first, ordered by publication time, newest
first; drafts follow, ordered by creation time, newest first. Only administrators see drafts, in the list and in
`GET /pages/{slug}` (everyone else gets `404`).

`POST` and `PATCH` take `{ "title", "content_md", "slug"?, "status"? }`: `title` and `content_md` are required on both,
so a `PATCH` replaces them rather than merging. `status` accepts `draft` or `published` (anything else `422`); a new page
starts as `draft` unless `published` is requested. `DELETE` soft-deletes the page and returns
`200 { "deleted": true }`. Writes are audited (`page.created`, `page.updated`, `page.deleted`). The `author` field is
`null` in `POST` and `PATCH` responses.

**Slug changes**: when `PATCH` supplies a new `slug`, the old value is recorded in `slug_history`. Requests for an old slug
return `301 Location: /api/v1/pages/{new_slug}` only for published pages. Missing and hidden targets return `404`.

---

## 9. Categories `/categories`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/categories` | Public | ✅ |
| POST | `/categories` | Administrator (CSRF) | ✅ |
| GET | `/categories/{key}` | Public (`{key}` = slug or UUID) | ✅ |
| PATCH | `/categories/{id}` | Administrator (CSRF); UUID only | ✅ |
| DELETE | `/categories/{id}` | Administrator (CSRF); UUID only | ✅ |

```json
{
  "id": "0192f3c1-...",
  "slug": "rust",
  "name": "Rust",
  "description": "Articles about Rust",
  "parent_id": null,
  "article_count": 12,
  "created_at": "2026-09-01T00:00:00Z",
  "updated_at": "2026-10-01T00:00:00Z"
}
```

**Hierarchy**: `parent_id` supports at most two levels (a parent must itself be top level); a deeper parent is rejected
by the database trigger `categories_depth_guard` and surfaces as `422` on field `parent_id`. **Deleting** a category
soft-deletes it, sets its articles' `category_id` to null and its children's `parent_id` to null, and returns
`200 { "deleted": true }`; articles are not deleted. `GET /categories` supports `page_size` and `cursor`, ordered by
name, then ID. `POST` and `PATCH` take `{ "name", "slug"?, "description"?, "parent_id"? }` (name 1–64 characters,
description at most 500); a `PATCH` that omits `description` or `parent_id` keeps the current value, and `null` does not
clear them. `article_count` counts published, non-deleted articles only. A category slug is not versioned: renaming it
records nothing in `slug_history`, so the old slug returns `404`.

---

## 10. Articles `/articles`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/articles` | Public (see visibility below) | ✅ |
| POST | `/articles` | `post.own` create (2), CSRF | ✅ |
| GET | `/articles/{key}` | Public (see visibility below); `{key}` = slug or UUID | ✅ |
| POST | `/articles/{key}/views` | Public article; `{key}` = slug or UUID | ✅ |
| PATCH | `/articles/{slug}` | `post.own`/`post.other` update (4), CSRF; slug only | ✅ |
| DELETE | `/articles/{slug}` | `post.own`/`post.other` delete (8), CSRF; slug only | ✅ |
| PUT | `/articles/{id}/status` | `post.own`/`post.other` update (4), CSRF; UUID only; `approved`/`rejected` are administrator-only | ✅ |

**Article object**

```json
{
  "id": "0192f3c1-...",
  "slug": "hello-world",
  "title": "Hello World",
  "summary": "The first article",
  "content_md": "# Hello\n\nMarkdown source.",
  "reading_minutes": 1,
  "locale": "en",
  "status": "scheduled",
  "category": { "id": "...", "slug": "rust", "name": "Rust" },
  "author": { "id": "...", "username": "admin" },
  "published_at": null,
  "published_at_local": null,
  "publish_at": "2026-11-01T00:00:00Z",
  "publish_at_local": "2026-11-01T08:00:00+08:00",
  "timezone": "Asia/Shanghai",
  "view_count": 0,
  "allow_comment": true,
  "require_comment_approval": "inherit",
  "created_at": "2026-10-01T00:00:00Z",
  "updated_at": "2026-10-01T00:00:00Z"
}
```

The detail response adds `can_edit` (whether the caller may update the article); list responses omit `content_md`.
`require_comment_approval` is returned as `inherit`, `required` or `not_required`; `on` and `off` are accepted as input.

When no slug is provided, articles, pages and categories derive one from the title or name: ASCII letters and digits are
lowercased, everything between them collapses to a single hyphen, and the result is cut to 128 characters. A title with
no ASCII letters or digits — a purely Chinese one, for example — gets a generated `post-<uuid>` slug; an empty title is
rejected with `422`. Titles are 1–200 characters, summaries at most 500 and Markdown at most 500,000. An unknown
category reference returns `422`. Page status accepts `draft` and `published`; article status accepts `draft`, `pending`,
`scheduled`, `published` and `archived`.

New article slugs and changed article slugs that parse as UUIDs return `422`. Auto-generated UUID-shaped
slugs receive a `post-` prefix. For older data, reads, comments and view reports resolve a real article ID
first, then fall back to the literal slug if that ID does not exist. Renaming an article changes the
write URL immediately. An old slug may redirect on GET, but PATCH always needs the current slug.

`PATCH /articles/{slug}` preserves omitted fields. Send `null` for `summary` or `category_id` to clear it.
Publishing an already published article preserves its original publication time.

**State machine**: `draft → scheduled` (with `publish_at`, which must be in the future), `scheduled → published`
(automatically when due, or manually), `published ⇄ archived`; `archived → published` republishes. Publishing sets
`published_at` to the earlier of the article's existing `published_at` or `publish_at` and the current time (a draft
has neither, so it gets the current time) and clears `publish_at`: a scheduled article published ahead of time is
public at once, a past-due one keeps its scheduled time as `published_at`. Repeated publish or archive calls preserve
the state and add no duplicate audit event. Archiving an article that is neither published nor already archived
returns `409`. **Cancelling a schedule
(`scheduled → draft`) is not exposed**: the service implements it, but no endpoint calls it. `PUT /articles/{id}/status`
accepts `published`, `archived`, `scheduled`, `approved` and `rejected`; any other value returns `422`, and `scheduled`
without `publish_at` returns `422` on that field. The response is `{ "status": "published" | "archived" | "draft" |
"scheduled", "publish_at"? }`. `published` requires a verified email address (`403` otherwise); `approved` and `rejected`
require `is_admin`.

With `content.post_requires_approval` enabled, articles created by non-admins start in `pending` (the creation body has
no `status` field). Use `PUT /articles/{id}/status` with `approved` (publish) or `rejected` (return to draft) as an
administrator. Authors cannot approve their own articles (`422`). Direct publication or scheduling of a pending article
returns `409`. While approval is required, non-admins cannot publish or schedule a draft, including a rejected
submission; administrators can. `approved` moves `pending` or `draft` to `published`; `rejected` only acts on `pending`.
A review in any other state returns `409`. Both actions accept optional `expected_status`. Send
`{"status":"approved","expected_status":"pending"}` when acting on a pending submission in the review queue.
The API checks the author and current state under a row lock and rejects a stale decision with `409`.
A successful response contains the stored state. Only completed transitions write a success event, with
the before and after states, in the same transaction.

**Visibility** applies to lists, searches, details, comments and old slugs. Unpublished articles require
`post.own` read for the author, `post.other` update for other users, or administrator access. Ordinary readers
cannot see other authors' drafts. Hidden articles are omitted from lists and return 404 without a redirect. Lists, details,
comments, view counts, category counts and XML feeds use PostgreSQL time. A due scheduled article reads
as `published` immediately, with the scheduled time in `published_at` and `publish_at` set to null.
A future publication remains hidden until its deadline, even when the web server clock differs.

**Scheduled publishing**: a background job runs at startup and then every 30 seconds and publishes anything with
`publish_at <= now()`. Articles whose deadline passed while the service was down are published on the next scan after
restart. There is **no distributed lock**: every instance runs the scan, and the conditional
`UPDATE … WHERE status = 'scheduled' AND publish_at <= now()` makes that safe, because a row is published exactly once.
No audit record is written for a scheduled publication. The same loop purges expired idempotency records.

`GET /articles` returns summaries with `reading_minutes`, estimated from Markdown when an article is written. Fetch the
article detail for `content_md`. The article's `locale` records its actual language (`zh-CN` or `en`). Existing articles
and new requests that omit the field use `zh-CN`; updates that omit it keep the current language.

The list accepts `page_size`, `cursor`, `category_id`, `author_id`, `status`, and `q`. Supported sorts are
`published_at:desc`, `created_at:desc`, `updated_at:desc`, and `view_count:desc`. The case-insensitive search term `q`
matches a literal substring in the title or Markdown. The query uses bound values and PostgreSQL trigram indexes.

`POST /articles/{key}/views` records a reported browser visit to a public article and returns the updated `data.view_count`.
Static builds and detail `GET` requests do not increment it. The count measures reported visits from browsers with
JavaScript enabled. The endpoint accepts anonymous requests. A 60-second Valkey window groups repeated reports
for the same article by signed-in user or, for anonymous visitors, a hash of client IP and user agent. Visitors
behind the same proxy can share a counter. Counting continues without deduplication if Valkey is unavailable.

---

## 11. Comments `/comments`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/articles/{key}/comments` | Public (the article must be visible to the caller) | ✅ |
| POST | `/articles/{key}/comments` | `comment.own` create (2), CSRF, verified email; plus `post.other` read / `comment.other` read when targeting others | ✅ |
| GET | `/comments?status=pending` | Administrator; pending comments only | ✅ |
| PATCH | `/comments/{id}` | Administrator (CSRF; `{"status": "visible" \| "rejected"}`) | ✅ |
| DELETE | `/comments/{id}` | `comment.own`/`comment.other` delete (8), CSRF | ✅ |

The article comment list and the pending moderation queue accept `page_size` and `cursor`. Both are ordered by creation
time and ID, oldest first. The queue returns only `pending` comments; `status` may be omitted or `pending`, any other
value returns `422`. The article list shows `visible` comments plus the caller's own `pending` ones, and hides replies
whose parent is not visible; administrators see every non-deleted comment. Article comment lists are sent with
`Cache-Control: private, no-store`.

New comments require a publicly visible article, even for administrators. Hidden articles return `404`.

**Create a comment**

```json
{ "content_md": "Great write-up!", "parent_id": null }
```

**Comment object**

```json
{
  "id": "0192f3c1-...",
  "article_id": "0192f3c1-...",
  "parent_id": null,
  "depth": 0,
  "content_md": "Great write-up!",
  "status": "visible",
  "author": { "id": "...", "username": "alice", "display_name": "Alice" },
  "created_at": "2026-10-11T08:00:00Z",
  "created_at_local": "2026-10-11T16:00:00+08:00",
  "timezone": "Asia/Shanghai"
}
```

**Rules**

- Maximum depth is **2 levels** (a top-level comment plus one reply). `parent_id` must reference a top-level comment on the
  same article, otherwise `422`.
- When the article has `allow_comment = false`, creation returns `403`.
- **Moderation**: the site switch `comment.moderation_enabled` defaults to `false`, meaning comments become `visible`
  immediately. When enabled, a new comment starts as `pending`; **the commenter can see their own pending comment** (flagged
  `pending`) while nobody else can. Replies under a `pending` parent are never visible. An article can override the switch
  with `require_comment_approval` (`required` / `not_required`; `inherit` follows the switch). **Only administrators
  moderate** (`PATCH /comments/{id}`), and only administrators bypass moderation: their comments are `visible`
  immediately. A reply can only target a `visible` top-level comment.
- Comment bodies are 1–10,000 characters after trimming; creating a comment requires a verified email address.
- Comment bodies are stored as raw Markdown. A `<script>` tag is acceptable as text because the rendering layer is
  responsible for whitelist sanitisation; consequently the comment endpoint never returns a 5xx merely because the payload
  looks like an attack.

`PATCH /comments/{id}` accepts `visible` or `approved` (stored as `visible`) and `rejected` or `hidden` (stored as
`hidden`); anything else returns `422`. Stored statuses are `pending`, `visible`, `hidden` and `deleted`; responses map
`hidden` and `deleted` to `rejected`. `DELETE /comments/{id}` soft-deletes the comment and returns
`200 { "deleted": true }`. Comments are audited (`comment.created`, `comment.approved`, `comment.rejected`,
`comment.deleted`).

---

## 12. Likes and bookmarks

| Method | Path | Permission | Status |
|---|---|---|---|
| PUT | `/articles/{id}/like` | Authenticated (CSRF; verified email) | ✅ |
| DELETE | `/articles/{id}/like` | Authenticated (CSRF) | ✅ |
| PUT | `/articles/{id}/bookmark` | Authenticated (CSRF; verified email) | ✅ |
| DELETE | `/articles/{id}/bookmark` | Authenticated (CSRF) | ✅ |
| GET | `/users/me/bookmarks` | Authenticated | ✅ |

There are no `like:*` or `bookmark:*` permissions: any signed-in user may use these endpoints, and they are not
restricted to articles the caller can otherwise see. All four writes return `200` with a JSON body; repeating a `PUT` or
deleting a missing interaction is a no-op that still returns `200`.

```json
{ "data": { "article_id": "...", "liked": true, "like_count": 42 }, "meta": {} }
{ "data": { "article_id": "...", "bookmarked": true }, "meta": {} }
```

The bookmarks list returns an array of article IDs, newest bookmark first. It accepts `page_size` (1–100, subject to the
site default and cap) and the previous page's `next_cursor`.

A like or bookmark on an article id that does not exist, or that has been soft-deleted, returns `404` `not-found` and
writes nothing. The four endpoints never check whether the article is visible to the caller, so a `404` here means
"no such article", not "not permitted". `DELETE` on a missing interaction is still a `200` no-op.

---

## 13. Users `/users`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/users/me` | Authenticated | ✅ |
| PATCH | `/users/me` | Authenticated (CSRF) | ✅ |
| PUT | `/users/me/password` | Authenticated (CSRF, current password required) | ✅ |
| GET | `/users` | Administrator | ✅ |
| GET | `/users/{id}` | Administrator, or the user themselves | ✅ |
| PATCH | `/users/{id}` | Administrator, or the user themselves (CSRF) | ✅ |
| DELETE | `/users/{id}` | Administrator (CSRF) | ✅ |
| PUT | `/users/{id}/group` | Administrator (CSRF; label only) | ✅ |
| PUT | `/users/{id}/permissions` | Administrator (CSRF) | ✅ |
| PUT | `/users/{id}/admin` | Administrator (CSRF) | ✅ |
| PUT | `/users/{id}/ban` | Administrator (CSRF) | ✅ |
| DELETE | `/users/{id}/ban` | Administrator (CSRF) | ✅ |

**User object** (`password_hash` is **never** included)

```json
{
  "id": "0192f3c1-...",
  "username": "alice",
  "email": "alice@example.com",
  "display_name": "Alice",
  "avatar_url": "https://cdn.example.com/a.png",
  "bio": "Hello there",
  "group": "member",
  "is_admin": false,
  "status": "banned",
  "ban": {
    "id": "...",
    "reason": "spam",
    "banned_at": "2026-12-01T08:00:00Z",
    "banned_until": "2027-01-01T00:00:00Z"
  },
  "timezone": "Asia/Shanghai",
  "permissions": {
    "post": { "own": "F", "other": "1" },
    "comment": { "own": "F", "other": "1" }
  },
  "email_verified_at": "2026-10-01T00:00:00Z",
  "two_factor": { "totp_enabled": true, "email_enabled": false },
  "last_login_at": "2026-10-11T08:00:00Z",
  "created_at": "2026-09-01T00:00:00Z"
}
```

`status` is `active` or `banned`. `two_factor` is returned only by `GET /users/me`; `permissions` is `null` in the
`GET /users` list and present in every single-user response. `GET /users` accepts `page_size`, `cursor` and
`sort=created_at:desc`; soft-deleted accounts are omitted everywhere.

**`PATCH /users/me` and `PATCH /users/{id}` mutable fields**: `display_name` (1–64 characters), `avatar_url`
(`http`/`https` only, or empty to clear; otherwise `422`), `bio` (at most 2000 characters), `timezone` (a valid IANA
zone). Self-escalation is impossible: profile updates never change `is_admin` or `group`. `status` is not a profile
field: `PATCH /users/{id}` rejects it with `422` (the message points at `PUT /api/v1/users/{id}/ban`, which is the
real endpoint for changing account status), while `PATCH /users/me` silently ignores it. The response is the
updated user object.

**`PUT /users/{id}/permissions`** replaces the whole content matrix:

```json
{ "permissions": { "post": { "own": "F", "other": "1" }, "comment": { "own": "3", "other": "1" } } }
```

Each mask must be a single hex digit `0-9A-F` (case-insensitive), otherwise the request is rejected with `422` (plain
text, §1.3). The response is `{ "id", "permissions" }`; the change is audited (`permission.update`).

**`PUT /users/{id}/admin`** toggles the built-in administrator flag:

```json
{ "is_admin": true }
```

Demoting yourself returns `403`; demoting the last active administrator returns `403`. The response is
`{ "id", "is_admin" }`.

**`PUT /users/{id}/ban`** creates or replaces the active ban:

```json
{ "reason": "spam", "until": "2027-01-01T00:00:00Z" }
```

`until` must be a future RFC 3339 timestamp; omit it or send `null` for a permanent ban. `reason` is optional and limited to
500 characters. Banning yourself returns `403`; banning the last active administrator returns `403`. A ban bumps the user's
session version, so all existing access and refresh tokens are invalidated; lifting the ban does not revive them — the
user must sign in again. The response is the updated user object.

**`DELETE /users/{id}/ban`** lifts the active ban and returns the updated user object. Bans live in the `user_bans` table
(one active row per user, history kept); `banned_until = null` means permanent. Expired bans are lifted automatically on
the next login or authenticated request. A banned user receives `403 account-banned` with `banned_until` and
`ban_reason`.

**`PUT /users/{id}/group`** changes the group **label only** (registration default, filtering); it does not affect
authorisation. Accepted values are `reader`, `member`, `author`, `admin`, `superadmin` and `root`; anything else returns
`422`, and a soft-deleted user returns `404`. The response is `{ "id", "group" }`. Only one account may carry the `root`
label (a unique index on `group_key = 'root'` that also covers soft-deleted rows), so a second one fails with `500`.

**`PUT /users/me/password`**: requires `current_password` and `new_password` (at least 12 characters, at most 4096 bytes,
not on the weak-password list); a wrong current password returns `401`. On success the user's session version is bumped,
all old access and refresh tokens are invalidated, and this browser receives a fresh set of session cookies. Other
sessions are therefore signed out immediately; the caller stays signed in. The response is `200 { "changed": true }`.

**`DELETE /users/{id}`** soft-deletes the account (audited as `user.deleted`) and returns `200 { "deleted": true }`; its
username and email become available again. A soft-deleted account is treated as nonexistent: `404` on every lookup and
`401` on a still-valid access token.

---

## 14. Groups

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/groups` | — | ❌ not implemented in the backend |

**`GET /groups` is not implemented.** It is absent from the router and from `openapi.json`, and exists only in the
frontend mock server (`frontend/scripts/mock-api-server.mjs`); the frontend never calls it. The `groups` table holds the
six built-in labels as display metadata — permissions come from each user's JSONB matrix, not from the group. The
mock server's response, whose descriptions are the original seed text, is:

```json
{
  "data": [
    { "key": "reader", "name": "Reader", "description": "Read published works and manage own profile" },
    { "key": "member", "name": "Member", "description": "reader plus comments, likes and bookmarks" },
    { "key": "author", "name": "Author", "description": "member plus own articles and own categories" },
    { "key": "admin", "name": "Admin", "description": "author plus moderation of any article/category/comment and non-admin users" },
    { "key": "superadmin", "name": "Superadmin", "description": "admin plus site settings, appointing admins and creating roles" },
    { "key": "root", "name": "Root", "description": "Full permission set; cannot be granted roles, demoted or deleted" }
  ],
  "meta": {}
}
```

The descriptions are the original seed text and are now only labels: a group grants nothing. Role templates, per-user role
assignments and allow/deny overrides were removed in favour of the per-user JSONB matrix. `root` is a label like any
other; apart from the single-`root` index noted in §13 it no longer implies any special treatment.

---

## 15. Site settings `/settings`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/settings` | Public (the 12 public keys); administrators see all 13 | ✅ |
| PATCH | `/settings` | Administrator (CSRF) | ✅ |

```json
{
  "data": {
    "site.title": "My Blog",
    "site.description": "",
    "site.base_url": "https://blog.example.com",
    "site.default_timezone": "Asia/Shanghai",
    "registration.enabled": false,
    "registration.default_group": "reader",
    "registration.require_email_verification": false,
    "comment.moderation_enabled": false,
    "content.default_page_size": 20,
    "content.max_page_size": 100,
    "content.post_requires_approval": false,
    "csp.extra_directives": ""
  },
  "meta": {}
}
```

`GET /settings` needs no authentication: anonymous callers get the twelve public keys shown above; administrators also
get `eol.safe_mode_strict`. `PATCH` takes a flat object of key/value pairs, is administrator-only, and accepts the public
keys that exist in the database — any other key returns `422` (`is not a known setting key`). **Read-only keys**:
`eol.safe_mode_strict` and any `security.*` key return `422 is read-only`. The value type
must match the stored one. `site.default_timezone` must be a valid IANA zone and `site.base_url` an absolute http(s)
origin without credentials, path, query or fragment. When `BLOG_PUBLIC_BASE_URL` is explicitly configured,
it overrides `site.base_url` for settings, RSS and sitemaps. Administrators see `security.site_url_managed=true`
and PATCH requests containing `site.base_url` return `422`. Both page sizes must be integers with
`1 <= content.default_page_size <= content.max_page_size <= 100`, checked against the stored values when only one
changes. The response is the full administrator view; the change is audited (`setting.update`).

**`csp.extra_directives` is stored but not consumed.** No code reads it and nothing validates its content; the Content
Security Policy is the constant compiled into the gateway (`frontend/gateway/src/responses.rs`). Treat the key as
inert. `eol.safe_mode_strict` is likewise not read by the EOL checker: strict mode comes from the `--safe-mode`
command-line flag and `BLOG_EOL_STRICT_PRODUCTS`.

---

## 16. Alerts and audit

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/alerts` | Administrator | ✅ |
| PATCH | `/alerts/{id}` | Administrator (CSRF; `{"acknowledged": true}`) | ✅ |
| GET | `/audit-logs` | Administrator | ✅ |

**Compatibility for non-EOL alerts**

The admin client has no alerts page. The compatibility API lists and acknowledges only non-EOL records.
Old EOL rows remain in the database for archival purposes. Acknowledging an EOL row, an unknown id or
an already acknowledged row returns `404`. Send `{"acknowledged": true}` to acknowledge an eligible row.
A value of `false` returns `422`. Successful requests return `{ "id", "acknowledged": true }`.

The lifecycle checker no longer inserts alerts into PostgreSQL. Each check updates the private scrape
snapshot. When `BLOG_EOL_PUSHGATEWAY_URL` is configured it also replaces the complete group
`/metrics/job/blog-eol/blog_site/<BLOG_MONITORING_SITE>` before any strict startup refusal.
[Prometheus rules](../../monitoring/blog.rules.yml) evaluate these metrics and route alerts to Alertmanager.

**Audit log query** accepts `page_size`, `cursor`, `sort=created_at:desc`, and exact filters `actor_id`, `action`,
`target_type`. The RFC 3339 time bounds `from` and `to` are inclusive (`from` after `to` returns `422`). Rows are ordered
newest first and carry `id`, `actor_id`, `action`, `target_type`, `target_id`, `before`/`after` (JSONB), `ip`,
`request_id` and `created_at`. Recorded actions: `auth.login`, `auth.password_changed`, `auth.refresh_reuse`,
`auth.2fa_enabled`, `auth.2fa_disabled`, `auth.2fa_recovery_codes_regenerated`, `bootstrap.completed`, `user.created`,
`user.deleted`, `user.banned`, `user.unbanned`, `user.group.updated`, `user.admin.granted`, `user.admin.revoked`,
`permission.update`, `setting.update`, `article.created`, `article.updated`, `article.deleted`, `article.published`,
`article.archived`, `article.scheduled`, `article.approved`, `article.rejected`, `page.created`, `page.updated`,
`page.deleted`, `category.created`, `category.updated`, `category.deleted`, `comment.created`, `comment.approved`,
`comment.rejected`, `comment.deleted`, `media.upload`, `media.delete`. Failed logins and permission denials are **not**
audited; they go to the log stream and metrics only. `before` is currently always `null` (the previous state of an
article update is stored inside `after.before`). The table is **append-only** and exposes no delete endpoint; a failed
audit write rolls back the entire business transaction.

---

## 17. Media `/media`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/media` | `post.own` create (2) or administrator | ✅ |
| POST | `/media` | `post.own` create (2) or administrator (CSRF) | ✅ |
| GET | `/media/{id}` | Public (subject to anti-hotlinking) | ✅ |
| DELETE | `/media/{id}` | Original uploader or administrator (CSRF) | ✅ |

**Upload**: `multipart/form-data`, field name `file` (the parser understands the usual browser `FormData` layout only).
The file itself must be **≤ 2 MiB** (otherwise `413`); the whole request body is capped by the single global limit
`BLOG_HTTP_BODY_LIMIT_BYTES` (default 3 MiB) — there is no per-route relaxation, so lowering that value below 2 MiB
makes larger uploads fail with `413` before the file check runs. CSRF and permission checks run **before** the body is
read, so an unauthorised request cannot make the server buffer it. `GET /media` lists **every** user's files, not just
the caller's.

**Processing chain** (defence against stored XSS): authorisation and CSRF → body size cap → header sniffing for
`image/jpeg`, `image/png`, `image/webp` and `image/gif` only (**anything else, including SVG and AVIF, is rejected**
with `415`; the client's `Content-Type` is not trusted) → decompression-bomb guard (≤ 50 million pixels, otherwise
`413`) → server-generated storage key, a UUID v7 with no extension (removing any path-traversal vector) → row plus
`media.upload` audit entry in one transaction; the file is removed again if the transaction fails. The file's SHA-256 is
stored for reference; it is not used to deduplicate.

The image is **not** decoded or re-encoded: only its header is parsed, so a malformed or hostile payload can never be
expanded inside the process. The stored bytes therefore still carry any EXIF/GPS metadata the uploader sent; the
response is served with `X-Content-Type-Options: nosniff`, `Cross-Origin-Resource-Policy: same-origin`, a sandbox CSP and
`Cache-Control: public, max-age=86400`, so the browser renders it as an image and nothing else.

**Response** `201`

```json
{ "data": { "id": "0192f3c1-...", "url": "/api/v1/media/0192f3c1-...", "mime": "image/webp", "size_bytes": 184320, "width": 1200, "height": 800, "uploaded_by": "0192f3c1-...", "created_at": "2026-10-11T08:00:00Z" }, "meta": {} }
```

**Anti-hotlinking**: same-origin browser references are allowed; cross-site `Sec-Fetch-Site` or external `Referer`
headers receive `403` outside dev mode; a **missing `Referer` is allowed** (so RSS readers, mail clients and direct links
continue to work) and is counted in `blog_media_referer_missing_total`. Responses include `X-Content-Type-Options: nosniff`,
`Cross-Origin-Resource-Policy: same-origin` and `Content-Security-Policy: default-src 'none'; sandbox`. A row whose file
is missing on disk returns `404` (and is logged). `DELETE` commits the row deletion first, then removes the file, and
returns `200 { "deleted": true }`; a missing file is ignored and any other removal failure is logged, not reported.

---

## 18. Client example

```sh
# Log in (persist cookies)
curl -c jar.txt -X POST http://127.0.0.1:4321/api/v1/auth/sessions \
  -H 'Content-Type: application/json' \
  -d '{"username":"admin","password":"..."}'

# Read the CSRF token out of the cookie jar (`__Host-csrf_token` when cookies are Secure)
CSRF=$(awk '$6 ~ /csrf_token$/{print $7}' jar.txt)

# State-changing request with the CSRF header
curl -b jar.txt -X POST http://127.0.0.1:4321/api/v1/articles \
  -H "X-CSRF-Token: $CSRF" \
  -H 'Content-Type: application/json' \
  -d '{"title":"Hello","slug":"hello","content_md":"# Hello"}'
```

> Outside dev mode, `Origin`/`Referer` and `Sec-Fetch-*` are enforced by the `browser_guard` middleware, and `/openapi.json`
> returns `404` in production.

---

## 19. Implementation status

| Stage | Scope | Status |
|---|---|---|
| ① | Skeleton, configuration, migrations, `/healthz` `/readyz` `/robots.txt` `/openapi.json` | ✅ |
| ② | Authentication and bootstrap (cookies, CSRF, yescrypt, session versioning, bootstrap token rotation) | ✅ |
| ③ | Per-user JSONB permission matrix (hex masks, own/other, built-in admin, 404 on denial) | ✅ |
| ④ | Pages / categories / articles CRUD, unified `PUT /articles/{id}/status`, 30s scheduled publisher | ✅ |
| ⑤ | Comments with moderation, likes and bookmarks | ✅ |
| ⑥ | Media uploads (local, magic-byte validation, anti-hotlinking, sandbox CSP), 2FA, email, EOL checker | ✅ |
| ⑦ | Security response headers, `X-Robots-Tag`, `exploit_guard`, `browser_guard`, cluster IP rate limiting | ✅ |
| ⑧ | Melange / apko, Trivy, Docker Compose, Helm chart, CI, `openapi.json` generated from the router | ✅ |

> Every stage above is implemented, and each endpoint appears in `openapi.json` automatically because that document is
> generated from the same definitions that register the routes. `GET /groups` (§14) is the only endpoint described here
> that the backend does not have.

## Public XML feeds

The gateway forwards `GET /rss.xml` and `GET /en/rss.xml` to the backend for the latest 20 public articles per language.
`GET /sitemap-index.xml` lists numbered parts starting at `/sitemap-0.xml`, each with up to 10,000 URLs.
The public URLs use `site.base_url`. These endpoints query public content on each request and use `Cache-Control: no-store`.
Unknown parts return 404. The site must be initialized before these endpoints are available.
