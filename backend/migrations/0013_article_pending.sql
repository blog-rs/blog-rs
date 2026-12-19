-- 0013: 文章状态新增 pending（审批中）。
--
-- ALTER TYPE ... ADD VALUE 不能与使用新值的约束同事务，
-- 枚举值单独一个迁移；状态约束在 0014 重建。

-- 事务外执行（PostgreSQL 对 ADD VALUE 的事务限制在 12+ 已放宽，但保持惯例）。
ALTER TYPE article_status ADD VALUE IF NOT EXISTS 'pending';
