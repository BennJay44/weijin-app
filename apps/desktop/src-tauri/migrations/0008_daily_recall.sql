ALTER TABLE recommendation_generations
    ADD COLUMN limited_by_cooldown INTEGER NOT NULL DEFAULT 0 CHECK (limited_by_cooldown IN (0, 1));

CREATE TABLE daily_recall_batches (
    local_day TEXT PRIMARY KEY,
    generation_id TEXT NOT NULL UNIQUE REFERENCES recommendation_generations(id) ON DELETE CASCADE
);

CREATE TABLE recommendation_batch_items (
    generation_id TEXT NOT NULL REFERENCES recommendation_generations(id) ON DELETE CASCADE,
    entry_id TEXT NOT NULL REFERENCES library_entries(id) ON DELETE CASCADE,
    candidate_pool TEXT NOT NULL,
    reason TEXT NOT NULL,
    position INTEGER NOT NULL,
    first_opened_at TEXT,
    last_opened_at TEXT,
    PRIMARY KEY (generation_id, entry_id),
    UNIQUE (generation_id, position)
);

ALTER TABLE recommendation_exposures
    ADD COLUMN visibility_confirmed INTEGER NOT NULL DEFAULT 0 CHECK (visibility_confirmed IN (0, 1));
ALTER TABLE feedback_events
    ADD COLUMN generation_id TEXT REFERENCES recommendation_generations(id) ON DELETE SET NULL;
