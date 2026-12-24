-- Keep the visible order indexed even when local edits mask server entries.
CREATE TABLE IF NOT EXISTS favorite_order(kind TEXT, id TEXT, starred TEXT NOT NULL, PRIMARY KEY(kind,id));
CREATE INDEX IF NOT EXISTS favorite_dates ON favorite_order(kind,starred DESC,id);
CREATE TABLE IF NOT EXISTS favorite_totals(kind TEXT PRIMARY KEY, total INTEGER NOT NULL);
CREATE TRIGGER IF NOT EXISTS favorite_added AFTER INSERT ON favorite_order BEGIN
    INSERT INTO favorite_totals VALUES(new.kind,1) ON CONFLICT(kind) DO UPDATE SET total=total+1;
END;
CREATE TRIGGER IF NOT EXISTS favorite_removed AFTER DELETE ON favorite_order BEGIN
    UPDATE favorite_totals SET total=total-1 WHERE kind=old.kind;
END;
INSERT OR IGNORE INTO favorite_order SELECT * FROM effective_favorites;
CREATE TABLE IF NOT EXISTS favorite_info(kind TEXT,id TEXT,data TEXT NOT NULL,PRIMARY KEY(kind,id));
CREATE TABLE IF NOT EXISTS star_failures(revision INTEGER PRIMARY KEY REFERENCES favorite_edits(revision) ON DELETE CASCADE, refused INTEGER NOT NULL);

-- Local intent always wins until confirmation, reconciliation or explicit discard.
CREATE TRIGGER IF NOT EXISTS star_insert AFTER INSERT ON favorites
WHEN NOT EXISTS(SELECT 1 FROM favorite_edits WHERE kind=new.kind AND id=new.id) BEGIN
    INSERT INTO favorite_order VALUES(new.kind,new.id,new.starred)
        ON CONFLICT(kind,id) DO UPDATE SET starred=excluded.starred;
END;
CREATE TRIGGER IF NOT EXISTS star_date AFTER UPDATE OF starred ON favorites
WHEN NOT EXISTS(SELECT 1 FROM favorite_edits WHERE kind=new.kind AND id=new.id) BEGIN
    UPDATE favorite_order SET starred=new.starred WHERE kind=new.kind AND id=new.id;
END;
CREATE TRIGGER IF NOT EXISTS star_remove AFTER DELETE ON favorites
WHEN NOT EXISTS(SELECT 1 FROM favorite_edits WHERE kind=old.kind AND id=old.id) BEGIN
    DELETE FROM favorite_order WHERE kind=old.kind AND id=old.id;
END;
CREATE TRIGGER IF NOT EXISTS star_edit AFTER INSERT ON favorite_edits BEGIN
    DELETE FROM favorite_order WHERE kind=new.kind AND id=new.id AND NOT new.wanted;
    INSERT INTO favorite_order SELECT new.kind,new.id,new.changed WHERE new.wanted
        ON CONFLICT(kind,id) DO UPDATE SET starred=excluded.starred;
END;
CREATE TRIGGER IF NOT EXISTS star_resolved AFTER DELETE ON favorite_edits BEGIN
    DELETE FROM favorite_order WHERE kind=old.kind AND id=old.id
        AND NOT EXISTS(SELECT 1 FROM favorites WHERE kind=old.kind AND id=old.id);
    INSERT INTO favorite_order SELECT * FROM favorites WHERE kind=old.kind AND id=old.id
        ON CONFLICT(kind,id) DO UPDATE SET starred=excluded.starred;
END;
