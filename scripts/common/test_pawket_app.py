"""Offline tests for the shared Pawket driver."""

import tempfile
import unittest
from pathlib import Path

from pawket_app import PawketApp, log_tail


class StartupFailureTests(unittest.TestCase):
    def test_a_program_that_exits_at_startup_reports_its_own_output(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            script = Path(directory) / "fake-pawket"
            script.write_text("#!/bin/sh\necho 'error: cannot open state folder' >&2\nexit 3\n")
            script.chmod(0o755)
            app = PawketApp(str(script), [], directory, startup_timeout=10.0)
            try:
                with self.assertRaises(RuntimeError) as raised:
                    app.start()
            finally:
                app.close()
            self.assertIn("cannot open state folder", str(raised.exception))

    def test_the_tail_keeps_the_last_lines_and_names_an_empty_log(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "pawket.log"
            log.write_text("".join(f"line {n}\n" for n in range(30)))
            self.assertEqual(log_tail(log, 2), "line 28\nline 29")
            log.write_text("")
            self.assertEqual(log_tail(log), "(the log is empty)")
            self.assertIn("could not read", log_tail(Path(directory) / "missing.log"))


if __name__ == "__main__":
    unittest.main()
