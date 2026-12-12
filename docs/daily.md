# Daily shortlists

Ask for a recurring search in **Agent** (⌘J), or use **Daily** (⌘5) without a model. Job Index stores the search on this Mac. Results appear in Daily. It never sends applications, email or messages to employers.

> Every morning at 8:30, find up to five senior backend engineering jobs posted in the US in the past seven days. Prefer distributed systems, Rust and Kafka. Skip management and frontend roles.

## Set it up

1. In **Daily**, choose **Describe to Agent**, type what you want and select **Review search** on the reply. You can also start locally with **Use my profile** or **Review my filters**.
2. Open **Search settings** for timing, job count, date range and filters. Changes to the pool or job count update the preview on the right. Click a job to read it and use **Back to Daily** to return to your draft. The preview uses the current index, so counts can change since the last message.
3. Choose **Start daily search** to save and deliver the first list immediately. Uncheck **Daily shortlist** and choose **Save search** for manual checks. Reopening the same draft and saving an identical search does not create a second schedule.
4. Keep **Auto index** on for new postings. Leave the desktop running or enable **Background off → Enable background searches**. Check the footer for the latest board update. If automatic indexing is paused, delivery uses the local catalog.

![The conversation and its draft shortlist](../evidence/workspace-review.png)

### Refine a draft

**Hide settings** or Escape closes the drawer and keeps your edits. On a narrow window, settings temporarily take the conversation’s place. Choose **Back to chat** to return. If you started without the agent, choose **Open chat** to add the conversation.

In the drawer, use the plus and minus buttons or type the job limit and posting window. For multiple phrases, use commas or separate lines. **Title contains** takes a single phrase. A time such as **08:30** uses the Mac’s local time.

In chat, **Use Jobs filters** includes the current Jobs filters in the next request. Edits in the drawer stay local. To change the proposal through chat, ask a follow-up such as “Make that three jobs at 9:15 instead.” Review the new proposal to switch drafts. The app asks before replacing unsaved edits.

![Editing a search while keeping the conversation and results visible](../evidence/workspace-settings.png)

### Which jobs qualify

- The app requires a known US location, an open posting and a known date within the last 1–30 days. A role listing several countries can qualify when it has a US location. Future dates and unknown countries are excluded. The selected employer, role, remote-only and date filters apply before ranking.
- **Title contains** is a literal substring. **Title includes any**, **Exclude titles with** and **US locations** match whole phrases, ignoring case and most punctuation. Senior also matches Sr. Locations are textual matches, without radius or commute estimates.
- **Require backend work** checks the title or cached text for backend, back-end, server-side or microservices work. The agent’s backend job family also limits the role categories to backend, software, infrastructure, platform and distributed systems engineering. For a generic title, the cached description must suggest direct work or experience such as building backend services. Merely partnering with a backend team, writing tests for microservices or listing backend work as a bonus generally won’t qualify. This conservative wording check can miss vague or missing descriptions. For a literal phrase, turn this off and use **Must mention all**.
- **Must mention all** requires every entered phrase in the title or cached description. **Prioritize these topics** boosts matches. A missing description gets a title-only label. A phrase is evidence of a mention, which can still be incidental. Some compensation and fraud notices are filtered out of payments matches.
- A search may return fewer than requested. The list contains 1–25 picks when available. You can keep up to 24 searches and the last 30 deliveries for each. The candidate count covers the metadata filters. The eligible count covers the checked candidates that passed every text requirement.

## Use a shortlist

**View in Jobs** opens the current items in order. Click a title for the reader. **Back to Daily** leaves your previous Jobs filters intact. Expired, closed and superseded results remain visible in history but cannot be opened from the old list.

| Action | Effect |
| --- | --- |
| Save | Bookmark a job and give similar jobs a positive signal. |
| Dismiss | Hide the job and reduce the rank of similar jobs. Undo in the row or under Feedback. |
| More like this / Less like this | Give an explicit relevance vote. A bookmark can coexist with either vote. The vote takes precedence and counts once. |
| Feedback | Inspect the strongest signals and remove a rating. Simply reading a job has no effect. |
| Check now | Check new, revised and reopened jobs since the last successful check. An unchanged manual check leaves the list in place. |
| Re-rank | Reconsider the whole current pool with the latest feedback. This can resurface previously seen, unrated jobs. |
| Edit | Changing filters starts a fresh baseline. Lists with earlier filters stay in the date menu. Editing a paused daily search keeps it paused. |
| Pause / Resume | Stop or resume future checks. Pausing also revokes scheduled paid reviews. |
| Delete search | Remove this schedule, its budget and its history after confirmation. Bookmarks and feedback remain. |

## How ranking works

1. A metadata pass uses the same [indexed predicates](../src/search.rs) as Jobs. Each search checkpoints the high job ID, last change sequence and check time. The next pass can pick up new IDs, revised postings, reopenings and future postings once their dates arrive. New cached text can unlock a posting for a description-dependent requirement.
2. The [ranker](../src/daily/rank.rs) gives priority to likely matches using title, role, work style and requested terms. It checks up to **500** candidates in depth, reading up to 9,000 cached description characters each. A broader search can miss a match below that cut. Narrow the filters or use **Re-rank**. Old candidates do not fill empty slots on subsequent daily checks.
3. With a confirmed profile, Daily takes 65% of the [local ranking points](matching.md#why-separate-retrieval-and-review). In every search the four strongest preferred phrases add up to six points each according to where they appear. A job posted now gets ten freshness points, declining linearly to zero at the end of the date window. Feedback adds or subtracts up to 14. An existing review adjusts the total by `0.46 × (score − 60)`. A recorded conflict subtracts 32. Only reviews for the same profile, posting revision, model and question version qualify. The displayed score is the original classifier result. The order can differ from score order.
4. [Feedback](../src/daily/feedback.rs) uses up to 200 recent explicit ratings. It compares topic, technology, title terms, role, employer and work style. New feedback uses description terms from work and requirements, ignoring recognized perks, company introductions and optional sections. Positive and negative examples cancel. Sparse evidence is discounted and the total adjustment is capped at ±14 ranking points. Every rated posting stays out of fresh suggestions until its rating is removed. No provider trains on these ratings through the app.
5. The app removes duplicates by employer, normalized title and location. It generally takes two roles per company before filling spare places. A one-company search can still show its full requested size.

## Delivery and recovery

Daily runs validated [saved search data](../src/daily/mod.rs). It does not save JavaScript to run later or call a chat model every morning. The desktop [worker](../src/ui/daily/worker.rs) checks due times every 30 seconds. When board data is stale it gives automatic indexing one cycle to refresh. A slow network cannot indefinitely postpone ranking.

On macOS 13 or later, the installed application can ask [Service Management](https://developer.apple.com/documentation/servicemanagement/smappservice) to register its bundled per-user helper. A [registration request](https://developer.apple.com/documentation/servicemanagement/smappservice/register%28%29) may require approval under **System Settings → General → Login Items & Extensions**. The app checks [the system status](https://developer.apple.com/documentation/servicemanagement/smappservice/status-swift.enum) before reporting background access. You can switch it off again in Daily.

The [helper](../assets/local.j1r.JobIndex.daily.plist) requests a one-minute interval in the signed-in desktop session. It exits when the desktop is open, there are no active daily searches or the personal index is unavailable. It reuses board leases, rate limits and cooldowns. Each invocation starts up to 40 public page reads within 40 seconds, then runs due searches. An in-flight request can finish later. A [launch interval](https://developer.apple.com/library/archive/documentation/MacOSX/Conceptual/BPSystemStartup/Chapters/ScheduledJobs.html) is approximate. Delivery is in-app and depends on the Mac being awake or the app reopening.

Times follow the Mac’s local clock. A missing local minute moves to the first valid minute, and a repeated hour uses its first occurrence. Missed days coalesce into one catch-up. A morning catch-up before the scheduled time also covers that day. An empty scheduled list preserves a path to earlier results. New nonempty lists show an unread count. The [transaction](../src/daily/store.rs) records the report, cursor and next schedule atomically, checking the search version, rating generation and current job revisions. A failed write leaves the check due.

## Optional classifier budget

**Local ranking · $0** is the default. Saving, previewing, checking manually and re-ranking use no model requests. A separate chat message uses the selected provider. Approving a scheduled review in the installed app’s default index permits up to **one OpenRouter request per search per local calendar day** covering at most six unreviewed, described candidates. Two separately approved searches can each use a request. Prices vary. This is a request limit, with no guaranteed currency cap beyond leaving reviews off.

The review sends the [profile evidence](matching.md#model-access) shown at approval plus public job text. Reconfirming a profile, changing the selected classifier, pausing or editing a search, and changing the OpenRouter connection revoke approval. Disabling future reviews cannot recall a dispatched request. The most recent receipt appears in the budget dialog. **Profile → Model access** shows recent requests and reported charges.

The [reservation](../src/daily/budget.rs) shares a transaction with the model call intent. A second worker, restart or same-day reapproval cannot spend the allowance again for that search. Invalid or uncertain responses stop scheduled reviews for that search. Check the provider before acknowledging an interrupted request. The app can still deliver locally. There is no automatic replay of a paid request.

## Local storage and diagnostics

Daily plans, delivery summaries, ratings, extracted feedback features and review allowances are stored in the same unencrypted SQLite file as the index. Confirming a new revision keeps saved searches and feedback for this applicant. Deleting the profile also deletes its searches, feedback and delivery history. A separate request ledger and backups can remain. Old job data, including linked bookmarks, can expire through normal retention.

```sh
# Query background access without opening the index or changing registration
"/Applications/Job Index.app/Contents/MacOS/j1r" daily-worker --status

# Complete due searches on an isolated index without a network or model
./target/release/j1r --offline --db /path/to/test.db daily-worker
```

`daily-worker` without `--offline` runs a single normal check. It may refresh boards and honor approved reviews in the default index. A custom `--db` cannot spend on scheduled reviews or register background access. The desktop’s `--offline` mode supports manual checks only.
