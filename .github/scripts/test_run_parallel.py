import io
import os
import sys
import time
import unittest
from unittest import mock

from run_parallel import main, parse_task, run_parallel


class RunParallelTests(unittest.TestCase):
    def test_parse_task_valid_and_invalid(self):
        self.assertEqual(parse_task("Lint = echo ok"), ("Lint", "echo ok"))
        self.assertEqual(parse_task("Env=FOO=1 echo hi"), ("Env", "FOO=1 echo hi"))
        for bad in ["missing-equals", "=echo ok", "EmptyCmd=   "]:
            with self.subTest(raw=bad):
                with self.assertRaises(Exception):
                    parse_task(bad)

    def test_runs_tasks_concurrently_and_succeeds(self):
        buf = io.StringIO()
        py = sys.executable
        start = time.monotonic()
        rc = run_parallel(
            [
                ("A", f'"{py}" -c "import time; time.sleep(0.2); print(\'alpha\')"'),
                ("B", f'"{py}" -c "import time; time.sleep(0.2); print(\'beta\')"'),
            ],
            stream=buf,
        )
        elapsed = time.monotonic() - start
        output = buf.getvalue()
        self.assertEqual(rc, 0)
        self.assertLess(elapsed, 0.38, f"Expected concurrent execution, took {elapsed:.2f}s")
        self.assertIn("alpha", output)
        self.assertIn("beta", output)
        self.assertIn("2/2 passed", output)

    def test_reports_every_failure_without_hiding_others(self):
        buf = io.StringIO()
        py = sys.executable
        rc = run_parallel(
            [
                ("FirstFail", f'"{py}" -c "import sys; print(\'boom1\'); sys.exit(2)"'),
                ("Passing", f'"{py}" -c "print(\'still ran\')"'),
                ("SecondFail", f'"{py}" -c "import sys; print(\'boom2\'); sys.exit(3)"'),
            ],
            stream=buf,
        )
        output = buf.getvalue()
        self.assertEqual(rc, 1)
        self.assertIn("boom1", output)
        self.assertIn("still ran", output)
        self.assertIn("boom2", output)
        self.assertIn("1/3 passed", output)
        self.assertIn("FirstFail (exit 2)", output)
        self.assertIn("SecondFail (exit 3)", output)

    def test_github_actions_annotations(self):
        buf = io.StringIO()
        py = sys.executable
        with mock.patch.dict(os.environ, {"GITHUB_ACTIONS": "true"}):
            rc = run_parallel(
                [
                    ("Ok", f'"{py}" -c "print(\'hi\')"'),
                    ("Bad", f'"{py}" -c "import sys; sys.exit(1)"'),
                ],
                stream=buf,
            )
        output = buf.getvalue()
        self.assertEqual(rc, 1)
        self.assertIn("::group::Ok — PASS", output)
        self.assertIn("::group::Bad — FAIL (exit 1)", output)
        self.assertIn("::endgroup::", output)
        self.assertIn("::error::Bad failed with exit code 1", output)

    def test_cli_entry_point(self):
        py = sys.executable
        self.assertEqual(main(["--task", f'Ping="{py}" -c "print(1)"']), 0)


if __name__ == "__main__":
    unittest.main()
