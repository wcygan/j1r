"""Local checks for benchmark inputs, scoring, and controls. No fixtures outside j1r required."""

import math
import unittest
from collections import Counter

import rank_bench as bench
from rank_specialty import views


class Metrics(unittest.TestCase):
    def test_discounts_conflicts_and_alternatives(self):
        grades = [3, 2, 1, 0, 0, 3]
        conflicts = [False] * 5 + [True]
        best = bench.measures([0, 1, 2, 3, 4, 5], grades, conflicts)
        self.assertEqual(best["n5"], 1.0)
        self.assertEqual(best["first"], 1)
        self.assertEqual(best["hit5"], 2)
        self.assertEqual(best["viable"], 2)
        self.assertEqual(best["conflict5"], 0)
        self.assertEqual(best["conflict10"], 1)
        missed = bench.measures([5, 1, 2, 3, 4, 0], grades, conflicts)
        alt_and_stretch = 3 / math.log2(3) + 1 / 2
        self.assertAlmostEqual(missed["n5"], alt_and_stretch / (7 + alt_and_stretch))
        self.assertEqual((missed["first"], missed["hit5"], missed["hit24"]), (0, 1, 2))
        self.assertEqual(missed["conflict5"], 1)

    def test_rejects_missing_or_invalid_evidence(self):
        for order in ([0, 1, 1], [0, 1, 3], [-1, 0, 1], [0, 1]):
            with self.assertRaises(ValueError):
                bench.measures(order, [3, 2, 1], [False] * 3)
        with self.assertRaises(ValueError):
            bench.measures([0, 1], [3, 1], [True, True])
        with self.assertRaises(ValueError):
            bench.paired([1], [])

    def test_invert_order_and_rank_ties(self):
        self.assertEqual(bench.positions([1, 2, 0]), [3, 1, 2])
        self.assertEqual(bench.midranks([3, 1, 1, 4]), [3.0, 1.5, 1.5, 4.0])
        self.assertAlmostEqual(bench.rho([5, 4, 3], [2, 5, 8]), -1.0)
        self.assertAlmostEqual(bench.rho([1, 1, 3], [1, 2, 3]), math.sqrt(0.75))
        self.assertIn("W1/L1", bench.paired([0.2, 0.3, 0.5], [0.1, 0.4, 0.5]))

    def test_fitted_weights_stay_bounded_and_do_not_learn_from_a_blocker(self):
        xs = [[1, 0, 0, 0, 0, 0], [0, 1, 0, 0, 0, 0], [0, 0, 1, 0, 0, -36]]
        examples = bench.pair_data(xs, ([3, 1, 3], [False, False, True]))
        self.assertEqual(len(examples), 3)
        self.assertAlmostEqual(sum(w for w, _ in examples), 1.0)
        self.assertTrue(all(row[2] <= 0 for _, row in examples))
        fitted = bench.learn([examples])
        self.assertTrue(all(w >= 0 for w in fitted))
        self.assertAlmostEqual(sum(fitted), bench.TOTAL)

    def test_full_text_control_respects_titles_and_tokens(self):
        docs = ["JavaScript", "Java services", "Rust services"]
        results = bench.okapi(["Java", "Rust", "No matching term"], docs)
        self.assertEqual(results[0][0], 1)
        self.assertEqual(results[1][0], 2)
        self.assertEqual(results[2], [0, 1, 2])


class Data(unittest.TestCase):
    def test_grades_do_not_reach_the_scorer(self):
        jobs, people, labels, names = bench.matrix("matrix")
        self.assertEqual(len(jobs) * len(people), 625)
        self.assertTrue(all(set(v) == {"title", "description", "arrangement"} for v in jobs))
        self.assertTrue(all(set(p) == {"facts", "goals", "trial"} for p in people))
        tally = Counter(-1 if b else g for grades, blocks in labels for g, b in zip(grades, blocks))
        self.assertEqual(tally, {-1: 113, 0: 364, 1: 94, 2: 29, 3: 25})
        self.assertEqual(len({grades.index(3) for grades, _ in labels}), 25)
        for mode in ("matrix", "blind", "noise"):
            variants, profiles, truth, ids = bench.matrix(mode)
            self.assertEqual((profiles, truth, ids), (people, labels, names))
            old = bench.baseline(mode, variants, profiles, ids)
            self.assertEqual(len(old), 25)
            if mode == "blind":
                self.assertEqual({j["title"] for j in variants}, {"Open position"})
            if mode == "noise":
                self.assertTrue(
                    all(
                        v["description"].startswith(j["description"])
                        for v, j in zip(variants, jobs)
                    )
                )
        with self.assertRaises(ValueError):
            bench.baseline("matrix", list(reversed(jobs)), people, names)

    def test_views_keep_sections_disjoint_and_skip_identifiers(self):
        first = "Build reliable backend services that process recurring card transactions. "
        work = (
            first
            + "Design a recovery procedure for insufficient funds and work with support engineers on reproducing reconciliation issues in a distributed system that serves thousands of customers."
        )
        needs = "Hands-on experience managing an event driven system across multiple production regions. Design of durable operations, stable schemas, asynchronous messaging, user interfaces, high availability infrastructure and tooling for on-call teams working on highly distributed services."
        ad = (
            f"Responsibilities\n{work}\nWrite to careers@example.org for access.\n"
            f"Requirements\n{first}\n{needs}\nWork directly at Example Corp here.\n"
            "Preferred qualifications\nSome optional things to learn."
        )
        a, b = views(ad, "Example Corp")
        self.assertIn("insufficient", a)
        self.assertNotIn("recurring", b)
        self.assertIn("durable", b)
        self.assertNotIn("@", a + b)
        self.assertNotIn("Example Corp", a + b)
        self.assertNotIn("optional", b)
        self.assertIsNone(views("Responsibilities\n" + work, "Example Corp"))


if __name__ == "__main__":
    unittest.main()
