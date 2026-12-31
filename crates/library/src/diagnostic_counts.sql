-- Keep counts independent of the last 100 detailed entries. The zero bucket
-- holds older errors and those whose timestamps were never recorded.
CREATE TABLE IF NOT EXISTS listen_error_counts(
    occurred_at INTEGER PRIMARY KEY,
    errors INTEGER NOT NULL
);
INSERT OR REPLACE INTO listen_error_counts
    SELECT coalesce(occurred_at,0),count(*) FROM listen_diagnostics GROUP BY 1;
-- Version 11 trimmed rows from the start of the log. Clearing the log
-- removed all rows and restarted its INTEGER PRIMARY KEY at one.
INSERT INTO listen_error_counts
    SELECT 0,max(id)-count(*) FROM listen_diagnostics HAVING max(id)>count(*)
    ON CONFLICT(occurred_at) DO UPDATE SET errors=errors+excluded.errors;

CREATE TRIGGER IF NOT EXISTS count_listen_error AFTER INSERT ON listen_diagnostics
BEGIN
    INSERT INTO listen_error_counts VALUES (coalesce(NEW.occurred_at,0),1)
        ON CONFLICT(occurred_at) DO UPDATE SET errors=errors+1;
END;
