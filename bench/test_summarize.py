"""Tests of the baseline summary: restarts, failed scrapes, counter resets, dead processes."""
import unittest

from summarize import summarize


def row(at, pid=1, rss=1048576, cpu=0.0, count=None, total=None, db=None, metrics=True):
    m = {}
    if metrics:
        if count is not None:
            m["rn_ledger_commit_seconds_count"] = count
            m["rn_ledger_commit_seconds_sum"] = total
        if db is not None:
            m['rn_raw_db_size{category="substates"}'] = db
    return {"at": at, "pid": pid, "status": {"VmRSS": rss, "Threads": 10}, "cpu_seconds": cpu,
            "io": {}, "fds": 5, "metrics": m}


class Summary(unittest.TestCase):
    def test_interval_means_are_per_interval(self):
        rows = [row(0, count=100, total=1.0), row(300, count=200, total=2.0), row(600, count=300, total=3.0)]
        self.assertEqual(summarize(rows)["commit_ms_interval_mean"]["max"], 10.0)

    def test_a_failed_scrape_is_skipped_not_read_as_zero(self):
        # Lifetime mean 49.88 ms; every interval is 10 ms. The empty scrape must not bring 49.88 in.
        rows = [row(0, count=1000, total=49.88), row(300, count=1100, total=50.88),
                row(600, metrics=False), row(900, count=1300, total=52.88)]
        self.assertEqual(summarize(rows)["commit_ms_interval_mean"]["max"], 10.0)

    def test_a_restart_or_reset_does_not_make_negative_rates(self):
        rows = [row(0, cpu=100.0), row(300, cpu=130.0), row(600, pid=2, cpu=1.0), row(900, pid=2, cpu=31.0)]
        out = summarize(rows)
        self.assertEqual(out["restarts"], 1)
        self.assertEqual(out["cpu_cores"]["max"], 0.1)

    def test_database_size_uses_the_last_good_scrape(self):
        rows = [row(0, db=10e9), row(86400, db=12e9), row(86700, metrics=False)]
        out = summarize(rows)
        self.assertEqual(out["db_total_gb_last"], 12.0)
        self.assertEqual(out["db_growth_gb_per_day"], 2.0)

    def test_a_process_that_died_mid_sample_is_not_a_sample(self):
        dead = {"at": 300, "pid": 1, "status": {}, "metrics": {}}
        out = summarize([row(0), dead, row(600)])
        self.assertEqual(out["samples"], 2)

    def test_disk_rates_and_latency_per_device(self):
        a, b = row(0), row(10)
        a["diskstats"] = [["8", "0", "sda", "100", "0", "800", "50", "10", "0", "80", "20", "0"],
                          ["7", "0", "idle", "1", "0", "1", "1", "1", "0", "1", "1", "0"]]
        b["diskstats"] = [["8", "0", "sda", "200", "0", "2800", "150", "20", "0", "100", "40", "0"],
                          ["7", "0", "idle", "1", "0", "1", "1", "1", "0", "1", "1", "0"]]
        d = summarize([a, b])["disks"]
        self.assertEqual(list(d), ["sda"])
        self.assertEqual(d["sda"]["r_iops"]["max"], 10.0)
        self.assertEqual(d["sda"]["r_kb_s"]["max"], 100.0)
        self.assertEqual(d["sda"]["r_ms"]["max"], 1.0)
        self.assertEqual(d["sda"]["w_ms"]["max"], 2.0)

    def test_too_few_samples_says_so(self):
        self.assertIn("error", summarize([row(0)]))


if __name__ == "__main__":
    unittest.main()
