"""Tests for scripts/app_served.py, against the repository's own `app/`.

Run with `python3 -m unittest discover -s scripts`. The origin is a stand-in
that answers as the files say, changed by each test in one respect.
"""

from __future__ import annotations

import json
import unittest
from pathlib import Path

import app_served

ROOT = Path(__file__).resolve().parent.parent
APP = ROOT / "app"
KEYS = ROOT / "crate" / "inka-core" / "issuer-keys"
ORIGIN = "https://app.example"
ISSUER = "https://issuer.example/issuer-key"
OTHER_KEY = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOtherOtherOtherOtherOtherOtherOtherOtherOtherO"


def current_key() -> str:
    """A key the repository's issuer keys list."""
    line = next(
        line for line in KEYS.read_text().splitlines() if line.strip() and not line.lstrip().startswith("#")
    )
    return " ".join(line.split()[:2])


def issuer_says(key: object) -> app_served.Answer:
    return 200, {}, json.dumps({"current": {"slot": "a", "public_key": key}}).encode()
DEPLOY = ROOT / ".github" / "workflows" / "app-deploy.yaml"


def as_deployed() -> dict[str, app_served.Answer]:
    """What the origin answers when it serves the files as they are."""
    rules = app_served.rules_of((APP / "_headers").read_text())
    every = rules["/*"]
    return {
        f"{ORIGIN}/": (200, dict(every), b"<!doctype html>"),
        f"{ORIGIN}/app-config.json": (
            200,
            {**every, **rules["/app-config.json"]},
            (APP / "app-config.json").read_bytes(),
        ),
        f"{ORIGIN}/issuer-keys": (200, {**every, **rules["/issuer-keys"]}, KEYS.read_bytes()),
        ISSUER: issuer_says(current_key()),
    }


def check(answers: dict[str, app_served.Answer]) -> list[str]:
    return app_served.check(ORIGIN, ISSUER, APP, KEYS, lambda url: answers[url])


class Rules(unittest.TestCase):
    def test_reads_the_headers_of_each_path_and_passes_over_comments(self) -> None:
        rules = app_served.rules_of("# every answer\n/*\n  X-One: a: b\n  X-Two: c\n\n/file\n  Cache-Control: no-store\n")
        self.assertEqual(rules, {"/*": {"x-one": "a: b", "x-two": "c"}, "/file": {"cache-control": "no-store"}})

    def test_the_application_gives_every_answer_a_content_security_policy(self) -> None:
        policy = app_served.rules_of((APP / "_headers").read_text())["/*"]["content-security-policy"]
        self.assertIn("default-src 'none'", policy)

    def test_a_header_outside_a_path_is_refused(self) -> None:
        with self.assertRaises(ValueError):
            app_served.rules_of("  X-One: a\n")


class Served(unittest.TestCase):
    def test_an_origin_that_serves_the_files_as_they_are_passes(self) -> None:
        self.assertEqual(check(as_deployed()), [])

    def test_a_page_without_the_policy_fails(self) -> None:
        answers = as_deployed()
        status, headers, body = answers[f"{ORIGIN}/"]
        del headers["content-security-policy"]
        answers[f"{ORIGIN}/"] = (status, headers, body)
        self.assertEqual(check(answers), ["/: no content-security-policy header"])

    def test_a_page_with_another_policy_fails(self) -> None:
        answers = as_deployed()
        status, headers, body = answers[f"{ORIGIN}/"]
        headers["content-security-policy"] = "default-src *"
        answers[f"{ORIGIN}/"] = (status, headers, body)
        problems = check(answers)
        self.assertEqual(len(problems), 1)
        self.assertIn("content-security-policy is 'default-src *'", problems[0])

    def test_every_header_of_the_file_is_asked_for_not_the_policy_alone(self) -> None:
        answers = as_deployed()
        status, headers, body = answers[f"{ORIGIN}/"]
        del headers["x-content-type-options"]
        answers[f"{ORIGIN}/"] = (status, headers, body)
        self.assertEqual(check(answers), ["/: no x-content-type-options header"])

    def test_settings_not_served_fail(self) -> None:
        answers = as_deployed()
        # The single-page fallback answers a file that is not there with the page.
        answers[f"{ORIGIN}/app-config.json"] = (200, answers[f"{ORIGIN}/"][1], b"<!doctype html>")
        problems = check(answers)
        self.assertIn("/app-config.json: not the settings of app/app-config.json", problems)
        self.assertIn("/app-config.json: no cache-control header", problems)

    def test_other_settings_fail(self) -> None:
        answers = as_deployed()
        status, headers, _ = answers[f"{ORIGIN}/app-config.json"]
        answers[f"{ORIGIN}/app-config.json"] = (status, headers, b'{"issuer": "https://issuer.example"}')
        self.assertEqual(check(answers), ["/app-config.json: not the settings of app/app-config.json"])

    def test_other_issuer_keys_fail(self) -> None:
        answers = as_deployed()
        status, headers, _ = answers[f"{ORIGIN}/issuer-keys"]
        answers[f"{ORIGIN}/issuer-keys"] = (status, headers, KEYS.read_bytes() + b"ssh-ed25519 AAAA another\n")
        self.assertEqual(check(answers), ["/issuer-keys: not crate/inka-core/issuer-keys"])

    def test_an_answer_that_is_not_a_success_fails(self) -> None:
        answers = as_deployed()
        answers[f"{ORIGIN}/"] = (503, {}, b"")
        self.assertIn("/: answered 503", check(answers))


class TrustsTheIssuer(unittest.TestCase):
    """What is served lists the key the issuer signs with now."""

    def test_keys_served_without_the_key_the_issuer_signs_with_fail(self) -> None:
        answers = as_deployed()
        answers[ISSUER] = issuer_says(OTHER_KEY)
        problems = check(answers)
        self.assertEqual(len(problems), 1)
        self.assertIn("do not list the key the issuer signs with", problems[0])
        self.assertIn(OTHER_KEY, problems[0])

    def test_an_issuer_that_names_no_key_fails(self) -> None:
        answers = as_deployed()
        answers[ISSUER] = (200, {}, b"{}")
        self.assertEqual(check(answers), ["/issuer-keys: The issuer did not name the key it signs with."])

    def test_an_issuer_that_does_not_answer_fails(self) -> None:
        answers = as_deployed()
        answers[ISSUER] = (503, {}, b"")
        self.assertEqual(check(answers), [f"{ISSUER}: answered 503"])

    def test_an_issuer_that_cannot_be_asked_fails_and_the_rest_is_still_said(self) -> None:
        answers = as_deployed()
        del answers[f"{ORIGIN}/"][1]["content-security-policy"]

        def fetch(url: str) -> app_served.Answer:
            if url == ISSUER:
                raise OSError("no route")
            return answers[url]

        problems = app_served.check(ORIGIN, ISSUER, APP, KEYS, fetch)
        self.assertEqual(problems[0], "/: no content-security-policy header")
        self.assertIn("the issuer could not be asked", problems[1])

    def test_keys_not_served_do_not_pass_for_trusting_the_issuer(self) -> None:
        answers = as_deployed()
        answers[f"{ORIGIN}/issuer-keys"] = (404, answers[f"{ORIGIN}/"][1], b"")
        problems = check(answers)
        self.assertIn("/issuer-keys: answered 404", problems)
        self.assertTrue(any("do not list the key the issuer signs with" in problem for problem in problems))


class World:
    """A clock that only requests and waits move, and an origin that takes `each` seconds to answer."""

    def __init__(self, answers: dict[str, app_served.Answer], each: float) -> None:
        self.answers = answers
        self.each = each
        self.now = 0.0
        self.asked: list[tuple[float, str, float]] = []
        self.waits: list[float] = []

    def clock(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.waits.append(seconds)
        self.now += seconds

    def ask(self, url: str, within: float) -> app_served.Answer:
        self.asked.append((self.now, url, within))
        if within < self.each:
            self.now += within
            raise TimeoutError("timed out")
        self.now += self.each
        return self.answers[url]

    def run(self) -> list[str]:
        return app_served.until_served(
            lambda ask: app_served.check(ORIGIN, ISSUER, APP, KEYS, ask), self.ask, self.clock, self.sleep
        )


class WithinAMinute(unittest.TestCase):
    """The check is over within its limit, the requests and the waits included."""

    def wrong(self) -> dict[str, app_served.Answer]:
        answers = as_deployed()
        del answers[f"{ORIGIN}/"][1]["content-security-policy"]
        return answers

    def test_slow_answers_that_stay_wrong_do_not_run_past_the_limit(self) -> None:
        world = World(self.wrong(), each=5.0)
        problems = world.run()
        self.assertEqual(problems, ["/: no content-security-policy header"])
        # Six tries of four requests of five seconds, with five waits, would be 170 seconds.
        self.assertLessEqual(world.now, app_served.LIMIT)
        self.assertEqual(len(world.asked), 8)

    def test_no_request_is_given_longer_than_what_is_left(self) -> None:
        world = World(self.wrong(), each=19.0)
        problems = world.run()
        self.assertLessEqual(world.now, app_served.LIMIT)
        for at, _url, within in world.asked:
            self.assertLessEqual(within, app_served.REQUEST)
            self.assertLessEqual(at + within, app_served.LIMIT + 1e-9)
        # The fourth request had three seconds left of the minute, and timed out.
        self.assertEqual([round(within) for _at, _url, within in world.asked], [20, 20, 20, 3])
        self.assertTrue(any("could not be asked" in problem for problem in problems), problems)

    def test_no_request_is_made_once_the_limit_is_over(self) -> None:
        world = World(self.wrong(), each=20.0)
        problems = world.run()
        # Three requests of twenty seconds use the minute up: the fourth, of the issuer, is not made.
        self.assertEqual(len(world.asked), 3)
        self.assertEqual(world.now, app_served.LIMIT)
        self.assertTrue(any("the time to check what is served is over" in problem for problem in problems), problems)

    def test_a_request_that_times_out_is_a_failure_of_the_check_and_ends_within_the_limit(self) -> None:
        world = World(self.wrong(), each=30.0)
        problems = world.run()
        self.assertEqual(problems, ["what is served could not be checked: timed out"])
        self.assertLessEqual(world.now, app_served.LIMIT)

    def test_a_deploy_that_is_served_a_moment_later_passes(self) -> None:
        wrong, right = self.wrong(), as_deployed()
        world = World(wrong, each=1.0)

        def sleep(seconds: float) -> None:
            World.sleep(world, seconds)
            world.answers = right

        world.sleep = sleep  # type: ignore[method-assign]
        self.assertEqual(world.run(), [])
        self.assertEqual(world.waits, [app_served.PAUSE])
        self.assertEqual(world.now, 4 + app_served.PAUSE + 4)

    def test_quick_answers_that_stay_wrong_are_asked_again_until_the_limit(self) -> None:
        world = World(self.wrong(), each=0.0)
        self.assertEqual(world.run(), ["/: no content-security-policy header"])
        self.assertEqual(world.waits, [app_served.PAUSE] * 5)
        self.assertEqual(len(world.asked), 6 * 4)
        self.assertLessEqual(world.now, app_served.LIMIT)


class Workflow(unittest.TestCase):
    def test_the_deploy_checks_what_is_served_after_it_deployed(self) -> None:
        lines = DEPLOY.read_text().splitlines()
        deploy = next(i for i, line in enumerate(lines) if '"${WRANGLER}" deploy' in line)
        checked = next(i for i, line in enumerate(lines) if "scripts/app_served.py https://app.inka-project.org" in line)
        self.assertLess(deploy, checked)
        self.assertIn("https://issuer.inka-project.org/issuer-key", lines[checked])

    def test_the_build_not_the_workflow_puts_the_headers_and_the_settings_beside_the_bundle(self) -> None:
        self.assertNotIn("cp _headers", DEPLOY.read_text())


if __name__ == "__main__":
    unittest.main()
