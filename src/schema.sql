-- Times are UTC milliseconds. Search, detail reads and the scheduler all
-- see the same commits. No read transaction lives across a network request.
CREATE TABLE meta (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    generation INTEGER NOT NULL DEFAULT 0,
    next_sweep INTEGER NOT NULL DEFAULT 0,
    catalog_hash TEXT NOT NULL DEFAULT ''
) STRICT;
INSERT INTO meta(singleton) VALUES(1);

CREATE TABLE providers (
    id TEXT PRIMARY KEY,
    next_request INTEGER NOT NULL DEFAULT 0,
    blocked_until INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE sources (
    id TEXT PRIMARY KEY,
    provider TEXT NOT NULL REFERENCES providers(id),
    company TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
    slot INTEGER NOT NULL CHECK (slot >= 0 AND slot < 3600000),
    due INTEGER NOT NULL,
    requested INTEGER NOT NULL DEFAULT 0,
    attempt INTEGER,
    lease_until INTEGER,
    last_start INTEGER,
    last_ok INTEGER,
    failures INTEGER NOT NULL DEFAULT 0,
    client_errors INTEGER NOT NULL DEFAULT 0,
    blocked_until INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    etag TEXT,
    walk_start INTEGER,
    cursor INTEGER NOT NULL DEFAULT 0,
    carry TEXT,
    seen INTEGER NOT NULL DEFAULT 0,
    expected INTEGER,
    pages INTEGER NOT NULL DEFAULT 0,
    changes INTEGER NOT NULL DEFAULT 0,
    quiet INTEGER NOT NULL DEFAULT 0,
    listed INTEGER NOT NULL DEFAULT 0,
    CHECK ((attempt IS NULL) = (lease_until IS NULL)),
    CHECK (attempt IS NULL OR enabled = 1),
    CHECK ((cursor = 0) = (walk_start IS NULL))
) STRICT;
CREATE INDEX schedule ON sources(due) WHERE enabled=1;

-- One intent is inserted at claim, before dispatch. A terminal outcome
-- commits with the page, or an interrupted read is reclaimed at expiry.
CREATE TABLE attempts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source TEXT NOT NULL REFERENCES sources(id),
    cursor INTEGER NOT NULL,
    started INTEGER NOT NULL,
    ended INTEGER,
    outcome TEXT NOT NULL DEFAULT 'reading',
    message TEXT,
    seen INTEGER NOT NULL DEFAULT 0,
    changed INTEGER NOT NULL DEFAULT 0,
    CHECK ((outcome='reading') = (ended IS NULL))
) STRICT;
CREATE INDEX attempt_age ON attempts(ended);

CREATE TABLE jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source TEXT NOT NULL REFERENCES sources(id),
    external TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1,
    digest BLOB NOT NULL,
    title TEXT NOT NULL,
    title_key TEXT NOT NULL,
    location TEXT NOT NULL,
    role TEXT,
    arrangement TEXT NOT NULL CHECK(arrangement IN ('remote','hybrid','onsite','unknown')),
    us INTEGER CHECK(us IN (0,1)),
    internship INTEGER NOT NULL CHECK(internship IN (0,1)),
    posted INTEGER,
    first_seen INTEGER NOT NULL,
    sort_at INTEGER GENERATED ALWAYS AS (coalesce(posted,first_seen)) STORED,
    closed INTEGER,
    missed INTEGER NOT NULL DEFAULT 0 CHECK(missed IN (0,1)),
    UNIQUE(source, external)
) STRICT;
-- Keyset traversal and exact counts can both stay on narrow title metadata.
CREATE INDEX title_search ON jobs(sort_at DESC, id DESC, title_key, role, us, arrangement, internship, closed, source);
CREATE TABLE details (
    job INTEGER PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
    body TEXT NOT NULL,
    extra TEXT,
    fetch_until INTEGER,
    fetch_error TEXT
) STRICT;

-- A multi-page board can shift while it is being read. Only the union of
-- its committed pages can tell us which jobs were absent at the end.
CREATE TABLE observed (
    source TEXT NOT NULL REFERENCES sources(id),
    external TEXT NOT NULL,
    PRIMARY KEY(source, external)
) WITHOUT ROWID, STRICT;

CREATE TABLE preferences (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;
PRAGMA user_version = 1;
