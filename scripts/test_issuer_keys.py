"""Tests for scripts/issuer_keys.py, and for the use the workflow that changes
the issuer keys makes of it.

Run with `python3 -m unittest discover -s scripts`.
"""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

import issuer_keys

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "issuer_keys.py"
WORKFLOW = ROOT / ".github" / "workflows" / "issuer-keys.yaml"
APP_DEPLOY = ROOT / ".github" / "workflows" / "app-deploy.yaml"

OLD = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOldOldOldOldOldOldOldOldOldOldOldOldOldOldOldO"
NEXT = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINextNextNextNextNextNextNextNextNextNextNextN"

KEYS = f"""\
# The issuer keys inka trusts.

{OLD} issuer-2026
"""


class Lists(unittest.TestCase):
    def test_a_key_of_the_file_is_listed_with_or_without_its_comment(self) -> None:
        self.assertTrue(issuer_keys.lists(KEYS, OLD))
        self.assertTrue(issuer_keys.lists(KEYS, f"{OLD} another comment"))

    def test_a_key_the_file_lacks_is_not_listed(self) -> None:
        self.assertFalse(issuer_keys.lists(KEYS, NEXT))
        self.assertTrue(issuer_keys.lists(f"{KEYS}{NEXT}\n", NEXT))

    def test_a_key_in_a_comment_line_is_not_listed(self) -> None:
        self.assertFalse(issuer_keys.lists(f"{KEYS}# {NEXT}\n", NEXT))

    def test_a_key_is_listed_whole_and_not_by_a_part_of_it(self) -> None:
        self.assertFalse(issuer_keys.lists(KEYS, OLD[:-4]))
        self.assertFalse(issuer_keys.lists(KEYS, OLD.replace("ssh-ed25519", "ssh-rsa")))

    def test_what_is_not_a_key_is_never_listed(self) -> None:
        for asked in ("", "   ", "ssh-ed25519", "# a comment"):
            self.assertFalse(issuer_keys.lists(f"{KEYS}\nssh-ed25519\n", asked), asked)

    def test_a_page_that_is_not_a_file_of_keys_lists_nothing(self) -> None:
        self.assertFalse(issuer_keys.lists("<!doctype html><title>inka</title>", NEXT))
        self.assertFalse(issuer_keys.lists("", NEXT))


class CommandLine(unittest.TestCase):
    def run_lists(self, text: str, key: str) -> int:
        return subprocess.run(
            [sys.executable, str(SCRIPT), "lists", key], input=text, text=True, capture_output=True, check=False
        ).returncode

    def test_exits_zero_only_when_the_key_is_listed(self) -> None:
        self.assertEqual(self.run_lists(KEYS, OLD), 0)
        self.assertEqual(self.run_lists(KEYS, NEXT), 1)

    def test_any_other_use_is_refused(self) -> None:
        done = subprocess.run([sys.executable, str(SCRIPT)], input="", text=True, capture_output=True, check=False)
        self.assertEqual(done.returncode, 2)


def case_of(workflow: str, operation: str) -> str:
    """The lines of the `case` branch of `operation` in the workflow's script."""
    lines = workflow.splitlines()
    start = next(i for i, line in enumerate(lines) if line.strip() == f"{operation})")
    end = next(i for i in range(start, len(lines)) if lines[i].strip() == ";;")
    return "\n".join(lines[start:end])


class Promotion(unittest.TestCase):
    """A key is promoted only once the latest release and the application both list it."""

    def setUp(self) -> None:
        self.workflow = WORKFLOW.read_text()
        self.promote = case_of(self.workflow, "promote")

    def test_promote_asks_the_release_and_the_application_before_it_changes_anything(self) -> None:
        asked = [i for i, line in enumerate(self.promote.splitlines()) if "scripts/issuer_keys.py lists" in line]
        self.assertEqual(len(asked), 2)
        self.assertIn('"${APP_ISSUER_KEYS}"', self.promote)
        first_put = next(i for i, line in enumerate(self.promote.splitlines()) if "| put" in line)
        self.assertLess(max(asked), first_put)

    def test_a_failure_to_read_the_application_refuses_the_promotion(self) -> None:
        served = next(line for line in self.promote.splitlines() if "curl" in line)
        self.assertIn("--fail", served)
        self.assertIn("--max-time", served)

    def test_no_input_skips_the_check_of_the_application(self) -> None:
        inputs = self.workflow.split("permissions: {}")[0]
        self.assertNotIn("skip", inputs.lower())
        self.assertNotIn("inputs.", self.promote)

    def test_an_emergency_does_not_wait_for_the_application(self) -> None:
        emergency = case_of(self.workflow, "emergency")
        self.assertNotIn("issuer_keys.py", emergency)
        self.assertNotIn("APP_ISSUER_KEYS", emergency)

    def test_the_application_serves_the_keys_its_core_was_built_with(self) -> None:
        deploy = APP_DEPLOY.read_text()
        self.assertIn("cp ../crate/inka-core/issuer-keys public/issuer-keys", deploy)
        self.assertIn("https://app.inka-project.org/issuer-keys", self.workflow)


if __name__ == "__main__":
    unittest.main()
