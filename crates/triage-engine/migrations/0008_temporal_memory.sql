-- Bi-Temporal Knowledge Graph & Provenance Memory (F7-graphiti-temporal-memory, spec §2).
-- Append-only provenance: historical edges are invalidated via invalid_at / expired_at, never deleted.

CREATE TABLE temporal_episodes (
    episode_id UUID PRIMARY KEY,
    episode_kind TEXT NOT NULL CHECK (
        episode_kind IN ('sop_revision', 'sop_archive', 'eval_provenance', 'incident_summary')
    ),
    segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL')),
    role_acl TEXT NOT NULL CHECK (role_acl IN ('all_office', 'admin_only')),
    source_ref TEXT NOT NULL CHECK (char_length(source_ref) <= 256),
    summary TEXT NOT NULL CHECK (char_length(summary) <= 2000),
    valid_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    sidecar_synced BOOLEAN NOT NULL DEFAULT FALSE,
    content_sha256 TEXT NOT NULL CHECK (content_sha256 ~ '^[0-9a-f]{64}$'),
    UNIQUE (episode_kind, source_ref, content_sha256)
);

CREATE INDEX idx_temporal_episodes_created
    ON temporal_episodes (created_at DESC, episode_id DESC);

CREATE TABLE temporal_entities (
    entity_id UUID PRIMARY KEY,
    entity_kind TEXT NOT NULL CHECK (
        entity_kind IN ('sop_document', 'error_code', 'component', 'segment', 'skill_file', 'eval_run')
    ),
    canonical_key TEXT NOT NULL CHECK (char_length(canonical_key) <= 256),
    display_name TEXT NOT NULL CHECK (char_length(display_name) <= 256),
    segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_kind, canonical_key)
);

CREATE TABLE temporal_edges (
    edge_id UUID PRIMARY KEY,
    episode_id UUID NOT NULL REFERENCES temporal_episodes(episode_id),
    source_entity_id UUID NOT NULL REFERENCES temporal_entities(entity_id),
    target_entity_id UUID NOT NULL REFERENCES temporal_entities(entity_id),
    relation TEXT NOT NULL CHECK (
        relation IN (
            'applies_to_segment',
            'references_error_code',
            'targets_component',
            'supersedes',
            'archived_by',
            'evaluated_segment',
            'proposed_skill_update'
        )
    ),
    fact TEXT NOT NULL CHECK (char_length(fact) <= 500),
    doc_id TEXT NULL CHECK (doc_id IS NULL OR char_length(doc_id) <= 64),
    doc_version INTEGER NULL CHECK (doc_version IS NULL OR doc_version >= 1),
    segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL')),
    role_acl TEXT NOT NULL CHECK (role_acl IN ('all_office', 'admin_only')),
    valid_at TIMESTAMPTZ NOT NULL,
    invalid_at TIMESTAMPTZ NULL CHECK (invalid_at IS NULL OR invalid_at >= valid_at),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expired_at TIMESTAMPTZ NULL CHECK (expired_at IS NULL OR expired_at >= created_at)
);

CREATE INDEX idx_temporal_edges_doc_active
    ON temporal_edges (doc_id, doc_version)
    WHERE invalid_at IS NULL AND expired_at IS NULL;

CREATE INDEX idx_temporal_edges_query
    ON temporal_edges (segment, role_acl, valid_at DESC, edge_id DESC);
