//! Small, explicitly opt-in smoke test of changing public board formats.
//! Read at most one page of each board, plus one description per supported board. No application actions.
use anyhow::{Context, Result, ensure};
use j1r::{boards::Reader, model::Event, now, publish::Outcome, search::Criteria, store::Store};

#[test]
#[ignore = "reads public job boards over HTTPS"]
fn first_pages_and_a_description() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::open(&dir.path().join("probe.sqlite"))?;
    let reader = Reader::new()?;
    let mut issues = vec![];
    for id in [
        "eightfold:jobs.dolby.com/dolby.com",
        "amazon:software-development",
        "google:google",
        "microsoft:microsoft.com",
        "smartrecruiters:LinkedIn3",
        "workday:turo.wd12.myworkdayjobs.com/turo/Turo_careers",
        "eightfold:v2:explore.jobs.netflix.net/netflix.com",
    ] {
        let result = (|| -> Result<()> {
            db.control(id, Event::Request, now())?;
            let state = db
                .boards()?
                .into_iter()
                .find(|s| s.id == id)
                .context("Board missing")?;
            let delay = state.due - now();
            ensure!(delay <= 3000, "Provider in cooldown");
            if delay > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay as u64));
            }
            let c = db.claim(Some(id), now())?.context("No claim")?;
            let report = db.finish(&c, reader.fetch(&c), now())?;
            println!("{}", serde_json::to_string(&report)?);
            ensure!(
                matches!(report.outcome, Outcome::Complete | Outcome::More),
                "{:?}",
                report.error
            );
            if report.inserted > 0 {
                let query = Criteria {
                    companies: [id.to_owned()].into(),
                    ..Default::default()
                };
                let page = db.search(&query, None, 1, now())?;
                ensure!(page.total == Some(report.inserted));
                let first = &page.jobs[0];
                if j1r::boards::has_detail(id) {
                    db.fetch_description(&reader, first.id, first.revision)?;
                    let detail = db.detail(first.id, Some(first.revision))?;
                    ensure!(
                        !detail.body.description.is_empty(),
                        "Empty description: {:?}",
                        detail.fetch_error
                    );
                    let before = db.generation()?;
                    db.fetch_description(&reader, first.id, first.revision)?;
                    ensure!(db.generation()? == before);
                    ensure!(
                        db.detail(first.id, Some(first.revision))?.body.description
                            == detail.body.description
                    );
                    println!(
                        "Read {} bytes of description",
                        detail.body.description.len()
                    );
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            issues.push(format!("{id} · {e:#}"));
        }
    }
    ensure!(issues.is_empty(), "{}", issues.join("\n"));
    Ok(())
}
