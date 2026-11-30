-- 0003_sop_registry.sql — canonical SOP registry, asset review gate state and SOP gaps (Task 3)

CREATE TABLE sop_documents (
    doc_id                  TEXT PRIMARY KEY,
    source_filename         TEXT NOT NULL,
    segment                 TEXT NOT NULL CHECK (segment IN ('EBIS','RETAIL','WIBS','GENERAL')),
    source_type             TEXT NOT NULL CHECK (source_type IN ('sop','domain_pack')),
    role_acl                JSONB NOT NULL,
    active_version          INTEGER NOT NULL CHECK (active_version > 0),
    latest_ingested_version INTEGER NOT NULL CHECK (latest_ingested_version > 0),
    valid_from              TIMESTAMPTZ NOT NULL,
    is_archived             BOOLEAN NOT NULL DEFAULT FALSE,
    chunk_count             INTEGER NOT NULL DEFAULT 0 CHECK (chunk_count >= 0),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT sop_documents_active_not_ahead
        CHECK (active_version <= latest_ingested_version),
    CONSTRAINT sop_documents_id_trimmed CHECK (doc_id = btrim(doc_id) AND length(doc_id) > 0)
);

CREATE INDEX sop_documents_segment_idx ON sop_documents (segment, is_archived, updated_at DESC);

CREATE TABLE sop_assets (
    asset_id        TEXT PRIMARY KEY,
    doc_id          TEXT NOT NULL REFERENCES sop_documents(doc_id) ON DELETE CASCADE,
    doc_version     INTEGER NOT NULL CHECK (doc_version > 0),
    storage_uri     TEXT NOT NULL,
    mime_type       TEXT NOT NULL,
    content_sha256  TEXT NOT NULL CHECK (length(content_sha256) = 64),
    caption         TEXT NOT NULL DEFAULT '',
    section_heading TEXT NOT NULL DEFAULT '',
    section_path    JSONB NOT NULL DEFAULT '[]'::jsonb,
    review_status   TEXT NOT NULL DEFAULT 'pending_review'
                    CHECK (review_status IN ('pending_review','approved','rejected')),
    reviewed_by     UUID REFERENCES users(user_id),
    reviewed_at     TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT sop_assets_review_pairing
        CHECK (review_status = 'pending_review' OR reviewed_by IS NOT NULL),
    CONSTRAINT sop_assets_reviewed_at_pairing
        CHECK (review_status = 'pending_review' OR reviewed_at IS NOT NULL)
);

CREATE INDEX sop_assets_review_idx ON sop_assets (review_status, doc_id);
CREATE INDEX sop_assets_doc_version_idx ON sop_assets (doc_id, doc_version);

CREATE TABLE sop_gaps (
    gap_id           UUID PRIMARY KEY,
    session_id       UUID REFERENCES triage_sessions(session_id) ON DELETE SET NULL,
    segment          TEXT NOT NULL CHECK (segment IN ('EBIS','RETAIL','WIBS','GENERAL')),
    query_hash       TEXT NOT NULL CHECK (length(query_hash) = 64),
    query_text       TEXT NOT NULL,
    status           TEXT NOT NULL DEFAULT 'open'
                     CHECK (status IN ('open','triaged','resolved','dismissed')),
    occurrence_count INTEGER NOT NULL DEFAULT 1 CHECK (occurrence_count >= 1),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (query_hash, segment)
);

CREATE INDEX sop_gaps_status_idx ON sop_gaps (status, segment, updated_at DESC);
