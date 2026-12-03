CREATE TABLE library_search_keys (
    id INTEGER PRIMARY KEY,
    video_id TEXT NOT NULL UNIQUE REFERENCES videos(id) ON DELETE CASCADE
);

CREATE VIRTUAL TABLE library_search USING fts5(
    metadata, analysis_text, tokenize = 'trigram'
);

-- Records remain the source of truth. The view can repopulate the index by key.
CREATE VIEW library_search_documents AS
SELECT k.id,
       v.title || char(10) || v.creator || char(10) ||
           COALESCE((SELECT group_concat(value, char(10))
                     FROM json_each(CASE WHEN json_valid(v.platform_tags_json)
                                         THEN v.platform_tags_json ELSE '[]' END)
                     WHERE type = 'text'), '') AS metadata,
       COALESCE(a.summary, '') || char(10) || COALESCE(a.overview, '') || char(10) ||
           COALESCE((SELECT group_concat(value, char(10))
                     FROM json_each(CASE WHEN json_valid(a.tags_json)
                                         THEN a.tags_json ELSE '[]' END)
                     WHERE type = 'text'), '') AS analysis_text,
       v.id AS video_id
FROM library_search_keys k
JOIN videos v ON v.id = k.video_id
LEFT JOIN analyses a ON a.video_id = v.id AND a.is_current = 1 AND a.status = 'complete';

INSERT INTO library_search_keys(video_id) SELECT id FROM videos;
INSERT INTO library_search(rowid, metadata, analysis_text)
SELECT id, metadata, analysis_text FROM library_search_documents;

CREATE TRIGGER library_search_insert_video AFTER INSERT ON videos BEGIN
    INSERT INTO library_search_keys(video_id) VALUES (NEW.id);
    INSERT INTO library_search(rowid, metadata, analysis_text)
    SELECT id, metadata, analysis_text FROM library_search_documents WHERE video_id = NEW.id;
END;

CREATE TRIGGER library_search_update_video
AFTER UPDATE OF title, creator, platform_tags_json ON videos
WHEN OLD.title IS NOT NEW.title OR OLD.creator IS NOT NEW.creator
     OR OLD.platform_tags_json IS NOT NEW.platform_tags_json
BEGIN
    INSERT OR REPLACE INTO library_search(rowid, metadata, analysis_text)
    SELECT id, metadata, analysis_text FROM library_search_documents WHERE video_id = NEW.id;
END;

CREATE TRIGGER library_search_delete_video BEFORE DELETE ON videos BEGIN
    DELETE FROM library_search
    WHERE rowid = (SELECT id FROM library_search_keys WHERE video_id = OLD.id);
    DELETE FROM library_search_keys WHERE video_id = OLD.id;
END;

CREATE TRIGGER library_search_insert_analysis AFTER INSERT ON analyses
WHEN NEW.is_current = 1 AND NEW.status = 'complete'
BEGIN
    INSERT OR REPLACE INTO library_search(rowid, metadata, analysis_text)
    SELECT id, metadata, analysis_text FROM library_search_documents WHERE video_id = NEW.video_id;
END;

CREATE TRIGGER library_search_update_analysis
AFTER UPDATE OF summary, overview, tags_json, status, is_current ON analyses
WHEN (OLD.is_current = 1 AND OLD.status = 'complete')
     OR (NEW.is_current = 1 AND NEW.status = 'complete')
BEGIN
    INSERT OR REPLACE INTO library_search(rowid, metadata, analysis_text)
    SELECT id, metadata, analysis_text FROM library_search_documents WHERE video_id = NEW.video_id;
END;

CREATE TRIGGER library_search_delete_analysis AFTER DELETE ON analyses
WHEN OLD.is_current = 1 AND OLD.status = 'complete'
BEGIN
    INSERT OR REPLACE INTO library_search(rowid, metadata, analysis_text)
    SELECT id, metadata, analysis_text FROM library_search_documents WHERE video_id = OLD.video_id;
END;

CREATE INDEX library_entries_saved_page_idx ON library_entries(last_saved_at DESC, id DESC);
