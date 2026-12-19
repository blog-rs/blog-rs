-- 0005: 互动 —— 评论、点赞、收藏

-- ---------------------------------------------------------------------------
-- 评论：支持层级但**限制最大深度为 2 层**（顶层 + 1 层回复），避免无限嵌套
-- status: pending（待审批）/ visible / hidden（管理员隐藏）/ deleted
-- ---------------------------------------------------------------------------
CREATE TABLE comments (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    article_id uuid NOT NULL REFERENCES articles (id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    parent_id  uuid REFERENCES comments (id) ON DELETE CASCADE,
    -- 冗余深度列：让「最大 2 层」成为数据库可断言的约束，而不是仅靠应用层
    depth      smallint NOT NULL DEFAULT 0,
    content_md text NOT NULL,
    status     comment_status NOT NULL DEFAULT 'visible',
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    deleted_at timestamptz,

    CONSTRAINT comments_content_len CHECK (length(content_md) BETWEEN 1 AND 10000),
    CONSTRAINT comments_depth_range CHECK (depth IN (0, 1)),
    -- 深度与父引用必须自洽
    CONSTRAINT comments_depth_parent CHECK ((depth = 0) = (parent_id IS NULL))
);

-- 评论列表的主查询路径：按文章取可见评论，时间正序（配合游标）
CREATE INDEX comments_article_idx
    ON comments (article_id, created_at, id)
    WHERE deleted_at IS NULL AND status = 'visible';

-- 待审队列（站点级与文章级都走它）
CREATE INDEX comments_pending_idx
    ON comments (created_at, id)
    WHERE deleted_at IS NULL AND status = 'pending';

CREATE INDEX comments_user_idx ON comments (user_id, created_at DESC);
CREATE INDEX comments_parent_idx ON comments (parent_id) WHERE parent_id IS NOT NULL;

CREATE TRIGGER comments_set_updated_at
    BEFORE UPDATE ON comments
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- 点赞：user_id + article_id 唯一
-- 软删除 + 部分唯一索引，让 PUT 可以幂等「复活」而不是撞唯一约束
-- ---------------------------------------------------------------------------
CREATE TABLE likes (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    article_id uuid NOT NULL REFERENCES articles (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    deleted_at timestamptz
);

CREATE UNIQUE INDEX likes_user_article_unique
    ON likes (user_id, article_id) WHERE deleted_at IS NULL;

CREATE INDEX likes_article_idx ON likes (article_id) WHERE deleted_at IS NULL;

-- ---------------------------------------------------------------------------
-- 收藏：同 likes，但保留 created_at 供「收藏夹排序」
-- ---------------------------------------------------------------------------
CREATE TABLE bookmarks (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    article_id uuid NOT NULL REFERENCES articles (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    deleted_at timestamptz
);

CREATE UNIQUE INDEX bookmarks_user_article_unique
    ON bookmarks (user_id, article_id) WHERE deleted_at IS NULL;

-- 收藏夹列表：按收藏时间倒序
CREATE INDEX bookmarks_user_created_idx
    ON bookmarks (user_id, created_at DESC, id DESC) WHERE deleted_at IS NULL;

CREATE INDEX bookmarks_article_idx ON bookmarks (article_id) WHERE deleted_at IS NULL;
