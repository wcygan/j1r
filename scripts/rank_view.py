#!/usr/bin/env python3
"""Build one self-contained HTML report for the 25×25 fixture only."""

import argparse
import json
import math
import subprocess
from pathlib import Path

from rank_bench import MATRIX, ROOT, START, baseline, judge, matrix, measures, require

LABELS = {
    "experiment": "Data science",
    "insights": "Data analysis",
    "modeling": "Analytics engineering",
    "stream": "Data pipelines",
    "learn": "Machine learning",
    "reliability": "Site reliability",
    "platform": "Platform",
    "kernel": "Linux systems",
    "build": "Developer tools",
    "defense": "Security",
    "ledger": "Payments backend",
    "retrieval": "Search backend",
    "product": "Full stack",
    "interface": "Frontend",
    "phone": "Mobile",
    "coach": "Engineering manager",
    "analyticslead": "Analytics manager",
    "roadmap": "Product manager",
    "quality": "Test engineering",
    "device": "Embedded systems",
    "starter": "Junior software",
    "storage": "Distributed systems",
    "cloud": "Cloud infrastructure",
    "field": "Solutions engineering",
    "assistant": "AI engineering",
}


# Retrospective reading notes. Never sent to the scorer or used to derive a grade.
REASONS = {
    "experiment": "The applicant designed randomized tests and estimated causal effects. The team needs to tell whether a recommendation feature causes repeat visits.",
    "insights": "The applicant investigates funnel definitions and attribution. The work centers on weekly conversion questions and clear reporting.",
    "modeling": "The applicant owned dbt tests and a shared finance metrics layer. This job connects those models to business reporting.",
    "stream": "Deduplicating financial events and owning ingestion pipelines directly prepare this engineer to process purchase events in real time.",
    "learn": "This engineer has served ranking models, watched for drift and reduced inference latency. The team needs a production recommendation service.",
    "reliability": "The role asks for on-call ownership and service objectives. The applicant led incidents and reduced alert noise.",
    "platform": "The applicant built self-service deployments and provisioning. This platform lets product teams deploy without filing tickets.",
    "kernel": "The applicant implemented packet scheduling in a Linux kernel module and profiled latency with eBPF. Job 08 specializes in that exact work. The database opening also rewards systems skills.",
    "build": "Remote build caching and incremental compilation are direct experience for a team working on faster builds and tests.",
    "defense": "The applicant reviewed authentication services and automated least privilege. This opening focuses on identity and access.",
    "ledger": "The applicant built idempotent settlement and repaired reconciliation failures. The job needs those safeguards in a payments ledger.",
    "retrieval": "Building an inverted index and testing relevance are direct experience for running catalog search.",
    "product": "The applicant built subscriptions across React and Node.js. This team owns both the customer flow and the services behind checkout.",
    "interface": "The applicant shipped keyboard navigation and maintained a design system. This job owns the browser experience even though the ad also mentions backend work.",
    "phone": "The applicant shipped an iOS app with offline sync. The job requires an iPhone client that also works offline.",
    "coach": "This manager hired leads, ran reviews and guided backend teams. The role carries direct people-management responsibilities.",
    "analyticslead": "Both hiring analysts and defining product metrics matter here. The applicant has led a mixed analytics and data science team.",
    "roadmap": "The applicant used customer discovery to launch developer APIs. The job owns the roadmap for developer products.",
    "quality": "Browser automation, mobile regression tests and work on flaky builds align with preventing escaped defects.",
    "device": "The applicant has brought up ARM hardware, written drivers and debugged real-time firmware. This opening requires work in a device lab.",
    "starter": "The applicant wrote Java endpoints with a mentor. This junior opening offers guidance while building backend endpoints.",
    "storage": "The applicant led a storage engine redesign across teams and implemented consensus protocols. This role sets direction for a distributed database.",
    "cloud": "This engineer built control plane APIs and reconciled resources across regions. The opening owns a managed cloud control plane.",
    "field": "The applicant worked with enterprise customers on discovery and proof-of-concept connectors. This role combines that work with enterprise sales.",
    "assistant": "The applicant built a retrieval-augmented support assistant and evaluated grounding. This role asks for a similar system.",
}


def records(binary, mode):
    jobs, people, labels, names = matrix(mode)
    current = judge(binary, jobs, people)
    earlier = baseline(mode, jobs, people, names)
    payload = json.dumps(dict(profiles=people, jobs=jobs, full=False))
    features = json.loads(
        subprocess.check_output([binary, "--features"], text=True, input=payload + "\n")
    )
    result = []
    for i, name in enumerate(names):
        # These cases use equal dates, distinct employers and no reviews or feedback.
        # Verify the displayed decomposition against the production order.
        parts = [[w * v for w, v in zip(START + [1], row)] for row in features[i]]
        require(
            len(parts) == 25
            and all(len(row) == 6 and all(map(math.isfinite, row)) for row in parts),
            "Expected six factors per job",
        )
        order = sorted(range(25), key=lambda n: -sum(parts[n]))
        require(order == current[i]["best"], "Factor mismatch for " + name)
        methods = {k: [earlier[i][k], current[i][k]] for k in ("best", "daily", "review")}
        metrics = {
            k: [measures(items, *labels[i]) for items in pair] for k, pair in methods.items()
        }
        result.append(
            dict(
                orders=methods, metrics=metrics, parts=[[round(v, 4) for v in row] for row in parts]
            )
        )
    return result


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--binary", type=Path, default=ROOT / "target/release/examples/ranking")
    cli.add_argument("--output", type=Path, required=True)
    args = cli.parse_args()
    fixture = json.loads(MATRIX.read_text())
    people = [dict(label=LABELS[k], reason=REASONS[k], **p) for k, p in fixture["people"].items()]
    labels = matrix("matrix")[2]
    require(len({y.index(3) for y, _ in labels}) == 25, "Expected different first choices")
    runs = {mode: records(args.binary, mode) for mode in ("matrix", "blind", "noise")}
    data = dict(people=people, jobs=list(fixture["jobs"].values()), labels=labels, runs=runs)
    payload = json.dumps(data, separators=(",", ":"), allow_nan=False).replace("<", "\\u003c")
    template = Path(__file__).with_suffix(".html").read_text()
    require(template.count("/*RANK_DATA*/null") == 1, "Missing HTML insertion point")
    args.output.write_text(template.replace("/*RANK_DATA*/null", payload))
    print("Verified 3 views × 3 variants × 625 pairs. Wrote", args.output)


if __name__ == "__main__":
    main()
