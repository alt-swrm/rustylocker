CREATE TABLE users (
    id            INTEGER PRIMARY KEY,
    username      TEXT    NOT NULL UNIQUE, -- stored lowercase
    password_hash TEXT    NOT NULL,
    is_admin      INTEGER NOT NULL DEFAULT 0 CHECK (is_admin IN (0, 1)),
    disabled      INTEGER NOT NULL DEFAULT 0 CHECK (disabled IN (0, 1)),
    quota_bytes   INTEGER CHECK (quota_bytes IS NULL OR quota_bytes >= 0), -- NULL: no limit
    created_at    INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

-- Web UI sign-ins (cookie).
CREATE TABLE sessions (
    token_hash TEXT    PRIMARY KEY, -- SHA-256 of the cookie value
    user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    expires_at INTEGER NOT NULL
) STRICT;

CREATE INDEX sessions_user ON sessions (user_id);
CREATE INDEX sessions_expiry ON sessions (expires_at);

-- App installs (bearer token). The name is whatever the app sent; it is only shown.
CREATE TABLE devices (
    -- AUTOINCREMENT: a new device must never get a revoked one's id, or it would be taken
    -- for the author of that device's changes and not hear about them.
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id      INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name         TEXT    NOT NULL,
    token_hash   TEXT    NOT NULL UNIQUE,
    created_at   INTEGER NOT NULL DEFAULT (unixepoch()),
    last_seen_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

CREATE INDEX devices_user ON devices (user_id);

-- The last change each device made below each top-level folder; device 0 is the web UI.
-- No device foreign key: a revoked device's writes must still count as changes for others.
CREATE TABLE folder_writes (
    user_id   INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    folder    TEXT    NOT NULL,
    device_id INTEGER NOT NULL,
    seq       INTEGER NOT NULL,
    PRIMARY KEY (user_id, folder, device_id)
) STRICT;

CREATE INDEX folder_writes_seq ON folder_writes (user_id, seq);
