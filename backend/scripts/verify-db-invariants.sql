-- 数据库层不变量验证
--
-- 用法（在 blog-postgres 容器内）：
--   container exec -i blog-postgres psql -U blog -d blog -v ON_ERROR_STOP=1 -f - < scripts/verify-db-invariants.sql
--
-- 目的：逐条尝试**违反**规格书 §4.4 与 §3 的数据库层约束，确认数据库确实会拒绝。
-- 只靠"应用层会拦截"是不够的——应用层有 bug 时，这些约束是最后一道防线。
-- 每条测试都用 EXCEPTION 块捕获预期错误，因此脚本可重复执行且不留下脏数据。
--
-- 注意：PL/pgSQL 变量一律用 `v_` 前缀。不加前缀时，变量名会与同名的列名冲突，
-- 报错 `column reference "article_id" is ambiguous`（本脚本第一版就踩了这个坑）。

\set ON_ERROR_STOP on

BEGIN;

-- ===========================================================================
-- 准备数据
-- ===========================================================================
DO $$
DECLARE
    v_normal  uuid;
    v_root    uuid;
    v_article uuid;
    v_c1      uuid;
    v_c2      uuid;
BEGIN
    -- 幂等清理
    DELETE FROM likes     WHERE likes.article_id IN (SELECT a.id FROM articles a WHERE a.slug = 'inv-article');
    DELETE FROM bookmarks WHERE bookmarks.article_id IN (SELECT a.id FROM articles a WHERE a.slug = 'inv-article');
    DELETE FROM comments  WHERE comments.article_id IN (SELECT a.id FROM articles a WHERE a.slug = 'inv-article');
    DELETE FROM articles  WHERE articles.slug = 'inv-article';
    DELETE FROM categories WHERE categories.slug IN ('inv-c1', 'inv-c2', 'inv-c3');
    DELETE FROM user_permissions WHERE user_permissions.user_id IN (SELECT u.id FROM users u WHERE u.username IN ('inv-normal', 'inv-root'));
    DELETE FROM users WHERE users.username IN ('inv-normal', 'inv-root');

    INSERT INTO users (username, email, password_hash, display_name, group_key)
    VALUES ('inv-normal', 'inv-normal@example.com', repeat('x', 60), 'Inv Normal', 'reader')
    RETURNING id INTO v_normal;

    INSERT INTO users (username, email, password_hash, display_name, group_key)
    VALUES ('inv-root', 'inv-root@example.com', repeat('x', 60), 'Inv Root', 'root')
    RETURNING id INTO v_root;

    INSERT INTO articles (slug, title, content_md, author_id, status, published_at)
    VALUES ('inv-article', 'Invariant Test', 'body', v_normal, 'published', now())
    RETURNING id INTO v_article;

    INSERT INTO categories (slug, name, owner_id) VALUES ('inv-c1', 'C1', v_normal) RETURNING id INTO v_c1;
    INSERT INTO categories (slug, name, owner_id, parent_id) VALUES ('inv-c2', 'C2', v_normal, v_c1) RETURNING id INTO v_c2;

    RAISE NOTICE '[setup] ok';
END $$;

-- ===========================================================================
-- 1. 用户组固定 6 条，不可增删改（规格书 §4.2）
-- ===========================================================================
DO $$
BEGIN
    BEGIN
        UPDATE groups SET name = 'Hacked' WHERE groups.key = 'reader';
        RAISE NOTICE '[FAIL] groups UPDATE was allowed';
    EXCEPTION WHEN restrict_violation THEN
        RAISE NOTICE '[PASS] groups 不可 UPDATE';
    END;

    BEGIN
        DELETE FROM groups WHERE groups.key = 'reader';
        RAISE NOTICE '[FAIL] groups DELETE was allowed';
    EXCEPTION WHEN restrict_violation THEN
        RAISE NOTICE '[PASS] groups 不可 DELETE';
    END;
END $$;

-- ===========================================================================
-- 2. 权限掩码：必须是单个十六进制字符，结构必须是 post/comment 的 own/other
-- ===========================================================================
DO $$
DECLARE
    v_normal uuid;
BEGIN
    SELECT u.id INTO v_normal FROM users u WHERE u.username = 'inv-normal';

    BEGIN
        INSERT INTO user_permissions (user_id, permissions)
        VALUES (v_normal, '{"post":{"own":"10","other":"1"},"comment":{"own":"F","other":"1"}}'::jsonb);
        RAISE NOTICE '[FAIL] two-digit mask was allowed';
    EXCEPTION WHEN raise_exception THEN
        RAISE NOTICE '[PASS] 超过一位的掩码被拒';
    END;

    BEGIN
        INSERT INTO user_permissions (user_id, permissions)
        VALUES (v_normal, '{"post":{"own":"G","other":"1"},"comment":{"own":"F","other":"1"}}'::jsonb);
        RAISE NOTICE '[FAIL] non-hex mask was allowed';
    EXCEPTION WHEN raise_exception THEN
        RAISE NOTICE '[PASS] 非十六进制掩码被拒';
    END;

    BEGIN
        INSERT INTO user_permissions (user_id, permissions)
        VALUES (v_normal, '{"post":{"own":"F"},"comment":{"own":"F","other":"F"}}'::jsonb);
        RAISE NOTICE '[FAIL] missing scope was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] 缺少 other 范围的矩阵被拒';
    END;

    INSERT INTO user_permissions (user_id, permissions)
    VALUES (v_normal, '{"post":{"own":"F","other":"1"},"comment":{"own":"F","other":"1"}}'::jsonb)
    ON CONFLICT (user_id) DO NOTHING;
    RAISE NOTICE '[PASS] 合法矩阵可以写入';
END $$;

-- ===========================================================================
-- 3. 审计日志只追加（规格书 §3）
-- ===========================================================================
DO $$
DECLARE
    v_log bigint;
BEGIN
    INSERT INTO audit_logs (action, target_type) VALUES ('inv.test', 'test') RETURNING id INTO v_log;

    BEGIN
        UPDATE audit_logs SET action = 'tampered' WHERE audit_logs.id = v_log;
        RAISE NOTICE '[FAIL] audit_logs UPDATE was allowed';
    EXCEPTION WHEN restrict_violation THEN
        RAISE NOTICE '[PASS] audit_logs 不可 UPDATE';
    END;

    BEGIN
        DELETE FROM audit_logs WHERE audit_logs.id = v_log;
        RAISE NOTICE '[FAIL] audit_logs DELETE was allowed';
    EXCEPTION WHEN restrict_violation THEN
        RAISE NOTICE '[PASS] audit_logs 不可 DELETE';
    END;
END $$;

-- ===========================================================================
-- 4. root 最多一条（规格书 §4.4.6）—— 部分唯一索引
-- ===========================================================================
DO $$
BEGIN
    BEGIN
        INSERT INTO users (username, email, password_hash, display_name, group_key)
        VALUES ('inv-root2', 'inv-root2@example.com', repeat('x', 60), 'Root 2', 'root');
        RAISE NOTICE '[FAIL] second root row was allowed';
    EXCEPTION WHEN unique_violation THEN
        RAISE NOTICE '[PASS] root 最多一条（部分唯一索引生效）';
    END;
END $$;

-- ===========================================================================
-- 5. 已删除的 RBAC 表确实不存在（0012 迁移）
-- ===========================================================================
DO $$
BEGIN
    IF to_regclass('public.roles') IS NULL
       AND to_regclass('public.user_roles') IS NULL
       AND to_regclass('public.user_permission_overrides') IS NULL
       AND to_regclass('public.permissions') IS NULL THEN
        RAISE NOTICE '[PASS] 旧 RBAC 表已删除';
    ELSE
        RAISE NOTICE '[FAIL] 旧 RBAC 表仍然存在';
    END IF;
END $$;

-- ===========================================================================
-- 5b. 封禁记录：每用户最多一条生效记录，原因长度受限
-- ===========================================================================
DO $$
DECLARE
    v_normal uuid;
    v_ban    uuid;
BEGIN
    SELECT u.id INTO v_normal FROM users u WHERE u.username = 'inv-normal';

    INSERT INTO user_bans (user_id, reason) VALUES (v_normal, 'inv test') RETURNING id INTO v_ban;

    BEGIN
        INSERT INTO user_bans (user_id, reason) VALUES (v_normal, 'second active ban');
        RAISE NOTICE '[FAIL] second active ban was allowed';
    EXCEPTION WHEN unique_violation THEN
        RAISE NOTICE '[PASS] 每用户最多一条生效封禁';
    END;

    UPDATE user_bans SET lifted_at = now() WHERE id = v_ban;
    RAISE NOTICE '[PASS] 封禁可以被解除';

    BEGIN
        INSERT INTO user_bans (user_id, reason) VALUES (v_normal, repeat('x', 501));
        RAISE NOTICE '[FAIL] oversized ban reason was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] 封禁原因超过 500 字符被拒';
    END;
END $$;

-- ===========================================================================
-- 6. 分类最多 2 层
-- ===========================================================================
DO $$
DECLARE
    v_c2     uuid;
    v_normal uuid;
BEGIN
    SELECT c.id INTO v_c2 FROM categories c WHERE c.slug = 'inv-c2';
    SELECT u.id INTO v_normal FROM users u WHERE u.username = 'inv-normal';

    BEGIN
        INSERT INTO categories (slug, name, owner_id, parent_id)
        VALUES ('inv-c3', 'C3', v_normal, v_c2);
        RAISE NOTICE '[FAIL] third-level category was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] 分类最多 2 层';
    END;
END $$;

-- ===========================================================================
-- 7. 评论最多 2 层，且父评论必须同文章
-- ===========================================================================
DO $$
DECLARE
    v_article uuid;
    v_normal  uuid;
    v_top     uuid;
    v_reply   uuid;
    v_other   uuid;
BEGIN
    SELECT a.id INTO v_article FROM articles a WHERE a.slug = 'inv-article';
    SELECT u.id INTO v_normal FROM users u WHERE u.username = 'inv-normal';

    INSERT INTO comments (article_id, user_id, content_md)
    VALUES (v_article, v_normal, 'top level') RETURNING id INTO v_top;

    INSERT INTO comments (article_id, user_id, parent_id, content_md)
    VALUES (v_article, v_normal, v_top, 'reply') RETURNING id INTO v_reply;

    BEGIN
        INSERT INTO comments (article_id, user_id, parent_id, content_md)
        VALUES (v_article, v_normal, v_reply, 'reply to reply');
        RAISE NOTICE '[FAIL] third-level comment was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] 评论最多 2 层';
    END;

    -- 父评论必须属于同一篇文章
    INSERT INTO articles (slug, title, author_id, status, published_at)
    VALUES ('inv-article-2', 'Other', v_normal, 'published', now()) RETURNING id INTO v_other;

    BEGIN
        INSERT INTO comments (article_id, user_id, parent_id, content_md)
        VALUES (v_other, v_normal, v_top, 'cross-article reply');
        RAISE NOTICE '[FAIL] cross-article parent was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] 父评论必须属于同一篇文章';
    END;
END $$;

-- ===========================================================================
-- 8. 告警只可确认，不可改写或删除
-- ===========================================================================
DO $$
DECLARE
    v_alert bigint;
BEGIN
    INSERT INTO alerts (severity, kind, subject, message)
    VALUES ('warning', 'eol', 'inv', 'test alert') RETURNING id INTO v_alert;

    BEGIN
        UPDATE alerts SET message = 'tampered' WHERE alerts.id = v_alert;
        RAISE NOTICE '[FAIL] alerts content UPDATE was allowed';
    EXCEPTION WHEN restrict_violation THEN
        RAISE NOTICE '[PASS] alerts 内容不可改写';
    END;

    UPDATE alerts SET acknowledged_at = now() WHERE alerts.id = v_alert;
    RAISE NOTICE '[PASS] alerts 可以确认';

    BEGIN
        UPDATE alerts SET acknowledged_at = NULL WHERE alerts.id = v_alert;
        RAISE NOTICE '[FAIL] un-acknowledging was allowed';
    EXCEPTION WHEN restrict_violation THEN
        RAISE NOTICE '[PASS] 确认不可撤销';
    END;

    BEGIN
        DELETE FROM alerts WHERE alerts.id = v_alert;
        RAISE NOTICE '[FAIL] alerts DELETE was allowed';
    EXCEPTION WHEN restrict_violation THEN
        RAISE NOTICE '[PASS] alerts 不可 DELETE';
    END;
END $$;

-- ===========================================================================
-- 9. 文章状态机约束
-- ===========================================================================
DO $$
DECLARE
    v_normal uuid;
BEGIN
    SELECT u.id INTO v_normal FROM users u WHERE u.username = 'inv-normal';

    BEGIN
        INSERT INTO articles (slug, title, author_id, status, publish_at)
        VALUES ('inv-bad', 'Bad', v_normal, 'draft', now());
        RAISE NOTICE '[FAIL] draft with publish_at was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] draft 不允许带 publish_at';
    END;

    BEGIN
        INSERT INTO articles (slug, title, author_id, status)
        VALUES ('inv-bad2', 'Bad2', v_normal, 'published');
        RAISE NOTICE '[FAIL] published without published_at was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] published 必须有 published_at';
    END;
END $$;

-- ===========================================================================
-- 10. 媒体约束：2 MiB 上限 / MIME 白名单（SVG 被拒）
-- ===========================================================================
DO $$
DECLARE
    v_normal uuid;
    v_hash   bytea := decode(repeat('00', 32), 'hex');
BEGIN
    SELECT u.id INTO v_normal FROM users u WHERE u.username = 'inv-normal';

    BEGIN
        INSERT INTO media (owner_id, storage_backend, object_key, sha256, mime, size_bytes, width, height)
        VALUES (v_normal, 'local', 'inv/big.png', v_hash, 'image/png', 2097153, 10, 10);
        RAISE NOTICE '[FAIL] oversize media was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] 媒体超过 2 MiB 被拒';
    END;

    BEGIN
        INSERT INTO media (owner_id, storage_backend, object_key, sha256, mime, size_bytes, width, height)
        VALUES (v_normal, 'local', 'inv/x.svg', v_hash, 'image/svg+xml', 100, 10, 10);
        RAISE NOTICE '[FAIL] SVG was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] SVG 被拒（防存储型 XSS）';
    END;

    BEGIN
        INSERT INTO media (owner_id, storage_backend, object_key, sha256, mime, size_bytes, width, height)
        VALUES (v_normal, 'local', 'inv/huge.png', v_hash, 'image/png', 100, 10000, 10000);
        RAISE NOTICE '[FAIL] decompression bomb was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] 像素超限被拒（解压炸弹防护）';
    END;
END $$;

-- ===========================================================================
-- 11. 设置的键白名单
-- ===========================================================================
DO $$
BEGIN
    BEGIN
        INSERT INTO site_settings (key, value) VALUES ('evil.key', '1');
        RAISE NOTICE '[FAIL] unknown setting key was allowed';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '[PASS] 未知设置键被拒（白名单）';
    END;
END $$;

-- 全部回滚：本脚本不对数据库留下任何改动
ROLLBACK;

\echo ''
\echo '不变量验证结束（事务已回滚，无残留数据）'
