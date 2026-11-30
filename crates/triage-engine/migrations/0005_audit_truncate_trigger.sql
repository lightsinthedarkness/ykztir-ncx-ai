-- 0005_audit_truncate_trigger.sql — TRUNCATE must also be rejected on audit_log (Task 3 audit).
--
-- 0004 is already applied in shared databases, and `sqlx` verifies migration checksums, so the
-- statement ships as its own migration instead of editing 0004 in place.

CREATE TRIGGER audit_log_no_truncate
    BEFORE TRUNCATE ON audit_log
    FOR EACH STATEMENT EXECUTE FUNCTION audit_log_immutable();
