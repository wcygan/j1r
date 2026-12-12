-- Searches belong to the single local applicant. A null profile supports
-- searching before onboarding. Confirmation moves the applicant's searches
-- and feedback forward. Deleting the profile deletes its entire collection.
CREATE TABLE IF NOT EXISTS daily_searches (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    profile INTEGER REFERENCES profile_revisions ON DELETE CASCADE,
    version INTEGER NOT NULL DEFAULT 1,
    plan TEXT NOT NULL,
    active_since INTEGER,
    checked INTEGER,
    CHECK (active_since IS NULL OR json_extract(plan, '$.minute') IS NOT NULL)
) STRICT;
CREATE TABLE IF NOT EXISTS daily_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    search INTEGER NOT NULL REFERENCES daily_searches ON DELETE CASCADE,
    at INTEGER NOT NULL,
    opened INTEGER NOT NULL,
    earlier INTEGER NOT NULL DEFAULT 0,
    report TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS daily_history ON daily_runs(search,id DESC);

-- Each search checkpoints one snapshot. New IDs are monotonic. For older
-- IDs only retain the latest material change and optional newly cached text.
CREATE TABLE IF NOT EXISTS daily_cursor (
    search INTEGER PRIMARY KEY REFERENCES daily_searches ON DELETE CASCADE,
    high_id INTEGER NOT NULL,
    changed INTEGER NOT NULL,
    checked INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS daily_changes (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    job INTEGER NOT NULL REFERENCES jobs ON DELETE CASCADE,
    detail INTEGER NOT NULL,
    UNIQUE(job,detail)
) STRICT;
CREATE TRIGGER IF NOT EXISTS daily_revision AFTER UPDATE OF revision,closed ON jobs
WHEN (NEW.revision<>OLD.revision OR (OLD.closed IS NOT NULL AND NEW.closed IS NULL))
    AND EXISTS(SELECT 1 FROM daily_searches)
BEGIN
    -- An outer UPSERT can override a trigger's OR REPLACE policy. Explicitly
    -- remove the old entry so every revision gets a fresh sequence number.
    DELETE FROM daily_changes WHERE job=NEW.id AND detail=0;
    INSERT INTO daily_changes(job,detail) VALUES (NEW.id,0);
END;
CREATE TRIGGER IF NOT EXISTS daily_detail AFTER UPDATE OF extra ON details
WHEN OLD.extra IS NULL AND NEW.extra IS NOT NULL AND EXISTS(SELECT 1 FROM daily_searches)
BEGIN
    DELETE FROM daily_changes WHERE job=NEW.job AND detail=1;
    INSERT INTO daily_changes(job,detail) VALUES (NEW.job,1);
END;

-- One reversible mark per job. Its features describe the version actually
-- rated, so later revisions never retroactively alter an applicant's signal.
CREATE TABLE IF NOT EXISTS daily_feedback (
    job INTEGER PRIMARY KEY REFERENCES jobs ON DELETE CASCADE,
    profile INTEGER REFERENCES profile_revisions ON DELETE CASCADE,
    at INTEGER NOT NULL,
    mark TEXT NOT NULL CHECK (mark IN ('saved','dismissed','more','less','saved_more','saved_less')),
    snapshot TEXT NOT NULL,
    features TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS daily_state (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    generation INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT OR IGNORE INTO daily_state(singleton) VALUES (1);

-- A separate, explicit approval is required after saving a search. This
-- capability is not a filter, cannot be serialized in a chat proposal and
-- cannot be restored by editing the search. Revoking keeps today's receipt.
CREATE TABLE IF NOT EXISTS daily_limits (
    search INTEGER PRIMARY KEY REFERENCES daily_searches ON DELETE CASCADE,
    model TEXT,
    approved INTEGER,
    day TEXT,
    last_call INTEGER REFERENCES model_calls,
    CHECK ((model IS NULL)=(approved IS NULL)),
    CHECK ((day IS NULL)=(last_call IS NULL))
) STRICT;
CREATE TRIGGER IF NOT EXISTS daily_revoke_edit
AFTER UPDATE OF plan,profile ON daily_searches
BEGIN
    UPDATE daily_limits SET model=NULL,approved=NULL WHERE search=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS daily_revoke_pause
AFTER UPDATE OF active_since ON daily_searches WHEN NEW.active_since IS NULL
BEGIN
    UPDATE daily_limits SET model=NULL,approved=NULL WHERE search=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS daily_revoke_model
AFTER INSERT ON preferences WHEN NEW.key='classifier'
BEGIN
    UPDATE daily_limits SET model=NULL,approved=NULL;
END;
CREATE TRIGGER IF NOT EXISTS daily_revoke_model_update
AFTER UPDATE OF value ON preferences WHEN NEW.key='classifier' AND OLD.value<>NEW.value
BEGIN
    UPDATE daily_limits SET model=NULL,approved=NULL;
END;
CREATE TRIGGER IF NOT EXISTS daily_stop_unverified
AFTER UPDATE OF outcome ON model_calls
WHEN NEW.purpose='Daily review' AND NEW.outcome IN ('discarded','interrupted','unverified')
BEGIN
    UPDATE daily_limits SET model=NULL,approved=NULL WHERE last_call=NEW.id;
END;
