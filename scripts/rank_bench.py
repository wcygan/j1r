#!/usr/bin/env python3
"""Paired job ranking evaluation. Python 3 standard library, no network.

Build with cargo build --release --locked --example ranking. The Rust process
receives only job fields and profiles. Labels remain in this script's process.
"""

import argparse
import ast
import csv
import hashlib
import json
import math
import random
import re
import statistics as st
import subprocess
from collections import Counter, defaultdict
from itertools import permutations
from pathlib import Path
from xml.etree import ElementTree as xml
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
MATRIX = ROOT / "tests/fixtures/vacancies.json"
DIGEST = "ebd4744cdbd5684c8056796c2ec40b488e41a5e7d87efccbc59c62a7750c3b4d"


def require(cond, message):
    if not cond:
        raise ValueError(message)


def profile(roles, level=0, style="Any", summary="", experience="", skills=""):
    return dict(
        trial=True,
        facts=dict(
            name="",
            education="",
            projects="",
            summary=summary,
            skills=skills,
            experience=experience,
        ),
        goals=dict(
            roles=roles, level=level, style=style, places="", min_salary="", sponsorship=None
        ),
    )


def judge(binary, jobs, people, full=True):
    payload = json.dumps(dict(profiles=people, jobs=jobs, full=full))
    rows = json.loads(
        subprocess.run(
            [binary], text=True, input=payload + "\n", stdout=subprocess.PIPE, check=True
        ).stdout
    )
    require(len(rows) == len(people), "Lost a profile")
    for row in rows:
        required = {"local", "bm25f", "rrf"}
        if full:
            required |= {"best", "daily", "review"}
        require(required <= row.keys(), "Missing benchmark methods")
        for key, order in row.items():
            n = min(len(jobs), {"daily": 25, "review": 60}.get(key, len(jobs)))
            require(
                len(order) == len(set(order)) == n and min(order) >= 0 and max(order) < len(jobs),
                f"Incomplete or repeated {key} results",
            )
    return rows


def matrix(mode):
    require(
        hashlib.sha256(MATRIX.read_bytes()).hexdigest() == DIGEST,
        "Fixture changed. Version the judgments and regenerate the baseline.",
    )
    data = json.loads(MATRIX.read_text())
    people, jobs, gold = data["people"], data["jobs"], data["judgments"]
    require(
        people.keys() == gold.keys()
        and len(people) == len(jobs) == 25
        and list(jobs) == [f"v{i:02}" for i in range(1, 26)],
        "Expected 25 by 25",
    )
    labels = []
    for key in people:
        raw = gold[key]
        blocked = [j in raw["blocked"] for j in jobs]
        grades = [int(g) for g in raw["grades"]]
        require(
            len(grades) == 25
            and grades.count(3) == 1
            and set(grades) <= set(range(4))
            and not blocked[grades.index(3)]
            and set(raw["blocked"]) <= jobs.keys(),
            f"Bad label for {key}",
        )
        labels.append((grades, blocked))
    for job in jobs.values():
        if mode == "blind":
            job["title"] = "Open position"
        if mode == "noise":
            job["description"] += (
                "\nBenefits\nOur company supports teams using Python, "
                "SQL, Go, Java, AWS, React, Kubernetes, Rust, Kafka and "
                "distributed systems. No payment is required to apply."
            ) * 6
    return list(jobs.values()), [profile(**p) for p in people.values()], labels, list(people)


def j1profile(p):
    style = p["work_arrangements"]
    return profile(
        ",".join(p["target_roles"]),
        {"L4": 3, "L5": 4, "L6": 5}.get(p.get("target_levels", [""])[0], 0),
        "HybridOrRemote" if "remote" in style and "onsite" not in style else "Any",
        p["summary"],
        "\n".join(e["job_title"] + "\n" + "\n".join(e["bullets"]) for e in p["experience"]),
        ",".join(p["skills"]),
    )


def fixtures(root, split, goals=False):
    path = root / "benchmarks/profile-job-personas.json"
    require(
        hashlib.sha256(path.read_bytes()).hexdigest()
        == "369d2688a155b1b2e7225628872211f8fc31e7b656c776dee61f93140da7dba3",
        "The J1 fixture changed. Revisit the adapters and the measured baseline.",
    )
    data = json.loads(path.read_text())
    names = sorted(data["profiles"])
    grouped = [
        [
            c
            for c in data["cases"]
            if c["profile"] == name and data["jobs"][c["job"]]["split"] == split
        ]
        for name in names
    ]
    # Mirror examples/evaluate.rs, including its first target level and reduced styles.
    ids = [c["job"] for c in grouped[0]]
    jobs = [
        {k: data["jobs"][j].get(k) for k in ("description", "title", "role", "arrangement")}
        for j in ids
    ]
    if goals:
        for row, j in zip(jobs, ids):
            job = data["jobs"][j]
            row["location"] = job["location"]
            # Only provider fields. Never use curated facts, parts, or requirements.
            row["salary"] = [
                f"USD up to {r['max']} / year"
                if r.get("currency") == "USD" and r.get("interval") == "year" and r.get("max")
                else "unknown"
                for r in job.get("pay", [])
            ]
    people, labels = [], []
    for name, cases in zip(names, grouped):
        require([c["job"] for c in cases] == ids, "Expected the same job order for each profile")
        p = data["profiles"][name]
        people.append(j1profile(p))
        if goals:
            goal = people[-1]["goals"]
            pay = p["base_salary"]
            if pay.get("currency") == "USD":
                goal["min_salary"] = str(pay["amount"])
            goal["sponsorship"] = p["eligibility"]["sponsorship"].get("US")
            place = p["location"]
            if place["city"] in place["intended_work_location"]:
                goal["places"] = place["city"]
        labels.append(([c["grade"] for c in cases], [bool(c["dealbreakers"]) for c in cases]))
    return jobs, people, labels, names


def dcg(grades):
    return sum((2**grade - 1) / math.log2(i + 2) for i, grade in enumerate(grades))


def measures(order, grades, blocked):
    require(
        len(blocked) == len(grades) > 0
        and len(order) == len(set(order))
        and set(order) <= set(range(len(grades))),
        "Invalid rankings or judgments",
    )
    kept = [0 if b else g for g, b in zip(grades, blocked)]
    ranked = [kept[i] for i in order]
    ideal = sorted(kept, reverse=True)
    require(ideal[0] > 0 and len(order) >= min(24, len(kept)), "Missing evidence")
    return dict(
        n5=dcg(ranked[:5]) / dcg(ideal[:5]),
        n10=dcg(ranked[:10]) / dcg(ideal[:10]),
        first=int(ranked[0] == ideal[0]),
        conflict5=sum(blocked[i] for i in order[:5]),
        conflict10=sum(blocked[i] for i in order[:10]),
        hit5=sum(g >= 2 for g in ranked[:5]),
        hit24=sum(g >= 2 for g in ranked[:24]),
        viable=sum(g >= 2 for g in kept),
    )


def paired(new, ref):
    rng = random.Random(20261212)
    delta = [a - b for a, b in zip(new, ref)]
    n = len(delta)
    require(n and n == len(new) == len(ref), "Unpaired results")
    estimates = sorted(sum(rng.choices(delta, k=n)) / n for _ in range(5000))
    return (
        f"{st.mean(delta):+.4f} [{estimates[124]:+.4f}, {estimates[4874]:+.4f}] "
        f"W{sum(d > 1e-9 for d in delta)}/L{sum(d < -1e-9 for d in delta)}"
    )


def fingerprint(jobs, people):
    payload = json.dumps([jobs, people], sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(payload.encode()).hexdigest()


def baseline(name, jobs, people, names):
    # Only original, zero-based orders are stored. Recompute metrics from
    # judgments on every run, and reject an order for different inputs.
    data = json.loads((MATRIX.parent / "ranking-baseline.json").read_text())
    row = data["batches"].get(name)
    require(row is not None, "No measured baseline for " + name)
    require(
        row["input"] == fingerprint(jobs, people) and set(row["orders"]) == set(names),
        "Earlier orders were measured on different inputs",
    )
    for orders in row["orders"].values():
        require(set(orders) == {"best", "daily", "review"}, "Missing comparison")
        for key, order in orders.items():
            n = min(len(jobs), {"daily": 25, "review": 60}.get(key, len(jobs)))
            require(
                len(order) == len(set(order)) == n and set(order) <= set(range(len(jobs))),
                "Malformed reference ranking",
            )
    return [row["orders"][k] for k in names]


def okapi(queries, documents, pattern=r"[\w+#]+"):
    """Literal, whole-text comparator with repeated query terms and no stemming."""

    def counts(s):
        return Counter(re.findall(pattern, s.lower()))

    docs = [counts(text) for text in documents]
    avg = st.mean(sum(d.values()) for d in docs) or 1
    df = Counter(t for d in docs for t in d)
    index = defaultdict(list)
    for i, d in enumerate(docs):
        k = 1.2 * (0.25 + 0.75 * sum(d.values()) / avg)
        for t, tf in d.items():
            idf = math.log((len(docs) + 1) / (df[t] + 0.5))
            index[t].append((i, idf * 2.2 * tf / (tf + k)))
    orders = []
    for q in queries:
        scores = [0.0] * len(docs)
        for term, n in counts(q).items():
            for i, w in index.get(term, ()):
                scores[i] += n * w
        orders.append(sorted(range(len(docs)), key=lambda i: -scores[i]))
    return orders


def add_fulltext(rows, people, jobs):
    # This is an offline baseline on fixtures. The app intentionally
    # does not tokenize all applicant prose for production ranking.
    queries = [
        "\n".join(
            [p["goals"]["roles"]]
            + [p["facts"][k] for k in ("summary", "skills", "experience", "projects")]
        )
        for p in people
    ]
    documents = [j["title"] + "\n" + j["description"] for j in jobs]
    for r, order in zip(rows, okapi(queries, documents)):
        r["fulltext"] = order


def evaluate(args, name, batch):
    jobs, people, labels, names = batch
    print(f"\n{name} ({len(people)} × {len(jobs)})")
    results = judge(args.binary, jobs, people)
    add_fulltext(results, people, jobs)
    old = judge(args.before, jobs, people) if args.before else baseline(name, jobs, people, names)
    for row, prev in zip(results, old):
        row.update({k + "-old": v for k, v in prev.items() if k in ("best", "daily", "review")})
    report = {}
    print(
        "method       NDCG@5     @10   top  conflicts@5/@10  viable@5/@24/total   paired Δ@5 [95%] vs old or RRF"
    )
    for method in results[0]:
        rows = [measures(row[method], *label) for row, label in zip(results, labels)]
        report[method] = rows
    for method, rows in report.items():
        m = {k: (st.mean if k.startswith("n") else sum)(x[k] for x in rows) for k in rows[0]}
        ref = report.get(method + "-old", report["rrf"])
        comp = paired([x["n5"] for x in rows], [x["n5"] for x in ref]) if ref != rows else ""
        print(
            f"{method:11} {m['n5']:.4f}  {m['n10']:.4f}   {m['first']:3}     "
            f"{m['conflict5']:3}/{m['conflict10']:<3}        "
            f"{m['hit5']:3}/{m['hit24']}/{m['viable']}       {comp}"
        )
    if args.details:
        for i, who in enumerate(names):
            print(who, " ".join(f"{k}={v[i]['n5']:.3f}" for k, v in report.items()))
    return {
        k: dict(orders=x, metrics={m: r[i] for m, r in report.items()})
        for i, (k, x) in enumerate(zip(names, results))
    }


def docx(path):
    # Only read the document text. Ignore links, media, instructions and metadata.
    with ZipFile(path) as z:
        require(z.getinfo("word/document.xml").file_size < 4_000_000, "Unexpected file size")
        root = xml.fromstring(z.read("word/document.xml"))
    ns = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
    lines = ["".join(t.text or "" for t in p.iter(ns + "t")) for p in root.iter(ns + "p")]
    text = "\n".join(lines).strip()
    require(bool(text), "Empty CV")
    return text


def positions(order):
    return [order.index(i) + 1 for i in range(len(order))]


def midranks(values):
    return [sum(x < v for x in values) + (1 + values.count(v)) / 2 for v in values]


def rho(a, b):
    # Python 3.9 has no statistics.correlation.
    x, y = midranks(a), midranks(b)
    mx, my = st.mean(x), st.mean(y)
    den = math.sqrt(sum((i - mx) ** 2 for i in x) * sum((j - my) ** 2 for j in y))
    require(den > 0, "Constant ranks have no correlation")
    return sum((i - mx) * (j - my) for i, j in zip(x, y)) / den


def classic(text, jobs):
    """Full-text controls, using the paper's lowercase, number-free inputs."""

    def clean(s):
        return " ".join(re.sub(r"\d+", "", s.lower()).split())

    def grams(s):
        return Counter(s[i : i + n] for n in range(1, 4) for i in range(len(s) - n + 1))

    def counts(s):
        return Counter(re.findall(r"\w+", s))

    def order(scores):
        return sorted(range(len(scores)), key=lambda i: -scores[i])

    docs = [clean(j["description"]) for j in jobs]
    query = clean(text)
    char = grams(query)
    distances = {"char-l1": [], "unit-l1": [], "unit-l2": []}
    for d in docs:
        other = grams(d)
        keys = sorted(char.keys() | other.keys())
        distances["char-l1"].append(sum(abs(char[k] - other[k]) for k in keys))
        for power in (1, 2):

            def norm(c, power=power):
                return sum(n**power for n in c.values()) ** (1 / power)

            a, b = norm(char), norm(other)
            distances[f"unit-l{power}"].append(sum(abs(char[k] / a - other[k] / b) for k in keys))
    corpus = list(map(counts, docs))
    avg = st.mean(sum(d.values()) for d in corpus)
    tf = counts(query)
    df = Counter(t for d in corpus for t in d)
    bm25 = []
    for d in corpus:
        k = 1.2 * (0.25 + 0.75 * sum(d.values()) / avg)
        bm25.append(
            sum(
                tf[t]
                * math.log(1 + (len(docs) - df[t] + 0.5) / (df[t] + 0.5))
                * 2.2
                * d[t]
                / (k + d[t])
                for t in d
                if t in tf
            )
        )
    return {
        "file": list(range(5)),
        "reverse": list(reversed(range(5))),
        **{key: order([-v for v in ds]) for key, ds in distances.items()},
        "okapi": order(bm25),
    }


def sensitivity(args, jobs, people, raters, truths):
    """Average over all possible input orders, including the order in the file."""
    complete = [i for i, pair in enumerate(raters) if len(pair) == 2]
    queries, gold = [people[i] for i in complete], [truths[i] for i in complete]
    keys = ["best", "daily", "review", "rrf", "bm25f"]
    if args.before:
        keys += ["best-old", "daily-old", "review-old"]
    orders = {key: [[] for _ in queries] for key in keys + ["file"]}
    for mapping in permutations(range(len(jobs))):
        docs = [jobs[i] for i in mapping]
        run = judge(args.binary, docs, queries)
        if args.before:
            for row, old in zip(run, judge(args.before, docs, queries)):
                row.update({k + "-old": old[k] for k in ("best", "daily", "review")})
        for i, row in enumerate(run):
            orders["file"][i].append(mapping)
            for name in keys:
                orders[name][i].append(tuple(mapping[k] for k in row[name]))
    # Mismatch each profile with every other query, preserving document order and
    # the same candidate pool. A strong absolute score can hide weak personalization.
    print("\nAll 120 input orders, 28 complete cases. Changed = any ordering difference.")
    print(
        "method       mean rho  mean first/28  changed  first-changed  rho other CVs  identity delta"
    )
    report = {}
    for name, rows in orders.items():
        hits, matched, other = [], [], []
        for i, row in enumerate(rows):
            counts = Counter(row)
            hits.append(st.mean(int(gold[i][o[0]] == min(gold[i])) for o in row))
            scores = [
                sum(n * rho(positions(list(o)), t) for o, n in counts.items()) / len(row)
                for t in gold
            ]
            matched.append(scores[i])
            other.append(st.mean(scores[:i] + scores[i + 1 :]))
        changed = sum(len(set(r)) > 1 for r in rows)
        top = sum(len(set(o[0] for o in r)) > 1 for r in rows)
        print(
            f"{name:11} {st.mean(matched):+.4f}    {sum(hits):5.2f}          {changed:2}        {top:2}"
            f"            {st.mean(other):+.4f}     {st.mean(matched) - st.mean(other):+.4f}"
        )
        report[name] = dict(
            rho=st.mean(matched),
            hits=sum(hits),
            changed=changed,
            top_changed=top,
            others=st.mean(other),
        )
    return report


def public(args):
    base = args.vanetik
    with (base / "5_vacancies.csv").open(encoding="utf-8-sig", newline="") as f:
        jobs = [
            dict(title=row["job_title"], description=row["job_description"], arrangement="unknown")
            for row in csv.DictReader(f)
        ]
    raw = (base / "annotations-for-the-first-30-vacancies.txt").read_text()
    annotations = [
        ast.literal_eval(a) for a in re.findall(r"RANKINGS\s*=\s*(\[\[.*?\]\])", raw, re.S)
    ]
    require(len(jobs) == 5 and list(map(len, annotations)) == [30, 30], "Wrong release")
    raters = [
        [positions([n - 1 for n in order]) for order in pair if sorted(order) == [1, 2, 3, 4, 5]]
        for pair in zip(*annotations)
    ]
    invalid = [i + 1 for i, p in enumerate(raters) if len(p) != 2]
    require(invalid == [9, 28], "Revisit protocol for updated annotations")
    truths = [[st.mean(x) for x in zip(*pair)] for pair in raters]
    texts = [docx(base / f"CV/{i}.docx") for i in range(1, 31)]
    # Corpus scope, fixed across CVs. No preferences learned from labels.
    people = [profile("Software Developer", experience=text) for text in texts]
    predictions = judge(args.binary, jobs, people)
    for i, row in enumerate(predictions):
        row.update(classic(texts[i], jobs))
        # A nonpersonalized diagnostic using ONLY the other complete queries.
        other = [v for j, v in enumerate(truths) if j != i and len(raters[j]) == 2]
        row["loo"] = sorted(range(5), key=lambda k: st.mean(v[k] for v in other))
    if args.before:
        for row, prev in zip(predictions, judge(args.before, jobs, people)):
            row.update({k + "-old": v for k, v in prev.items() if k in ("best", "daily", "review")})
    print("\nVanetik & Kogan 2023, five vacancies. Invalid first-rater rows", invalid)
    print(f"Mean inter-rater Spearman {st.mean(rho(*p) for p in raters if len(p) == 2):.4f}")
    print("method      rho28   best28   rho30   best30   paired Δ rho28 vs old or RRF")
    scores = {}
    for key in predictions[0]:
        vals = []
        for i, (t, row) in enumerate(zip(truths, predictions)):
            order = row[key]
            vals.append((rho(positions(order), t), int(t[order[0]] == min(t)), len(raters[i]) == 2))
        scores[key] = vals
    for k, v in scores.items():
        ref = scores.get(k + "-old", scores["rrf"])
        valid = [x for x, _, ok in v if ok]
        comp = paired(valid, [x for x, _, ok in ref if ok]) if v != ref else ""
        print(
            f"{k:11} {st.mean(valid):.4f}    {sum(y for _, y, ok in v if ok):2}    "
            f"{st.mean(x for x, _, _ in v):.4f}    {sum(y for _, y, _ in v):2}     {comp}"
        )
    if args.permute:
        return dict(
            file_order=predictions, sensitivity=sensitivity(args, jobs, people, raters, truths)
        )
    return predictions


# Small development-only test. Work, evidence, title specialty, seniority, specificity.
# Pay, visa, arrangement, place, years and availability of text stay fixed.
START = [30, 26, 5, 6, 30]
TOTAL = sum(START)


def pair_data(xs, label, rng=None):
    grades, blocked = label
    gain = [0 if b else 2**g - 1 for g, b in zip(grades, blocked)]
    if rng is None:
        indices = [(i, j) for i in range(len(xs)) for j in range(len(xs)) if gain[i] > gain[j]]
    else:
        # Uniform draws from all strictly ordered pairs. Avoid materializing
        # 200² pairs for every profile in the external development sample.
        require(len(set(gain)) > 1, "No preferences to fit")
        groups = defaultdict(list)
        for i, g in enumerate(gain):
            groups[g].append(i)
        edges = [(a, b) for a in groups for b in groups if a > b]
        sizes = [len(groups[a]) * len(groups[b]) for a, b in edges]
        indices = [
            (rng.choice(groups[a]), rng.choice(groups[b]))
            for a, b in rng.choices(edges, weights=sizes, k=96)
        ]
    pairs = [(gain[i] - gain[j], tuple(a - b for a, b in zip(xs[i], xs[j]))) for i, j in indices]
    norm = sum(g for g, _ in pairs)
    return [(g / norm, x) for g, x in pairs]


def learn(examples):
    # Pairwise log loss at a 15-point temperature. Project onto the
    # nonnegative simplex so the overall evidence budget cannot inflate.
    prior = [x / TOTAL for x in START]
    w = prior.copy()
    scale = TOTAL / 15
    for _ in range(60):
        grad = [0.5 * (x - y) for x, y in zip(w, prior)]
        for rows in examples:
            for g, (a, b, c, d, e, f) in rows:
                z = scale * (a * w[0] + b * w[1] + c * w[2] + d * w[3] + e * w[4]) + f / 15
                t = -scale * g / (len(examples) * (1 + math.exp(z)))
                grad[0] += t * a
                grad[1] += t * b
                grad[2] += t * c
                grad[3] += t * d
                grad[4] += t * e
        step = [x - 0.08 * y for x, y in zip(w, grad)]
        u = sorted(step, reverse=True)
        threshold = max((sum(u[:k]) - 1) / k for k in range(1, len(u) + 1))
        w = [max(0, x - threshold) for x in step]
    return [x * TOTAL for x in w]


def calibrate(args):
    require(args.fixtures, "Pass J1 fixtures for calibration")
    groups = []
    for full in (False, True):
        jobs, people, labels, names = fixtures(args.fixtures, "dev", full)
        payload = json.dumps(dict(profiles=people, jobs=jobs, full=False))
        feats = json.loads(
            subprocess.run(
                [args.binary, "--features"],
                text=True,
                input=payload + "\n",
                stdout=subprocess.PIPE,
                check=True,
            ).stdout
        )
        groups.append([(name, x, y, pair_data(x, y)) for name, x, y in zip(names, feats, labels)])
    train = groups[0] + groups[1]
    weights = {key: learn([p for k, _, _, p in train if k != key]) for key in names}
    print("Left out             work  evidence  title level distinctive")
    for key, w in weights.items():
        print(f"{key:17}", *(f"{x:6.2f}" for x in w))
    print("All dev profiles ", *(f"{x:6.2f}" for x in learn([p for _, _, _, p in train])))
    for label, group in zip(["dev", "dev-goals"], groups):
        for scheme in ("prior", "held-person-out"):
            results = []
            for key, rows, gold, _ in group:
                w = (START if scheme == "prior" else weights[key]) + [1]
                scores = [sum(x * y for x, y in zip(row, w)) for row in rows]
                order = sorted(range(len(rows)), key=lambda i: -scores[i])
                results.append(measures(order, *gold))
            values = [m["n5"] for m in results]
            if scheme == "prior":
                prior = values
            print(
                label,
                scheme,
                f"NDCG@5 {st.mean(values):.4f}",
                f"@10 {st.mean(m['n10'] for m in results):.4f}",
                "conflicts@5",
                sum(m["conflict5"] for m in results),
                "viable@5",
                sum(m["hit5"] for m in results),
                paired(values, prior) if scheme != "prior" else "",
            )


def diagnose(binary, name, batch):
    """Post-selection controls. Keep applicant preferences and judgments fixed."""
    jobs, people, labels, names = batch
    pool, count = len(jobs), len(people)
    require(1 < count <= 25 and count == len(names), "Use the curated diagnostic pools")
    real = [r["best"] for r in judge(binary, jobs, people)]
    rows = defaultdict(list)

    def record(key, orders):
        rows[key].append([measures(order, *label) for order, label in zip(orders, labels)])

    record("full", real)
    # The UI requires a nonempty fact. Education is outside the local
    # feature set. Empty work, skills and summary remove all CV signals.
    goals = [dict(p, facts=dict(profile("")["facts"], education="Undisclosed")) for p in people]
    record("goals-only", [r["best"] for r in judge(binary, jobs, goals)])
    for step in range(1, count):
        # A full donor cycle gives each applicant every other history once.
        donors = people[step:] + people[:step]
        for key in ("experience", "resume"):
            queries = []
            for p, donor in zip(people, donors):
                facts = (
                    donor["facts"]
                    if key == "resume"
                    else dict(p["facts"], experience=donor["facts"]["experience"])
                )
                queries.append(dict(p, facts=facts))
            record("swap-" + key, [r["best"] for r in judge(binary, jobs, queries)])

    # Ties in this bridge go to earlier input positions. Rotate the inputs
    # through every possible first position and map results back to IDs.
    changes = set()
    for step in range(pool):
        rotated = jobs[step:] + jobs[:step]
        orders = [[(j + step) % pool for j in r["best"]] for r in judge(binary, rotated, people)]
        for i, (before, after) in enumerate(zip(real, orders)):
            if before[0] != after[0]:
                changes.add(i)
        record("rotation", orders)
    print(f"\n{name} · Best matches · {len(changes)}/{count} first choices vary by tie order")
    report = {}
    for key, batches in rows.items():
        means = [st.mean(r["n5"] for r in run) for run in batches]
        first = [sum(r["first"] for r in run) for run in batches]
        report[key] = dict(n5=st.mean(means), low=min(means), high=max(means), first=st.mean(first))
        print(
            f"{key:17} mean NDCG@5 {st.mean(means):.4f} range {min(means):.4f}–{max(means):.4f}"
            f" mean first {st.mean(first):.2f}/{count}"
        )
    return dict(first_changes=len(changes), results=report)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--binary", type=Path, default=ROOT / "target/release/examples/ranking")
    cli.add_argument("--before", type=Path, help="Optional pre-change ranking example")
    cli.add_argument("--fixtures", type=Path, help="Optional J1 fixtures directory")
    cli.add_argument("--vanetik", type=Path, help="Optional local copy of the paper's data")
    cli.add_argument(
        "--diagnose",
        action="store_true",
        help="Test applicant history and input order on the matrix and optional J1 jobs",
    )
    cli.add_argument(
        "--permute", action="store_true", help="Check all 120 vacancy orders on the public release"
    )
    cli.add_argument("--dev-only", action="store_true", help="Only J1 development cases")
    cli.add_argument("--details", action="store_true")
    cli.add_argument(
        "--goals",
        action="store_true",
        help="Also use structured USD pay, sponsorship and explicitly requested cities",
    )
    cli.add_argument("--out", type=Path, help="Write orders and per-profile metrics only")
    cli.add_argument(
        "--calibrate",
        action="store_true",
        help="Only compare fixed and learned weights on development profiles",
    )
    args = cli.parse_args()
    if args.diagnose:
        require(
            not (args.dev_only or args.calibrate or args.before or args.permute or args.vanetik),
            "Use --diagnose separately from calibration, public data and ordinary comparisons",
        )
        batches = {key: matrix(key) for key in ("matrix", "blind")}
        if args.fixtures:
            batches["judge"] = fixtures(args.fixtures, "judge", args.goals)
        reports = {name: diagnose(args.binary, name, batch) for name, batch in batches.items()}
        if args.out:
            args.out.write_text(json.dumps(reports, indent=2) + "\n")
        return
    if args.calibrate:
        calibrate(args)
        return
    results = {}
    if args.fixtures:
        for name in ["dev"] if args.dev_only else ["dev", "judge"]:
            results[name] = evaluate(args, name, fixtures(args.fixtures, name))
            if args.goals:
                results[name + "-goals"] = evaluate(
                    args, name + "-goals", fixtures(args.fixtures, name, True)
                )
    if not args.dev_only:
        for mode in ("matrix", "blind", "noise"):
            results[mode] = evaluate(args, mode, matrix(mode))
        if args.vanetik:
            results["vanetik"] = public(args)
    require(results, "Pass --fixtures with --dev-only")
    if args.out:
        args.out.write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
