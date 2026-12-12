# Matching in Job Index

The app keeps a single applicant per index. A confirmed profile is enough to find relevant U.S. jobs without a model account. A model can help organize the résumé or read a specific set of job descriptions. Each has a separate approval.

```mermaid
flowchart LR
    A[PDF or text] --> B[Local text preview]
    B --> C[Local section parser]
    B -->|Send and organize| D[Language model]
    D --> E[Validate source lines]
    E --> F[Editable draft]
    C --> F
    F --> G[Preferences and confirmation]
    G --> H[Profile revision]
    H --> I[Rank filtered U.S. titles]
    I --> N[Compare up to 500 cached descriptions locally]
    N --> J[Best matches]
    N -->|Review with AI| O[Inspect up to 60 jobs and choose]
    O -->|Approve selected batch| K[Decision model]
    K --> L[Validated scores and choices]
    L --> M[Apply policy locally]
    H --> M
    M --> J
```

## Model access

[Model sign-in](https://github.com/nu-sync/model-signin) owns browser sign-in, callback verification, credential storage and token refresh. [Rig](https://rig.rs/) handles language generation. The exact Rig version follows the sign-in adapter. For structured decisions, the app uses the OpenRouter System One transport. The classifier does not construct a prompt for a chat completion.

| Capability | Route | Data and result |
| --- | --- | --- |
| Language generation | ChatGPT `gpt-6-luna` or OpenRouter `openai/gpt-6-luna` | One numbered text input, capped at 50,000 characters. The JSON result can only select evidence for the draft. |
| [Conversational search](agent.md) | ChatGPT or OpenRouter via Rig | Up to six requests per message. The agent can read saved scores, compare descriptions and open a shortlist when the user chooses it. |
| Structured decisions | OpenRouter [Jev 1.14](https://openrouter.ai/typesafe/jev-1.14) or [Microsoft Decision 1](https://openrouter.ai/microsoft/microsoft-decision-1) | One matching profile and up to six job descriptions per request. Answer types include ordinal ratings, choices with probabilities and booleans. |

Files are read locally up to 5 MiB. The app keeps extracted text while a draft exists. A confirmed revision stores editable facts and goals. Confirmation clears the draft and source text from the active rows. The source PDF is never copied to the catalog. Text in the normalization preview may include name, email, phone or other private details. The optional contact cleanup edits the text preview on the Mac. Inspect it for names, eligibility statements and other personal details before sending. The source file stays unchanged.

The matching payload omits the name field, salary floor and sponsorship choice. It includes targets, preferred places, summary, skills, experience, projects and education. Obvious contact lines are removed and long fields are clipped. The preview uses the payload builder itself. Check the preview because free text, employers and education can still identify someone. The description is limited to 9,000 characters per posting. A missing description makes qualification coverage neutral. There is no OCR.

The SQLite catalog is local and unencrypted. The default application directory is owner-only. The sign-in library writes separate credential files under `~/Library/Application Support/j1r/accounts`. Disconnect removes that sign-in locally. Provider-side access can be managed in the provider account. Deleting the profile removes its revisions, chats, job assessments, saved searches, delivery history and ratings from the index. Reconfirming a profile keeps Daily searches and feedback but revokes their paid review allowances. Chats created before confirming a profile have no profile link. The metadata-only activity log remains. SQLite journals and backups can retain earlier data. Custom `--db` locations must be kept private by their owner.

## Engineering evidence

The editable profile separates facts from preferences. The language model selects source lines. Rust rejects invented names, unsupported skills, duplicates and invalid line numbers. A manually edited field is an applicant assertion. **Evidence from work** links concepts back to specific experience lines. A test revision can be used for matching until the applicant explicitly reviews and confirms a replacement.

[The matching payload](../src/matching.rs) uses `engineering-evidence-v1`. It includes targets, preferred places, arrays of lines for summary, skills, experience, projects and education, and a derived list of signals. For example, an experience bullet mentioning Kafka can produce `{"label":"Kafka","source":"experience","line":2}` if Kafka is in the skills list. A signal identifies a search term and its one-based line within a section. It makes no claim of proficiency. This representation is regenerated from the clipped, contact-filtered profile. The question version for this payload is `engineering-fit-2`.

## How ranking works

1. Search enforces explicit U.S. eligibility and open postings. The active date window requires a known posting date. A posting with several locations can qualify if one is in the U.S.
2. **Best matches** compares all matching titles with the target roles, skills, level and work arrangement on the indexed metadata. It then reads at most 9,000 characters of cached description for each of up to 500 unreviewed postings and ranks them on a worker. If text is missing the job can still qualify. A strong match without the right title can fall outside this pool. Narrowing the filters changes the pool.
3. **Review with AI** starts with the same [local ranking](../src/retrieval/rank.rs). A normalized title appears once per employer, with at most three jobs per employer and 60 choices total. The applicant can select individual jobs. The initial selection is up to six.
4. Approval freezes job IDs and revisions. Missing public descriptions can be read on demand. The classifier rates work, demonstrated requirements, domain and optionally location on a 0–4 scale. It classifies seniority, the main qualification gap, sponsorship or clearance language and optionally work arrangement. Ties abstain. Each request covers at most six jobs, with a maximum of ten requests for one approval. Validated answers and probabilities are cached.
5. Confidence pulls uncertain ratings toward 2. The weights are 35% kind of work, 30% requirements, 20% level and 15% domain. Weak work overlap and probable conflicts reduce the total. [Local rules](../src/qualifications.rs) extract an illustrative requirement and compare explicit software experience with a direct statement in the résumé summary. Each year short reduces the weighted score by 8%, capped at 24%. Ambiguous alternatives prompt a check. Missing years have no penalty and years alone cannot exclude a posting. The heuristic can miss requirements, especially with unusual formatting. A fit score describes content alignment. It does not estimate the chance of an interview.
6. **Best matches** shows reviewed jobs without clear conflicts first, unreviewed jobs in local order next and conflicts last. **Reviewed** isolates assessed jobs including conflicts. Both show up to 500 results within the active filters. A different model or profile revision starts a separate set. A posting change or newly available description invalidates the old review. Rescoring cached answers and changing filters use no model calls.

### Why separate retrieval and review

The [local pass](../src/retrieval.rs) runs whenever the applicant changes filters. It compares the actual work with stated goals and experience, even before spending money on a classifier. The reader shows a short passage when the text supports the overlap. A local caution is a prompt to check a detail. Only the classifier's reviewed results have a score out of 100. The profile, posting and filter pool matter, so even the same two jobs can change places when a third job enters the list.

#### Local points for one eligible pool

| Component | Contribution | How to read it |
| --- | ---: | --- |
| Work sought | 0–30 | An exact specialty or target phrase gets full weight. Partial title agreement is discounted. A generic software role can recover up to 70% of this budget from strong evidence for a requested specialty. |
| Evidence | 26 × S / (S + 5) | S sums the ten strongest distinct terms. An extra technology helps less as support grows. |
| Distinctive terms | 0–30 | Credit for résumé and target terms that distinguish this posting from the others in the eligible pool. |
| Specialty in the title | 0–5 | 2.5 points per literal skill, up to two. |
| Level | 0–6 | 100% for the requested level, 45% for an adjacent level, 65% for missing or unspecified level. A combined senior/staff title can count for senior. |
| Description and place | +3 and +5 | Cached description present and preferred location phrase matched, respectively. On multi-location postings only a recognized U.S. site can earn the boost. |
| Possible conflict | −36 once | Incompatible known arrangement, a listed annual USD ceiling below the applicant's floor, or explicit sponsorship restrictions for someone who needs it. Unknowns and mixed pay units are neutral. |
| Explicit experience gap | −4 per year, up to −12 | Only a direct summary claim and an unambiguous software minimum. Preferred, conflicting or alternative minima carry no penalty. |

**Evidence.** A term demonstrated at work counts 1, a project 0.8, a summary 0.75 and a skill list 0.6. A goal alone contributes zero to S. A broad topic multiplies support by 0.55. Keep the strongest occurrence per term across the title and posting. The [section rules](../src/retrieval/rank/sections.rs) use 1 for titles and requirements, 0.95 for responsibilities and work phrases, 0.75 for ordinary text, 0.25 for preferences, 0.20 for company introductions or collaboration mentions, and zero for recognized benefits and boilerplate. Matching uses word boundaries and aliases. Negation and section detection are heuristic. An unusual heading or a one-paragraph description can defeat them.

**Distinctiveness.** Use up to 512 ordered groups of skill and role tokens, adjacent pairs and known technologies in work history. Spare slots can hold [technical terms](../src/retrieval/rank/tasks.txt) found in experience and projects. This small vocabulary groups related forms like “query” and “queries”. A group inferred solely this way has 0.6 times the weight of a declared term. These terms affect specificity and can select a short supporting passage. They never add a new claim to the saved profile or give literal skill points. For each group count at most four mentions in experience, projects or summary. Weight it by `1 + 0.5 × ln(1 + count)`. For each posting keep the strongest field match of at least 0.7 and multiply a title hit by 1.8. For N postings and df postings with a qualifying hit, multiply the contribution by `ln((N + 1) / (df + 1))^1.5`. The [normalizer](../src/retrieval/rank/distinct.rs) divides each sum by the larger of the highest sum or `3 × ln(N + 1)^1.5`. Common terms add little. With one eligible job this component is zero.

**Boundaries.** Within the local tier, later posting dates break ties, then higher job IDs. A read transaction keeps the metadata and text consistent. The per-connection cache holds up to 500 derived results for one profile revision, including sparse term hits, labels and short posting excerpts. It keys each result by job, revision and availability of supplemental text. A new pool recomputes document frequencies and rechecks filters and reviews. **Newest** keeps the original index path. [Daily and personalized Agent results](daily.md#how-ranking-works) layer on stated topics, recency, feedback and current classifier assessments. They can have different orders.

These are testable engineering choices. The [research review](ranking-research.md) distinguishes them from published coefficients. The [evaluation](../evidence/2026-12-12-ranking.md) compares earlier app behavior, field-weighted BM25, reciprocal rank fusion, ablations, development-only fitted weights and a local embedding model. BM25F and fusion remain as offline controls.

## Adding a model feature

- Add the bounded, typed task in its feature module. For decisions, define a versioned question set using [Batch](../src/models/decisions.rs). Bump the question ID when the wording or evidence changes. Validate answers against what was asked before use. Keep weights and decisions in a pure function.
- Call [dispatch](../src/models/mod.rs) with an explicit request budget, the transport call and a transaction callback. Provider clients stay in [live.rs](../src/models/live.rs). The shared worker runs independently of painting, interactive search and board scheduling.
- Persist the intent before network I/O. Commit validated results and the call outcome together. Never retry automatically or switch providers. Interactive approvals last for one action. Only [Daily](daily.md#optional-classifier-budget) accepts a revocable scheduled allowance, with an atomic reservation for each local day. Cancellation stops subsequent calls. A lost reply requires acknowledgement in **Model access**. A crashed process leaves a pending record that can be acknowledged after 150 seconds. Check the provider first because the request may have been billed.
- Exercise success, malformed answers, interruption, cancellation, duplicate actions, stale versions, input minimization and model isolation with a fake transport. Check the fixture benchmark before changing the policy. See [the tests](../tests/matching.rs) and [ranking results](../evidence/2026-12-12-ranking.md).
