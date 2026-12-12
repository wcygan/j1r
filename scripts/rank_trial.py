#!/usr/bin/env python3
"""Compare cold local ranking to previously recorded trial reviews.

Read-only SQLite input. Never sends recorded answers to either scoring build.
Use only local, trusted ranking examples. Outputs aggregate diagnostics only.
"""

import argparse
import hashlib
import json
import math
import sqlite3
import statistics as st
import subprocess
from collections import defaultdict
from contextlib import closing
from pathlib import Path

from rank_bench import ROOT, judge, positions, require, rho


def target(record, adjusted):
    """Normalize the three continuous model judgments without deterministic rules."""
    require(not record["limited"], "All reviews must have full text")
    total = 0
    for key, weight in (("family", 35), ("must", 30), ("domain", 15)):
        answer = record["answers"][key]
        x, conf = answer["score"], answer["confidence"]
        require(
            answer["type"] == "score" and 0 <= x <= 4 and 0 <= conf <= 1,
            "Invalid recorded rating",
        )
        total += weight * (2 + (x - 2) * conf if adjusted else x)
    return total * 100 / (4 * 80)


def trial(path, at):
    """Take a single read transaction. Do not copy the database or write an export."""
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        db.execute("PRAGMA query_only=ON")
        db.execute("BEGIN")
        row = db.execute(
            "SELECT id, document FROM profile_revisions ORDER BY id DESC LIMIT 1"
        ).fetchone()
        require(row is not None, "No current profile")
        pid, body = row
        person = json.loads(body)
        require(person.get("trial") is True, "Trial profile required")
        person["facts"]["name"] = ""
        require(not person["goals"]["places"], "This benchmark assumes no preferred city")
        rows = db.execute(
            """SELECT j.id, j.title, j.arrangement, j.location,
                      substr(coalesce(d.extra, json_extract(d.body,'$.description'), ''),1,9000),
                      coalesce(json_extract(d.body,'$.salary'),'[]'), a.answers
               FROM assessments a JOIN jobs j ON j.id=a.job AND j.revision=a.revision
               JOIN details d ON d.job=j.id
               WHERE a.profile=? AND a.model='typesafe/jev-1.14'
                 AND a.questions='engineering-fit-2' AND j.us=1 AND j.closed IS NULL
                 AND j.posted BETWEEN ? AND ? LIMIT 26""",
            (pid, at - 7 * 86400000, at),
        ).fetchall()
    require(6 <= len(rows) <= 25, "Expected 6 to 25 current trial reviews")
    rows.sort(key=lambda row: hashlib.sha256(f"trial:{row[0]}".encode()).digest())
    jobs, adjusted, raw = [], [], []
    for _, title, style, location, text, pay, answers in rows:
        require(text.strip(), "Missing posting text")
        jobs.append(dict(title=title, arrangement=style, location=location, salary=json.loads(pay),
                         description=text))
        record = json.loads(answers)
        adjusted.append(target(record, True))
        raw.append(target(record, False))
    return person, jobs, adjusted, raw


def backend(binary, jobs):
    # No applicant facts or labels needed for the backend evidence filter.
    payload = dict(jobs=jobs, profiles=[], full=True)
    result = subprocess.run(
        [binary, "--backend"], input=json.dumps(payload) + "\n", text=True,
        stdout=subprocess.PIPE, check=True,
    )
    ids = json.loads(result.stdout)
    require(ids == sorted(set(ids)) and set(ids) <= set(range(len(jobs))), "Invalid filter")
    return ids


def compare(person, jobs, before, after):
    # No answer argument. Each bridge gets a new in-memory app store per rotation.
    n = len(jobs)
    out = defaultdict(list)
    for i in range(n):
        rotated = jobs[i:] + jobs[:i]
        for prefix, binary in (("previous", before), ("current", after)):
            if not binary:
                continue
            methods = judge(binary, rotated, [person])[0]
            keys = ["best", "review", "daily"]
            if prefix == "current":
                keys += ["bm25f", "rrf"]
            for key in keys:
                order = [(j + i) % n for j in methods[key]]
                require(sorted(order) == list(range(n)), "Incomplete order")
                out[prefix + "-" + key].append(order)
    return out


def stats(orders, adjusted, raw):
    primary = [st.mean(adjusted[i] for i in order[:5]) for order in orders]
    secondary = [st.mean(raw[i] for i in order[:5]) for order in orders]
    # Smaller 1-based positions and larger hidden assessments are better.
    correlations = [-rho(positions(order), adjusted) for order in orders]
    return st.mean(primary), min(primary), max(primary), st.mean(secondary), st.mean(correlations)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", type=Path, required=True)
    parser.add_argument("--at", type=int, required=True, help="As-of Unix milliseconds")
    parser.add_argument("--before", type=Path, help="Optional earlier ranking example")
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/examples/ranking")
    args = parser.parse_args()
    person, jobs, adjusted, raw = trial(args.db, args.at)
    for binary in [args.before, args.binary]:
        if binary:
            print("Bridge SHA-256", hashlib.sha256(binary.read_bytes()).hexdigest())
    for name, subset in [("all", list(range(len(jobs)))), ("backend", backend(args.binary, jobs))]:
        print(name, len(subset))
        if len(subset) <= 5:
            print("Too few postings to compare top-five membership.")
            continue
        y, z = [adjusted[i] for i in subset], [raw[i] for i in subset]
        if math.isclose(min(y), max(y)):
            print("Constant assessments, no rank correlation.")
            continue
        orders = compare(person, [jobs[i] for i in subset], args.before, args.binary)
        print("pool adjusted / raw, best possible adjusted / raw",
              *(f"{st.mean(v):.4f}" for v in [y, z, sorted(y)[-5:], sorted(z)[-5:]]))
        print("method                 mean@5    min@5    max@5    raw@5      rho")
        for key, runs in orders.items():
            print(f"{key:20}", " ".join(f"{x:8.4f}" for x in stats(runs, y, z)))


if __name__ == "__main__":
    main()
