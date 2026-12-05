-- Mod install history: one row per mod change; rows of one apply share batch_id and at.
CREATE TABLE mod_history (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    server_id     TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    batch_id      TEXT NOT NULL,
    at            TEXT NOT NULL,
    action        TEXT NOT NULL,
    source        TEXT,
    project       TEXT,
    display_name  TEXT,
    from_version  TEXT,
    to_version    TEXT,
    outcome       TEXT NOT NULL,
    backup_path   TEXT,
    error_code    TEXT
);
CREATE INDEX mod_history_by_server ON mod_history(server_id, at);

-- Saved mod collections; body is the collection JSON (ugsm-collection format).
CREATE TABLE mod_collections (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    game_id     TEXT NOT NULL,
    body        TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
