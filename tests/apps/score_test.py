"""Synthetic arithmetic checks, never counted as real measurements."""
import unittest
from score import score


class Scoring(unittest.TestCase):
    def setUp(self):
        self.protocol = dict(model_version="mock", initial_materials="fixed", tools="offline",
                             feedback="fixed", budget=1, suite="synthetic", independent=True)

    def measure(self, *groups):
        tasks = [dict(id=str(i), language="example", kind="change",
                      read_context_tokens=9, attempts=group) for i, group in enumerate(groups)]
        return score(dict(protocol=self.protocol, tasks=tasks))["languages"]["example"]["all"]

    def test_missing_and_failed(self):
        self.assertFalse(score({"tasks": []})["measured"])
        res = self.measure([dict(status="timeout", cost_microusd=2)], [dict(status="no_answer")])
        self.assertEqual((res["tasks"], res["final_passed"], res["repair_rate"]), (2, 0, 0))
        self.assertIsNone(res["totals"]["cost_microusd"])
        self.assertIsNone(res["cost_per_success_usd"])
        known = self.measure([dict(status="invalid", cost_microusd=100)])
        self.assertEqual(known["totals"]["cost_microusd"], 100)
        self.assertIsNone(known["cost_per_success_usd"])

    def test_count_every_attempt_once(self):
        def row(status):
            return dict(status=status, input_tokens=30, cached_tokens=18, doc_tokens=3, tool_tokens=5,
                        output_tokens=6, cost_microusd=1000, interventions=1)
        res = self.measure([row("pass")], [row("fail"), row("pass")], [row("timeout")])
        self.assertEqual(res["first_rate"], 1 / 3)
        self.assertEqual(res["repair_rate"], .5)
        self.assertEqual(res["final_rate"], 2 / 3)
        self.assertEqual(res["total_tokens"], 144)
        self.assertEqual(res["read_context_tokens"], 27)
        self.assertEqual(res["totals"]["interventions"], 4)
        self.assertEqual(res["cost_per_success_usd"], .002)
        self.assertIsNone(self.measure([row("pass")])["repair_rate"])
        with self.assertRaises(ValueError):
            self.measure([row("fail")] * 3)
        with self.assertRaises(ValueError):
            self.measure([row("pass"), row("pass")])


if __name__ == "__main__":
    unittest.main()
