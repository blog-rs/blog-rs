-- 0004: 内容 —— 页面、分类、文章、slug 历史
--
-- 状态机约束（DESIGN.md §10.5）：
--   articles.status = draft      → publish_at IS NULL AND published_at IS NULL
--                     scheduled  → publish_at IS NOT NULL
--                     published  → published_at IS NOT NULL
--                     archived   → published_at IS NOT NULL（保留原发布时间）

-- ---------------------------------------------------------------------------
-- slug 历史：改 slug 后旧链接可以 301 而不是 404（规格书 §5 要求）
-- ---------------------------------------------------------------------------
CREATE TABLE slug_history (
    resource_type text NOT NULL,
    old_slug      citext NOT NULL,
    resource_id   uuid NOT NULL,
    changed_at    timestamptz NOT NULL DEFAULT now(),

    PRIMARY KEY (resource_type, old_slug),
    CONSTRAINT slug_history_type CHECK (resource_type IN ('page', 'article', 'category')),
    CONSTRAINT slug_history_slug_format CHECK (old_slug::text ~ '^[a-z0-9][a-z0-9-]{0,127}$')
);

CREATE INDEX slug_history_resource_idx ON slug_history (resource_type, resource_id);

-- ---------------------------------------------------------------------------
-- 页面（站点级内容，如「关于我」）
-- ---------------------------------------------------------------------------
CREATE TABLE pages (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    slug         citext NOT NULL,
    title        text NOT NULL,
    content_md   text NOT NULL DEFAULT '',
    status       content_status NOT NULL DEFAULT 'draft',
    published_at timestamptz,
    author_id    uuid NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    deleted_at   timestamptz,

    CONSTRAINT pages_slug_format CHECK (slug::text ~ '^[a-z0-9][a-z0-9-]{0,127}$'),
    CONSTRAINT pages_title_len   CHECK (length(title) BETWEEN 1 AND 200),
    CONSTRAINT pages_content_len CHECK (length(content_md) <= 500000),
    CONSTRAINT pages_published_consistency CHECK (
        (status = 'published' AND published_at IS NOT NULL)
        OR (status = 'draft' AND published_at IS NULL)
    )
);

CREATE UNIQUE INDEX pages_slug_unique ON pages (slug) WHERE deleted_at IS NULL;
CREATE INDEX pages_listing_idx ON pages (status, published_at DESC, id DESC) WHERE deleted_at IS NULL;
CREATE INDEX pages_author_idx  ON pages (author_id, created_at DESC) WHERE deleted_at IS NULL;

CREATE TRIGGER pages_set_updated_at
    BEFORE UPDATE ON pages
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- 分类（= 规格书里的「文章分组」；与「用户组 groups」是完全不同的概念）
-- 最多 2 层：父节点必须自身是顶层（由 0007 的触发器强制）
-- ---------------------------------------------------------------------------
CREATE TABLE categories (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    slug        citext NOT NULL,
    name        text NOT NULL,
    description text NOT NULL DEFAULT '',
    owner_id    uuid NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    parent_id   uuid REFERENCES categories (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    deleted_at  timestamptz,

    CONSTRAINT categories_slug_format CHECK (slug::text ~ '^[a-z0-9][a-z0-9-]{0,127}$'),
    CONSTRAINT categories_name_len    CHECK (length(name) BETWEEN 1 AND 64),
    CONSTRAINT categories_desc_len    CHECK (length(description) <= 500),
    CONSTRAINT categories_not_self_parent CHECK (parent_id IS NULL OR parent_id <> id)
);

CREATE UNIQUE INDEX categories_slug_unique ON categories (slug) WHERE deleted_at IS NULL;
CREATE INDEX categories_parent_idx ON categories (parent_id) WHERE deleted_at IS NULL;
CREATE INDEX categories_owner_idx  ON categories (owner_id) WHERE deleted_at IS NULL;

CREATE TRIGGER categories_set_updated_at
    BEFORE UPDATE ON categories
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- 文章
-- ---------------------------------------------------------------------------
CREATE TABLE articles (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    slug         citext NOT NULL,
    title        text NOT NULL,
    summary      text,
    content_md   text NOT NULL DEFAULT '',
    category_id  uuid REFERENCES categories (id) ON DELETE SET NULL,
    author_id    uuid NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    status       article_status NOT NULL DEFAULT 'draft',
    published_at timestamptz,
    -- 定时发布时间；只由调度器在到点时转成 published_at
    publish_at   timestamptz,
    view_count   bigint NOT NULL DEFAULT 0,
    allow_comment boolean NOT NULL DEFAULT true,
    -- 三态：继承站点设置 / 强制需要审批 / 强制不需要审批
    require_comment_approval text NOT NULL DEFAULT 'inherit',
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    deleted_at   timestamptz,

    CONSTRAINT articles_slug_format CHECK (slug::text ~ '^[a-z0-9][a-z0-9-]{0,127}$'),
    CONSTRAINT articles_title_len   CHECK (length(title) BETWEEN 1 AND 200),
    CONSTRAINT articles_summary_len CHECK (summary IS NULL OR length(summary) <= 500),
    CONSTRAINT articles_content_len CHECK (length(content_md) <= 500000),
    CONSTRAINT articles_view_count_nonneg CHECK (view_count >= 0),
    CONSTRAINT articles_approval_enum CHECK (require_comment_approval IN ('inherit', 'on', 'off')),

    -- 状态机不变量
    CONSTRAINT articles_state_machine CHECK (
        (status = 'draft'     AND publish_at IS NULL     AND published_at IS NULL)
        OR (status = 'scheduled' AND publish_at IS NOT NULL AND published_at IS NULL)
        OR (status = 'published' AND published_at IS NOT NULL)
        OR (status = 'archived'  AND published_at IS NOT NULL)
    )
);

CREATE UNIQUE INDEX articles_slug_unique ON articles (slug) WHERE deleted_at IS NULL;

-- 公开列表的主查询路径：只取已发布、按发布时间倒序、游标分页
CREATE INDEX articles_listing_idx
    ON articles (status, published_at DESC, id DESC)
    WHERE deleted_at IS NULL;

-- 分类下的文章
CREATE INDEX articles_category_idx
    ON articles (category_id, published_at DESC)
    WHERE deleted_at IS NULL;

-- 作者的草稿箱
CREATE INDEX articles_author_idx
    ON articles (author_id, created_at DESC)
    WHERE deleted_at IS NULL;

-- 调度器扫描：到点的定时文章
CREATE INDEX articles_due_publish_idx
    ON articles (publish_at)
    WHERE status = 'scheduled' AND deleted_at IS NULL;

CREATE TRIGGER articles_set_updated_at
    BEFORE UPDATE ON articles
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();
