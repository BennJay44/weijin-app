ALTER TABLE ai_settings ADD COLUMN consent_granted INTEGER NOT NULL DEFAULT 0
    CHECK (consent_granted IN (0, 1));

-- Earlier builds wrote enabled = 1 only after checking explicit consent.
UPDATE ai_settings SET consent_granted = 1 WHERE enabled = 1;

ALTER TABLE videos ADD COLUMN is_demo INTEGER NOT NULL DEFAULT 0 CHECK (is_demo IN (0, 1));

UPDATE videos SET is_demo = 1
WHERE id IN ('video-watch-later', 'video-favourite', 'video-old-interest', 'video-recent');
