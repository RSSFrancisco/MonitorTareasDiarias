CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('administrator', 'user'))
) STRICT;

CREATE TABLE reports (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id),
    report_date TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    revision INTEGER NOT NULL DEFAULT 0,
    UNIQUE (user_id, report_date)
) STRICT;

CREATE TABLE captures (
    id INTEGER PRIMARY KEY,
    report_id INTEGER NOT NULL REFERENCES reports(id),
    captured_at INTEGER NOT NULL,
    monitor TEXT NOT NULL,
    jpeg BLOB NOT NULL CHECK (length(jpeg) BETWEEN 1 AND 8388608)
) STRICT;

CREATE TABLE report_edits (
    report_id INTEGER NOT NULL REFERENCES reports(id),
    revision INTEGER NOT NULL,
    editor_id INTEGER NOT NULL REFERENCES users(id),
    edited_at INTEGER NOT NULL,
    description TEXT NOT NULL,
    PRIMARY KEY (report_id, revision)
) STRICT;

CREATE INDEX reports_by_date ON reports(report_date, user_id);
CREATE INDEX captures_by_report ON captures(report_id, captured_at, id);
