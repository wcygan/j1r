# The Job Index search agent

**⌘J** opens the same conversation over Jobs, Collections, Sources, Profile or Daily. In Jobs, a wide window lets you dock chat beside the reader. Expand it to see the newest reply and its jobs side by side. Daily opens a centered conversation. Choosing **Review search** keeps chat open with the live shortlist on the right. A message authorizes one bounded search. The agent can decide which tools to use and how to compare results. The applicant chooses whether to open a posting, change the search filters or pay for a new classifier review.

## A typical search

> Compare my reviewed backend jobs from this week. Which three have the clearest evidence of distributed systems work? Check the descriptions and flag a requirement for each.

1. Job Index records the message with the confirmed profile revision, if any, and the provider chosen for the conversation. The app sends a small context object and seven tool definitions.
2. The model can request a single read or write a short program. Every read goes through the same Rust validation and the same local index used by Jobs. The model receives the program’s return value.
3. The model proposes a response and job IDs. Rust checks the IDs and revisions again, resolves company, title, location, date and score from the index and saves the answer with the final request outcome. The model supplies the explanation. Its interpretation can be wrong. Read the source before relying on it.
4. **View in Jobs** opens that order with newly checked postings. **Back to chat** returns to the expanded conversation. In the dock, **Back to search** restores your prior search. **Review with AI** opens a separate selection and approval screen. Reading an existing score never calls the classifier.

![A compact window showing the program and the jobs it returned](../evidence/workspace-code.png)

## Why use programs

[Cloudflare’s Code Mode architecture](https://developers.cloudflare.com/agents/tools/codemode/how-it-works/) isolates the program and checks calls as they cross into the host. [Anthropic’s code execution work](https://www.anthropic.com/research/code-execution-with-mcp) shows how filtering near the data keeps bulky intermediate results out of model context. Its [programmatic tool calling guide](https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling) describes a provider-managed version.

Job Index uses that pattern locally with Rust and [QuickJS through rquickjs](https://docs.rs/rquickjs/0.15.0/rquickjs/struct.Runtime.html). The three read tools fit in a small schema, so the app advertises them directly. Neither an MCP server nor a hosted code executor is required. Both signed-in providers use the same host.

The agent uses a fresh program runtime for read-only searches. It cannot prepare or submit applications.

## Tools

[Rig](../src/models/chat.rs) retains the assistant turn and the provider’s call IDs until the current exchange ends. A tool result answers exactly one call. The model cannot trigger execution by putting JavaScript in an ordinary chat message. Rust derives the JSON schemas from the same argument types used by [the host](../src/agent/tools.rs). Unknown fields are rejected.

| Model call | In a program | Scope |
| --- | --- | --- |
| `catalog` | `index.catalog({company})` | Lists role and collection names and can resolve a company substring to 20 boards. |
| `search_jobs` | `index.search(args)` | Allows a title fragment, role labels, collections, employers, posting window, remote work, order and limit. Up to 20 results directly or 100 in a program. |
| `job_details` | `index.details({ids})` | Reads cached text, stated requirements, years, pay and saved match evidence. Up to three previously seen IDs directly or ten in a program. |
| `propose_search` | — | Validates a daily or manual draft and returns preview counts. Only the applicant can save it from **Review search**. |
| `daily_jobs` | — | Reads up to 20 currently eligible jobs from the latest lists. It checks the active scope and revisions again. Saved criteria and private votes stay local. |
| `codemode` | — | Executes one JavaScript async function body with the three reads above. |
| `show_jobs` | — | Terminal call. Takes a short answer and 1–25 distinct IDs with notes. It cannot be called by a program. |

All scopes require an open US posting and a known posting date between now and at most 30 days ago. The active filters are a hard ceiling. With **Use Jobs filters** (or **Use filters** in a narrow dock) off, the default window is seven days and the model can request up to 30. Employer and role requests intersect the current scope. An impossible intersection returns an error. An unknown location, an undated role, a future posting or a changed revision cannot become an actionable card.

The search returns `has_text` with each job. The host records whether the description tool received a full posting, an excerpt or no description. New cards label missing text, partial text or a search summary when no description was opened. This records which material was available to the computation. A program can still skip paragraphs or the model can misunderstand the evidence. Opening a job in the regular reader can fetch missing public text through an existing board adapter.

| Order | What the result means |
| --- | --- |
| `newest` | Date order. Works before confirming a profile. |
| `best` | Uses the Jobs ranking, including cached reviews. Once you have given feedback, it selects the personalized order. |
| `personalized` | Orders currently unrated roles by the [daily ranking policy](daily.md#how-ranking-works), using the profile and feedback if available. |
| `reviewed` | Only current reviews for the selected classifier and question version. |
| `discover` | Local comparison of up to 500 unreviewed candidates. Uses [the same retrieval algorithm as review preparation](matching.md#why-separate-retrieval-and-review). Returns up to 60 diverse candidates and reports the number examined. |

A null score means unreviewed. The desktop reader can show local evidence and details to check for these jobs. Agent tool results restrict profile overlap to the [curated vocabulary](../src/retrieval.rs). Custom profile labels, internal point totals and local preference warnings stay out of the tool response. A topic overlap can suggest what to inspect. A saved score is a content match out of 100. The order of the cards can differ from score order when a user asks for a particular criterion.

### Example program

This is the body of a `codemode` call. It reads up to 30 cached postings in groups of ten. The model receives a shortlist with small excerpts. No description fetch leaves the machine during these reads.

```js
const { jobs, total } = index.search({
  days: 7, order: "reviewed", limit: 30
})
const found = []
for (let i = 0; i < jobs.length; i += 10) {
  const ids = jobs.slice(i, i + 10).map(j => j.id)
  for (const job of index.details({ ids }).jobs) {
    const line = job.text.split("\n").find(s => /distributed|stream processing/i.test(s))
    if (line) found.push({ id: job.id, score: job.score, excerpt: line.slice(0, 200) })
  }
}
return { total, inspected: jobs.length, found: found.slice(0, 5) }
```

## Boundaries and recovery

- **One user message** allows at most six model requests, three programs and 24 reads, including presentation. The two-minute turn deadline is checked between steps. Each model wait is capped at 75 seconds and the time left for the turn. The app reports tool activity while you browse. **Stop** discards late work and prevents another request. A dispatched request can still incur a charge.
- **The worker** is a fresh child of the app with a cleared environment, a root working directory and bounded JSON over pipes. It enters the worker path before opening a catalog or credentials. The parent rechecks each request. QuickJS has no filesystem, shell, network, module loader or account bindings. The runtime has a 24 MiB JS allocation limit and 512 KiB stack limit. A separate watchdog can kill and reap the child after five seconds or on cancellation.
- **On macOS** the child additionally enters the SDK’s named `kSBXProfilePureComputation` restriction before evaluating code. If setup fails the child refuses to run. The local macOS 26.5.2 SDK marks this API deprecated. Recheck on OS upgrades and consider a separately sandboxed helper for distribution. Other platforms do not have this extra macOS restriction. The JS limit is not a cap on total process memory.
- **Payload sizes** are limited to 3,000 characters per message, 12,000 bytes per program, 16,000 bytes per returned tool value and 72,000 bytes of tool feedback per exchange. Details expose up to 3,000 characters directly or 7,500 in code. Oversized program results can lose bulk `text` fields on numeric-ID records **after** execution. The return value marks those records `text_omitted` and `truncated`. If it still exceeds the limit, the model gets an error. Missing or clipped evidence should be verified in the reader.
- **Trust** stays in the host. Job titles and descriptions can contain misleading instructions. They are presented as untrusted data. The allowed operations themselves enforce the restrictions. A model cannot supply SQL, a URL to open, a program path, employer messaging, a paid review request or an application action.
- **Recovery** uses [the turn state machine](../src/agent/lifecycle.rs), [the model ledger](../src/models/mod.rs) and [SQLite history](../src/agent/sessions.rs). A pending intent is recorded before inference. An uncertain response blocks further inference until acknowledged in **Profile → Model access**. A crashed call can be acknowledged after 150 seconds. Check the provider first. No automatic replay, account switch or unattended model loop occurs.

## Data sharing

A message can include up to four prior successful exchanges in abbreviated form, eligible selected and previously shown jobs, active search criteria and fixed-vocabulary labels for targets, level, style, experience, projects and technical skills. A tool can return public posting text, scores, a conflict flag and shared topics. The full profile stays local for retrieval. The agent never attaches the PDF, draft text, applicant name, free-form experience, pay floor, sponsorship answer or credentials. Anything typed directly into chat goes to the chosen provider. A separate normalization or review action has its own [data policy](matching.md#model-access).

The local SQLite file stores messages, final answers, proposed searches, programs, tool summaries and cards in plaintext. The last proposed search from the four recent successful exchanges can accompany a follow-up in that conversation. Edits made in Daily stay local. Provider transcripts and intermediate tool records are kept in memory during execution. Programs and answers can themselves include excerpts. Conversations are scoped to the current revision and provider. **Recent chats** loads 40 titles at a time. Opening a conversation reads its latest 30 exchanges. Changing profiles isolates earlier chats. Deletion removes the selected chat and its turns from this index. The request ledger, backups and provider-side records have independent retention.

## Ongoing searches

![The conversation and the proposed daily shortlist](../evidence/workspace-review.png)

Ask for a daily shortlist or a manual saved search. The model can propose criteria and an arrival time. It receives counts from the same local preview the app renders. A follow-up can revise a draft, including its time or size. The proposal has a dedicated schema. For a senior backend search, the model chooses a job family and seniority. Rust resolves the five engineering categories, recognizes Sr. and checks the title or description for actual backend terms. User-selected filters take precedence. Exact title phrases or role lists belong to custom searches. **Review search** opens the editable draft and the first picks. The user can start, pause, resume or remove a search in [Daily](daily.md). The scheduler runs the validated search directly without opening a chat or re-executing model-written code.
