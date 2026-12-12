use crate::{
    DAY, HOUR, MINUTE, SECOND,
    catalog::{CATALOG, validate_custom},
    model::{CLOSED_AGE, Event, MAX_AGE, STALE, Scan},
};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

pub fn default_path() -> Result<PathBuf> {
    let base =
        directories::BaseDirs::new().context("Cannot find a user data directory. Specify --db.")?;
    Ok(base.data_local_dir().join("j1r").join("index.sqlite3"))
}

// Discovery doesn't hold the writer lock. Check all the same guards
// again when reserving the attempt in an immediate transaction.
const ELIGIBLE: &str = "JOIN providers p ON p.id=s.provider
    WHERE enabled=1 AND due<=?1 AND coalesce(lease_until,0)<=?1
      AND s.blocked_until<=?1 AND p.next_request<=?1 AND p.blocked_until<=?1
      AND (p.next_request=0 OR s.provider NOT IN (
           SELECT provider FROM sources WHERE lease_until>?1))";
static PICK_BOARD: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT s.id FROM sources s INDEXED BY dispatch {ELIGIBLE} AND requested>=?2
     ORDER BY requested DESC,(cursor>0) DESC,due,s.id LIMIT 1"
    )
});
static CLAIM_BOARD: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT s.id,provider,enabled,due,attempt,lease_until,cursor,carry,etag,last_start
     FROM sources s {ELIGIBLE} AND s.id=?2 AND requested>=?3"
    )
});

pub struct Store {
    pub(crate) db: Connection,
    #[cfg(feature = "models")]
    pub(crate) local_fits: std::cell::RefCell<crate::retrieval::Cache>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Board {
    pub id: String,
    pub company: String,
    pub provider: String,
    pub enabled: bool,
    pub due: i64,
    pub blocked_until: i64,
    pub reading_until: Option<i64>,
    pub last_start: Option<i64>,
    pub last_ok: Option<i64>,
    pub error: Option<String>,
    pub failures: u32,
    pub listed: usize,
    pub seen: usize,
    pub expected: Option<usize>,
    pub pages: usize,
    pub requested: bool,
}

impl Board {
    pub fn reading(&self, now: i64) -> bool {
        self.reading_until.is_some_and(|t| t > now)
    }

    pub fn status(&self, now: i64) -> &'static str {
        if !self.enabled {
            "Paused"
        } else if self.reading(now) {
            "Reading"
        } else if self.blocked_until > now {
            "Cooling down"
        } else if self.error.is_some() {
            "Retrying"
        } else if self.pages > 0 {
            "Indexing"
        } else if self.due <= now {
            "Queued"
        } else if self.last_ok.is_some() {
            "Current"
        } else {
            "Scheduled"
        }
    }
}

#[derive(Debug, Clone)]
pub struct Claim {
    pub id: String,
    pub attempt: i64,
    pub cursor: u32,
    pub carry: Option<String>,
    pub etag: Option<String>,
    pub started: i64,
}

impl Claim {
    pub fn parts(&self) -> (&str, &str) {
        self.id.split_once(':').expect("provider:board")
    }
}

pub fn gap(provider: &str) -> i64 {
    match provider {
        "meta" | "microsoft" => 10 * SECOND,
        "eightfold" => 3 * SECOND,
        "google" => SECOND,
        _ => 0,
    }
}

pub(crate) fn scan_state(
    enabled: bool,
    due: i64,
    attempt: Option<i64>,
    until: Option<i64>,
) -> Scan {
    match (enabled, attempt, until) {
        (false, _, _) => Scan::Paused,
        (_, Some(attempt), Some(until)) => Scan::Reading { attempt, until },
        _ => Scan::Waiting { due },
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut store = Self::connect(path)?;
        // journal_mode persists in the file. Reject an unrelated --db path
        // before changing its journal mode, even if it uses user_version 1.
        let valid: bool = store.db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%')
             OR (SELECT count(*) FROM sqlite_schema WHERE type='table'
                 AND name IN ('meta','sources','attempts','observed','jobs','details'))=6",
            [],
            |r| r.get(0),
        )?;
        ensure!(valid, "This file is not a Job Index database");
        // Only the app's own directory is ours to restrict. A custom
        // --db path can belong to a caller-managed shared directory.
        #[cfg(all(unix, feature = "models"))]
        if default_path().as_deref().ok() == Some(path) {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                path.parent().unwrap(),
                std::fs::Permissions::from_mode(0o700),
            )?;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        store.db.pragma_update(None, "journal_mode", "WAL")?;
        let tx = store
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match version {
            0 => {
                ensure!(
                    tx.query_row(
                        "SELECT count(*) FROM sqlite_master WHERE type='table'",
                        [],
                        |r| r.get::<_, i64>(0)
                    )? == 0,
                    "This is not an empty j1r database"
                );
                tx.execute_batch(include_str!("schema.sql"))?;
            }
            1 => (),
            v => bail!("Unsupported index version {v}. Please use a compatible version of j1r."),
        }
        // Also install on existing v1 catalogs. The ordering lets SQLite
        // stop after the first eligible board, even after a long shutdown.
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS dispatch ON sources(
            requested DESC,(cursor>0) DESC,due,id) WHERE enabled=1;
            CREATE INDEX IF NOT EXISTS us_open ON jobs(source) WHERE us=1 AND closed IS NULL;",
        )?;
        #[cfg(feature = "models")]
        {
            tx.execute_batch(include_str!("intelligence.sql"))?;
            tx.execute_batch(include_str!("daily/schema.sql"))?;
        }
        let hash = blake3::hash(include_bytes!("../assets/catalog.json")).to_hex();
        let current: String = tx.query_row("SELECT catalog_hash FROM meta", [], |r| r.get(0))?;
        if current != hash.as_str() {
            let mut count = HashMap::new();
            let mut position = HashMap::new();
            for s in &CATALOG.sources {
                *count.entry(s.parts().0).or_insert(0_i64) += 1;
            }
            let now = crate::now();
            for s in &CATALOG.sources {
                let (provider, _) = s.parts();
                let index = position.entry(provider).or_insert(0_i64);
                let offset = *index * HOUR / count[provider] + (position_offset(provider) % HOUR);
                *index += 1;
                let delay = offset % HOUR;
                // A handful of useful boards start immediately on a fresh install.
                let initial = if matches!(
                    s.id.as_str(),
                    "ashby:linear" | "greenhouse:anthropic" | "ashby:openai" | "lever:palantir"
                ) {
                    0
                } else {
                    delay
                };
                tx.execute("INSERT OR IGNORE INTO providers(id) VALUES(?)", [provider])?;
                tx.execute(
                    "INSERT INTO sources(id,provider,company,enabled,slot,due) VALUES(?,?,?,?,?,?)
                    ON CONFLICT(id) DO UPDATE SET company=excluded.company, slot=excluded.slot",
                    params![
                        s.id,
                        provider,
                        s.name,
                        provider != "meta",
                        (now + delay) % HOUR,
                        now + initial
                    ],
                )?;
            }
            tx.execute("UPDATE meta SET catalog_hash=?", [hash.as_str()])?;
        }
        tx.commit()?;
        Ok(store)
    }

    /// Additional connections are opened only after initialization.
    pub fn connect(path: &Path) -> Result<Self> {
        let db = Connection::open(path).with_context(|| format!("Open {}", path.display()))?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;
            PRAGMA temp_store=MEMORY; PRAGMA cache_size=-16384; PRAGMA mmap_size=1073741824;",
        )?;
        crate::search::register(&db)?;
        Ok(Self {
            db,
            #[cfg(feature = "models")]
            local_fits: Default::default(),
        })
    }

    const BOARD_SQL:&'static str="SELECT s.id,company,provider,enabled,max(due,s.blocked_until,p.blocked_until,p.next_request),
                max(s.blocked_until,p.blocked_until),lease_until,last_start,last_ok,error,failures,
                listed,seen,expected,pages,requested FROM sources s JOIN providers p ON p.id=s.provider";

    fn decode_board(r: &rusqlite::Row<'_>) -> rusqlite::Result<Board> {
        Ok(Board {
            id: r.get(0)?,
            company: r.get(1)?,
            provider: r.get(2)?,
            enabled: r.get(3)?,
            due: r.get(4)?,
            blocked_until: r.get(5)?,
            reading_until: r.get(6)?,
            last_start: r.get(7)?,
            last_ok: r.get(8)?,
            error: r.get(9)?,
            failures: r.get(10)?,
            listed: r.get(11)?,
            seen: r.get(12)?,
            expected: r.get(13)?,
            pages: r.get(14)?,
            requested: r.get(15)?,
        })
    }

    pub fn boards(&self) -> Result<Vec<Board>> {
        let mut stmt = self.db.prepare_cached(&format!(
            "{} ORDER BY company COLLATE NOCASE,s.id",
            Self::BOARD_SQL
        ))?;
        Ok(stmt
            .query_map([], Self::decode_board)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn board(&self, id: &str) -> Result<Board> {
        Ok(self
            .db
            .prepare_cached(&format!("{} WHERE s.id=?", Self::BOARD_SQL))?
            .query_row([id], Self::decode_board)?)
    }

    pub fn add(&self, id: &str, company: &str, now: i64) -> Result<()> {
        validate_custom(id, company)?;
        let provider = id.split_once(':').unwrap().0;
        ensure!(self.db.execute(
            "INSERT OR IGNORE INTO sources(id,provider,company,slot,due,requested) VALUES(?,?,?,?,?,1)",
            params![id, provider, company.trim(), now % HOUR, now])? == 1,
            "Already tracking {id}");
        Ok(())
    }

    pub fn control(&mut self, id: &str, event: Event, now: i64) -> Result<&'static str> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (state, blocked) = tx
            .query_row(
                "SELECT enabled,due,attempt,lease_until,max(s.blocked_until,p.blocked_until)
            FROM sources s JOIN providers p ON p.id=s.provider WHERE s.id=?",
                [id],
                |r| {
                    Ok((
                        scan_state(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?),
                        r.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()?
            .with_context(|| format!("Unknown source {id}"))?;
        let next = state.transition(event, now);
        let result = match (event, next) {
            (Event::Disable, Scan::Paused) => {
                tx.execute("UPDATE attempts SET ended=?,outcome='cancelled' WHERE id=(SELECT attempt FROM sources WHERE id=?)",params![now,id])?;
                tx.execute("UPDATE sources SET enabled=0,attempt=NULL,lease_until=NULL,requested=0 WHERE id=?", [id])?;
                Self::reset_walk(&tx, id)?;
                "paused"
            }
            (Event::Enable, _) => {
                tx.execute("UPDATE sources SET enabled=1,client_errors=0,due=?,requested=1 WHERE id=? AND enabled=0",params![now,id])?;
                "enabled"
            }
            (Event::Request, Scan::Paused) => bail!("Enable {id} before scanning it"),
            (Event::Request, Scan::Reading { until, .. }) if until > now => "already reading",
            (Event::Request, _) => {
                tx.execute(
                    "UPDATE sources SET due=?,requested=1 WHERE id=?",
                    params![now, id],
                )?;
                if blocked > now {
                    "deferred until cooldown ends"
                } else {
                    "queued"
                }
            }
            _ => bail!("Invalid source action"),
        };
        tx.commit()?;
        Ok(result)
    }

    // Discard the page plan only. Already published listings stay searchable.
    pub(crate) fn reset_walk(db: &Connection, id: &str) -> Result<()> {
        db.execute("DELETE FROM observed WHERE source=?", [id])?;
        db.execute(
            "UPDATE sources SET cursor=0,walk_start=NULL,carry=NULL,pages=0,changes=0,
                    seen=0,expected=NULL WHERE id=? AND cursor>0",
            [id],
        )?;
        Ok(())
    }

    /// Acquire one bounded read. Two processes can use the same index.
    /// The provider gap, lease and intent are reserved atomically.
    pub fn claim(&mut self, only: Option<&str>, now: i64) -> Result<Option<Claim>> {
        self.claim_mode(only, now, false)
    }

    pub fn claim_mode(
        &mut self,
        only: Option<&str>,
        now: i64,
        manual_only: bool,
    ) -> Result<Option<Claim>> {
        // Idle readers must not acquire SQLite's only writer lock. A
        // candidate is just a hint until the locked query checks it again.
        let hint;
        let id = if let Some(id) = only {
            id
        } else {
            hint = self
                .db
                .prepare_cached(&PICK_BOARD)?
                .query_row(params![now, manual_only], |r| r.get::<_, String>(0))
                .optional()?;
            let Some(ref id) = hint else { return Ok(None) };
            id
        };
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let candidate = tx
            .prepare_cached(&CLAIM_BOARD)?
            .query_row(params![now, id, manual_only], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    scan_state(r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?),
                    r.get::<_, u32>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, Option<i64>>(9)?,
                ))
            })
            .optional()?;
        let Some((id, provider, state, mut cursor, mut carry, etag, last_start)) = candidate else {
            return Ok(None);
        };
        // A plan from a much earlier session, or one missing its required
        // continuation data, cannot safely decide which postings vanished.
        let needs_plan = matches!(provider.as_str(), "workday" | "meta" | "rippling");
        if cursor > 0
            && (last_start.is_none_or(|t| t < now - DAY) || (needs_plan && carry.is_none()))
        {
            Self::reset_walk(&tx, &id)?;
            cursor = 0;
            carry = None;
        }
        if let Scan::Reading { attempt, .. } = state {
            tx.execute(
                "UPDATE attempts SET ended=?,outcome='interrupted' WHERE id=?",
                params![now, attempt],
            )?;
        }
        tx.execute(
            "INSERT INTO attempts(source,cursor,started) VALUES(?,?,?)",
            params![id, cursor, now],
        )?;
        let attempt = tx.last_insert_rowid();
        let Scan::Reading {
            attempt: token,
            until,
        } = state.transition(Event::Claim(attempt), now)
        else {
            bail!("Source was not due")
        };
        ensure!(token == attempt, "Source already claimed");
        tx.execute(
            "UPDATE sources SET attempt=?,lease_until=?,last_start=? WHERE id=?",
            params![attempt, until, now, id],
        )?;
        if gap(&provider) > 0 {
            tx.execute(
                "UPDATE providers SET next_request=? WHERE id=?",
                params![now + gap(&provider), provider],
            )?;
        }
        tx.commit()?;
        Ok(Some(Claim {
            id,
            attempt,
            cursor,
            carry,
            etag,
            started: now,
        }))
    }

    /// Earliest legal wake-up after an empty dispatch. A paced provider
    /// can be busy with an automatic read even when only manual work is allowed.
    pub(crate) fn next_read(&self, manual: bool) -> Result<Option<i64>> {
        Ok(self
            .db
            .prepare_cached(
                "WITH busy AS (
                SELECT provider,max(lease_until) until FROM sources
                WHERE lease_until IS NOT NULL GROUP BY provider
            )
            SELECT min(max(s.due,s.blocked_until,p.blocked_until,p.next_request,
                coalesce(s.lease_until,0),
                CASE WHEN p.next_request>0 THEN coalesce(busy.until,0) ELSE 0 END))
            FROM sources s JOIN providers p ON p.id=s.provider
            LEFT JOIN busy ON busy.provider=s.provider
            WHERE s.enabled=1 AND s.requested>=?1",
            )?
            .query_row([manual], |r| r.get(0))?)
    }

    /// Compare only on the same connection. Own commits don't increment it.
    pub fn data_version(&self) -> Result<i64> {
        Ok(self
            .db
            .prepare_cached("PRAGMA data_version")?
            .query_row([], |r| r.get(0))?)
    }

    pub fn generation(&self) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT generation FROM meta", [], |r| r.get(0))?)
    }

    pub fn preference(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM preferences WHERE key=?", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn save_preference(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute("INSERT INTO preferences(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value<>excluded.value", params![key,value])?;
        Ok(())
    }

    /// Keep sweeps short. If more rows remain, the next idle turn continues.
    pub fn sweep(&mut self, now: i64) -> Result<usize> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut removed = 0;
        {
            let mut delete=tx.prepare(
                "DELETE FROM jobs WHERE id IN (
                 SELECT j.id FROM jobs j JOIN sources s ON s.id=j.source
                 WHERE sort_at<?1 AND (sort_at<?2 OR closed IS NOT NULL OR s.enabled=0 OR coalesce(s.last_ok,0)<?3)
                 ORDER BY sort_at LIMIT 500) RETURNING source, closed IS NULL")?;
            let mut rows = delete.query(params![now - CLOSED_AGE, now - MAX_AGE, now - STALE])?;
            while let Some(row) = rows.next()? {
                removed += 1;
                if row.get::<_, bool>(1)? {
                    *counts.entry(row.get(0)?).or_default() += 1;
                }
            }
        }
        // Invalidate the validator of a stale board when we remove a listed
        // job. Otherwise a later 304 could leave that job missing forever.
        for (id, n) in counts {
            tx.prepare_cached("UPDATE sources SET listed=listed-?,etag=NULL WHERE id=?")?
                .execute(params![n, id])?;
        }
        let trimmed = tx.execute("DELETE FROM attempts WHERE id IN (SELECT id FROM attempts WHERE ended<? ORDER BY ended LIMIT 2000)", [now-7*DAY])?;
        tx.execute(
            "UPDATE meta SET generation=generation+?,next_sweep=?",
            params![
                removed > 0,
                now + if removed == 500 || trimmed == 2000 {
                    SECOND
                } else {
                    6 * HOUR
                }
            ],
        )?;
        tx.commit()?;
        Ok(removed)
    }

    pub fn next_sweep(&self) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT next_sweep FROM meta", [], |r| r.get(0))?)
    }
}

fn position_offset(provider: &str) -> i64 {
    match provider {
        "ashby" => 0,
        "greenhouse" => 4 * SECOND,
        "lever" => 8 * SECOND,
        "smartrecruiters" => MINUTE,
        "eightfold" => 2 * MINUTE,
        "workable" => 3 * MINUTE,
        "amazon" => 4 * MINUTE,
        "gem" => 5 * MINUTE,
        "jibe" => 6 * MINUTE,
        "rippling" => 7 * MINUTE,
        "workday" => 8 * MINUTE,
        "microsoft" => 9 * MINUTE,
        "google" => 10 * MINUTE,
        _ => 11 * MINUTE,
    }
}
