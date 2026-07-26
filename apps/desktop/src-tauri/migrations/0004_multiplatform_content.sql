ALTER TABLE videos ADD COLUMN platform TEXT NOT NULL DEFAULT 'bilibili';
ALTER TABLE videos ADD COLUMN external_id TEXT;
ALTER TABLE videos ADD COLUMN canonical_url TEXT;

UPDATE videos
SET external_id = bvid,
    canonical_url = 'https://www.bilibili.com/video/' || bvid
WHERE external_id IS NULL;

CREATE UNIQUE INDEX videos_platform_external_id
    ON videos(platform, external_id);

ALTER TABLE source_memberships
    ADD COLUMN platform TEXT NOT NULL DEFAULT 'bilibili';

CREATE UNIQUE INDEX source_memberships_platform_source_entry
    ON source_memberships(platform, source_type, remote_source_id, entry_id);
