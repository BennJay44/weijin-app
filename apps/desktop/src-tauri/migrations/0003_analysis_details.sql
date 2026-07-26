ALTER TABLE analyses ADD COLUMN overview TEXT;
ALTER TABLE analyses ADD COLUMN key_points_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE analyses ADD COLUMN worth_watching TEXT;
