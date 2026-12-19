-- 0002: 权限点镜像表、用户组、用户
--
-- 设计要点（DESIGN.md §3.3 / §4）：
--   * `permissions` 是**代码常量 `Permission` 枚举的镜像**，由迁移播种，没有任何 API。
--     它存在的唯一目的是给 role_permissions / user_permission_overrides 提供外键完整性，
--     避免数据库里写进拼错的权限点。代码侧的枚举仍是唯一真源，
--     迁移 CHECK 列表与枚举的一致性由单元测试断言。
--   * `groups` 是**系统内置、固定 6 条**，不可通过 API 增删改；这里只有 6 条种子数据。
--   * `users.group_key` 外键指向 `groups(key)` 而不是 `group_id`。
--     原因：§4.4.6 要求「数据库层面用部分唯一索引保证 root 最多一条」，
--     用 key 才能在单表内建出这个索引。

-- ---------------------------------------------------------------------------
-- 权限点镜像
-- ---------------------------------------------------------------------------
CREATE TABLE permissions (
    key         text PRIMARY KEY,
    category    text NOT NULL,
    description text NOT NULL DEFAULT ''
);

COMMENT ON TABLE permissions IS '权限点清单（代码常量的镜像，仅供外键完整性，无 API）';

INSERT INTO permissions (key, category, description) VALUES
    ('page:read',            'page',   '读取已发布页面'),
    ('page:create',          'page',   '创建页面'),
    ('page:update:own',      'page',   '修改自己创建的页面'),
    ('page:update:any',      'page',   '修改任意页面'),
    ('page:delete:any',      'page',   '删除任意页面'),
    ('category:read',        'category', '读取分类'),
    ('category:create',      'category', '创建分类'),
    ('category:update:own',  'category', '修改自己创建的分类'),
    ('category:update:any',  'category', '修改任意分类'),
    ('category:delete:own',  'category', '删除自己创建的分类'),
    ('category:delete:any',  'category', '删除任意分类'),
    ('article:read',         'article', '读取已发布文章'),
    ('article:create',       'article', '创建文章'),
    ('article:update:own',   'article', '修改自己的文章'),
    ('article:update:any',   'article', '修改任意文章'),
    ('article:delete:own',   'article', '删除自己的文章'),
    ('article:delete:any',   'article', '删除任意文章'),
    ('article:publish',      'article', '发布 / 归档 / 定时发布'),
    ('article:moderate',     'article', '内容仲裁（屏蔽评论、锁定评论等）'),
    ('comment:read',         'comment', '读取评论'),
    ('comment:create',       'comment', '发表评论'),
    ('comment:update:own',   'comment', '修改自己的评论'),
    ('comment:delete:own',   'comment', '删除自己的评论'),
    ('comment:delete:any',   'comment', '删除/审批任意评论'),
    ('like:create',          'like',    '点赞'),
    ('bookmark:create',      'bookmark', '收藏'),
    ('user:read',            'user',    '读取用户列表与详情'),
    ('user:update:own',      'user',    '修改自己的账号资料'),
    ('user:update:any',      'user',    '修改任意用户资料'),
    ('user:delete:any',      'user',    '删除任意用户'),
    ('user:disable:any',     'user',    '禁用/启用任意用户'),
    ('role:read',            'role',    '读取角色'),
    ('role:create',          'role',    '创建角色模板'),
    ('role:assign',          'role',    '给用户授予/撤销角色'),
    ('group:assign',         'group',   '调整用户所属组'),
    ('permission:override',  'permission', '设置用户个人权限覆盖'),
    ('setting:read',         'setting', '读取站点设置与告警'),
    ('setting:update',       'setting', '修改站点设置、确认告警'),
    ('admin:appoint',        'admin',   '任免普通管理员（superadmin 专属）'),
    ('superadmin:appoint',   'superadmin', '任免超级管理员（仅 root）'),
    ('audit:read',           'audit',   '读取审计日志');

-- ---------------------------------------------------------------------------
-- 用户组（固定 6 条）
-- ---------------------------------------------------------------------------
CREATE TABLE groups (
    id          smallint PRIMARY KEY,
    key         text NOT NULL UNIQUE,
    name        text NOT NULL,
    description text NOT NULL DEFAULT '',
    is_system   boolean NOT NULL DEFAULT true,
    CONSTRAINT groups_key_format CHECK (key ~ '^[a-z][a-z0-9_]*$')
);

COMMENT ON TABLE groups IS '系统内置用户组，固定 6 条，不可通过 API 增删改';

INSERT INTO groups (id, key, name, description) VALUES
    (1, 'reader',     'Reader',     'Read published works and manage own profile'),
    (2, 'member',     'Member',     'reader plus comments, likes and bookmarks'),
    (3, 'author',     'Author',     'member plus own articles and own categories'),
    (4, 'admin',      'Admin',      'author plus moderation of any article/category/comment and non-admin users'),
    (5, 'superadmin', 'Superadmin', 'admin plus site settings, appointing admins and creating roles'),
    (6, 'root',       'Root',       'Full permission set; cannot be granted roles, demoted or deleted');

-- ---------------------------------------------------------------------------
-- 用户
-- ---------------------------------------------------------------------------
CREATE TABLE users (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    -- citext 让大小写不敏感的唯一性由类型系统保证，而不是靠应用层到处 lower()
    username         citext NOT NULL,
    email            citext NOT NULL,
    password_hash    text NOT NULL,
    display_name     text NOT NULL,
    avatar_url       text,
    bio              text NOT NULL DEFAULT '',
    -- 外键指向 groups.key：这样下面的 root 部分唯一索引才能建在单表内
    group_key        text NOT NULL REFERENCES groups (key) ON UPDATE CASCADE,
    status           user_status NOT NULL DEFAULT 'active',
    -- IANA 时区名；合法值由应用层用 chrono-tz 校验
    timezone         text NOT NULL DEFAULT 'UTC',
    email_verified_at timestamptz,
    last_login_at    timestamptz,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    deleted_at       timestamptz,

    CONSTRAINT users_username_format CHECK (username::text ~ '^[a-z0-9_-]{3,32}$'),
    CONSTRAINT users_email_shape     CHECK (email::text ~ '^[^@[:space:]]+@[^@[:space:]]+[.][^@[:space:]]+$'),
    CONSTRAINT users_password_hash_len CHECK (length(password_hash) >= 20),
    CONSTRAINT users_display_name_len  CHECK (length(display_name) BETWEEN 1 AND 64),
    CONSTRAINT users_bio_len           CHECK (length(bio) <= 2000),
    -- URL 字段只接受 http/https（规格书 §7.2 第 6 条）
    CONSTRAINT users_avatar_scheme CHECK (avatar_url IS NULL OR avatar_url ~* '^https?://'),
    CONSTRAINT users_timezone_len  CHECK (length(timezone) BETWEEN 1 AND 64)
);

-- 软删除语义下的唯一性：删掉的用户不占用 username / email
CREATE UNIQUE INDEX users_username_unique ON users (username) WHERE deleted_at IS NULL;
CREATE UNIQUE INDEX users_email_unique    ON users (email)    WHERE deleted_at IS NULL;

-- §4.4.6：数据库层保证 group='root' 的行**最多一条**（永久，即使被软删除也不允许第二条）
CREATE UNIQUE INDEX users_single_root ON users (group_key) WHERE group_key = 'root';

CREATE INDEX users_group_key_idx ON users (group_key) WHERE deleted_at IS NULL;
CREATE INDEX users_created_at_idx ON users (created_at DESC);

-- updated_at 自动维护。后续迁移里的表复用同一个函数。
CREATE FUNCTION set_updated_at() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    NEW.updated_at := now();
    RETURN NEW;
END;
$$;

CREATE TRIGGER users_set_updated_at
    BEFORE UPDATE ON users
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();
