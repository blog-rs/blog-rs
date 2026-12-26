# Personal Blog Backend — API Documentation

> **Document version**: 0.2 (RESTful unification & security hardening, English only). Source of truth for design: [DESIGN.md](https://github.com/blog-rs/docs/blob/dev/backend/DESIGN.md).
> **Implementation status**: All endpoints documented below are implemented in `backend/src/api/router.rs`.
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
| Operational endpoints | `/healthz`, `/readyz`, `/metrics`, `/robots.txt`, `/openapi.json` (**outside** `/api/v1`; `/openapi.json` returns `404` in `prod`) |
| Request content type | `application/json` (uploads: `multipart/form-data`) |
| Response content type | `application/json; charset=utf-8` |
| Error content type | `application/problem+json` |
| Character encoding | UTF-8 |
| Timestamps | Input: RFC 3339 **with an explicit offset** (e.g. `2026-10-11T15:42:00+08:00`). A bare local time such as `2026-10-11T15:42:00` is rejected with `422` |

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
    "next_cursor": "eyJwdWJsaXNoZWRfYXQiOiIyMDI2LTEwLTExVDA3OjQyOjAwWiIsImlkIjoiMDE5Li4uIn0",
    "has_more": true
  }
}
```

`next_cursor: null` means the last page has been reached.

### 1.3 Errors (RFC 9457 Problem Details)

```json
{
  "type": "https://blog-backend.local/problems/validation-failed",
  "title": "Unprocessable Entity",
  "status": 422,
  "detail": "The request contains invalid fields; see `errors` for details",
  "instance": "/api/v1/articles",
  "errors": [
    { "field": "slug", "message": "must contain only lowercase letters, digits and hyphens (length 1-128)" }
  ]
}
```

**Security guarantees**

- Internal details (SQL errors, stack frames, filesystem paths) never appear in `detail`. The real cause is written to the
  server log only.
- The rejection reason for `403` is written to the audit log and **not** echoed to the client.
- **Permission denials return `404` `not-found`**, never `403`: an unauthorised caller cannot tell whether the resource
  exists. `403` is reserved for account-state and policy rejections (banned account, registration closed, unverified
  email, comments disabled, self-demotion / last-administrator protection). A banned account receives `403`
  `account-banned` with optional `banned_until` and `ban_reason` fields so the sign-in page can explain the ban.
- `<`, `>`, `&`, `U+2028` and `U+2029` are escaped as `\uXXXX` in every JSON response, so a JSON body can never break out
  when embedded into an HTML `<script>` context.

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
| 405 | `method-not-allowed` | Method not supported (response carries `Allow`) |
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
| `access_token` cookie | `HttpOnly; Secure; SameSite=Strict; Path=/`; lifetime ≤ 15 minutes |
| `X-CSRF-Token` header | Value read from the **JS-readable** `csrf_token` cookie (double submit). The token is bound to the session, rotates automatically every 10 minutes, and the previous value stays valid for a 60-second grace window |
| `Origin` or `Referer` | Must match `BLOG_PUBLIC_BASE_URL`. Referer is used only if Origin is absent. |
| `Sec-Fetch-Site: same-origin` | Required outside dev mode, including for command-line clients |

The `refresh_token` cookie is scoped to `Path=/api/v1/auth` and is only sent on refresh requests.

> **Capability boundary (must be understood).** `Origin` and `Sec-Fetch-*` are set by browsers automatically and are absent from
> Postman/curl by default, so casual tool-based probing fails with `403`. However, a tool can set those headers by hand.
> This is therefore **not** a security boundary — it raises the bar and improves observability. The actual access control is
> the cookie plus the CSRF token plus the permission engine.

Protected endpoints are marked `🔒` below, together with the required permission.

### 1.5 Pagination

Paginated endpoints accept `page_size` (1–100) and `cursor`. Omitted sizes use `content.default_page_size` (initially 20). Valid requests above `content.max_page_size` (initially 100) are capped. The response reports the effective size in `meta.page_size`. Pass back `next_cursor` verbatim with the
same filters and ordering. Invalid cursors and out-of-range page sizes return `422`.
Endpoints with configurable ordering accept a whitelisted `sort` value. Pagination uses the ordered fields and the ID as a
tie-breaker when needed. Users, audit logs, media, and alerts use `created_at:desc`. Alerts can be filtered by
acknowledgement with `resolved`. The built-in group label catalog is returned in full.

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

### 1.8 Rate limiting

| Endpoint | Limit |
|---|---|
| `POST /auth/login` | 30 requests/minute/IP; 10 consecutive failures lock the account for 15 minutes |
| `POST /auth/register` | 10 requests/minute/IP while registration is enabled; disabled registration returns `403` |
| `POST /setup` | 5 requests/minute/IP; 10 consecutive invalid tokens lock the IP for 15 minutes |
| `POST /auth/2fa/challenge` | 5 attempts per challenge, 15 per 5 minutes per account, and 30 per minute per IP |
| `POST /auth/2fa/email/send` | 1 per 60 seconds and 5 per hour per account; 10 per minute per IP |
| `POST /auth/resend-verification` | 3 per hour per account; 10 per minute per IP |
| `POST /auth/refresh`, `/auth/verify-email`, `/auth/2fa/enable`, `/auth/2fa/disable`, `/auth/2fa/recovery-codes/regenerate` | 30 requests/minute/IP per route |
| `GET /media/{id}` | 120 requests/minute/IP across media |

Exceeding a limit returns `429` with a `Retry-After` header.
An expired, exhausted, or already consumed 2FA challenge returns `401` and requires a new sign-in.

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
administration endpoints: user management, site settings, audit, media, pages, categories, alerts and content approval.

**Admin invariants** (permission violations are `404`; the self/last-admin business rules are `403`; all write an audit
record): nobody can demote, disable or delete themselves;
the last active administrator cannot be removed; every access change is written to the audit log.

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

### `GET /metrics` ✅ implemented

Prometheus text exposition format. When `BLOG_METRICS_TOKEN` is configured, the `X-Metrics-Token` header is mandatory and is
compared in constant time; a missing or wrong token returns `401`.

Key metrics: `blog_http_requests_total`, `blog_http_request_duration_seconds`, `blog_dependency_up`,
`blog_dependency_eol_days_remaining`, `blog_auth_failures_total`, `blog_permission_denials_total`,
`blog_audit_write_failures_total`, `blog_media_referer_missing_total`.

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

While the site is not bootstrapped, **every** endpoint except `/healthz`, `/readyz`, `/metrics`, `/robots.txt`,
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

A missing or incorrect token returns `401`, and repeated failures can return `429`. When two setup requests compete,
only one creates the root account. A losing request that reached the transaction returns `409`; after setup, requests
return `410` unless they qualify for the exact keyed replay described in §1.6.

**Obtaining the token** (three ways, see DESIGN section 9.3): `$BOOTSTRAP_TOKEN_FILE` (default `./run/bootstrap-token`,
mode `0600`), printed to stdout at startup, or `blogctl bootstrap-token show`. It rotates every 300 seconds and the previous
value is invalidated immediately.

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

**Rules**: password minimum 12 characters plus a weak-password blocklist; username matches `^[a-z0-9_-]{3,32}$` and is
case-insensitively unique. If `registration.require_email_verification` is true **and** email delivery is configured, a
verification email is sent and `email_verification_required` is `true`.

### `POST /auth/sessions`

Creates a new session (log in).

**Request**: `{ "username": "alice", "password": "..." }`

**Case A — no 2FA required** `200`. Sets `access_token`, `refresh_token` and `csrf_token` cookies:

```json
{
  "data": {
    "status": "authenticated",
    "user": { "id": "...", "username": "alice", "group": "reader" },
    "csrf_token": "..."
  },
  "meta": {}
}
```

**Case B — 2FA required** `200`. **No session cookies** are issued; only a 5-minute `2fa_challenge` cookie:

```json
{ "data": { "status": "2fa_required", "challenge_id": "...", "methods": ["totp", "email"] }, "meta": {} }
```

**Case C — 2FA mandated but nothing enrolled** `200`:

```json
{ "data": { "status": "2fa_enrollment_required", "user": { "id": "..." } }, "meta": {} }
```

In this state the session may only call `POST /auth/2fa/totp`, `PUT /auth/2fa/totp`, `DELETE /auth/sessions/current`,
`DELETE /auth/sessions`, `GET /users/me`, and public read endpoints.

The `admins` policy applies to accounts with `is_admin = true`; group labels are display metadata and do **not** decide
whether two-factor authentication is required.

**Security**: whether or not the account exists, a failed login returns the same body:

```json
{
  "type": "https://blog-backend.local/problems/unauthorized",
  "title": "Unauthorized",
  "status": 401,
  "detail": "Invalid username or password"
}
```

### `PUT /auth/sessions/current`

Exchanges the `refresh_token` cookie for a fresh session. **One-time rotation**: the old refresh token is invalidated
immediately. If an already-used token is presented again it is treated as a leak: **all sessions for that user are revoked**,
an `auth.refresh_reuse` audit record is written, and the caller receives `401`. Concurrent use of the same token counts as replay. The successor is revoked as well.

Each refresh token records the `users.session_version` it was issued under. After a password change, global session deletion, or ban
bumps that version, presenting the old refresh token returns `401` (it is not treated as reuse, so it cannot revoke newer
sessions). A refresh token revoked by deleting the session is likewise rejected without triggering the reuse alarm.

### `DELETE /auth/sessions/current` 🔒

Revokes the current refresh token and clears all authentication cookies (`204 No Content`). The current access token is stateless and remains
valid until its short expiry; use `DELETE /auth/sessions` or a password change when immediate access-token invalidation is required.

### `DELETE /auth/sessions` 🔒

Revokes every session of the user ("sign out everywhere"), including already-issued access tokens: the user's session
version is incremented and refresh tokens are removed. The caller must authenticate again.

---

## 6. Two-factor authentication `/auth/2fa`

### `POST /auth/2fa/totp` 🔒

Requires `X-CSRF-Token`. Generates a pending TOTP secret (sealed at rest by the server). This response is the only time the plaintext secret
is ever returned.

```json
{
  "data": {
    "secret": "JBSWY3DPEHPK3PXP",
    "otpauth_uri": "otpauth://totp/MyBlog:alice?secret=JBSWY3DPEHPK3PXP&issuer=MyBlog&algorithm=SHA1&digits=6&period=30",
    "issuer": "MyBlog",
    "account": "alice"
  },
  "meta": {}
}
```

### `PUT /auth/2fa/totp` 🔒

**Request**: `{ "code": "123456" }` — one valid TOTP code confirms enrolment.

**Response** `200`: 10 recovery codes, returned exactly once (only hashes are stored).

```json
{ "data": { "enabled": true, "recovery_codes": ["ABCD-EFGH-...", "..."] }, "meta": {} }
```

### `DELETE /auth/2fa/totp` 🔒

Requires the password plus a current TOTP or recovery code. Accounts that the configured policy requires to use two-factor
authentication (the `admins` policy covers accounts with `is_admin = true`) **cannot** disable it → `403`.

### `POST /auth/2fa/challenges`

Second stage. Uses the `2fa_challenge` cookie; an access token is not required.

**Request**: `{ "method": "totp", "code": "123456", "trust_device": false }`

**Response** `200`: sets the real session cookies. `method` may be `totp`, `email` or `recovery_code`.

### `POST /auth/2fa/email-codes`

Sends an email OTP. **Only available when email delivery is configured**, otherwise `503`. The code is 6 digits, only its
hash is stored in Valkey, the TTL is 5 minutes and at most 5 attempts are allowed.

### `POST /auth/2fa/recovery-codes` 🔒

Regenerates recovery codes. Requires the password plus a current TOTP or recovery code. All previous recovery codes are invalidated.

**Request**: `{ "password": "...", "code": "123456" }`

---

## 7. Email verification `/auth/email-verifications`

### `PUT /auth/email-verifications`

**Request**: `{ "token": "..." }`. The token is 32 CSPRNG bytes; only its SHA-256 hash is stored, with a 24-hour TTL, and it
is single-use.

### `POST /auth/email-verifications` 🔒

Sends (or resends) a verification email. 3 per hour per account. Returns `503` when email delivery is not configured.

**Restrictions while unverified** (recommended policy, pending confirmation): the user can sign in but **cannot** comment,
like, bookmark or publish; email-based 2FA is unavailable. Affected endpoints return `403` with
`type=.../email-verification-required`.

---

## 8. Pages `/pages`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/pages` | `page:read` | ⏳ |
| POST | `/pages` | `page:create` | ⏳ |
| GET | `/pages/{slug}` | `page:read` (drafts need `page:update:any`) | ⏳ |
| PATCH | `/pages/{slug}` | `page:update:own` or `page:update:any` | ⏳ |
| DELETE | `/pages/{slug}` | `page:delete:any` | ⏳ |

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

`GET /pages` supports `page_size`, `cursor`, and `status`. Published pages are ordered by publication time, newest first.
Viewers with `page:update:any` can also see drafts, which follow the published pages in creation order, newest first.

**Slug changes**: when `PATCH` supplies a new `slug`, the old value is recorded in `slug_history`. Requests for an old slug
return `301 Location: /api/v1/pages/{new_slug}`; a slug that never existed returns `404` (never a `500`).

---

## 9. Categories `/categories`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/categories` | `category:read` | ⏳ |
| POST | `/categories` | `category:create` | ⏳ |
| GET | `/categories/{id}` | `category:read` | ⏳ |
| PATCH | `/categories/{id}` | `category:update:own` / `:any` | ⏳ |
| DELETE | `/categories/{id}` | `category:delete:own` / `:any` | ⏳ |

```json
{
  "id": "0192f3c1-...",
  "slug": "rust",
  "name": "Rust",
  "description": "Articles about Rust",
  "owner": { "id": "...", "username": "admin" },
  "parent_id": null,
  "article_count": 12,
  "created_at": "2026-09-01T00:00:00Z",
  "updated_at": "2026-10-01T00:00:00Z"
}
```

**Hierarchy**: `parent_id` supports at most two levels (a parent must itself be top level); deeper nesting → `422`.
Deleting a category does not delete articles; their `category_id` is set to null. `GET /categories` supports `page_size`
and `cursor`, ordered by name and ID.

---

## 10. Articles `/articles`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/articles` | Public (see visibility below) | ✅ |
| POST | `/articles` | `post:own:create` | ✅ |
| GET | `/articles/{key}` | Public (see visibility below) | ✅ |
| POST | `/articles/{key}/views` | Public article | ✅ |
| PATCH | `/articles/{key}` | `post:own\|other:update` | ✅ |
| DELETE | `/articles/{key}` | `post:own\|other:delete` | ✅ |
| PUT | `/articles/{id}/status` | `post:own\|other:update` (or admin for `approved`/`rejected`) | ✅ |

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

When no slug is provided, articles, pages and categories derive one from the title or name. If it contains no ASCII
letters or digits, a generated slug keeps the URL valid. Article summaries are limited to 500 characters and Markdown
to 500,000 characters. Invalid category references return `422`. Page status accepts `draft` and `published`.

`PATCH /articles/{key}` preserves omitted fields. Send `null` for `summary` or `category_id` to clear it.
Publishing an already published article preserves its original publication time.

**State machine**: `draft → scheduled` (with `publish_at`), `scheduled → draft` (cancel), `scheduled → published`
(automatically when due, or manually), `published ⇄ archived`. Early manual publication takes effect immediately.
Repeated publish or archive calls preserve the state and add no duplicate audit event.
Archiving an article outside the published or already archived states returns 409.

With `content.post_requires_approval` enabled, articles created by non-admins start in `pending`.
Use `PUT /articles/{id}/status` with `approved` (publish) or `rejected` (return to draft) as an administrator.
Authors cannot approve their own articles. Direct publication or scheduling of pending articles returns 409.
While approval is required, non-admins cannot publish or schedule a draft, including a rejected submission.

**Visibility** applies to lists, searches, details, comments and old slugs. Unpublished articles require
`post.own` read for the author, `post.other` update for other users, or administrator access. Ordinary readers
cannot see other authors' drafts. Hidden articles are omitted from lists and return 404 without a redirect.

**Scheduled publishing**: a background job scans every 30 seconds and publishes anything with `publish_at <= now()`. Articles
whose deadline passed while the service was down are published on the next scan after restart. Under HA, a Valkey
distributed lock guarantees that only one instance runs the job.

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
| GET | `/articles/{key}/comments` | Public | ✅ |
| POST | `/articles/{key}/comments` | `comment:own:create` (+ `other:read` when targeting others) | ✅ |
| GET | `/comments?status=pending` | Admin | ✅ |
| PATCH | `/comments/{id}` | Admin (`{"status": "visible" \| "rejected"}`) | ✅ |
| DELETE | `/comments/{id}` | `comment:own\|other:delete` | ✅ |

The article comment list and the pending moderation queue accept `page_size` and `cursor`. Both are ordered by creation
time and ID, oldest first.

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
  `pending`) while nobody else can. Replies under a `pending` parent are never visible. Approval is granted to the article's
  author or to holders of `comment:delete:any`. Comments from users who can approve comments on the article become
  `visible` immediately, even when moderation is required.
- Comment bodies are stored as raw Markdown. A `<script>` tag is acceptable as text because the rendering layer is
  responsible for whitelist sanitisation; consequently the comment endpoint never returns a 5xx merely because the payload
  looks like an attack.

---

## 12. Likes and bookmarks

| Method | Path | Permission | Status |
|---|---|---|---|
| PUT | `/articles/{id}/like` | `like:create` | ✅ |
| DELETE | `/articles/{id}/like` | `like:create` | ✅ |
| PUT | `/articles/{id}/bookmark` | `bookmark:create` | ✅ |
| DELETE | `/articles/{id}/bookmark` | `bookmark:create` | ✅ |
| GET | `/users/me/bookmarks` | `bookmark:create` | ✅ |

The bookmarks list returns an array of article IDs, newest bookmark first. It accepts `page_size` (1–100, subject to the site default and cap)
and the previous page's `next_cursor`.

Repeating a `PUT` or deleting a missing interaction returns `200`.

```json
{ "data": { "article_id": "...", "liked": true, "like_count": 42 }, "meta": {} }
```

---

## 13. Users `/users`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/users/me` | Authenticated | ⏳ |
| PATCH | `/users/me` | Authenticated (CSRF) | ⏳ |
| PUT | `/users/me/password` | Authenticated (current password required) | ⏳ |
| GET | `/users` | Administrator | ⏳ |
| GET | `/users/{id}` | Administrator (self always allowed) | ⏳ |
| PATCH | `/users/{id}` | Administrator (self always allowed) | ⏳ |
| DELETE | `/users/{id}` | Administrator | ⏳ |
| PUT | `/users/{id}/group` | Administrator (label only) | ⏳ |
| PUT | `/users/{id}/permissions` | Administrator | ⏳ |
| PUT | `/users/{id}/admin` | Administrator | ⏳ |
| PUT | `/users/{id}/ban` | Administrator | ⏳ |
| DELETE | `/users/{id}/ban` | Administrator | ⏳ |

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

**`PATCH /users/me` mutable fields**: `display_name`, `avatar_url` (`http`/`https` only, otherwise `422`), `bio`, `timezone`.
Self-escalation is impossible: profile updates never change `is_admin` or `group`.

**`PUT /users/{id}/permissions`** replaces the whole content matrix:

```json
{ "permissions": { "post": { "own": "F", "other": "1" }, "comment": { "own": "3", "other": "1" } } }
```

Each mask must be a single hex digit `0-9A-F`, otherwise `422`. The change is audited (`permission.update`).

**`PUT /users/{id}/admin`** toggles the built-in administrator flag:

```json
{ "is_admin": true }
```

Demoting yourself returns `403`; demoting the last active administrator returns `403`.

**`PUT /users/{id}/ban`** creates or replaces the active ban:

```json
{ "reason": "spam", "until": "2027-01-01T00:00:00Z" }
```

`until` must be a future RFC 3339 timestamp; omit it or send `null` for a permanent ban. `reason` is optional and limited to
500 characters. Banning yourself returns `403`; banning the last active administrator returns `403`. A ban bumps the user's
session version, so all existing access and refresh tokens stay invalid even after the ban is lifted.

**`DELETE /users/{id}/ban`** lifts the active ban. Bans live in the `user_bans` table (one active row per user, history kept);
`banned_until = null` means permanent. Expired bans are lifted automatically on the next login or authenticated request.

**`PUT /users/{id}/group`** changes the group **label only** (registration default, filtering); it does not affect
authorisation.

**`PUT /users/me/password`**: requires `current_password` and `new_password`; on success the user's session version is
bumped, all old access and refresh tokens are invalidated, and this browser receives a fresh set of session cookies. Other
sessions are therefore signed out immediately; the caller stays signed in.

---

## 14. Groups

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/groups` | Administrator | ⏳ |

**`GET /groups`** returns the six built-in group labels. They are display metadata only — permissions come from each user's
JSONB matrix, not from the group:

```json
{
  "data": [
    { "key": "reader", "name": "Reader", "description": "Read published works and manage own profile", "is_system": true },
    { "key": "member", "name": "Member", "description": "reader plus comments, likes and bookmarks", "is_system": true }
  ],
  "meta": {}
}
```

Role templates, per-user role assignments and allow/deny overrides were removed in favour of the per-user JSONB matrix.
`root` is a label like any other; it no longer implies any special treatment.

---

## 15. Site settings `/settings`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/settings` | `setting:read` | ⏳ |
| PATCH | `/settings` | `setting:update` | ⏳ |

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
    "csp.extra_directives": ""
  },
  "meta": {}
}
```

`PATCH` accepts whitelisted keys only. Unknown keys return `422`. Both page sizes must be integers with
`1 <= content.default_page_size <= content.max_page_size <= 100`, including when only one value changes. **Read-only keys** (not mutable through the API):
`eol.safe_mode_strict` (decided by configuration/environment) and `security.*`. `csp.extra_directives` can only append
controlled directives and can never relax `script-src`.

---

## 16. Alerts and audit

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/alerts` | Admin | ✅ |
| PATCH | `/alerts/{id}` | Admin (`{"acknowledged": true}`) | ✅ |
| GET | `/audit-logs` | Admin | ✅ |

**Alert object**

```json
{
  "id": 42,
  "severity": "critical",
  "kind": "eol",
  "subject": "postgresql 15.4",
  "message": "PostgreSQL 15.4 has reached end of life (EOL 2026-11-10); please upgrade soon",
  "details": { "cycle": "15", "eol": "2026-11-10", "days_remaining": -23 },
  "created_at": "2026-10-11T08:00:00Z",
  "acknowledged_at": null,
  "acknowledged_by": null
}
```

`severity`: within `BLOG_EOL_ALERT_DAYS_BEFORE` days of EOL (default 30) → `warning`; already EOL → `critical`;
past mainline support but not EOL / unknown version / EOL API unreachable → `warning`. `days_remaining` is a **snapshot**
taken when the alert was recorded; clients that show a live countdown should recompute it from `details.eol` and the current
date. The table is **append-only and acknowledge-only**; there is no delete endpoint.

**Audit log query** accepts `page_size`, `cursor`, and exact filters `actor_id`, `action`, `target_type`.
The RFC 3339 time bounds `from` and `to` are inclusive. Registration and comment writes produce
`user.created`, `comment.created` and `comment.deleted` events with the affected resource ID.
Every permission change, bootstrap and dangerous operation is recorded with `actor_id`, `action`, `target_type`, `target_id`,
`before`/`after` (JSONB), `ip`, `request_id` and `created_at`. The table is **append-only** and exposes no delete endpoint;
a failed audit write rolls back the entire business transaction.

---

## 17. Media `/media`

| Method | Path | Permission | Status |
|---|---|---|---|
| GET | `/media` | Admin | ✅ |
| POST | `/media` | Authenticated (`post:own:create` or admin) | ✅ |
| GET | `/media/{id}` | Public (subject to anti-hotlinking) | ✅ |
| DELETE | `/media/{id}` | Original uploader or admin | ✅ |

**Upload**: `multipart/form-data`, field name `file`. The file itself must be **≤ 2 MiB** (otherwise `413`).

**Processing chain** (defence against stored XSS): MIME whitelist (`image/jpeg`, `image/png`, `image/webp`, `image/gif`,
`image/avif`; **SVG is rejected**) → magic-byte verification (mismatch → `415`) → decompression-bomb guard (≤ 50 million
pixels, edge ≤ 10000) → **full decode and re-encode** (which also strips EXIF/GPS) → server-generated storage key (removing
any path-traversal vector).

**Response** `201`

```json
{ "data": { "id": "...", "url": "/media/0192f3c1-...", "mime": "image/webp", "size_bytes": 184320, "width": 1200, "height": 800 }, "meta": {} }
```

**Anti-hotlinking**: same-origin browser references are allowed; cross-site `Sec-Fetch-Site` or external `Referer`
headers receive `403` outside dev mode; a **missing `Referer` is allowed** (so RSS readers, mail clients and direct links
continue to work) and is counted in `blog_media_referer_missing_total`. Responses include `X-Content-Type-Options: nosniff`,
`Cross-Origin-Resource-Policy: same-origin` and `Content-Security-Policy: default-src 'none'; sandbox`.

---

## 18. Client example

```sh
# Log in (persist cookies)
curl -c jar.txt -X POST http://127.0.0.1:4321/api/v1/auth/sessions \
  -H 'Content-Type: application/json' \
  -d '{"username":"admin","password":"..."}'

# Read the CSRF token out of the cookie jar
CSRF=$(awk '$6=="csrf_token"{print $7}' jar.txt)

# State-changing request with the CSRF header
curl -b jar.txt -X POST http://127.0.0.1:4321/api/v1/articles \
  -H "X-CSRF-Token: $CSRF" \
  -H 'Content-Type: application/json' \
  -d '{"title":"Hello","slug":"hello","content_md":"# Hello","status":"draft"}'
```

> Outside dev mode, `Origin`/`Referer` and `Sec-Fetch-*` are enforced by the `browser_guard` middleware, and `/openapi.json`
> returns `404` in production.

---

## 19. Implementation status

| Stage | Scope | Status |
|---|---|---|
| ① | Skeleton, configuration, migrations, `/healthz` `/readyz` `/metrics` `/robots.txt` `/openapi.json` | ✅ |
| ② | Authentication and bootstrap (cookies, CSRF, yescrypt, session versioning, bootstrap token rotation) | ✅ |
| ③ | Per-user JSONB permission matrix (hex masks, own/other, built-in admin, 404 on denial) | ✅ |
| ④ | Pages / categories / articles CRUD, unified `PUT /articles/{id}/status`, 30s scheduled publisher | ✅ |
| ⑤ | Comments with moderation, likes and bookmarks | ✅ |
| ⑥ | Media uploads (local, magic-byte validation, anti-hotlinking, sandbox CSP), 2FA, email, EOL checker | ✅ |
| ⑦ | Security response headers, `X-Robots-Tag`, `exploit_guard`, `browser_guard`, cluster IP rate limiting | ✅ |
| ⑧ | Melange / apko, Trivy, Docker Compose, Helm chart, CI, `openapi.json` generated from the router | ✅ |

> All endpoints in this document are contracts agreed in DESIGN.md. As each stage lands, its endpoints appear in
> `openapi.json` automatically because the document is generated from the same definitions that register the routes.

## Public XML feeds

The gateway forwards `GET /rss.xml` and `GET /en/rss.xml` to the backend for the latest 20 public articles per language.
`GET /sitemap-index.xml` lists numbered parts starting at `/sitemap-0.xml`, each with up to 10,000 URLs.
The public URLs use `site.base_url`. These endpoints query public content on each request and use `Cache-Control: no-store`.
Unknown parts return 404. The site must be initialized before these endpoints are available.
