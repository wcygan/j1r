#!/usr/bin/env python3
"""External transfer check for ranking, see evidence/2026-12-12-transfer-plan.md.

Uses an installed DuckDB CLI to read three pinned, local Malt Parquet files.
No network, persistent database, model calls or real applicant data.
"""

import argparse
import hashlib
import json
import random
import re
import statistics as st
import subprocess
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from rank_bench import (
    ROOT,
    START,
    add_fulltext,
    dcg,
    j1profile,
    judge,
    learn,
    measures,
    pair_data,
    paired,
    profile,
    require,
)

CHECKSUMS = {
    "query-queries": "d7647c7fd9d75dac12a759a4f859ef020b5a3531ad9f072149cbf1c628afd89c",
    "query-qrels": "02a4f72cddc30f2bb2c7d9f3e1f07b241896c187cce2fbd5b908fc55805c8fb6",
    "brief-qrels": "c0670a1ad45d1a040c51d7e8948f21083feb7f7ec05e57b7f4a918f00217b948",
    "brief-queries": "07e7c9683f92077586ec9bd2ea6c026663c57a21c5829b4b95a012436312c7c6",
    "freelancer-corpus": "3fe8532959cf9ba67f71e5ac98293acda1fa6a434e4b2b23de14d43786864836",
}
TECH = re.compile(
    r"\b(software|sre|site reliability|devops|cloud|infrastructure|back[ -]?end|"
    r"front[ -]?end|full[ -]?stack|data|ml|machine learning|security|mobile)\b",
    re.I,
)
APP = ("best", "daily", "review")
CONTROLS = ("rrf", "bm25f", "local", "equal", "evidence", "occupation")


def digest(s):
    return hashlib.sha256(s.encode()).digest()


def malt(folder, subset, raw=False, short=False):
    task = "query" if short else "brief"
    for stem in (task + "-queries", task + "-qrels", "freelancer-corpus"):
        expected = CHECKSUMS[stem]
        data = (folder / (stem + ".parquet")).read_bytes()
        require(hashlib.sha256(data).hexdigest() == expected, "Check Malt revision")

    def read(sql):
        out = subprocess.check_output(["duckdb", "-batch", "-json", "-c", sql], cwd=folder)
        return json.loads(out)

    tasks = read(f"SELECT * FROM '{task}-queries.parquet'")
    tasks.sort(key=lambda j: digest(task + ":" + j["id"]))
    jobs = []
    for j in tasks:
        title, body = (j["text"].strip(), "") if short else j["text"].strip().split("\n", 1)
        jobs.append(dict(title=title, description=body.strip(), arrangement="unknown"))

    records = read("SELECT * FROM 'freelancer-corpus.parquet'")
    query = f"""SELECT "corpus-id" AS id, list(score ORDER BY "query-id") AS scores,
                      count(distinct "query-id") AS n FROM '{task}-qrels.parquet' GROUP BY 1"""
    scores = read(query)
    require(
        len(tasks) == 200
        and len(scores) == len(records) == 4019
        and all(r["n"] == len(r["scores"]) == 200 for r in scores),
        "Not a dense matrix",
    )
    indices = sorted(j["id"] for j in tasks)
    require(
        indices
        == [
            r["id"]
            for r in read(
                f"""SELECT DISTINCT "query-id" AS id FROM '{task}-qrels.parquet' ORDER BY 1"""
            )
        ],
        "Vacancy IDs disagree",
    )
    cols = [indices.index(j["id"]) for j in tasks]
    labels = {r["id"]: [r["scores"][c] for c in cols] for r in scores}
    require(
        len(labels) == 4019 and sum(max(y) <= 0 for y in labels.values()) == (15 if short else 97),
        "Invalid labels",
    )
    records.sort(key=lambda r: digest("freelancer:" + r["id"]))
    people, gold, texts = [], [], []
    for row in records:
        dev = digest("freelancer:" + row["id"])[0] % 5 == 0
        if subset != "paper" and (subset == "dev") != dev:
            continue
        head, tail = row["text"].split("Bio:", 1)
        bio, tail = tail.split("Skills:", 1)
        skills, work = tail.split("Experiences:", 1)
        people.append(
            profile(
                head.strip(), summary=bio.strip(), skills=skills.strip(), experience=work.strip()
            )
        )
        gold.append(labels[row["id"]])
        if raw:
            texts.append(row["text"])
    if raw:
        return [j["text"] for j in tasks], texts, gold
    return jobs, people, gold


def predict(args, jobs, people):
    """Send only the fields of a real profile and posting to the Rust bridge."""

    def batch(group):
        now = judge(args.binary, jobs, group)
        for row in now:
            for k in list(row):
                if k not in APP + CONTROLS:
                    del row[k]
        for key, binary in [("old", args.before), ("frozen", args.reference)]:
            if binary:
                for row, ref in zip(now, judge(binary, jobs, group)):
                    row.update({k + "-" + key: ref[k] for k in APP})
        return now

    groups = [people[i : i + 48] for i in range(0, len(people), 48)]
    with ThreadPoolExecutor(max_workers=args.workers) as pool:
        rows = [r for runs in pool.map(batch, groups) for r in runs]
    add_fulltext(rows, people, jobs)
    return rows


def summarize(people, labels, ranks):
    # All positions here are indices into the same 200 jobs, not IDs.
    def shift(ids):
        return dict(zip(ids, ids[1:] + ids[:1]))

    all_ids = list(range(len(labels)))
    valid = [i for i in all_ids if max(labels[i]) > 0]
    empty = [i for i in all_ids if max(labels[i]) <= 0]
    heads = [p["goals"]["roles"].casefold() for p in people]
    same = defaultdict(list)
    for i in valid:
        same[heads[i]].append(i)
    peers = {i: j for group in same.values() if len(group) > 1 for i, j in shift(group).items()}
    tech = [i for i in valid if TECH.search(heads[i])]
    swaps = shift(valid)
    kept = [[max(0, g) for g in row] for row in labels]
    best = [sorted(row, reverse=True) for row in kept]
    ideal = {k: [dcg(row[:k]) for row in best] for k in (5, 10)}
    print(
        f"Positive {len(valid)}, technical {len(tech)}, same title {len(peers)}, no positive {len(empty)}"
    )
    print(
        "method          n5     n10     P5   strong severe  tech5  swap5   peers5 swapped   neg5(empty)"
    )
    report, per = {}, {}
    for key in ranks[0]:
        orders = [r[key] for r in ranks]

        def ndcg(i, j, k=5, orders=orders):
            return dcg([kept[i][doc] for doc in orders[j][:k]]) / ideal[k][i]

        def fraction(ids, test, orders=orders):
            return st.mean(int(test(labels[i][x])) for i in ids for x in orders[i][:5])

        values = [ndcg(i, i) for i in valid]
        per[key] = values
        stats = dict(
            n5=st.mean(values),
            n10=st.mean(ndcg(i, i, 10) for i in valid),
            p5=fraction(valid, lambda g: g >= 1),
            strong=fraction(valid, lambda g: g >= 2),
            severe=fraction(valid, lambda g: g == -2),
            technical=st.mean(ndcg(i, i) for i in tech),
            swapped=st.mean(ndcg(i, swaps[i]) for i in valid),
            peers=st.mean(ndcg(i, i) for i in peers),
            peer_swap=st.mean(ndcg(i, peers[i]) for i in peers),
            empty_negative=fraction(empty, lambda g: g < 0),
        )
        report[key] = stats
        print(f"{key:14}", " ".join(f"{v:.4f}" for v in stats.values()))
    if "best" in per and "fulltext" in per:
        print("best vs fulltext", paired(per["best"], per["fulltext"]))
    if "local" in per and "hybrid" in per:
        print("hybrid vs local", paired(per["hybrid"], per["local"]))
    for key in APP:
        for suffix in ("old", "frozen"):
            ref = key + "-" + suffix
            if ref in per:
                print(key, "vs", ref, paired(per[key], per[ref]))
    return dict(
        positive=len(valid), tech=len(tech), peers=len(peers), empty=len(empty), results=report
    )


def archive(args):
    seen, runs = set(), []
    for suffix in ("-personas", "-graded", "", "-jobs-platform"):
        file = args.archive / f"benchmarks/profile-job{suffix}.json"
        data = json.loads(file.read_text())
        keys = {
            key: (j["title"].strip().casefold(), j["company"].strip().casefold())
            for key, j in data["jobs"].items()
        }
        novel = {key for key, terms in keys.items() if terms not in seen}
        seen.update(keys.values())
        if suffix == "-personas":
            continue
        for name, p in data["profiles"].items():
            cases = [c for c in data["cases"] if c["profile"] == name and c["job"] in novel]
            jobs = [
                {
                    k: data["jobs"][c["job"]].get(k)
                    for k in ("description", "title", "role", "arrangement")
                }
                for c in cases
            ]
            result = predict(args, jobs, [j1profile(p)])[0]
            grades = [c["grade"] for c in cases]
            blocks = [bool(c.get("dealbreakers")) for c in cases]
            runs.append({k: measures(order, grades, blocks) for k, order in result.items()})
            print(file.name, name, len(cases), f"{runs[-1]['best']['n5']:.4f}")
    print("method          NDCG@5  NDCG@10  top   conflicts@5  viable@5")
    report = {}
    for method in runs[0]:
        stats = {
            key: (st.mean if key.startswith("n") else sum)(r[method][key] for r in runs)
            for key in runs[0][method]
        }
        print(
            f"{method:14} {stats['n5']:.4f}  {stats['n10']:.4f}   {stats['first']}       "
            f"{stats['conflict5']}         {stats['hit5']}/{stats['viable']}"
        )
        report[method] = stats
    for key in APP:
        for suffix in ("old", "frozen"):
            ref = key + "-" + suffix
            if ref in report:
                print(
                    key,
                    "vs",
                    ref,
                    paired([r[key]["n5"] for r in runs], [r[ref]["n5"] for r in runs]),
                )
    return report


def calibrate(args, jobs, people, labels):
    """Stratify by exact headline, so peers never train one another."""
    require(args.split == "dev", "Training uses only development cases")
    rng = random.Random(20261212)
    records = []
    for start in range(0, len(people), 48):
        group = people[start : start + 48]
        request = json.dumps(dict(profiles=group, jobs=jobs, full=False))
        data = json.loads(
            subprocess.check_output([args.binary, "--features"], text=True, input=request + "\n")
        )
        require(len(data) == len(group), "Lost a person during calibration")
        for p, x, y in zip(group, data, labels[start:]):
            if max(y) <= 0:
                continue
            gold = ([max(0, v) for v in y], [False] * len(y))
            bucket = digest(p["goals"]["roles"].casefold())[0] % 5
            records.append((bucket, x, gold, pair_data(x, gold, rng)))
    w = [learn([pairs for b, _, _, pairs in records if b != i]) for i in range(5)]
    trained = learn([pairs for _, _, _, pairs in records])
    print("Malt dev · work, evidence, title, level, distinctive")
    for i, row in enumerate(w + [trained]):
        print("Holdout " + str(i) if i < 5 else "All dev  ", *(f"{v:.2f}" for v in row))
    results = {}
    for key in ("prior", "grouped"):
        rows = []
        for bucket, x, gold, _ in records:
            weights = (START if key == "prior" else w[bucket]) + [1]
            scores = [sum(a * b for a, b in zip(doc, weights)) for doc in x]
            rows.append(measures(sorted(range(len(x)), key=lambda i: -scores[i]), *gold))
        values = [r["n5"] for r in rows]
        if key == "prior":
            prior = values
        results[key] = st.mean(values)
        print(
            key,
            f"NDCG@5 {st.mean(values):.4f} @10 {st.mean(r['n10'] for r in rows):.4f}",
            paired(values, prior) if key == "grouped" else "",
        )
    return dict(weights=trained, results=results)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--binary", type=Path, default=ROOT / "target/release/examples/ranking")
    cli.add_argument("--before", type=Path, help="Earlier app bridge")
    cli.add_argument("--reference", type=Path, help="Optional other bridge")
    cli.add_argument(
        "--short",
        action="store_true",
        help="Evaluate the 200 Malt short queries as unexpanded job titles",
    )
    cli.add_argument("--calibrate", action="store_true", help="Malt development calibration only")
    cli.add_argument("--archive", type=Path, help="J1 fixtures for archival test")
    cli.add_argument("--malt", type=Path, help="Directory of three parquet files")
    cli.add_argument("--split", choices=("dev", "test"), default="dev")
    cli.add_argument("--workers", type=int, choices=range(1, 5), default=2)
    cli.add_argument("--out", type=Path, help="Write aggregate scores only")
    args = cli.parse_args()
    require(not args.short or args.malt, "Select --malt for short queries")
    if args.calibrate:
        require(
            args.malt and args.split == "dev" and not args.archive, "Use --malt --split dev only"
        )
    out = {}
    if args.archive:
        out["archive"] = archive(args)
    if args.malt:
        jobs, people, labels = malt(args.malt, args.split, short=args.short)
        print(
            "Malt",
            args.split,
            len(people),
            "profiles ×",
            len(jobs),
            "short titles" if args.short else "briefs",
            flush=True,
        )
        if args.calibrate:
            out["calibration"] = calibrate(args, jobs, people, labels)
        else:
            ranks = predict(args, jobs, people)
            out[args.split] = summarize(people, labels, ranks)
    require(out, "Select --malt or --archive")
    if args.out:
        args.out.write_text(json.dumps(out, indent=2) + "\n")


if __name__ == "__main__":
    main()
