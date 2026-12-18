-- 0009: 两步验证与恢复码。
-- 站点主人由引导创建，不走公开注册，视为已验证邮箱。

UPDATE users
SET email_verified_at = COALESCE(email_verified_at, created_at)
WHERE group_key = 'root' AND email_verified_at IS NULL;

CREATE TABLE user_two_factor (
    user_id            uuid PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    totp_secret_enc    text,
    totp_confirmed_at  timestamptz,
    email_enabled      boolean NOT NULL DEFAULT false,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now()
);

CREATE TRIGGER user_two_factor_set_updated_at
    BEFORE UPDATE ON user_two_factor
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE user_recovery_codes (
    user_id   uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    code_hash text NOT NULL,
    used_at   timestamptz,
    PRIMARY KEY (user_id, code_hash)
);
