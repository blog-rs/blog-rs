-- 0003: 角色、角色权限差量、用户角色、个人权限覆盖、初始化状态、审计日志

-- ---------------------------------------------------------------------------
-- 角色模板
-- ---------------------------------------------------------------------------
CREATE TABLE roles (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    key         citext NOT NULL,
    name        text NOT NULL,
    description text NOT NULL DEFAULT '',
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    is_system   boolean NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    deleted_at  timestamptz,

    CONSTRAINT roles_key_format CHECK (key::text ~ '^[a-z][a-z0-9_]{2,63}$'),
    CONSTRAINT roles_name_len   CHECK (length(name) BETWEEN 1 AND 64),
    CONSTRAINT roles_desc_len   CHECK (length(description) <= 500)
);

CREATE UNIQUE INDEX roles_key_unique ON roles (key) WHERE deleted_at IS NULL;

CREATE TRIGGER roles_set_updated_at
    BEFORE UPDATE ON roles
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- 角色权限差量：角色 = 在组基线之上「增加或移除」权限的集合
-- ---------------------------------------------------------------------------
CREATE TABLE role_permissions (
    role_id    uuid NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    permission text NOT NULL REFERENCES permissions (key) ON UPDATE CASCADE,
    effect     perm_effect NOT NULL,
    PRIMARY KEY (role_id, permission)
);

-- ---------------------------------------------------------------------------
-- 用户角色（一个用户可有多个角色，可设过期时间）
-- ---------------------------------------------------------------------------
CREATE TABLE user_roles (
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role_id    uuid NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    granted_by uuid REFERENCES users (id) ON DELETE SET NULL,
    granted_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz,
    PRIMARY KEY (user_id, role_id)
);

CREATE INDEX user_roles_user_idx ON user_roles (user_id);

-- ---------------------------------------------------------------------------
-- 个人权限覆盖（优先级最高的一层）
-- ---------------------------------------------------------------------------
CREATE TABLE user_permission_overrides (
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    permission text NOT NULL REFERENCES permissions (key) ON UPDATE CASCADE,
    effect     perm_effect NOT NULL,
    reason     text NOT NULL DEFAULT '',
    granted_by uuid REFERENCES users (id) ON DELETE SET NULL,
    granted_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, permission),
    CONSTRAINT upo_reason_len CHECK (length(reason) <= 500)
);

-- ---------------------------------------------------------------------------
-- 初始化状态（单行）
-- ---------------------------------------------------------------------------
CREATE TABLE bootstrap_state (
    id              boolean PRIMARY KEY DEFAULT true,
    setup_completed boolean NOT NULL DEFAULT false,
    completed_at    timestamptz,
    completed_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    token_rotated_at timestamptz,

    -- 单行表的经典做法：只允许 id = true
    CONSTRAINT bootstrap_state_singleton CHECK (id),
    -- 完成状态与完成时间必须一致，避免出现「已完成但没有时间」的脏状态
    CONSTRAINT bootstrap_state_consistency CHECK (
        (setup_completed AND completed_at IS NOT NULL)
        OR (NOT setup_completed AND completed_at IS NULL)
    )
);

-- 必须预置这一行：应用启动时会读它，缺失会导致「未初始化」判断走异常分支
INSERT INTO bootstrap_state (id, setup_completed) VALUES (true, false);

-- ---------------------------------------------------------------------------
-- 审计日志：只追加
-- ---------------------------------------------------------------------------
CREATE TABLE audit_logs (
    -- 纯追加的高写入表用 bigint identity 而不是 uuid：
    -- 天然按时间有序，时间倒序分页效率高，也不需要应用层生成 id
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor_id    uuid REFERENCES users (id) ON DELETE SET NULL,
    action      text NOT NULL,
    target_type text NOT NULL,
    target_id   text,
    before      jsonb,
    after       jsonb,
    ip          inet,
    request_id  text,
    created_at  timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT audit_action_len CHECK (length(action) BETWEEN 1 AND 128),
    CONSTRAINT audit_target_type_len CHECK (length(target_type) BETWEEN 1 AND 64)
);

COMMENT ON TABLE audit_logs IS '审计日志，只追加；触发器拒绝 UPDATE/DELETE，应用账号只被授予 INSERT/SELECT';

CREATE INDEX audit_logs_created_at_idx ON audit_logs (created_at DESC);
CREATE INDEX audit_logs_actor_idx      ON audit_logs (actor_id, created_at DESC);
CREATE INDEX audit_logs_target_idx     ON audit_logs (target_type, target_id, created_at DESC);
