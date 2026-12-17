-- Format 7 to 8, for a store that never ran retention (checked by the caller).
-- The result must equal schema.sql; migration/tests.rs compares the two.
CREATE TABLE store_meta_8 (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    format_version INTEGER NOT NULL CHECK (format_version = 8),
    store_id TEXT NOT NULL,
    deployment_id TEXT NOT NULL,
    last_commit INTEGER NOT NULL CHECK (last_commit >= 0)
) STRICT;
INSERT INTO store_meta_8 SELECT singleton, 8, store_id, deployment_id, last_commit FROM store_meta;
DROP TABLE store_meta;
ALTER TABLE store_meta_8 RENAME TO store_meta;
DROP TABLE expired_samples;
DROP TABLE retention_operations;
DROP TABLE job_expired_samples;
DROP TABLE retention_job_pending;
CREATE TABLE retention_job_pending (
    job_id TEXT NOT NULL REFERENCES retention_jobs,
    series_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    from_ms INTEGER NOT NULL CHECK (from_ms BETWEEN -9007199254740991 AND 9007199254740990),
    to_ms INTEGER NOT NULL CHECK (to_ms > from_ms AND to_ms <= 9007199254740991),
    deleted_records INTEGER NOT NULL CHECK (deleted_records BETWEEN 1 AND 9007199254740991),
    PRIMARY KEY (job_id, series_id, session_id),
    FOREIGN KEY (session_id, series_id) REFERENCES session_members
) STRICT;
CREATE TABLE expired_ranges (
    series_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    from_ms INTEGER NOT NULL CHECK (from_ms BETWEEN -9007199254740991 AND 9007199254740990),
    to_ms INTEGER NOT NULL CHECK (to_ms > from_ms AND to_ms <= 9007199254740991),
    deleted_records INTEGER NOT NULL CHECK (deleted_records BETWEEN 1 AND 9007199254740991),
    job_id TEXT NOT NULL REFERENCES retention_jobs,
    PRIMARY KEY (series_id, session_id),
    FOREIGN KEY (session_id, series_id) REFERENCES session_members
) STRICT;
PRAGMA user_version = 8;
