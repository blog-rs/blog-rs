-- 0016: 封禁记录表。
--
-- 封禁是独立记录（保留历史）：每次封禁一行；`lifted_at IS NULL` 且未到期的行
-- 是当前生效的封禁。`users.status` 仅作为同步后的账号状态标志，
-- 详情（原因、截止时间）一律来自本表。
--
-- banned_until IS NULL 表示永久封禁；到期由应用层惰性清理（写 lifted_at）。

BEGIN;

CREATE TABLE user_bans (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id      uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    reason       text,
    banned_at    timestamptz NOT NULL DEFAULT now(),
    banned_until timestamptz,
    lifted_at    timestamptz,
    lifted_by    uuid REFERENCES users(id) ON DELETE SET NULL,
    created_by   uuid REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT user_bans_reason_len CHECK (reason IS NULL OR length(reason) <= 500),
    CONSTRAINT user_bans_window CHECK (banned_until IS NULL OR banned_until > banned_at)
);

-- 每个用户同时最多一条生效中的封禁记录。
CREATE UNIQUE INDEX user_bans_active_idx ON user_bans (user_id) WHERE lifted_at IS NULL;
CREATE INDEX user_bans_user_idx ON user_bans (user_id, banned_at DESC);

-- 旧的「禁用」账号统一按永久封禁补一条记录。
INSERT INTO user_bans (user_id, reason, banned_at)
SELECT id, NULL, now() FROM users WHERE status = 'banned';

COMMIT;
