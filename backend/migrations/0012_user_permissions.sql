-- 0012: 权限模型改造 —— 按用户存储 JSONB 十六进制权限。
--
-- 旧的 RBAC（角色差量、个人覆盖、权限点镜像表）整体下线；
-- 内容权限收敛为 user_permissions 一张表，后台能力收敛为 users.is_admin。
-- groups / users.group_key 保留为纯标签（注册默认组、筛选），不再参与判定。

BEGIN;

-- 1. 新的按用户权限表 -------------------------------------------------------
CREATE TABLE user_permissions (
    user_id     uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    permissions jsonb NOT NULL,
    updated_at  timestamptz NOT NULL DEFAULT now(),
    updated_by  uuid REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT user_permissions_is_object CHECK (jsonb_typeof(permissions) = 'object'),
    CONSTRAINT user_permissions_shape CHECK (
        permissions ? 'post' AND permissions ? 'comment'
        AND jsonb_typeof(permissions->'post') = 'object'
        AND jsonb_typeof(permissions->'comment') = 'object'
        AND (permissions->'post') ? 'own' AND (permissions->'post') ? 'other'
        AND (permissions->'comment') ? 'own' AND (permissions->'comment') ? 'other'
    )
);

-- 掩码必须是单个十六进制字符（0-9A-F，大小写均可）。
CREATE FUNCTION user_permissions_mask_check() RETURNS trigger AS $$
BEGIN
    IF EXISTS (
        SELECT 1
        FROM jsonb_each_text(NEW.permissions) AS res(resource, scopes)
        CROSS JOIN LATERAL jsonb_each_text(scopes::jsonb) AS s(scope, mask)
        WHERE mask !~ '^[0-9A-Fa-f]$'
    ) THEN
        RAISE EXCEPTION 'permission masks must be single hex digits 0-9A-F';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER user_permissions_mask
    BEFORE INSERT OR UPDATE ON user_permissions
    FOR EACH ROW EXECUTE FUNCTION user_permissions_mask_check();

-- 2. 内置管理员标记 ---------------------------------------------------------
ALTER TABLE users ADD COLUMN is_admin boolean NOT NULL DEFAULT false;

-- 3. 按旧组回填 ------------------------------------------------------------
-- 角色/覆盖无法逐条等价映射，按组基线回填；管理员组同时获得 is_admin。
UPDATE users u SET is_admin = true
WHERE u.group_key IN ('root', 'superadmin', 'admin') AND u.deleted_at IS NULL;

-- 掩码：R=1 读；3=读+增；F=读+增+改+删
INSERT INTO user_permissions (user_id, permissions)
SELECT u.id,
       CASE
           WHEN u.group_key IN ('root', 'superadmin', 'admin')
               THEN '{"post":{"own":"F","other":"F"},"comment":{"own":"F","other":"F"}}'::jsonb
           WHEN u.group_key = 'author'
               THEN '{"post":{"own":"F","other":"1"},"comment":{"own":"F","other":"1"}}'::jsonb
           WHEN u.group_key = 'member'
               THEN '{"post":{"own":"1","other":"1"},"comment":{"own":"3","other":"1"}}'::jsonb
           ELSE '{"post":{"own":"1","other":"1"},"comment":{"own":"1","other":"1"}}'::jsonb
       END
FROM users u
WHERE u.deleted_at IS NULL
ON CONFLICT (user_id) DO NOTHING;

-- 4. 新设置键：文章创建是否需要审批 ---------------------------------------
-- 0006 的键白名单需要先扩展，否则 INSERT 会触发 CHECK 约束。
ALTER TABLE site_settings DROP CONSTRAINT site_settings_key_whitelist;
ALTER TABLE site_settings ADD CONSTRAINT site_settings_key_whitelist CHECK (key IN (
    'site.title',
    'site.description',
    'site.base_url',
    'site.default_timezone',
    'registration.enabled',
    'registration.default_group',
    'registration.require_email_verification',
    'comment.moderation_enabled',
    'content.default_page_size',
    'content.max_page_size',
    'content.post_requires_approval',
    'csp.extra_directives',
    'eol.safe_mode_strict'
));


INSERT INTO site_settings (key, value) VALUES
    ('content.post_requires_approval', 'false')
ON CONFLICT (key) DO NOTHING;

-- 5. 下线旧 RBAC 表 -------------------------------------------------------
-- root 的角色/覆盖保护触发器随表删除；函数单独清掉。
DROP TABLE IF EXISTS user_permission_overrides;
DROP TABLE IF EXISTS user_roles;
DROP TABLE IF EXISTS role_permissions;
DROP TABLE IF EXISTS roles;
DROP TABLE IF EXISTS permissions;

DROP FUNCTION IF EXISTS forbid_root_role_or_override();

-- 组表保留为纯标签；删除对 permissions 的引用（无）后组仍完整。
-- registration.default_group 继续指 groups.key，语义不变（仅标签）。

COMMIT;
