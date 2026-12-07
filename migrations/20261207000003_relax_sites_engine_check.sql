-- Relax `sites.engine` CHECK constraint so new protocol drivers (e.g. `piggo`) can be added
-- without schema lock-in. `Database::connect` runs migrations with `foreign_keys = OFF` so
-- rebuilding `sites` atomically preserves all child rows referencing `sites(id)`.
CREATE TABLE sites_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    engine TEXT NOT NULL CHECK (length(trim(engine)) > 0),
    template_id TEXT,
    domain TEXT NOT NULL,
    rss_url TEXT,
    cookie_enc TEXT,
    api_key_enc TEXT,
    passkey_enc TEXT,
    use_proxy INTEGER NOT NULL DEFAULT 0,
    rate_limit_ms INTEGER NOT NULL DEFAULT 2500,
    priority INTEGER NOT NULL DEFAULT 0,
    allow_hr INTEGER NOT NULL DEFAULT 0,
    enabled INTEGER NOT NULL DEFAULT 1,
    health_status TEXT NOT NULL DEFAULT 'unknown',
    last_error TEXT,
    last_checked_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

INSERT INTO sites_new (
    id, code, name, engine, template_id, domain, rss_url,
    cookie_enc, api_key_enc, passkey_enc, use_proxy, rate_limit_ms,
    priority, allow_hr, enabled, health_status, last_error,
    last_checked_at, created_at, updated_at
)
SELECT
    id, code, name, engine, template_id, domain, rss_url,
    cookie_enc, api_key_enc, passkey_enc, use_proxy, rate_limit_ms,
    priority, allow_hr, enabled, health_status, last_error,
    last_checked_at, created_at, updated_at
FROM sites;

DROP TABLE sites;
ALTER TABLE sites_new RENAME TO sites;
