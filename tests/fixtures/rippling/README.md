# A trimmed Rippling response

`mytra-sample.json` holds five postings from Mytra's board, captured 2026-10-20T03:28Z: the pages of a five-posting walk. `page` (page 0) is `GET https://ats.rippling.com/api/v2/board/mytra/jobs?groupJobsByLocation=true` cut to those five, and `details` is each one's `GET …/jobs/{id}` (pages 1–5), without `activeJobApplication` (the application form) and with `board` cut to its name and URL. The five cover onsite, remote in two countries, onsite or remote, an internship with no pay, and a posting past 120 days. Tests read it; never edit it by hand.

It is not named after a board, so it is not a frozen source: the scale replay and its baselines stay on the first 30 Ashby, Greenhouse and Lever boards (`src/adapters/fixtures.ts`).
