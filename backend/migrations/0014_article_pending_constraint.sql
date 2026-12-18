-- 0014: 重建 article_status 状态约束，纳入 pending。
--
-- pending 与 draft 一样：不允许有 publish_at / published_at。

BEGIN;

ALTER TABLE articles DROP CONSTRAINT IF EXISTS article_status_timing;

ALTER TABLE articles ADD CONSTRAINT article_status_timing CHECK (
    (status = 'draft' AND publish_at IS NULL AND published_at IS NULL)
    OR (status = 'pending' AND publish_at IS NULL AND published_at IS NULL)
    OR (status = 'scheduled' AND publish_at IS NOT NULL AND published_at IS NULL)
    OR (status = 'published' AND published_at IS NOT NULL)
    OR (status = 'archived' AND published_at IS NOT NULL)
);

COMMIT;
