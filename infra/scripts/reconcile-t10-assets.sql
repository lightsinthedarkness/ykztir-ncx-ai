-- Run through reconcile-t10-assets.sh. Validate before printing any report rows.
BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY;

SELECT current_database()::text = :'expected_db'
       AND current_setting('transaction_isolation') = 'repeatable read'
       AND current_setting('transaction_read_only') = 'on'
       AND to_regclass('sop_documents') IS NOT NULL
       AND to_regclass('sop_assets') IS NOT NULL AS target_ok
\gset
\if :target_ok
\else
DO $$ BEGIN RAISE EXCEPTION 'T10 target validation failed'; END; $$;
\endif

-- 1. Document inventory
SELECT segment, source_type,
       count(*) FILTER (WHERE NOT is_archived) AS active_documents,
       count(*) FILTER (WHERE is_archived) AS archived_documents
FROM sop_documents
GROUP BY segment, source_type
ORDER BY segment, source_type;

-- 2. All versions and review decisions
SELECT a.review_status, d.is_archived AS doc_is_archived,
       a.doc_version = d.active_version AS is_active_version, count(*) AS assets
FROM sop_assets a JOIN sop_documents d USING (doc_id)
GROUP BY a.review_status, d.is_archived, a.doc_version = d.active_version
ORDER BY review_status, doc_is_archived, is_active_version;

-- 3. The registry FK and NOT NULL constraints make these four cases exhaustive.
WITH pending AS (
    SELECT d.is_archived, a.doc_version = d.active_version AS current_version
    FROM sop_assets a JOIN sop_documents d USING (doc_id)
    WHERE a.review_status = 'pending_review'
)
SELECT count(*) FILTER (WHERE NOT is_archived AND current_version) AS active_default_queue,
       count(*) FILTER (WHERE is_archived AND current_version) AS hidden_archived_active_version,
       count(*) FILTER (WHERE NOT is_archived AND NOT current_version) AS hidden_inactive_version_unarchived,
       count(*) FILTER (WHERE is_archived AND NOT current_version) AS hidden_archived_and_inactive_version,
       count(*) AS total_pending
FROM pending;

-- 4. Count literal prefixes across all assets without disclosing caption text.
SELECT count(*) FILTER (WHERE starts_with(caption, '[NOOP_VISION]')) AS noop_vision,
       count(*) FILTER (WHERE NOT starts_with(caption, '[NOOP_VISION]')) AS non_noop
FROM sop_assets;

-- 5. Keep missing candidates visible, with null document fields and zero counts.
WITH candidates(doc_id) AS (VALUES
    ('general-sop-user-1-customer-management-new-crm-siebe-pptx-c666a3'),
    ('general-sop-user-3-quote-and-agreement-management-si-pptx-112a8a'),
    ('general-sop-user-4-order-management-ao-pptx-b970f2'),
    ('general-sop-user-5-order-management-mo-pptx-b19adf'),
    ('general-sop-user-6-order-management-do-pptx-ab9f21'),
    ('general-sop-user-7-order-management-so-pptx-b61a15'),
    ('general-sop-user-8-order-management-ro-pptx-f887f3'),
    ('general-sop-user-9-renewal-agreement-pptx-65193e'),
    ('general-overview1-new-crm-2-pptx-e5205a'),
    ('general-telkom-crm-bispro-new-crm-v0-3-pptx-acf90f')
)
SELECT c.doc_id, d.is_archived, d.active_version, count(a.asset_id) AS pending,
       count(a.asset_id) FILTER (WHERE NOT d.is_archived AND a.doc_version = d.active_version) AS active_pending
FROM candidates c
LEFT JOIN sop_documents d ON d.doc_id = c.doc_id
LEFT JOIN sop_assets a ON a.doc_id = d.doc_id AND a.review_status = 'pending_review'
GROUP BY c.doc_id, d.is_archived, d.active_version
ORDER BY c.doc_id;

-- 6. Section 4 gate sample
SELECT sample.asset_id, coalesce(a.review_status, 'missing') AS review_status
FROM (VALUES ('wibs-wibs-sop-suspend-aps-010818-pdf-7c80a5:v1:img9')) sample(asset_id)
LEFT JOIN sop_assets a USING (asset_id);

-- 7. Top 20 active SOP documents prioritized by pending asset count.
WITH active_pending AS (
    SELECT d.doc_id, d.segment, d.source_filename, d.active_version,
           count(a.asset_id) AS active_pending_assets
    FROM sop_documents d
    JOIN sop_assets a ON a.doc_id = d.doc_id
    WHERE d.source_type = 'sop'
      AND NOT d.is_archived
      AND a.doc_version = d.active_version
      AND a.review_status = 'pending_review'
    GROUP BY d.doc_id, d.segment, d.source_filename, d.active_version
)
-- Keep document IDs in this section distinct from the unprefixed candidates in report 5.
SELECT 'top20' AS report, doc_id, segment, source_filename, active_version, active_pending_assets
FROM active_pending
ORDER BY active_pending_assets DESC, doc_id ASC
LIMIT 20;

ROLLBACK;
