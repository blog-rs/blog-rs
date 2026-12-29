-- The scheduler persists publication asynchronously. Readers see the same
-- effective state and sort key on either side of that write, using database time.
CREATE VIEW article_reads AS
SELECT id, slug, title, summary, content_md, reading_minutes, locale,
       category_id, author_id, view_count, allow_comment, require_comment_approval,
       created_at, updated_at, deleted_at, now() AS read_at,
       CASE WHEN due THEN 'published'::article_status ELSE status END AS status,
       CASE WHEN due THEN publish_at ELSE published_at END AS published_at,
       CASE WHEN due THEN NULL ELSE publish_at END AS publish_at,
       ((status = 'published' AND published_at <= now()) OR due) AS is_public
FROM (
    SELECT articles.*, (status = 'scheduled' AND publish_at <= now()) AS due
    FROM articles
) AS source;

-- Preserve old UUID-shaped slugs while giving a real id precedence, even
-- when the article it identifies is private.
CREATE FUNCTION article_id_for_key(candidate uuid, literal_slug text)
RETURNS uuid LANGUAGE sql STABLE AS $$
    SELECT COALESCE(
        (SELECT id FROM articles WHERE id = candidate AND deleted_at IS NULL),
        (SELECT id FROM articles WHERE slug = literal_slug::citext AND deleted_at IS NULL)
    )
$$;
