DROP TRIGGER library_search_update_video;

-- The outer UPSERT can override the conflict policy of an INSERT OR REPLACE
-- in a trigger. Remove the existing FTS row explicitly before rebuilding it.
CREATE TRIGGER library_search_update_video
AFTER UPDATE OF title, creator, platform_tags_json ON videos
WHEN OLD.title IS NOT NEW.title OR OLD.creator IS NOT NEW.creator
     OR OLD.platform_tags_json IS NOT NEW.platform_tags_json
BEGIN
    DELETE FROM library_search
    WHERE rowid = (SELECT id FROM library_search_keys WHERE video_id = NEW.id);
    INSERT INTO library_search(rowid, metadata, analysis_text)
    SELECT id, metadata, analysis_text FROM library_search_documents WHERE video_id = NEW.id;
END;
