ALTER TABLE feedback_events ADD COLUMN reason_kind TEXT CHECK (
    reason_kind IS NULL OR reason_kind IN ('item_only', 'topic', 'format', 'creator')
);
ALTER TABLE feedback_events ADD COLUMN previous_state TEXT;
ALTER TABLE feedback_events ADD COLUMN previous_deferred_until TEXT;
ALTER TABLE feedback_events ADD COLUMN reverted_at TEXT;

CREATE TABLE feedback_interest_signals (
    id TEXT PRIMARY KEY,
    feedback_event_id TEXT NOT NULL REFERENCES feedback_events(id) ON DELETE CASCADE,
    entry_id TEXT NOT NULL REFERENCES library_entries(id) ON DELETE CASCADE,
    dimension TEXT NOT NULL CHECK (dimension IN ('topic', 'format', 'creator')),
    value TEXT NOT NULL,
    weight REAL NOT NULL DEFAULT 1 CHECK (weight > 0),
    created_at TEXT NOT NULL,
    UNIQUE (feedback_event_id, dimension, value)
);

CREATE INDEX recommendation_exposures_entry_shown_idx
    ON recommendation_exposures(entry_id, shown_at);
CREATE INDEX recommendation_exposures_entry_opened_idx
    ON recommendation_exposures(entry_id, opened_at);
CREATE INDEX feedback_interest_signals_active_idx
    ON feedback_interest_signals(dimension, value, created_at);
