-- 0004 named the original constraint articles_state_machine. 0014 added
-- article_status_timing (which allows pending) without removing the original.
ALTER TABLE articles DROP CONSTRAINT IF EXISTS articles_state_machine;
