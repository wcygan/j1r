# Job Index

A native Rust desktop app for collecting public job postings, searching titles and matching U.S. roles to a confirmed résumé. Its optional chat agent can compare postings and draft a daily shortlist that learns from your feedback. The window and command line use the same local SQLite index. The bundled catalog contains 1,162 boards, 49 company collections and 16 software engineering roles.

## Get started on macOS

Install the Xcode command line tools and [rustup](https://rustup.rs/). From the repository root, run the following command. The first build downloads the pinned Rust toolchain and dependencies.

```sh
cargo run --release --locked
```

On first launch Job Index creates a local database and starts reading public boards. Results appear as scans finish. Open **Sources** to check progress. To start without fetching postings, use `cargo run --release --locked -- --offline`.

Search, résumé editing, local matching and daily shortlists work without an AI account. To try matching without a résumé, open **Profile** and choose the sample. Optional model features use your own account and can send selected data to a provider. Read [Privacy](PRIVACY.md) before importing personal information.

To build a local app bundle, see [Build from source](#build-from-source). Job Index opens original listings in your browser and does not submit applications.

![Offline desktop search with US engineering filters and a listing beside the results](evidence/search.png)

## Find jobs

- In **Jobs**, type part of a title. Matching ignores case and treats punctuation, `%` and `_` literally. The desktop always requires a US location. It excludes unknown countries, including remote jobs without a US match. Multi-location jobs qualify when one location is in the US. The initial search shows open US jobs posted in the last seven days in 11 engineering roles. It remembers your last search.
- The **Companies**, **Collections** and **Roles** menus support multiple selections. Companies and collections combine into one set of employers. Other filters narrow the results.
- Filter clicks immediately search again, including any title being typed. Typing alone waits 65 ms. **Filters** controls remote work, internships and open status. Use the date menu above the results to change the posting window. Only **Any time** includes undated postings, shown with a dash.
- The reset arrow keeps your title and returns to open US jobs from the last seven days across all roles and employers. **Filters → Restore US engineering filters** adds the initial role selection. With no results, **Try 30 days** keeps the other filters.
- Drag the divider to resize the list and posting. Double-click it to reset. Expand a posting with the diagonal arrows or Return. In narrow windows, clicking a result opens the [full reader](evidence/reader.png). **All results** returns to the list.
- Scroll to load 50 more jobs. Results are ordered by posting time, falling back to first sight, then by ID. A green dot on the refresh icon indicates a newer index snapshot. Reload to include new postings without interrupting your reading position during automatic scans. The first page and exact total share a database snapshot.

## Match jobs to your profile

1. Open **Profile** (⌘4). Drop a PDF or text file, paste the résumé, try a fictional sample, or start manually. File reading and **Review locally** work offline. Image-only PDFs need pasted text.
2. For AI organization, open **Model access**, connect ChatGPT or OpenRouter in your browser and choose a normalizer. **Send and organize** sends the displayed text with line numbers once. Use **Remove emails, phones and links** to clean up common contact details in the preview. Check for names and other personal details yourself.
3. Compare the draft with the source, expand **Evidence from work** to inspect supporting lines, correct the details and choose your target titles, work preferences and any pay or sponsorship requirements. Confirm the accuracy checkbox, then **Confirm profile**. Edits stay separate until reconfirmed.
4. **View matches** keeps your saved filters, including any selected company collections. **Show matches across all recent U.S. jobs** starts a fresh seven-day search. The local ranker checks every filtered open U.S. title. For up to 500 unreviewed jobs it also checks cached descriptions, compares the actual work with your experience and flags details to verify. Select a job to see the evidence. **Newest** retains normal pagination.
5. For a deeper review, connect OpenRouter and use **Jobs → Best matches → Review with AI**. Job Index prepares up to 60 choices from the same local ranking, removing repeated titles per employer. Pick individual jobs or use the 1, 6, 24 or 60 shortcuts. Check the profile preview and paid request count before sending. **Reviewed** shows the scores, shared signals, requirements and possible conflicts. A score is a content match, not an interview probability. Changing filters only searches locally. Changing the model or confirming an edited profile gives you a separate set of reviews.

If **Test profile** appears, open **Profile → Edit details** to check the assumptions and confirm a new revision. Earlier reviews stay attached to the earlier profile.

[Architecture and recovery](docs/matching.md) covers how the models work, what is stored and how to add another classifier. Read the [research review](docs/ranking-research.md) and [measured tradeoffs](evidence/2026-12-12-ranking.md), or open the [interactive 25 × 25 comparison](evidence/2026-12-12-ranking.html) in a browser. Click a cell to see the profile, job, intended fit, and change in rank.

To repeat the synthetic comparison, use the commands below. They create a temporary in-memory catalog and make no model calls.

```sh
cargo build --release --locked --no-default-features --features models --example ranking
python3 -B scripts/rank_bench.py
```

## Search with the agent

Open **Agent** or press **⌘J**. Connect ChatGPT or OpenRouter under **Profile → Model access**. A confirmed profile enables personalized ranking. You can also search without one.

> Find five remote senior backend jobs posted in the past two days. Check the descriptions for distributed systems work, and tell me which requirements to verify.

- Pick a starter or type a request. Return sends it. Shift+Return inserts a line. **Stop** prevents further requests. A request already sent to the provider may finish.
- **Use Jobs filters** (shown as **Use filters** in the narrow dock) keeps your current title, employers, roles, work arrangement and posting window. Clear it to explore a wider set without changing Jobs. The agent only sees open, dated US jobs posted within 30 days.
- Expand the activity to inspect searches, read the JavaScript used in **Code Mode**, or apply a search to Jobs. If a card marks a partial or unavailable description, open the posting to check its requirements. Click a card to read the posting. **View in Jobs** opens the ordered shortlist. **Back to search** restores the previous filters. New classifier reviews require their own approval.
- New chats default to ChatGPT. Choosing OpenRouter asks for permission on each paid message. The information icon explains what the model receives. **Recent chats** opens conversations for this profile, including saved cards. Chat works from the local index and never contacts an employer.
- Expand the chat to read the latest reply alongside its jobs. Click a job, then **Back to chat** to return. In a wide Jobs window you can also dock the chat beside the job reader.

![Expanded conversation with the two jobs from the latest reply](evidence/workspace-results.png)

[How the agent works](docs/agent.md) covers the model, limits, privacy and prior art.

## Get a daily shortlist

> Every morning at 8:30, find up to five senior US backend engineering roles posted in the past week. Prefer distributed systems, Rust and Kafka. Skip management and frontend roles.

1. Ask **Agent** (⌘J). Refine the request in chat, then choose **Review search**. You can also start in **Daily** (⌘5) with your profile or Jobs filters.
2. Open **Search settings** to adjust the time, filters and priorities. The preview on the right updates automatically. You can open a job and use **Back to Daily** without losing your draft. Choose **Start daily search** for an immediate shortlist and future deliveries. Uncheck **Daily shortlist** for manual checks.
3. **Save**, **Dismiss**, **More like this** and **Less like this** shape future picks. **Feedback** shows the signals and lets you undo them. Use the re-rank icon for an immediate update. **Check now** looks for new or changed jobs.
4. Leave the app open or let it catch up when you return. For closed-window searches, enable **Daily → Background off → Enable background searches** in the installed Mac app. Keep **Auto index** on to refresh boards.

Daily uses local ranking at **$0** by default. Chat uses the provider you select. For each scheduled search you can separately authorize up to one paid classifier request per local day in **Local ranking · $0**. The price varies. The agent cannot authorize charges, apply or contact employers.

![A daily shortlist on an example catalog](evidence/daily.png)

[Daily guide](docs/daily.md)

## Explore the index

[**Collections**](evidence/collections.png) groups employers by field, industry and stage. Search by collection or company. Sort by name, current openings or open jobs posted in the past seven days. **Boards read** shows how many member boards have completed a scan. A dash means the count is unavailable. Counts cover open US jobs. Selecting a group replaces your employer selection and keeps the title, date, roles and other filters.

[**Sources**](evidence/sources.png) shows individual boards, scan progress, cooldowns and errors. Filter by provider or status and sort by company, open jobs or last successful read. Select a company to search its US jobs with your current non-employer filters. **Scan now** requests a manual read even when automatic indexing is paused. Use the pause button on a row to disable that board, **Enable** to resume it, or **Add board** to track another employer.

| Shortcut on macOS | Action |
| --- | --- |
| ⌘J | Open or close the agent |
| Return / Shift+Return in chat | Send a message or insert a line |
| ⌘F | Select the search field on the current page |
| ⌘1, ⌘2, ⌘3, ⌘4, ⌘5 | Jobs, Collections, Sources, Profile, Daily |
| ⌘R | Refresh results or status |
| ⌘[ / ⌘] | Previous or next search |
| ↑ / ↓ | Select the previous or next job |
| Return / Esc | Expand the selected posting or return to results |
| ⌘Return | Open the selected posting in your browser |

## Build from source

Use rustup with Cargo. The project pins Rust 1.100.0 on macOS 26.5.2. The package script requires the macOS developer command line tools. The application icon, board catalog, company logos and SQLite are included at build time.

```sh
./scripts/package-macos.sh
open "dist/Job Index.app"
```

The packaging script defaults to ad hoc signing. To use an Apple Development identity, set `J1R_SIGN_IDENTITY` to its name or fingerprint before packaging. This package is for local use.

For a CLI-only build, use `cargo build --release --locked --no-default-features`. The package script builds the desktop feature again when needed.

## Use the same index in a terminal

```sh
./target/release/j1r status
./target/release/j1r sources --problems
./target/release/j1r scan ashby:linear greenhouse:anthropic lever:palantir
./target/release/j1r search engineer --open --us --remote --limit 10
./target/release/j1r search platform --collection frontier-labs --open --json
./target/release/j1r search --company Linear --days 30
./target/release/j1r collections
./target/release/j1r roles
```

Use `show <id>` for locally stored details and `search --help` for the filter list. CLI searches start unfiltered. As on desktop, `--days` requires a known posting date within the window. Repeat `--company`, `--collection` or `--role` to select multiple values. For pagination, pass the `next` JSON object to `--after` with the same criteria. `total` is provided on the first page only.

The database lives at `~/Library/Application Support/j1r/index.sqlite3` on macOS. Set `J1R_DB` or supply `--db PATH` for an independent index. The SQLite file contains job data, scan state, preferences, draft text, confirmed profiles, assessment answers, chat transcripts, tool activity, generated programs, saved cards, daily searches, review allowances, shortlists, feedback and request metadata. The database is unencrypted. The default folder is restricted to your user. Protect custom paths and backups. Account credentials are kept separately in the app’s accounts directory and shared by local catalogs. A new file starts empty and seeds its own board schedule.

## Control network activity

- A single dispatcher gives work to four readers. Manual requests take priority, followed by unfinished walks, then due boards. Provider gaps, cooldowns and active leases still apply. The first few boards run immediately on a new index, with the rest staggered over the first hour. Closing the app ends its foreground workers. The optional macOS service can update the index while a daily search is active. Run `./target/release/j1r watch` for an explicit foreground scheduler without the window. Stop it with Ctrl+C.
- The pause button at the top right stops new automatic reads in that window and saves the choice for the background worker. Scheduled shortlists can still run on the existing index. Pause a search in Daily to stop its deliveries and revoke its review allowance. In-flight pages can finish. Manual scans and on-demand descriptions still work. Use `./target/release/j1r --offline` to open the desktop without board requests or model access.
- SmartRecruiters and Workday descriptions are fetched when the detail is visible or a review requests them, and cached for that revision. Some providers, including Microsoft and Eightfold, supply only summary information. Open the posting for details. Workday dates are estimates from its relative labels.
- Meta starts paused because the source project's specification flags a collection permission requirement. The adapter was tested only with saved responses. Other boards can change format, move or throttle requests. Failures appear in **Sources** and preserve previously indexed jobs.
- Add a board with `add <provider>:<slug> "Company name"`. The supported custom providers are Ashby, Greenhouse, Lever, Workable, Gem, SmartRecruiters and Rippling. Use lowercase provider IDs. Custom boards appear in the company picker. Curated collection membership is static.

## How the index stays consistent

[Scan and listing transitions](src/model.rs) are pure functions. [Claims](src/store.rs) reserve a page in SQLite before network I/O. [Publication](src/publish.rs) validates listings and commits changes, the attempt outcome and the next cursor together. WAL permits concurrent readers. A crashed reader's lease expires after 100 seconds. Another process can resume the last committed page plan. Late completions are fenced by attempt and cursor.

One complete single-page read or two consecutive complete multi-page reads must miss a posting before it closes. A walk below 90% of the stated total cannot close jobs. Conditional requests and content digests avoid rewriting unchanged listings. Quiet multi-page boards back off to 2, 4 and then 6 hours. Retry delays honor provider cooldowns.

The dispatcher waits for the next eligible read or sweep. A local board change or completed page wakes it immediately. A lightweight SQLite version check detects work from another process about once per second. An idle scheduler does not reserve the write lock to look for jobs.

The desktop scheduler and `watch` run retention every six hours in batches of 500. Closed postings and those on disabled or stale boards expire after 120 days. Listed jobs on current boards expire after 365 days. Age uses the posting date or first sight when missing. A board is stale after seven days without a successful read. Attempt history lasts seven days.

The search worker cancels superseded title queries. Open-only searches across boards use the listing counts updated in the same transaction as the jobs. Other searches count matching postings directly. For filters with 40 or more boards, SQLite checks membership in a statement-local hash set. SQLite may memory-map up to 1 GiB of the database per connection. The file grows with stored data.

## Verify

For desktop frame timing, run `J1R_FRAME_TEST=1 "./dist/Job Index.app/Contents/MacOS/j1r" --offline --db /path/to/populated-copy.db` with the window visible. The test closes automatically. Normal use redraws on demand and follows the display during motion.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets
cargo test --locked --no-default-features --all-targets
cargo run --locked --release --example replay -- tests/fixtures
cargo run --locked --release --example scale
cargo run --locked --release --example schedule
```

The replay and million-row benchmark use temporary databases. Run `cargo test --locked --test live -- --ignored --nocapture` only when you want the optional public network checks.

## License

The original code and documentation are available under the [MIT License](LICENSE). Third-party dependencies, company marks, logos and example job board responses retain their respective owners’ rights. The inclusion of a company does not imply endorsement.
