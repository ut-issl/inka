#!/usr/bin/env python3
"""Check that the application opened directly is served as it was deployed.

    python3 scripts/app_served.py https://app.inka-project.org

`.github/workflows/app-deploy.yaml` runs it after the deploy. It asks the
origin itself, so that what is checked is what a browser is given, not what
the build put in a directory:

- `/` is answered with every header `app/_headers` gives `/*`, among them
  the Content-Security-Policy, each with the value of the file;
- `/app-config.json` is answered with the settings of `app/app-config.json`,
  with the headers of `/*` and its own;
- `/issuer-keys` is answered with `crate/inka-core/issuer-keys`, the keys
  the core in the bundle was built with, with the headers of `/*` and its
  own.

A deploy takes a moment to be served everywhere, so a check that fails is
made again, for up to a minute. It exits 0 when all three hold and 1 with
what differs when they do not.
"""

from __future__ import annotations

import json
import sys
import time
import urllib.error
import urllib.request
from collections.abc import Callable
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# What `fetch` gives: the status, the headers with lower-case names, the body.
Answer = tuple[int, dict[str, str], bytes]


def rules_of(text: str) -> dict[str, dict[str, str]]:
    """The headers `_headers` gives each path: a path on a line of its own, its headers indented below it."""
    rules: dict[str, dict[str, str]] = {}
    path: str | None = None
    for line in text.splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if not line[0].isspace():
            path = line.strip()
            rules[path] = {}
            continue
        if path is None or ":" not in line:
            raise ValueError(f"_headers: a header outside a path, or without a colon: {line!r}")
        name, value = line.split(":", 1)
        rules[path][name.strip().lower()] = value.strip()
    return rules


def headers_differ(wanted: dict[str, str], got: dict[str, str], where: str) -> list[str]:
    """What of `wanted` the answer for `where` lacks or gives another value for."""
    problems = []
    for name, value in wanted.items():
        if name not in got:
            problems.append(f"{where}: no {name} header")
        elif got[name].strip() != value:
            problems.append(f"{where}: {name} is {got[name]!r}, not {value!r}")
    return problems


def check(origin: str, app: Path, keys: Path, fetch: Callable[[str], Answer]) -> list[str]:
    """What the origin serves otherwise than the files say; nothing when it is served as deployed."""
    rules = rules_of((app / "_headers").read_text())
    every = rules.get("/*", {})
    if "content-security-policy" not in every:
        return ["app/_headers gives /* no Content-Security-Policy"]
    problems: list[str] = []

    status, headers, _ = fetch(f"{origin}/")
    if status != 200:
        problems.append(f"/: answered {status}")
    problems += headers_differ(every, headers, "/")

    status, headers, body = fetch(f"{origin}/app-config.json")
    if status != 200:
        problems.append(f"/app-config.json: answered {status}")
    else:
        try:
            served = json.loads(body)
        except ValueError:
            served = None
        if served != json.loads((app / "app-config.json").read_text()):
            problems.append("/app-config.json: not the settings of app/app-config.json")
    problems += headers_differ({**every, **rules.get("/app-config.json", {})}, headers, "/app-config.json")

    status, headers, body = fetch(f"{origin}/issuer-keys")
    if status != 200:
        problems.append(f"/issuer-keys: answered {status}")
    elif body != keys.read_bytes():
        problems.append("/issuer-keys: not crate/inka-core/issuer-keys")
    problems += headers_differ({**every, **rules.get("/issuer-keys", {})}, headers, "/issuer-keys")
    return problems


def fetch(url: str) -> Answer:
    """Asks `url`, without a cache in between where the origin allows it."""
    request = urllib.request.Request(url, headers={"Cache-Control": "no-cache", "User-Agent": "inka-app-deploy"})
    try:
        with urllib.request.urlopen(request, timeout=20) as answer:  # noqa: S310 (an https origin given by the workflow)
            return answer.status, {name.lower(): value for name, value in answer.headers.items()}, answer.read()
    except urllib.error.HTTPError as error:
        return error.code, {name.lower(): value for name, value in error.headers.items()}, b""


def main(argv: list[str]) -> int:
    if len(argv) != 2 or not argv[1].startswith("https://"):
        print(__doc__, file=sys.stderr)
        return 2
    origin = argv[1].rstrip("/")
    problems: list[str] = []
    for attempt in range(6):
        if attempt:
            time.sleep(10)
        try:
            problems = check(origin, ROOT / "app", ROOT / "crate" / "inka-core" / "issuer-keys", fetch)
        except (OSError, ValueError) as error:
            problems = [f"{origin} could not be checked: {error}"]
        if not problems:
            print(f"{origin} is served with the headers of app/_headers, its settings and its issuer keys")
            return 0
    for problem in problems:
        print(f"::error title=App deploy::{problem}")
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
