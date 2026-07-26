PRAGMA foreign_keys = ON;

CREATE TABLE videos (
    id TEXT PRIMARY KEY,
    bvid TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    creator TEXT NOT NULL,
    cover_url TEXT,
    duration_seconds INTEGER NOT NULL CHECK (duration_seconds >= 0),
    description TEXT NOT NULL DEFAULT '',
    platform_tags_json TEXT NOT NULL DEFAULT '[]',
    published_at TEXT,
    availability TEXT NOT NULL DEFAULT 'available',
    upstream_updated_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE library_entries (
    id TEXT PRIMARY KEY,
    video_id TEXT NOT NULL UNIQUE REFERENCES videos(id) ON DELETE RESTRICT,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (
        state IN ('pending', 'mastered', 'outdated', 'not_interested')
    ),
    progress_seconds INTEGER NOT NULL DEFAULT 0 CHECK (progress_seconds >= 0),
    progress_ratio REAL NOT NULL DEFAULT 0 CHECK (
        progress_ratio >= 0 AND progress_ratio <= 1
    ),
    first_saved_at TEXT NOT NULL,
    last_saved_at TEXT NOT NULL,
    deferred_until TEXT,
    last_opened_at TEXT,
    last_upstream_seen_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE source_memberships (
    id TEXT PRIMARY KEY,
    entry_id TEXT NOT NULL REFERENCES library_entries(id) ON DELETE CASCADE,
    source_type TEXT NOT NULL CHECK (source_type IN ('watch_later', 'favourite')),
    remote_source_id TEXT NOT NULL,
    source_name TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    observed INTEGER NOT NULL DEFAULT 1 CHECK (observed IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (source_type, remote_source_id, entry_id)
);

CREATE TABLE analyses (
    id TEXT PRIMARY KEY,
    video_id TEXT NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
    source_kind TEXT NOT NULL,
    source_hash TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    summary TEXT,
    tags_json TEXT NOT NULL DEFAULT '[]',
    embedding_json TEXT,
    quality_level TEXT NOT NULL CHECK (quality_level IN ('full', 'limited', 'pending')),
    status TEXT NOT NULL CHECK (status IN ('pending', 'complete', 'failed')),
    analysis_version TEXT NOT NULL,
    is_current INTEGER NOT NULL DEFAULT 0 CHECK (is_current IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (video_id, source_hash, provider, model)
);

CREATE UNIQUE INDEX analyses_one_current_per_video
    ON analyses(video_id)
    WHERE is_current = 1;

CREATE TABLE recommendation_generations (
    id TEXT PRIMARY KEY,
    algorithm_version TEXT NOT NULL,
    generated_at TEXT NOT NULL
);

CREATE TABLE recommendation_exposures (
    id TEXT PRIMARY KEY,
    generation_id TEXT NOT NULL REFERENCES recommendation_generations(id) ON DELETE CASCADE,
    entry_id TEXT NOT NULL REFERENCES library_entries(id) ON DELETE CASCADE,
    candidate_pool TEXT NOT NULL,
    reason_code TEXT NOT NULL,
    position INTEGER NOT NULL,
    shown_at TEXT NOT NULL,
    opened_at TEXT,
    UNIQUE (generation_id, entry_id)
);

CREATE TABLE feedback_events (
    id TEXT PRIMARY KEY,
    entry_id TEXT NOT NULL REFERENCES library_entries(id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (
        action IN ('mastered', 'later', 'outdated', 'not_interested')
    ),
    deferred_until TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE sync_runs (
    id TEXT PRIMARY KEY,
    status TEXT NOT NULL,
    cursor_json TEXT,
    imported_count INTEGER NOT NULL DEFAULT 0,
    error_code TEXT,
    started_at TEXT NOT NULL,
    finished_at TEXT
);

CREATE TABLE jobs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    status TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    available_at TEXT NOT NULL,
    lease_expires_at TEXT,
    last_error_code TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX source_memberships_entry_idx ON source_memberships(entry_id);
CREATE INDEX feedback_events_entry_idx ON feedback_events(entry_id, created_at);
CREATE INDEX jobs_ready_idx ON jobs(status, available_at);

