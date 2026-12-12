# Privacy in Job Index

## What stays on your Mac

The app creates an unencrypted SQLite database at `~/Library/Application Support/j1r/index.sqlite3` by default. It can contain imported text, confirmed profile revisions, searches, feedback, chat transcripts, reviews, job descriptions and request metadata. Keep the database, its sidecar files and backups private. Profile edits create new revisions. Older data can remain in storage and backups.

Model credentials are stored separately under `~/Library/Application Support/j1r/accounts`. A different `--db` path still uses the same account directory. Disconnect accounts in **Profile → Model access**. Protect any custom database directory with your own user permissions.

## What goes over the network

- Automatic indexing contacts job boards to read public listings. **Pause** stops new automatic reads. The **Sources** page also supports manual reads. Opening an original listing uses your browser.
- Local profile review, search and ranking do not need a model account. **Send and organize** sends the displayed résumé text to the selected provider. Inspect it before sending. Removing contact details can leave identifying career information.
- **Review with AI** sends selected job details and profile evidence through OpenRouter. The app can fetch missing job text. A scheduled classifier allowance can authorize future requests until revoked.
- **Agent** sends messages, conversation context and tool results to the chosen provider. Avoid putting secrets into chat. Review [agent access](docs/agent.md) and [daily budgets](docs/daily.md) for details.

## Sharing diagnostics

Use synthetic profiles and temporary databases for reports. Keep credentials, private snapshots, ratings exports and screenshots of personal searches out of commits and issue reports. Check the staged files and Git author address before pushing.
