"""Can duties retrieve the corresponding requirements with the title held fixed?

Only reads public posting fields from a local SQLite snapshot. No network,
profile queries, model calls, or saved text. See the specialization plan.
"""

import argparse
import hashlib
import math
import random
import re
import sqlite3
import statistics as st
from collections import Counter, defaultdict
from contextlib import closing
from pathlib import Path

from rank_bench import ROOT, judge, profile, require

GROUPS = {
    "Software Engineer": "Software Engineer",
    "Backend Software Engineer": "Backend Software Engineer",
    "Infrastructure Software Engineer": "Backend Software Engineer",
    "Site Reliability Engineer": "Backend Software Engineer",
    "Platform Engineer": "Backend Software Engineer",
    "Security Engineer": "Security Engineer",
    "Machine Learning Engineer": "Machine Learning Engineer",
    "AI Engineer": "Machine Learning Engineer",
    "Data Engineer": "Data Engineer",
}
# Only start a view on an explicit heading. Exclude preferred sections.
WORK = re.compile(
    r"(?:your |key |primary |core |job )?responsibilities|(?:the |your |about the )?(?:role|opportunity)"
    r"|what you(?: will| ll) (?:do|work on|be doing|build)|(?:your )?impact|in this role(?: you will)?"
    r"|how you(?: ll| will) (?:make an impact|contribute)|what you do|what you ll be responsible for"
)
QUAL = re.compile(
    r"(?:(?:minimum|basic|required|key|job|technical|essential|core) )?(?:requirements|qualifications|skills)"
    r"|what (?:we re|we are) looking for|what (?:you bring|you ll bring|we need|you ll need|you need)"
    r"|who you are|about you|you have|must have|your background|experience and skills"
)
STOP = re.compile(
    r"compensation|benefits|about us|the team|about (?:the|our|your) (?:team|company)|why |perks|we offer"
    r"|who we are|preferred |nice to have|bonus |additional information|salary|pay |our (?:values|mission|culture)"
    r"|equal (?:employment|opportunity)|our benefits|what we offer|what s in it for you|more about"
)
OMIT = re.compile(
    r"@|https?://|www\.|\b(?:inc\.|linkedin|glassdoor|benefits|salary|sponsorship|veteran|protected status"
    r"|commute|hybrid|compensation|retirement|headquarters|equal opportunity|disability|discriminate"
    r"|united states|relocat\w*|accommodation|recruiter|pay range|insurance|full time|apply now)\b"
    r"|\$\d|[A-Z0-9._%+-]+@[A-Z0-9.-]+|(?:\d{3}[- .]){2}\d{4}|\d{3,5}\s+\w+\s+(?:st|road|ave)\b",
    re.I,
)


def digest(s):
    return hashlib.sha256(s.encode()).digest()


def key(text):
    return " ".join(re.findall(r"[a-z0-9+#]+", text.lower()))


def views(text, company):
    # Remove duplicates across the two views as well as within a view.
    lines = [[], []]
    seen = set()
    section = None
    company = key(company)
    for raw in text.splitlines():
        line = raw.strip(" *#•:–-\t")
        label = key(line)
        if not label:
            continue
        if len(label) < 78:
            if WORK.fullmatch(label):
                section = 0
                continue
            if QUAL.fullmatch(label):
                section = 1
                continue
            if STOP.match(label):
                section = None
                continue
        if section is None or OMIT.search(line) or (company and company in label):
            continue
        for sentence in re.split(r"(?<=[.!?])\s+|•", line):
            words = key(sentence)
            if words not in seen and 4 <= len(words.split()) <= 80:
                seen.add(words)
                lines[section].append(sentence.strip())
    a, b = ("\n".join(view) for view in lines)
    if min(len(a.split()), len(b.split())) < 30:
        return None
    if similar(a, b):
        return None
    return a, b


def similar(a, b):
    def shingles(s):
        parts = key(s).split()
        return set(zip(parts, parts[1:], parts[2:]))

    x, y = shingles(a), shingles(b)
    return len(x & y) > 0.5 * min(len(x), len(y))


def sample(db, at, split):
    sql = f"""SELECT j.role, s.company, j.id,
             substr(coalesce(d.extra,json_extract(d.body,'$.description'),''),1,9000)
             FROM jobs j JOIN sources s ON s.id=j.source JOIN details d ON d.job=j.id
             WHERE j.us=1 AND j.closed IS NULL AND j.posted BETWEEN ? AND ?
             AND j.role IN ({",".join(["?"] * len(GROUPS))})
             AND length(coalesce(d.extra,json_extract(d.body,'$.description'),'')) > 1000
             ORDER BY j.posted DESC, j.id DESC"""
    groups = defaultdict(dict)
    counts = Counter()
    for role, firm, doc, text in db.execute(sql, (at - 30 * 86400000, at, *GROUPS)):
        owner = digest("company:" + key(firm))
        if (owner[0] % 2 == 0) != (split == "dev"):
            continue
        counts["considered"] += 1
        group = groups[GROUPS[role]]
        if owner in group:
            continue
        parts = views(text, firm)
        if not parts:
            continue
        if any(similar(parts[0], a) or similar(parts[1], b) for _, a, b in group.values()):
            continue
        group[owner] = (str(doc), *parts)
    pools = {k: v for k, v in groups.items() if len(v) >= 5}
    counts["retained"] = sum(map(len, pools.values()))
    print(split, dict(counts), "employers", len(set().union(*pools.values())))
    return pools


def okapi(people, jobs):
    # A full-text lexical control, independent of the app's skills list.
    def counts(text):
        return Counter(key(text).split())

    docs = [counts(j["description"]) for j in jobs]
    n = len(docs)
    avg = st.mean(sum(d.values()) for d in docs)
    df = Counter(t for d in docs for t in d)
    out = []
    for p in people:
        query = counts(p["facts"]["experience"])
        scores = []
        for d in docs:
            k = 1.2 * (0.25 + 0.75 * sum(d.values()) / avg)
            scores.append(
                sum(
                    query[t] * math.log((n + 1) / (df[t] + 0.5)) * 2.2 * d[t] / (d[t] + k)
                    for t in d
                    if t in query
                )
            )
        out.append(sorted(range(n), key=lambda i: -scores[i]))
    return out


def rank(family, group, args):
    docs = sorted(group, key=lambda owner: digest("job:" + group[owner][0]))
    queries = sorted(group, key=lambda owner: digest("duties:" + group[owner][0]))
    jobs = [dict(title=family, description=group[i][2], arrangement="unknown") for i in docs]
    people = [profile(family, experience=group[i][1]) for i in queries]
    result = judge(args.binary, jobs, people)
    orders = {k: [r[k] for r in result] for k in ("best", "local", "bm25f", "rrf")}
    orders["swapped"] = orders["best"][1:] + orders["best"][:1]
    if args.before:
        baseline = judge(args.before, jobs, people)
        for k in ("best", "review", "daily"):
            orders[k + "-old"] = [r[k] for r in baseline]
    if args.reference:
        orders["reference"] = [r["best"] for r in judge(args.reference, jobs, people)]
    orders["okapi"] = okapi(people, jobs)
    rows = []
    for i, owner in enumerate(queries):
        gold = docs.index(owner)
        row = {}
        for method, lists in orders.items():
            ranked = lists[i]
            pos = ranked.index(gold) + 1 if gold in ranked else None
            hit = int(pos is not None and pos <= 5)
            row[method] = (
                int(pos == 1),
                hit,
                1 / math.log2(1 + pos) if hit else 0.0,
                1 / pos if pos and pos <= 5 else 0.0,
            )
        rows.append((owner, row))
    return rows


def report(label, rows):
    require(rows, "No pools of at least five. Check snapshot and as-of date.")
    print(label, len(rows), "queries. Top1 Top5 NDCG@5 MRR@5")
    for method in rows[0][1]:
        first, hits, ndcg, mrr = zip(*(r[method] for _, r in rows))
        print(f"{method:12} {sum(first):4} {sum(hits):4} {st.mean(ndcg):.4f} {st.mean(mrr):.4f}")


def compare(rows, other):
    # Keep multiple queries from an employer in the same bootstrap draw.
    companies = defaultdict(list)
    for firm, result in rows:
        companies[firm].append(result["best"][2] - result[other][2])
    clusters = [(sum(v), len(v)) for v in companies.values()]
    rng = random.Random(20261212)
    delta = []
    for _ in range(5000):
        x, n = zip(*rng.choices(clusters, k=len(clusters)))
        delta.append(sum(x) / sum(n))
    delta.sort()
    avg = sum(a for a, _ in clusters) / len(rows)
    print(f"Best vs {other}: {avg:+.4f} [{delta[124]:+.4f}, {delta[4874]:+.4f}]")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--snapshot", required=True, type=Path)
    cli.add_argument("--at", required=True, type=int, help="As-of Unix milliseconds")
    cli.add_argument("--split", choices=("dev", "test"), default="dev")
    cli.add_argument("--binary", type=Path, default=ROOT / "target/release/examples/ranking")
    cli.add_argument("--reference", type=Path)
    cli.add_argument("--before", type=Path)
    args = cli.parse_args()
    uri = args.snapshot.resolve().as_uri() + "?mode=ro&immutable=1"
    require(not Path(str(args.snapshot) + "-wal").exists(), "Use a checkpointed, offline copy")
    with closing(sqlite3.connect(uri, uri=True)) as db:
        pools = sample(db, args.at, args.split)
    all_rows = []
    for family, pool in sorted(pools.items()):
        rows = rank(family, pool, args)
        report(family, rows)
        all_rows.extend(rows)
    report("All", all_rows)
    for method in ("swapped", "rrf", "okapi", "reference"):
        if method in all_rows[0][1]:
            compare(all_rows, method)


if __name__ == "__main__":
    main()
