-- 0008: 把 audit_logs.actor_id 的外键动作从 SET NULL 改成 RESTRICT
--
-- 背景（第 9 轮实测发现）：
--   `DELETE FROM users WHERE ...` 会触发 audit_logs.actor_id 的 ON DELETE SET NULL，
--   而 audit_logs 上有 append-only 触发器拒绝 UPDATE —— 于是删除用户会以
--   「table audit_logs is read-only (operation UPDATE)」这种**令人困惑**的方式失败，
--   错误信息指向审计表，而真正的操作是删用户。
--
-- 选择 RESTRICT 而不是想办法放行 SET NULL，理由：
--   1. 本项目**全程软删除用户**（users.deleted_at），硬删除本来就不是正常路径；
--   2. 审计记录的价值恰恰在于不可篡改。为了「删用户」而让审计行可被改写，
--      是把审计的意义让掉了；
--   3. RESTRICT 会让失败**直接、明确**：外键约束违反，一眼就知道
--      「这个用户有审计记录，不能硬删」，而不是去查审计表的触发器。
--
-- 代价：确实需要硬删除用户时（例如 GDPR 场景）必须先处理其审计记录。
-- 这条路径在 README 的 break-glass 说明里，不在 API 里。

ALTER TABLE audit_logs
    DROP CONSTRAINT audit_logs_actor_id_fkey;

ALTER TABLE audit_logs
    ADD CONSTRAINT audit_logs_actor_id_fkey
    FOREIGN KEY (actor_id) REFERENCES users (id) ON DELETE RESTRICT;

COMMENT ON CONSTRAINT audit_logs_actor_id_fkey ON audit_logs IS
    'RESTRICT 而非 SET NULL：审计表只追加，SET NULL 会被 append-only 触发器拦截并产生误导性报错';
