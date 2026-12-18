-- 0007: 触发器与不变量
--
-- 这一层是**数据库兜底**：即使应用层出现 bug，这些不变量也不会被破坏。
-- 规格书 §4.4 的 8 条不变量里，能在数据库层强制的都在这里落地：
--   §4.4.5 root 不可被授予角色 / 不可被个人覆盖
--   §4.4.6 root 最多一条（部分唯一索引，见 0002）
--   审计日志只追加

-- ---------------------------------------------------------------------------
-- 通用：拒绝任何修改（用于只读表）
-- ---------------------------------------------------------------------------
CREATE FUNCTION reject_mutation() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'table % is read-only (operation %)', TG_TABLE_NAME, TG_OP
        USING ERRCODE = 'restrict_violation',
              HINT = 'this table is seeded by migrations and must not be changed at runtime';
END;
$$;

-- 用户组固定 6 条，不可通过 API 增删改（规格书 §4.2）
CREATE TRIGGER groups_immutable
    BEFORE UPDATE OR DELETE ON groups
    FOR EACH STATEMENT EXECUTE FUNCTION reject_mutation();

-- 权限点镜像由迁移播种，运行时不得修改（保证代码枚举与数据库一致）
CREATE TRIGGER permissions_immutable
    BEFORE UPDATE OR DELETE ON permissions
    FOR EACH STATEMENT EXECUTE FUNCTION reject_mutation();

-- 审计日志只追加，不提供删除接口（规格书 §3）
CREATE TRIGGER audit_logs_append_only
    BEFORE UPDATE OR DELETE ON audit_logs
    FOR EACH STATEMENT EXECUTE FUNCTION reject_mutation();

-- ---------------------------------------------------------------------------
-- 告警：只允许「确认」，不允许改写内容或删除
-- ---------------------------------------------------------------------------
CREATE FUNCTION alerts_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'alerts is append-only; acknowledgement is the only allowed change'
            USING ERRCODE = 'restrict_violation';
    END IF;

    IF NEW.severity   IS DISTINCT FROM OLD.severity
       OR NEW.kind        IS DISTINCT FROM OLD.kind
       OR NEW.subject     IS DISTINCT FROM OLD.subject
       OR NEW.message     IS DISTINCT FROM OLD.message
       OR NEW.details     IS DISTINCT FROM OLD.details
       OR NEW.created_at  IS DISTINCT FROM OLD.created_at
    THEN
        RAISE EXCEPTION 'alerts content is immutable; only acknowledgement may change'
            USING ERRCODE = 'restrict_violation';
    END IF;

    -- 不允许「取消确认」，否则 ack 就失去审计意义
    IF OLD.acknowledged_at IS NOT NULL AND NEW.acknowledged_at IS NULL THEN
        RAISE EXCEPTION 'alert acknowledgement cannot be reverted'
            USING ERRCODE = 'restrict_violation';
    END IF;

    RETURN NEW;
END;
$$;

CREATE TRIGGER alerts_guard_update
    BEFORE UPDATE OR DELETE ON alerts
    FOR EACH ROW EXECUTE FUNCTION alerts_guard();

-- ---------------------------------------------------------------------------
-- §4.4.5：root 不可被授予任何角色，也不能被个人权限覆盖修改
-- 它的权限是硬编码全集，任何角色/覆盖都无意义且可能造成误解
-- ---------------------------------------------------------------------------
CREATE FUNCTION forbid_root_role_or_override() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    target_group text;
BEGIN
    SELECT group_key INTO target_group FROM users WHERE id = NEW.user_id;

    IF target_group = 'root' THEN
        RAISE EXCEPTION 'root cannot be granted roles or permission overrides'
            USING ERRCODE = 'restrict_violation';
    END IF;

    RETURN NEW;
END;
$$;

CREATE TRIGGER user_roles_forbid_root
    BEFORE INSERT OR UPDATE ON user_roles
    FOR EACH ROW EXECUTE FUNCTION forbid_root_role_or_override();

CREATE TRIGGER user_overrides_forbid_root
    BEFORE INSERT OR UPDATE ON user_permission_overrides
    FOR EACH ROW EXECUTE FUNCTION forbid_root_role_or_override();

-- ---------------------------------------------------------------------------
-- 分类最多 2 层：父节点必须自身是顶层
-- ---------------------------------------------------------------------------
CREATE FUNCTION categories_max_depth() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    parent_parent uuid;
BEGIN
    IF NEW.parent_id IS NULL THEN
        RETURN NEW;
    END IF;

    SELECT parent_id INTO parent_parent FROM categories WHERE id = NEW.parent_id;

    IF NOT FOUND THEN
        RAISE EXCEPTION 'parent category % does not exist', NEW.parent_id
            USING ERRCODE = 'foreign_key_violation';
    END IF;

    IF parent_parent IS NOT NULL THEN
        RAISE EXCEPTION 'categories support at most 2 levels'
            USING ERRCODE = 'check_violation',
              HINT = 'the parent category must itself be top level';
    END IF;

    RETURN NEW;
END;
$$;

CREATE TRIGGER categories_depth_guard
    BEFORE INSERT OR UPDATE OF parent_id ON categories
    FOR EACH ROW EXECUTE FUNCTION categories_max_depth();

-- ---------------------------------------------------------------------------
-- 评论：深度与父引用的一致性
--   * 顶层评论 depth = 0
--   * 回复的父评论必须是同文章的顶层评论，且 reply 的 depth 恒为 1
-- 这样「最大 2 层」成为数据库可断言的事实，而不是只靠应用层自觉
-- ---------------------------------------------------------------------------
CREATE FUNCTION comments_depth_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    parent_article uuid;
    parent_depth   smallint;
BEGIN
    IF NEW.parent_id IS NULL THEN
        NEW.depth := 0;
        RETURN NEW;
    END IF;

    SELECT article_id, depth INTO parent_article, parent_depth
    FROM comments WHERE id = NEW.parent_id;

    IF NOT FOUND THEN
        RAISE EXCEPTION 'parent comment % does not exist', NEW.parent_id
            USING ERRCODE = 'foreign_key_violation';
    END IF;

    IF parent_article <> NEW.article_id THEN
        RAISE EXCEPTION 'parent comment belongs to a different article'
            USING ERRCODE = 'check_violation';
    END IF;

    IF parent_depth <> 0 THEN
        RAISE EXCEPTION 'comments support at most 2 levels'
            USING ERRCODE = 'check_violation',
              HINT = 'a reply can only target a top-level comment';
    END IF;

    NEW.depth := 1;
    RETURN NEW;
END;
$$;

CREATE TRIGGER comments_depth_guard
    BEFORE INSERT OR UPDATE OF parent_id, article_id ON comments
    FOR EACH ROW EXECUTE FUNCTION comments_depth_guard();

-- ---------------------------------------------------------------------------
-- site_settings.updated_at 自动维护
-- ---------------------------------------------------------------------------
CREATE FUNCTION touch_site_settings() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    NEW.updated_at := now();
    RETURN NEW;
END;
$$;

CREATE TRIGGER site_settings_touch
    BEFORE UPDATE ON site_settings
    FOR EACH ROW EXECUTE FUNCTION touch_site_settings();
