"""Tests for the hidden-review comparison. All data are invented."""

import json
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import rank_trial as trial


def record(score=4, confidence=0.5):
    answer = dict(type="score", score=score, confidence=confidence)
    return dict(limited=False, answers=dict.fromkeys(["must", "domain", "family"], answer))


class HiddenReview(unittest.TestCase):
    def test_neutral_confidence_and_absent_text(self):
        self.assertEqual(trial.target(record(0, 0), True), 50)
        self.assertEqual(trial.target(record(0, 0), False), 0)
        self.assertEqual(trial.target(record(), True), 75)
        partial = record()
        partial["answers"]["domain"] = dict(type="score", score=0, confidence=1)
        self.assertAlmostEqual(trial.target(partial, True), 65 * 3 / 320 * 100)
        for bad in [dict(record(), limited=True), record(-0.1), record(4, 1.1)]:
            with self.assertRaises(ValueError):
                trial.target(bad, True)

    def test_order_direction_and_rotation(self):
        original, reverse = list(range(6)), list(reversed(range(6)))
        self.assertEqual(trial.stats([reverse], original, reverse), (3, 3, 3, 2, 1))
        self.assertEqual(trial.stats([original, reverse], original, reverse), (2.5, 2, 3, 2.5, 0))
        # A ranker that always keeps input order must average the pool mean at five.
        keys = ["best", "daily", "review", "bm25f", "rrf"]
        with patch.object(trial, "judge", return_value=[dict.fromkeys(keys, original)]):
            runs = trial.compare({}, original, None, "dummy")["current-best"]
        self.assertEqual(trial.stats(runs, original, original)[0], 2.5)

    def test_database_and_labels_stay_separate(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "review.sqlite3"
            db = sqlite3.connect(path)
            db.executescript("""
                CREATE TABLE jobs(id,title,arrangement,location,revision,us,closed,posted);
                CREATE TABLE details(job,body,extra);
                CREATE TABLE profile_revisions(id,document);
                CREATE TABLE assessments(job,profile,model,questions,revision,answers);
            """)
            person = dict(trial=True, goals=dict(places=""), facts=dict(name="PRIVATE"))
            db.execute("INSERT INTO profile_revisions VALUES(1,?)", (json.dumps(person),))
            # Last six are foreign, closed, stale revision, future, age 8d and old profile.
            at = 10 * 86400000
            for i in range(12):
                posted = at + {9: 1, 10: -8 * 86400000}.get(i, 0)
                db.execute("INSERT INTO jobs VALUES(?,?,'remote','US',1,?,?,?)",
                           (i, str(i), int(i != 6), at if i == 7 else None, posted))
                db.execute("INSERT INTO details VALUES(?,'{}',?)", (i, "x" * 9100))
                db.execute("INSERT INTO assessments VALUES(?,?,'typesafe/jev-1.14',"
                           "'engineering-fit-2',?,?)",
                           (i, 0 if i == 11 else 1, int(i != 8), json.dumps(record())))
            db.commit()
            db.close()
            initial = path.read_bytes()
            p, jobs, y, z = trial.trial(path, at)
            self.assertEqual(initial, path.read_bytes())
            self.assertNotIn("PRIVATE", json.dumps(p))
            self.assertEqual(sorted(x["title"] for x in jobs), list("012345"))
            self.assertTrue(all(len(x["description"]) == 9000 for x in jobs))
            self.assertTrue(all(set(x) == {"title", "arrangement", "location",
                                         "salary", "description"} for x in jobs))
            self.assertEqual(y, [75] * 6)
            self.assertEqual(z, [100] * 6)
            db = sqlite3.connect(path)
            db.execute("INSERT INTO profile_revisions VALUES(2,?)", (json.dumps({"trial":False}),))
            db.commit()
            db.close()
            with self.assertRaisesRegex(ValueError, "Trial"):
                trial.trial(path, at)


if __name__ == "__main__":
    unittest.main()
