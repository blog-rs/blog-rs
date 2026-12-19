-- 0001: 扩展与枚举类型
--
-- 约定（DESIGN §3.1）：
--   * 主键统一 uuid（应用层生成 UUID v7；DEFAULT gen_random_uuid() 仅作兜底）
--   * 所有时间列为 timestamptz，服务端统一 UTC（在连接参数中设置 TimeZone）
--   * 软删除列统一命名 deleted_at，唯一约束一律使用部分唯一索引
--
-- 本迁移只创建扩展与枚举，不创建任何表，便于后续迁移独立演进。

-- citext：让 username / email / slug 的大小写不敏感唯一性由数据库类型保证，
-- 而不是靠应用层 lower()（应用层漏掉一处就会出现重复账号）。
-- citext 自 PostgreSQL 13 起属于 trusted extension，数据库属主即可创建。
CREATE EXTENSION IF NOT EXISTS citext;

-- 页面状态：页面要么是草稿，要么已发布。
CREATE TYPE content_status AS ENUM ('draft', 'published');

-- 文章状态：比页面多出 scheduled（定时发布）与 archived（归档）。
CREATE TYPE article_status AS ENUM ('draft', 'scheduled', 'published', 'archived');

-- 评论状态：pending 用于「开启审批」的站点（DESIGN §10.4）。
CREATE TYPE comment_status AS ENUM ('pending', 'visible', 'hidden', 'deleted');

-- 用户状态：禁用是「可逆」操作，删除走 deleted_at。
CREATE TYPE user_status AS ENUM ('active', 'disabled');

-- 权限差量效果：deny 永远优先于 allow（DESIGN §4.1）。
CREATE TYPE perm_effect AS ENUM ('allow', 'deny');

COMMENT ON TYPE content_status IS '页面状态：draft=草稿, published=已发布';
COMMENT ON TYPE article_status IS '文章状态：draft=草稿, scheduled=定时待发, published=已发布, archived=已归档';
COMMENT ON TYPE comment_status IS '评论状态：pending=待审核, visible=可见, hidden=被隐藏, deleted=已删除';
COMMENT ON TYPE user_status IS '用户状态：active=正常, disabled=已禁用';
COMMENT ON TYPE perm_effect IS '权限差量效果：allow=授予, deny=拒绝（deny 优先）';
