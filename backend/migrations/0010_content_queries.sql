-- Preserve list reading estimates without transferring or scanning Markdown on every list read.
CREATE FUNCTION article_reading_minutes(markdown text) RETURNS integer
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    WITH prose AS (
        SELECT regexp_replace(regexp_replace(markdown, '```.*?```', ' ', 'gs'),
                              '`[^`]*`', ' ', 'g') AS value
    ), split AS (
        SELECT value, regexp_replace(value COLLATE "C",
                   '[㐀-䶿一-鿿豈-﫿぀-ヿ가-힯]', ' ', 'g') AS other_words,
               regexp_count(value COLLATE "C", '[㐀-䶿一-鿿豈-﫿぀-ヿ가-힯]') AS cjk_count
        FROM prose
    )
    SELECT greatest(1, round((cjk_count + 2 * (
        SELECT count(*) FROM regexp_split_to_table(other_words, '\s+') AS part(word)
        WHERE word ~ '[[:alnum:]]'
    )) / 400.0)::integer) FROM split;
$$;

ALTER TABLE articles
    ADD COLUMN reading_minutes integer GENERATED ALWAYS AS (article_reading_minutes(content_md)) STORED,
    ADD COLUMN locale text NOT NULL DEFAULT 'zh-CN',
    ADD CONSTRAINT articles_locale CHECK (locale IN ('zh-CN', 'en'));

CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE INDEX articles_title_trgm_idx ON articles USING gin (title gin_trgm_ops) WHERE deleted_at IS NULL;
CREATE INDEX articles_content_trgm_idx ON articles USING gin (content_md gin_trgm_ops) WHERE deleted_at IS NULL;
CREATE INDEX articles_view_count_idx ON articles (view_count DESC, id DESC) WHERE deleted_at IS NULL;
CREATE INDEX categories_name_cursor_idx ON categories (name, id) WHERE deleted_at IS NULL;

-- A visit changes the counter without moving an article in the editorial update feed.
DROP TRIGGER articles_set_updated_at ON articles;
CREATE TRIGGER articles_set_updated_at
    BEFORE UPDATE OF slug, title, summary, content_md, category_id, author_id, status,
                     published_at, publish_at, allow_comment, require_comment_approval, locale, deleted_at
    ON articles FOR EACH ROW EXECUTE FUNCTION set_updated_at();
