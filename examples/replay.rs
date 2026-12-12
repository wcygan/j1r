//! Offline compatibility check for a directory of frozen, single-page boards.
//! The replay runs in an isolated temporary index, never the user's catalog.
use anyhow::{Context, Result, ensure};
use j1r::{
    boards::parse,
    model::Event,
    publish::{Fetch, Outcome},
    search::Criteria,
    store::Store,
};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

fn main() -> Result<()> {
    let root = PathBuf::from(env::args_os().nth(1).context("Pass a fixtures directory")?);
    let temp = tempfile::tempdir()?;
    let mut store = Store::open(&temp.path().join("replay.sqlite"))?;
    let mut t = 1_792_560_000_000;
    let mut n = 0;
    for pass in 1..=2 {
        for provider in ["ashby", "greenhouse", "lever"] {
            let mut sources = 0;
            let mut seen = 0;
            let mut inserted = 0;
            let mut ignored = 0;
            for entry in fs::read_dir(root.join(provider))? {
                let path = entry?.path();
                let Some(board) = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.strip_suffix(".json.gz"))
                else {
                    continue;
                };
                let source = j1r::catalog::CATALOG
                    .sources
                    .iter()
                    .find(|s| {
                        let (provider_id, slug) = s.parts();
                        provider_id == provider
                            && slug.replace(
                                |c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'),
                                "-",
                            ) == board
                    })
                    .with_context(|| format!("Untracked fixture {board}"))?
                    .id
                    .clone();
                t += 10;
                store.control(&source, Event::Request, t)?;
                let c = store.claim(Some(&source), t)?.context("No claim")?;
                let mut body = String::new();
                flate2::read::GzDecoder::new(fs::File::open(Path::new(&path))?)
                    .read_to_string(&mut body)?;
                let page = parse(&c, &body).with_context(|| source.clone())?;
                let report = store.finish(&c, Fetch::Read { page, etag: None }, t + 1)?;
                ensure!(report.outcome == Outcome::Complete, "{report:?}");
                if pass == 2 {
                    ensure!(report.changes() == 0, "{report:?}");
                }
                sources += 1;
                seen += report.seen;
                inserted += report.inserted;
                ignored += report.ignored;
            }
            ensure!(sources > 0, "No {provider} fixtures found");
            println!(
                "pass {pass}  {provider}  boards={sources}  seen={seen}  inserted={inserted}  ignored={ignored}"
            );
            n += inserted;
        }
        let results = store.search(&Criteria::default(), None, 50, t)?;
        ensure!(
            results.total == Some(n),
            "{} inserted but counted {:?}",
            n,
            results.total
        );
        println!("{} indexed postings, generation {}", n, results.generation);
    }
    if let Some(output) = env::args_os().nth(2) {
        let conn = rusqlite::Connection::open(temp.path().join("replay.sqlite"))?;
        let mut stmt=conn.prepare("SELECT source || ':' || external,title,posted,us,arrangement,internship,role FROM jobs")?;
        let mut metadata = std::collections::BTreeMap::new();
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                serde_json::json!([
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<bool>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, bool>(5)?,
                    r.get::<_, Option<String>>(6)?
                ]),
            ))
        })? {
            let (id, value) = row?;
            metadata.insert(id, value);
        }
        fs::write(output, serde_json::to_vec(&metadata)?)?;
    }
    Ok(())
}
