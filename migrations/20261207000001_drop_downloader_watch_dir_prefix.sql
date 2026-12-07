-- Remove obsolete watch_dir_prefix column from downloaders (manual takeover uses managed_label only).
ALTER TABLE downloaders DROP COLUMN watch_dir_prefix;
