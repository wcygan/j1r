#!/usr/bin/env python3
"""Reproduce Malt Table 5 for Arctic Embed S, then swap the retrieval direction.

Optional standalone experiment. Requires numpy, onnxruntime and tokenizers.
Only runs on the pinned synthetic benchmark and J1 benchmark examples.
The desktop application does not load these runtimes or weights.
"""

import argparse
import hashlib
import json
import math
import random
import statistics as st
import subprocess
import time
from pathlib import Path

import numpy as np
from rank_bench import ROOT, START, dcg, fixtures, measures, paired, require
from rank_transfer import malt, summarize
from tokenizers import Tokenizer

MODEL = {
    "tokenizer.json": "91f1def9b9391fdabe028cd3f3fcc4efd34e5d1f08c3bf2de513ebb5911a1854",
    "model.onnx": "579c1f1778a0993eb0d2a1403340ffb491c769247fb46acc4f5cf8ac5b89c1e1",
    "model_int8.onnx": "f93ff225320628d2e88baf2a395cae791b0e3b27edf5c70bf7b312a4d3260c14",
}
PROMPT = "Represent this sentence for searching relevant passages: "


def checked(folder, name):
    path = folder / name
    require(hashlib.sha256(path.read_bytes()).hexdigest() == MODEL[name], "Check " + name)
    return str(path)


class Encoder:
    def __init__(self, args):
        import onnxruntime as ort

        ort.disable_telemetry_events()
        opts = ort.SessionOptions()
        opts.intra_op_num_threads = args.threads
        name = "model_int8.onnx" if args.int8 else "model.onnx"
        self.session = ort.InferenceSession(
            checked(args.model, name), opts, providers=["CPUExecutionProvider"]
        )
        self.tokenizer = Tokenizer.from_file(checked(args.model, "tokenizer.json"))
        self.tokenizer.enable_truncation(max_length=512)
        self.tokenizer.enable_padding()

    def batch(self, ids, mask):
        out = self.session.run(
            ["last_hidden_state"],
            dict(input_ids=ids, attention_mask=mask, token_type_ids=np.zeros_like(ids)),
        )[0]
        return out[:, 0]

    def embed(self, docs, query=False):
        start = time.perf_counter()
        result = []
        prefix = PROMPT if query else ""
        for i in range(0, len(docs), 32):
            rows = self.tokenizer.encode_batch([prefix + t for t in docs[i : i + 32]])
            ids = np.array([r.ids for r in rows], dtype=np.int64)
            mask = np.array([r.attention_mask for r in rows], dtype=np.int64)
            cls = self.batch(ids, mask)
            result.append(cls / np.linalg.norm(cls, axis=1, keepdims=True))
        elapsed = time.perf_counter() - start
        print(
            f"Encoded {len(docs)} {'queries' if query else 'documents'} in {elapsed:.3f}s "
            f"({elapsed * 1000 / len(docs):.2f} ms per input in batches)",
            flush=True,
        )
        vectors = np.concatenate(result)
        require(vectors.shape == (len(docs), 384) and np.isfinite(vectors).all(), "Bad output")
        return vectors


def paper(scores, labels):
    # Original direction and paper's nonnegative exponential gain.
    gold = np.maximum(np.array(labels).T, 0)
    require(scores.shape == gold.shape == (200, 4019), "Paper direction is brief to profile")

    # Post-replay sensitivity: the published NDCG value differs even when
    # first-hit and precision agree. Compare linear gain on the very same lists.
    def linear(grades):
        return sum(g / math.log2(idx + 2) for idx, g in enumerate(grades))

    metrics = []
    for row, grades in zip(scores, gold):
        top = grades[np.argsort(-row, kind="stable")[:10]].tolist()
        ideal = sorted(grades.tolist(), reverse=True)[:10]
        ndcg = dcg(top) / dcg(ideal)
        precision = sum(v >= 1 for v in top) / 10
        reciprocal = next((1 / (i + 1) for i, v in enumerate(top) if v >= 1), 0.0)
        metrics.append((ndcg, precision, reciprocal, linear(top) / linear(ideal)))
    for name, values in zip(("NDCG@10", "P@10", "MRR@10", "linear NDCG@10"), zip(*metrics)):
        rng = random.Random(20261212)
        dist = sorted(sum(rng.choices(values, k=200)) / 200 for _ in range(1000))
        print(f"{name} {st.mean(values):.4f} [{dist[24]:.4f}, {dist[974]:.4f}]")


def methods(binary, jobs, people, cosine):
    require(cosine.shape == (len(people), len(jobs)), "App direction is profile to jobs")
    all_rows = []
    for offset in range(0, len(people), 48):
        payload = json.dumps(dict(profiles=people[offset : offset + 48], jobs=jobs, full=False))
        values = json.loads(
            subprocess.check_output([binary, "--features"], text=True, input=payload + "\n")
        )
        all_rows.extend(values)
    local = np.asarray(all_rows) @ np.array(START + [1])
    # One predeclared combination. A cosine lift over this pool's median
    # can add up to 20 internal points. Small differences are damped.
    above = cosine - np.median(cosine, axis=1, keepdims=True)
    boost = np.maximum(0.0, above) / np.maximum(0.10, above.max(axis=1, keepdims=True))
    orders = {
        name: np.argsort(-outputs, axis=1, kind="stable").tolist()
        for name, outputs in [("local", local), ("encoder", cosine), ("hybrid", local + 20 * boost)]
    }
    return [{m: ranks[i] for m, ranks in orders.items()} for i in range(len(people))]


def engineering(args, model):
    split = "dev" if args.split == "dev" else "judge"
    jobs, people, labels, _ = fixtures(args.fixtures, split, True)

    def text(p):
        f = p["facts"]
        return "\n".join((p["goals"]["roles"], f["summary"], f["skills"], f["experience"]))

    queries = model.embed([text(p) for p in people], True)
    docs = model.embed([j["title"] + "\n\n" + j["description"] for j in jobs])
    runs = methods(args.binary, jobs, people, queries @ docs.T)
    print("J1", split, "with goals")
    for k in runs[0]:
        metrics = [measures(row[k], *gold) for row, gold in zip(runs, labels)]
        vals = [r["n5"] for r in metrics]
        if k == "local":
            base = vals
        print(
            k,
            f"NDCG@5 {st.mean(vals):.4f} @10 {st.mean(r['n10'] for r in metrics):.4f}",
            "conflicts@5",
            sum(r["conflict5"] for r in metrics),
            paired(vals, base),
        )


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--model", type=Path, required=True)
    cli.add_argument("--binary", type=Path, default=ROOT / "target/release/examples/ranking")
    cli.add_argument("--malt", type=Path)
    cli.add_argument("--fixtures", type=Path)
    cli.add_argument("--split", choices=("dev", "test", "paper"), default="dev")
    cli.add_argument("--int8", action="store_true")
    cli.add_argument("--threads", type=int, default=6)
    args = cli.parse_args()
    require(args.malt or args.fixtures, "Pass the paths to the local synthetic fixtures")
    model = Encoder(args)
    if args.fixtures and args.split != "paper":
        engineering(args, model)
    if args.malt:
        jobs, people, labels = malt(args.malt, args.split, raw=True)
        if args.split == "paper":
            q = model.embed(jobs, True)
            paper(q @ model.embed(people).T, labels)
        else:
            scores = model.embed(people, True) @ model.embed(jobs).T
            docs, profiles, _ = malt(args.malt, args.split)
            runs = methods(args.binary, docs, profiles, scores)
            summarize(profiles, labels, runs)


if __name__ == "__main__":
    main()
