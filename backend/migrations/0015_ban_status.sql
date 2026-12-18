-- 0015: 账号状态「禁用」改名为「封禁」。
--
-- 枚举值改名单独一个迁移：ALTER TYPE ... RENAME VALUE 之后，
-- 同一事务内引用新值的约束/回填放到 0016。

ALTER TYPE user_status RENAME VALUE 'disabled' TO 'banned';
