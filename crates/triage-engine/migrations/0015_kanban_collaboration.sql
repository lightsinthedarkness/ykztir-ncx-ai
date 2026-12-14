-- 0015_kanban_collaboration.sql
-- Kanban card collaboration metadata (labels, due_at, chat_session_id),
-- threaded comments, and bounded checklists (Wave 4 / Section 4.1).
-- Strictly non-DB knowledge automation & advisory orchestration (ADR-002).

-- 1. Extend kanban_cards with labels, due_at, and linked chat_session_id.
ALTER TABLE kanban_cards
    ADD COLUMN IF NOT EXISTS labels TEXT[] NOT NULL DEFAULT '{}'::TEXT[]
        CHECK (cardinality(labels) <= 8),
    ADD COLUMN IF NOT EXISTS due_at TIMESTAMPTZ NULL,
    ADD COLUMN IF NOT EXISTS chat_session_id UUID NULL;

CREATE INDEX IF NOT EXISTS idx_kanban_cards_labels_active
    ON kanban_cards USING GIN (labels)
    WHERE archived_at IS NULL;

-- 2. Kanban card collaboration comments (human / ai / system timeline).
CREATE TABLE IF NOT EXISTS kanban_card_comments (
    comment_id UUID PRIMARY KEY,
    card_id UUID NOT NULL REFERENCES kanban_cards(card_id) ON DELETE CASCADE,
    author_user_id UUID NULL REFERENCES users(user_id) ON DELETE SET NULL,
    author_kind TEXT NOT NULL CHECK (author_kind IN ('human', 'ai', 'system')),
    body TEXT NOT NULL CHECK (char_length(body) BETWEEN 1 AND 2000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_kanban_card_comments_card_created
    ON kanban_card_comments (card_id, created_at ASC, comment_id ASC);

-- 3. Kanban card checklists (max 50 items/card enforced atomically by repository).
CREATE TABLE IF NOT EXISTS kanban_card_checklist_items (
    item_id UUID PRIMARY KEY,
    card_id UUID NOT NULL REFERENCES kanban_cards(card_id) ON DELETE CASCADE,
    text TEXT NOT NULL CHECK (char_length(text) BETWEEN 1 AND 300),
    done BOOLEAN NOT NULL DEFAULT FALSE,
    position INTEGER NOT NULL DEFAULT 0 CHECK (position >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_kanban_card_checklist_card_position
    ON kanban_card_checklist_items (card_id, position ASC, created_at ASC, item_id ASC);

-- 4. Least-privilege runtime grants for triage_app (when provisioned).
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'triage_app') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE
            ON kanban_card_comments, kanban_card_checklist_items
            TO triage_app;
    END IF;
END $$;
