ALTER TABLE sync_runs ADD COLUMN platform TEXT CHECK (
    platform IS NULL OR platform IN ('bilibili', 'zhihu', 'douyin', 'xiaohongshu')
);
ALTER TABLE sync_runs ADD COLUMN source_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sync_runs ADD COLUMN warning_count INTEGER NOT NULL DEFAULT 0;

CREATE INDEX sync_runs_platform_started_idx
    ON sync_runs(platform, started_at DESC);
CREATE INDEX sync_runs_platform_success_idx
    ON sync_runs(platform, finished_at DESC) WHERE status = 'succeeded';
