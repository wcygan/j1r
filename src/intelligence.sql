-- One local applicant per catalog. Draft text never belongs to a revision.
CREATE TABLE IF NOT EXISTS profile_draft (
    id INTEGER PRIMARY KEY CHECK(id=1),
    version INTEGER NOT NULL,
    body TEXT
) STRICT;
INSERT OR IGNORE INTO profile_draft VALUES (1,0,NULL);
CREATE TABLE IF NOT EXISTS profile_revisions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    confirmed INTEGER NOT NULL,
    document TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS model_calls (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    purpose TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    started INTEGER NOT NULL,
    ended INTEGER,
    outcome TEXT NOT NULL CHECK(outcome IN ('pending','received','saved','discarded','unverified','interrupted')),
    tokens_in INTEGER,
    tokens_out INTEGER,
    usd REAL,
    CHECK ((outcome='pending')=(ended IS NULL))
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS model_inflight ON model_calls(outcome) WHERE outcome='pending';
CREATE TABLE IF NOT EXISTS assessments (
    profile INTEGER NOT NULL REFERENCES profile_revisions ON DELETE CASCADE,
    job INTEGER NOT NULL REFERENCES jobs ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    model TEXT NOT NULL,
    questions TEXT NOT NULL,
    answers TEXT NOT NULL,
    PRIMARY KEY(profile,model,questions,job)
) WITHOUT ROWID, STRICT;
CREATE TRIGGER IF NOT EXISTS clear_extra_assessments AFTER UPDATE OF extra ON details
WHEN old.extra IS NOT new.extra BEGIN DELETE FROM assessments WHERE job=new.job; END;
CREATE INDEX IF NOT EXISTS job_assessments ON assessments(job);

-- Conversation text is local to the confirmed revision and chosen provider.
-- Agent steps retain a bounded trace, not intermediate descriptions or SDK replies.
CREATE TABLE IF NOT EXISTS agent_threads (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    profile INTEGER REFERENCES profile_revisions ON DELETE CASCADE,
    provider TEXT NOT NULL CHECK(provider IN ('ChatGPT','OpenRouter')),
    title TEXT NOT NULL,
    updated INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS agent_turns (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    thread INTEGER NOT NULL REFERENCES agent_threads ON DELETE CASCADE,
    started INTEGER NOT NULL,
    ended INTEGER,
    status TEXT NOT NULL CHECK(status IN ('running','done','stopped','failed','limited','interrupted')),
    question TEXT NOT NULL,
    answer TEXT NOT NULL DEFAULT '',
    steps TEXT NOT NULL DEFAULT '[]',
    cards TEXT NOT NULL DEFAULT '[]',
    CHECK ((status='running')=(ended IS NULL))
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS agent_active ON agent_turns(thread) WHERE status='running';
CREATE INDEX IF NOT EXISTS agent_history ON agent_turns(thread,id DESC);
