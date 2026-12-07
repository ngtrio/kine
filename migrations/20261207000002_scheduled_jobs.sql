-- Persist per-job dynamic schedule configuration and last execution telemetry.
CREATE TABLE IF NOT EXISTS scheduled_jobs (
    job_key TEXT PRIMARY KEY,
    enabled INTEGER NOT NULL DEFAULT 1,
    interval_secs INTEGER NOT NULL,
    last_started_at TEXT,
    last_finished_at TEXT,
    last_duration_ms INTEGER,
    last_status TEXT NOT NULL DEFAULT 'idle',
    last_summary TEXT,
    last_error TEXT,
    updated_at TEXT NOT NULL
);
