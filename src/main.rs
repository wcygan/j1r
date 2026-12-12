use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use j1r::{
    boards::Reader,
    catalog::CATALOG,
    engine,
    model::Event,
    now, roles,
    search::{Criteria, Cursor},
    store::{Store, default_path},
};
use std::{collections::BTreeSet, path::PathBuf};

#[cfg(feature = "desktop")]
mod ui;

#[derive(Parser)]
#[command(
    version,
    about = "A local job index. Run without a command to open the desktop app."
)]
struct Cli {
    /// Use an independent SQLite index at this path.
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    /// Open the desktop without contacting job boards.
    #[arg(long)]
    offline: bool,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Search a literal title fragment. An empty fragment lists everything.
    Search(Box<Query>),
    /// Print the locally stored content of a posting.
    Show { id: i64 },
    /// Inspect job counts and board coverage.
    Status,
    /// Show tracked boards and their next read times.
    Sources {
        /// Filter board names, providers and IDs.
        filter: Option<String>,
        #[arg(long)]
        problems: bool,
        #[arg(long)]
        json: bool,
    },
    /// List the company groups available to search.
    Collections,
    /// List the exact role names available to search.
    Roles,
    /// Track an extra board, e.g. add ashby:acme Acme.
    Add { source: String, company: String },
    /// Stop reading this board.
    Pause { source: String },
    /// Resume a paused board and mark it due.
    Enable { source: String },
    /// Read one or more boards now. Use the provider:board IDs from sources.
    #[command(visible_alias = "index")]
    Scan {
        #[arg(required = true)]
        sources: Vec<String>,
    },
    /// Run the scheduler and retention loop until interrupted.
    Watch,
    /// Refresh boards and deliver due shortlists once. Put --offline before daily-worker for a local check.
    #[cfg(feature = "models")]
    DailyWorker {
        /// Print the installed app’s background access state without opening the index.
        #[cfg(feature = "desktop")]
        #[arg(long, conflicts_with = "background")]
        status: bool,
        /// Reserved for the signed app's optional macOS login agent.
        #[arg(long, hide = true)]
        background: bool,
    },
}

#[derive(Args)]
struct Query {
    title: Option<String>,
    /// Repeat to select a union of boards.
    #[arg(long)]
    company: Vec<String>,
    #[arg(long)]
    collection: Vec<String>,
    #[arg(long)]
    role: Vec<String>,
    #[arg(long)]
    us: bool,
    #[arg(long)]
    remote: bool,
    #[arg(long)]
    internship: bool,
    /// Include unknown US/remote classifications.
    #[arg(long)]
    unknown: bool,
    /// Exclude postings no longer listed.
    #[arg(long)]
    open: bool,
    /// Require a known posting date in the last N days.
    #[arg(long)]
    days: Option<u32>,
    #[arg(long, default_value_t = 25)]
    limit: usize,
    /// JSON cursor returned by the previous --json page.
    #[arg(long)]
    after: Option<String>,
    #[arg(long)]
    json: bool,
}

fn main() -> Result<()> {
    // Code Mode must never initialize desktop state, model access or SQLite.
    #[cfg(feature = "models")]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == j1r::agent::WORKER)
    {
        return j1r::agent::worker_main();
    }
    let cli = Cli::parse();
    if matches!(cli.action, Some(Action::Collections)) {
        for c in &CATALOG.collections {
            println!("{}\t{}\t{}\t{}", c.id, c.group, c.name, c.members.len());
        }
        return Ok(());
    }
    if matches!(cli.action, Some(Action::Roles)) {
        for r in roles::ROLES {
            println!("{r}");
        }
        return Ok(());
    }
    let path = match cli.db {
        Some(p) => p,
        None => std::env::var_os("J1R_DB")
            .map(PathBuf::from)
            .map_or_else(default_path, Ok)?,
    };
    #[cfg(feature = "desktop")]
    if matches!(cli.action, Some(Action::DailyWorker { status: true, .. })) {
        println!(
            "Background searches · {}",
            ui::daily::background_status(&path)?
        );
        return Ok(());
    }
    #[cfg(feature = "models")]
    if matches!(
        cli.action,
        Some(Action::DailyWorker {
            background: true,
            ..
        })
    ) && (path != default_path()? || !path.is_file() || j1r::daily::worker::desktop_open(&path)?)
    {
        return Ok(());
    }
    let mut store = Store::open(&path)?;
    match cli.action {
        None => {
            #[cfg(feature = "desktop")]
            {
                let _desktop = if default_path().as_deref().ok() == Some(path.as_path()) {
                    Some(j1r::daily::worker::foreground(&path)?)
                } else {
                    None
                };
                ui::run(path, store, cli.offline)?;
            }
            #[cfg(not(feature = "desktop"))]
            bail!("Desktop feature disabled. Run with --help for CLI commands.");
        }
        Some(Action::Search(query)) => {
            let q = *query;
            let mut companies = BTreeSet::new();
            let boards = store.boards()?;
            for name in q.company {
                let matches: Vec<_> = boards
                    .iter()
                    .filter(|b| {
                        b.id.eq_ignore_ascii_case(&name)
                            || b.company.eq_ignore_ascii_case(&name)
                            || b.id
                                .split_once(':')
                                .is_some_and(|(_, board)| board.eq_ignore_ascii_case(&name))
                    })
                    .collect();
                ensure!(
                    !matches.is_empty(),
                    "Unknown board or company {name}. Run j1r sources to list IDs."
                );
                companies.extend(matches.into_iter().map(|b| b.id.clone()));
            }
            let criteria = Criteria {
                title: q.title.unwrap_or_default(),
                companies,
                collections: q.collection.into_iter().collect(),
                roles: q.role.into_iter().collect(),
                us: q.us,
                remote: q.remote,
                internship: q.internship,
                unknown: q.unknown,
                open: q.open,
                days: q.days,
            };
            let cursor: Option<Cursor> = q
                .after
                .map(|s| serde_json::from_str(&s))
                .transpose()
                .context("Invalid JSON cursor")?;
            let results = store.search(&criteria, cursor.as_ref(), q.limit, now())?;
            if q.json {
                println!("{}", serde_json::to_string_pretty(&results)?);
            } else {
                if let Some(n) = results.total {
                    println!("{n} matches");
                }
                for job in results.jobs {
                    println!(
                        "{}\t{}\t{}\t{}\t{}\t{}{}",
                        job.id,
                        date(job.date()),
                        job.company,
                        job.title,
                        job.location,
                        job.arrangement.label(),
                        if job.closed.is_some() {
                            " (closed)"
                        } else {
                            ""
                        }
                    );
                }
            }
        }
        Some(Action::Show { id }) => println!(
            "{}",
            serde_json::to_string_pretty(&store.detail(id, None)?)?
        ),
        Some(Action::Status) => {
            let boards = store.boards()?;
            let counts = |f: fn(&j1r::store::Board) -> bool| boards.iter().filter(|b| f(b)).count();
            println!("Index  {}", path.display());
            println!(
                "{} jobs · {} listed",
                store
                    .search(&Criteria::default(), None, 1, now())?
                    .total
                    .unwrap(),
                boards.iter().map(|s| s.listed).sum::<usize>()
            );
            println!(
                "{} boards · {} read successfully · {} paused · {} with errors",
                boards.len(),
                counts(|b| b.last_ok.is_some()),
                counts(|b| !b.enabled),
                counts(|b| b.error.is_some())
            );
        }
        Some(Action::Sources {
            filter,
            problems,
            json,
        }) => {
            let query = filter.unwrap_or_default().to_lowercase();
            let boards = store
                .boards()?
                .into_iter()
                .filter(|s| {
                    (!problems || s.error.is_some())
                        && (s.company.to_lowercase().contains(&query)
                            || s.id.to_lowercase().contains(&query))
                })
                .collect::<Vec<_>>();
            if json {
                println!("{}", serde_json::to_string_pretty(&boards)?);
            } else {
                for b in boards {
                    println!(
                        "{}\t{}\t{}\t{}\t{}\t{}",
                        b.id,
                        b.company,
                        b.listed,
                        b.status(now()),
                        if b.enabled { date(b.due) } else { "—".into() },
                        b.error.as_deref().unwrap_or("")
                    );
                }
            }
        }
        Some(Action::Add { source, company }) => {
            store.add(&source, &company, now())?;
            println!("Queued {source}");
        }
        Some(Action::Pause { source }) => println!(
            "{} {}",
            source,
            store.control(&source, Event::Disable, now())?
        ),
        Some(Action::Enable { source }) => println!(
            "{} {}",
            source,
            store.control(&source, Event::Enable, now())?
        ),
        Some(Action::Scan { sources }) => {
            ensure!(
                !cli.offline,
                "Scanning requires network access. Remove --offline."
            );
            let reader = Reader::new()?;
            let mut failed = 0;
            for id in sources {
                if let Err(e) = engine::scan(&mut store, &reader, &id, |r| {
                    println!("{}", serde_json::to_string(r).unwrap())
                }) {
                    eprintln!("{e:#}");
                    failed += 1;
                }
            }
            if failed > 0 {
                bail!("{failed} scans did not complete");
            }
        }
        #[cfg(feature = "models")]
        Some(Action::DailyWorker { .. }) => {
            let cycle = j1r::daily::worker::check(&mut store, cli.offline)?;
            println!(
                "{} board page{} · {} daily search{}",
                cycle.pages,
                if cycle.pages == 1 { "" } else { "s" },
                cycle.searches,
                if cycle.searches == 1 { "" } else { "es" }
            );
        }
        Some(Action::Watch) => {
            ensure!(
                !cli.offline,
                "Watch requires network access. Remove --offline."
            );
            let indexer = engine::Indexer::start(&path, true)?;
            for event in &indexer.events {
                match event {
                    Ok(report) => println!("{}", serde_json::to_string(&report)?),
                    Err(e) => eprintln!("{e:#}"),
                }
            }
            bail!("Index workers stopped");
        }
        Some(Action::Roles | Action::Collections) => unreachable!(),
    }
    Ok(())
}

fn date(time: i64) -> String {
    chrono::DateTime::from_timestamp_millis(time).map_or_else(
        || "—".into(),
        |d| {
            d.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}
