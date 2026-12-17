import unittest

import measure

MAC_REPORT = """        1.52 real         0.31 user         0.07 sys
            48168960  maximum resident set size
                   0  average shared memory size
                3011  page reclaims
          2201834512  instructions retired
           803456789  cycles elapsed
            21234688  peak memory footprint
"""

GNU_REPORT = """\tCommand being timed: "pawket --version"
\tUser time (seconds): 0.01
\tSystem time (seconds): 0.02
\tPercent of CPU this job got: 85%
\tElapsed (wall clock) time (h:mm:ss or m:ss): 0:00.04
\tMaximum resident set size (kbytes): 9876
"""


class TimeReportTests(unittest.TestCase):
    def test_reads_the_macos_report(self):
        usage = measure.parse_time(MAC_REPORT)
        self.assertEqual((usage.wall_s, usage.user_s, usage.sys_s), (1.52, 0.31, 0.07))
        self.assertAlmostEqual(usage.cpu_s, 0.38)
        self.assertEqual(usage.peak_rss_bytes, 48_168_960)
        self.assertEqual(usage.instructions, 2_201_834_512)
        self.assertEqual(usage.peak_footprint_bytes, 21_234_688)

    def test_reads_the_linux_report(self):
        usage = measure.parse_time(GNU_REPORT)
        self.assertEqual((usage.wall_s, usage.user_s, usage.sys_s), (0.04, 0.01, 0.02))
        self.assertEqual(usage.peak_rss_bytes, 9876 * 1024)
        self.assertIsNone(usage.instructions)

    def test_program_output_before_the_report_is_ignored(self):
        usage = measure.parse_time("pawket 0.3.6\n" + MAC_REPORT)
        self.assertEqual(usage.peak_rss_bytes, 48_168_960)

    def test_a_report_without_memory_is_refused(self):
        with self.assertRaises(ValueError):
            measure.parse_time("        1.00 real         0.10 user         0.01 sys\n")
        with self.assertRaises(ValueError):
            measure.parse_time("nothing useful")


class ClockTests(unittest.TestCase):
    def test_reads_ps_and_gnu_clock_times(self):
        self.assertEqual(measure.clock_seconds("0:00.04"), 0.04)
        self.assertEqual(measure.clock_seconds("1:02.50"), 62.5)
        self.assertEqual(measure.clock_seconds("01:00:01"), 3601.0)
        self.assertEqual(measure.clock_seconds("2-00:00:00"), 172_800.0)
        with self.assertRaises(ValueError):
            measure.clock_seconds("1:2:3:4")


class IdleTests(unittest.TestCase):
    def test_idle_use_is_the_difference_between_samples(self):
        idle = measure.idle_from_samples(" 20480   0:00.50", " 21504   0:00.62", 30)
        self.assertEqual(idle.rss_bytes, 21_504 * 1024)
        self.assertAlmostEqual(idle.cpu_s, 0.12)
        self.assertAlmostEqual(idle.cpu_percent, 0.4)

    def test_a_restarted_counter_never_gives_negative_use(self):
        idle = measure.idle_from_samples("100 0:05.00", "100 0:01.00", 10)
        self.assertEqual(idle.cpu_s, 0.0)


class EnergyTests(unittest.TestCase):
    def test_reads_the_last_sample_for_the_process(self):
        report = """Processes: 512 total
PID    POWER
4242   7.3

Processes: 513 total
PID    POWER
4242   0.4
"""
        self.assertEqual(measure.parse_top_power(report, 4242), 0.4)
        self.assertIsNone(measure.parse_top_power(report, 99))
        self.assertIsNone(measure.parse_top_power("PID POWER\n4242 n/a\n", 4242))


class SummaryTests(unittest.TestCase):
    def test_median_of_each_figure(self):
        runs = [
            measure.Usage(1.0, 0.1, 0.0, 100, 1000, None),
            measure.Usage(3.0, 0.3, 0.1, 300, None, 50),
            measure.Usage(2.0, 0.2, 0.0, 200, 3000, 70),
        ]
        middle = measure.median_usage(runs)
        self.assertEqual((middle.wall_s, middle.user_s, middle.peak_rss_bytes), (2.0, 0.2, 200))
        self.assertEqual(middle.instructions, 2000)
        self.assertEqual(middle.peak_footprint_bytes, 60)
        with self.assertRaises(ValueError):
            measure.median_usage([])

    def test_ratios_and_sizes_read_naturally(self):
        self.assertEqual(measure.ratio(10, 32), "3.2× less")
        self.assertEqual(measure.ratio(20, 10), "2.0× more")
        self.assertEqual(measure.ratio(None, 10), "–")
        self.assertEqual(measure.ratio(0, 10), "too little to measure")
        self.assertEqual(measure.seconds(0.004), "4 ms")
        self.assertEqual(measure.seconds(0), "under 10 ms")
        self.assertEqual(measure.seconds(2.5), "2.50 s")
        self.assertEqual(measure.megabytes(15 * 1024 * 1024), "15.0 MB")
        self.assertEqual(measure.megabytes(None), "–")


if __name__ == "__main__":
    unittest.main()
