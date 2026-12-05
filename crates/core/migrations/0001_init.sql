-- Index of server instances. The source of truth for an instance's
-- configuration is <server dir>/.ugsm/instance.json; this table is an index.
CREATE TABLE servers (
    id                TEXT PRIMARY KEY,
    game_id           TEXT NOT NULL,
    name              TEXT NOT NULL,
    root_path         TEXT NOT NULL UNIQUE,
    created_at        TEXT NOT NULL,
    last_seen_status  TEXT NOT NULL DEFAULT 'stopped'
);
CREATE INDEX servers_by_game ON servers(game_id);

-- Long-running operations: installs, updates, backups, mod changes.
CREATE TABLE jobs (
    id           TEXT PRIMARY KEY,
    server_id    TEXT REFERENCES servers(id) ON DELETE CASCADE,
    kind         TEXT NOT NULL,
    state        TEXT NOT NULL,
    started_at   TEXT NOT NULL,
    finished_at  TEXT,
    error_code   TEXT,
    log_path     TEXT
);
CREATE INDEX jobs_by_server ON jobs(server_id, started_at);

-- Lets the app reattach to servers still running after it restarts.
CREATE TABLE runtime_state (
    server_id       TEXT PRIMARY KEY REFERENCES servers(id) ON DELETE CASCADE,
    host_pid        INTEGER NOT NULL,
    host_started_at TEXT NOT NULL,
    pipe_name       TEXT NOT NULL
);
