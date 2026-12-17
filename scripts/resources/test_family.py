import unittest

import family

TABLE = """    1     0   9000   1:00.00 /sbin/launchd
  500     1  20480   0:00.50 /Applications/Downie 4.app/Contents/MacOS/Downie 4
  501   500   4096   0:00.10 /Applications/Downie 4.app/Contents/Helpers/helper
  502   501   1024   0:00.01 /opt/homebrew/bin/ffmpeg
  600     1   2048   0:00.00 /usr/bin/other
"""


class TableTests(unittest.TestCase):
    def test_reads_ps_rows_with_spaces_in_the_path(self):
        table = family.parse_table(TABLE)
        self.assertEqual(table[500].command, "/Applications/Downie 4.app/Contents/MacOS/Downie 4")
        self.assertEqual(table[501].ppid, 500)
        self.assertEqual(table[500].rss_bytes, 20_480 * 1024)
        self.assertAlmostEqual(table[1].cpu_s, 60.0)

    def test_skips_lines_that_are_not_rows(self):
        self.assertEqual(family.parse_table("\nnot a row\n  7  1  x  0:00.00 /bin/a\n"), {})


class FamilyTests(unittest.TestCase):
    def test_a_program_and_everything_it_started(self):
        table = family.parse_table(TABLE)
        self.assertEqual(family.family(table, [500]), {500, 501, 502})
        self.assertEqual(family.family(table, [600]), {600})
        self.assertEqual(family.family(table, [999]), set())

    def test_finds_an_app_by_its_folder(self):
        table = family.parse_table(TABLE)
        self.assertEqual(family.inside(table, "/Applications/Downie 4.app"), {500, 501})
        # A folder that merely starts the same way is another app.
        self.assertEqual(family.inside(table, "/Applications/Downie"), set())


class IdleTests(unittest.TestCase):
    def test_adds_up_memory_and_the_cpu_used_between_samples(self):
        first = family.parse_table(TABLE)
        last = family.parse_table(TABLE.replace("0:00.50", "0:00.62").replace(
            "  502   501   1024   0:00.01", "  503   501   1024   0:00.03"))
        idle = family.idle(first, last, family.family(last, [500]), 30, energy=0.4)
        self.assertEqual(idle.processes, 3)
        self.assertEqual(idle.rss_bytes, (20_480 + 4096 + 1024) * 1024)
        self.assertEqual(idle.largest_rss_bytes, 20_480 * 1024)
        # 0.12 s more in the app, and a new process that used 0.03 s.
        self.assertAlmostEqual(idle.cpu_s, 0.15)
        self.assertEqual(idle.energy_impact, 0.4)

    def test_a_restarted_counter_never_gives_negative_use(self):
        first = family.parse_table("  5  1  100  0:05.00 /bin/a\n")
        last = family.parse_table("  5  1  100  0:01.00 /bin/a\n")
        self.assertEqual(family.idle(first, last, {5}, 10).cpu_s, 0.0)


class WatchedTests(unittest.TestCase):
    def test_leaves_out_processes_that_turned_out_not_to_belong(self):
        first = family.parse_table(TABLE)
        watched = family.Watched(first, first, {500, 501, 600}, 30.0, {500: 0.4, 600: 2.0})
        idle = watched.idle(leave_out={600})
        self.assertEqual(idle.processes, 2)
        self.assertEqual(idle.rss_bytes, (20_480 + 4096) * 1024)
        self.assertAlmostEqual(idle.energy_impact, 0.4)
        self.assertIsNone(family.Watched(first, first, {500}, 30.0, None).idle().energy_impact)


class SystemHelperTests(unittest.TestCase):
    def test_new_system_services_are_candidates(self):
        before = family.parse_table(TABLE)
        now = family.parse_table(TABLE + """  700     1  81456   0:00.20 /System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent
  701   500   1000   0:00.00 /System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/x.xpc/Contents/MacOS/x
  702     1   1000   0:00.00 /usr/libexec/somethingd
""")
        # Started by launchd from a system XPC service, and new since `before`.
        self.assertEqual(family.new_system_helpers(before, now), {700})
        self.assertEqual(family.new_system_helpers(now, now), set())


class EnergyTests(unittest.TestCase):
    REPORT = """Processes: 512 total
PID    POWER
500    7.3
501    2.0

Processes: 513 total
PID    POWER
500    0.4
501    0.1
"""

    def test_adds_up_the_second_sample(self):
        self.assertAlmostEqual(family.energy(self.REPORT, {500, 501}), 0.5)
        self.assertAlmostEqual(family.energy(self.REPORT, {500}), 0.4)
        self.assertEqual(family.power_by_process(self.REPORT, {500, 501, 99}), {500: 0.4, 501: 0.1})

    def test_a_missing_second_sample_is_not_read_as_zero(self):
        # The first sample always reads 0.0; an exited process has no second.
        self.assertIsNone(family.energy(self.REPORT, {99}))
        self.assertIsNone(family.energy("PID POWER\n5 0.0\n\nPID POWER\n", {5}))
        self.assertIsNone(family.energy("PID POWER\n5 0.0\n", {5}))
        self.assertIsNone(family.energy("PID POWER\n5 0.0\nPID POWER\n5 n/a\n", {5}))


if __name__ == "__main__":
    unittest.main()
