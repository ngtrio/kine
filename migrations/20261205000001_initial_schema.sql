-- Kine V1 Initial Schema (SQLite WAL)

-- 1. Key-value application settings (secret values encrypted with AES-256-GCM)
CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL,
    is_encrypted INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

-- 2. Single-admin authentication & persistent sessions
CREATE TABLE IF NOT EXISTS admin_users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE IF NOT EXISTS admin_sessions (
    token_hash TEXT PRIMARY KEY NOT NULL,
    user_id INTEGER NOT NULL REFERENCES admin_users(id) ON DELETE CASCADE,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_admin_sessions_expires_at ON admin_sessions(expires_at);

-- 3. Built-in CookieCloud encrypted payload storage
CREATE TABLE IF NOT EXISTS cookiecloud_blobs (
    uuid TEXT PRIMARY KEY NOT NULL,
    encrypted TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

-- 4. PT sites configuration & health
CREATE TABLE IF NOT EXISTS sites (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    engine TEXT NOT NULL CHECK (engine IN ('mteam', 'nexusphp', 'ttg', 'gazelle')),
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

-- 5. Daily site user statistics snapshots
CREATE TABLE IF NOT EXISTS site_stats_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id INTEGER NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    uploaded_bytes INTEGER NOT NULL DEFAULT 0,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
    ratio REAL NOT NULL DEFAULT 0.0,
    bonus REAL NOT NULL DEFAULT 0.0,
    seeding_count INTEGER NOT NULL DEFAULT 0,
    seeding_bytes INTEGER NOT NULL DEFAULT 0,
    hr_active_count INTEGER NOT NULL DEFAULT 0,
    recorded_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_site_stats_site_time ON site_stats_history(site_id, recorded_at DESC);

-- 6. Local RSS incremental torrent cache + FTS5 index
CREATE TABLE IF NOT EXISTS rss_torrents (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id INTEGER NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    site_torrent_id TEXT NOT NULL,
    info_hash TEXT,
    title TEXT NOT NULL,
    subtitle TEXT NOT NULL DEFAULT '',
    imdb_id TEXT,
    tmdb_id INTEGER,
    media_type TEXT,
    parsed_json TEXT,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    seeders INTEGER NOT NULL DEFAULT 0,
    leechers INTEGER NOT NULL DEFAULT 0,
    promo TEXT NOT NULL DEFAULT 'none',
    has_hr INTEGER NOT NULL DEFAULT 0,
    download_url TEXT NOT NULL,
    details_url TEXT,
    published_at TEXT,
    fetched_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    UNIQUE(site_id, site_torrent_id)
);

CREATE INDEX IF NOT EXISTS idx_rss_torrents_imdb ON rss_torrents(imdb_id);
CREATE INDEX IF NOT EXISTS idx_rss_torrents_tmdb ON rss_torrents(tmdb_id);
CREATE INDEX IF NOT EXISTS idx_rss_torrents_fetched ON rss_torrents(fetched_at DESC);

CREATE VIRTUAL TABLE IF NOT EXISTS rss_torrents_fts USING fts5(
    title,
    subtitle,
    content='rss_torrents',
    content_rowid='id'
);

CREATE TRIGGER IF NOT EXISTS rss_torrents_ai AFTER INSERT ON rss_torrents BEGIN
    INSERT INTO rss_torrents_fts(rowid, title, subtitle) VALUES (new.id, new.title, new.subtitle);
END;

CREATE TRIGGER IF NOT EXISTS rss_torrents_ad AFTER DELETE ON rss_torrents BEGIN
    INSERT INTO rss_torrents_fts(rss_torrents_fts, rowid, title, subtitle) VALUES ('delete', old.id, old.title, old.subtitle);
END;

CREATE TRIGGER IF NOT EXISTS rss_torrents_au AFTER UPDATE ON rss_torrents BEGIN
    INSERT INTO rss_torrents_fts(rss_torrents_fts, rowid, title, subtitle) VALUES ('delete', old.id, old.title, old.subtitle);
    INSERT INTO rss_torrents_fts(rowid, title, subtitle) VALUES (new.id, new.title, new.subtitle);
END;

-- 7. Short-TTL on-demand search cache
CREATE TABLE IF NOT EXISTS search_cache (
    cache_key TEXT PRIMARY KEY NOT NULL,
    site_id INTEGER NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    results_json TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_search_cache_expires ON search_cache(expires_at);

-- 8. Selection scoring profiles (hard filters + weighted scoring)
CREATE TABLE IF NOT EXISTS scoring_profiles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    is_default INTEGER NOT NULL DEFAULT 0,
    hard_filters_json TEXT NOT NULL,
    weights_json TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

-- Seed two sensible default profiles
INSERT OR IGNORE INTO scoring_profiles (name, is_default, hard_filters_json, weights_json) VALUES (
    '4K 优质优先',
    1,
    '{"exclude_hr":true,"free_only":false,"require_chinese_sub":false,"min_seeders":1,"min_size_gb":null,"max_size_gb":null,"blocked_keywords":["CAM","TS","TC","HDTS","DVDSCR","HC"]}',
    '{"resolution":{"2160p":40,"1080p":25,"720p":10},"source":{"remux":35,"webdl":25,"bluray":22,"webrip":15},"hdr":{"dovi":10,"hdr10plus":8,"hdr10":5},"audio":{"atmos":5,"dts_hd_ma":4,"truehd":4},"preferred_groups":["WiKi","FRDS","CMCT","CHD","HDS","OurBits","OurTV","PTer","MTeam","ADWeb","HHWEB"],"preferred_group_bonus":30,"promo":{"two_x_free":25,"free":20,"half":8,"two_x":5},"seeder_weight":0.2,"seeder_cap":50,"site_priority_weight":2.0}'
), (
    '1080p 均衡省空间',
    0,
    '{"exclude_hr":true,"free_only":false,"require_chinese_sub":false,"min_seeders":1,"min_size_gb":null,"max_size_gb":25.0,"blocked_keywords":["CAM","TS","TC","HDTS","DVDSCR","HC","REMUX"]}',
    '{"resolution":{"2160p":15,"1080p":40,"720p":15},"source":{"remux":0,"webdl":30,"bluray":28,"webrip":18},"hdr":{"dovi":5,"hdr10plus":4,"hdr10":3},"audio":{"atmos":3,"dts_hd_ma":2,"truehd":2},"preferred_groups":["FRDS","CMCT","WiKi","OurBits","OurTV","PTer","CHD","HDS","ADWeb","HHWEB"],"preferred_group_bonus":30,"promo":{"two_x_free":25,"free":20,"half":8,"two_x":5},"seeder_weight":0.2,"seeder_cap":50,"site_priority_weight":2.0}'
);

-- 9. Movie & TV subscriptions
CREATE TABLE IF NOT EXISTS subscriptions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tmdb_id INTEGER NOT NULL,
    imdb_id TEXT,
    media_type TEXT NOT NULL CHECK (media_type IN ('movie', 'tv')),
    title TEXT NOT NULL,
    original_title TEXT,
    year INTEGER,
    poster_path TEXT,
    season_number INTEGER,
    scoring_profile_id INTEGER REFERENCES scoring_profiles(id) ON DELETE SET NULL,
    site_ids_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'completed', 'paused')),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_subscriptions_tmdb ON subscriptions(tmdb_id, media_type);

CREATE TABLE IF NOT EXISTS subscription_episodes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    subscription_id INTEGER NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
    season INTEGER NOT NULL,
    episode INTEGER NOT NULL,
    air_date TEXT,
    status TEXT NOT NULL DEFAULT 'missing' CHECK (status IN ('missing', 'downloading', 'organized', 'in_emby')),
    download_task_id INTEGER,
    UNIQUE(subscription_id, season, episode)
);

-- 10. Downloaders (multi-instance Transmission)
CREATE TABLE IF NOT EXISTS downloaders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL DEFAULT 'transmission' CHECK (kind IN ('transmission', 'qbittorrent')),
    rpc_url TEXT NOT NULL,
    username TEXT,
    password_enc TEXT,
    default_download_dir TEXT NOT NULL,
    managed_label TEXT NOT NULL DEFAULT 'kine',
    watch_dir_prefix TEXT,
    is_default INTEGER NOT NULL DEFAULT 0,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

-- 11. Download tasks & file byte fingerprints (V1.5 cross-seeding hook)
CREATE TABLE IF NOT EXISTS download_tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    downloader_id INTEGER NOT NULL REFERENCES downloaders(id) ON DELETE CASCADE,
    info_hash TEXT NOT NULL,
    site_id INTEGER REFERENCES sites(id) ON DELETE SET NULL,
    site_torrent_id TEXT,
    tmdb_id INTEGER,
    media_type TEXT,
    subscription_id INTEGER REFERENCES subscriptions(id) ON DELETE SET NULL,
    title TEXT NOT NULL,
    save_path TEXT NOT NULL,
    total_size_bytes INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL DEFAULT 'app' CHECK (source IN ('app', 'manual_takeover')),
    status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'downloading', 'completed', 'organized', 'manual_pending', 'failed')),
    error_msg TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    completed_at TEXT,
    UNIQUE(downloader_id, info_hash)
);

CREATE INDEX IF NOT EXISTS idx_download_tasks_status ON download_tasks(status);

CREATE TABLE IF NOT EXISTS torrent_file_fingerprints (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    download_task_id INTEGER NOT NULL REFERENCES download_tasks(id) ON DELETE CASCADE,
    info_hash TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    file_size_bytes INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_fingerprints_size ON torrent_file_fingerprints(file_size_bytes);
CREATE INDEX IF NOT EXISTS idx_fingerprints_hash ON torrent_file_fingerprints(info_hash);

-- 12. Media hardlink transfers & manual resolution queue
CREATE TABLE IF NOT EXISTS media_transfers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    download_task_id INTEGER REFERENCES download_tasks(id) ON DELETE SET NULL,
    source_path TEXT NOT NULL,
    target_path TEXT,
    tmdb_id INTEGER,
    media_type TEXT,
    season INTEGER,
    episode INTEGER,
    status TEXT NOT NULL DEFAULT 'linked' CHECK (status IN ('linked', 'manual_pending', 'failed')),
    error_msg TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_media_transfers_status ON media_transfers(status);

-- 13. In-app event log & alert center
CREATE TABLE IF NOT EXISTS system_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    level TEXT NOT NULL CHECK (level IN ('info', 'warn', 'error')),
    category TEXT NOT NULL,
    title TEXT NOT NULL,
    message TEXT NOT NULL,
    payload_json TEXT,
    acknowledged INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_system_events_ack_time ON system_events(acknowledged, created_at DESC);
