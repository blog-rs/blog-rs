-- 0017: session version for immediate access-token revocation.
--
-- Access tokens are stateless JWTs.  Embedding this version in every access token
-- lets a password change, "log out everywhere" or a ban invalidate all previously
-- issued access tokens immediately, without maintaining a per-token denylist.
-- Refresh tokens record the version they were issued under as well, so a rotated
-- refresh token from an older session cannot mint a new access token after a bump.

ALTER TABLE users ADD COLUMN session_version bigint NOT NULL DEFAULT 0;

-- Bans that already exist when this migration runs must invalidate their old
-- sessions as well; new bans increment the column in the same statement as the
-- status change.
UPDATE users SET session_version = session_version + 1 WHERE status = 'banned';
