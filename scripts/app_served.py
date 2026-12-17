#!/usr/bin/env python3
"""Check that the application opened directly is served as it was deployed.

    python3 scripts/app_served.py https://app.inka-project.org https://issuer.inka-project.org/issuer-key

`.github/workflows/app-deploy.yaml` runs it after the deploy. It asks the
origin itself, so that what is checked is what a browser is given, not what
the build put in a directory:

- `/` is answered with every header `app/_headers` gives `/*`, among them
  the Content-Security-Policy, each with the value of the file;
- `/app-config.json` is answered with the settings of `app/app-config.json`,
  with the headers of `/*` and its own;
- `/issuer-keys` is answered with `crate/inka-core/issuer-keys`, the keys
  the core in the bundle was built with, with the headers of `/*` and its
  own;
- those keys list the key the issuer signs with now, by its
  `GET /issuer-key`: a core built without it refuses the certificates the
  issuer gives. An issuer that cannot be asked, or names no key, fails this.

Nothing here refuses a deploy: it has happened. A deploy takes a moment to
be served everywhere, so a check that fails is made again, for up to a
minute in all: the minute covers the requests and the waits between them, a
request is given no longer than what is left of it, and none is made once it
is over. It exits 0 when all four hold and 1 with what differs when they do
not.
"""

from __future__ import annotations

import json
import signal
import sys
import time
import urllib.error
import urllib.request
from collections.abc import Callable
from pathlib import Path

import issuer_keys

ROOT = Path(__file__).resolve().parent.parent

# What `fetch` gives: the status, the headers with lower-case names, the body.
Answer = tuple[int, dict[str, str], bytes]

# For how long, in seconds, the origin is asked in all, the waits included.
LIMIT = 60.0
# How long is waited before the origin is asked again.
PAUSE = 10.0
# The longest one request is given, when that much of the limit is left.
REQUEST = 20.0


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


def check(origin: str, issuer: str, app: Path, keys: Path, fetch: Callable[[str], Answer]) -> list[str]:
    """
    What the origin serves otherwise than the files say, or without the key
    the issuer at `issuer` (its `GET /issuer-key`) signs with; nothing when
    it is served as deployed and trusts the issuer.
    """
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
    served_keys = body.decode(errors="replace") if status == 200 else ""

    try:
        status, _, answer = fetch(issuer)
    except OSError as error:
        problems.append(f"{issuer}: the issuer could not be asked which key it signs with: {error}")
        return problems
    if status != 200:
        problems.append(f"{issuer}: answered {status}")
        return problems
    listed, message = issuer_keys.lists_current(served_keys, answer.decode(errors="replace"))
    if not listed:
        problems.append(f"/issuer-keys: {message}")
    return problems


def fetch(url: str, within: float = REQUEST) -> Answer:
    """Asks `url`, without a cache in between where the origin allows it, waiting `within` seconds at most for it."""
    request = urllib.request.Request(url, headers={"Cache-Control": "no-cache", "User-Agent": "inka-app-deploy"})
    try:
        with urllib.request.urlopen(request, timeout=within) as answer:  # noqa: S310 (an https origin given by the workflow)
            return answer.status, {name.lower(): value for name, value in answer.headers.items()}, answer.read()
    except urllib.error.HTTPError as error:
        return error.code, {name.lower(): value for name, value in error.headers.items()}, b""


def until_served(
    once: Callable[[Callable[[str], Answer]], list[str]],
    ask: Callable[[str, float], Answer],
    clock: Callable[[], float],
    sleep: Callable[[float], None],
    limit: float = LIMIT,
) -> list[str]:
    """
    What `once` still finds wrong when `limit` seconds are over, or nothing
    as soon as it finds nothing. `once` is given the way to ask an address;
    each request is given what is left of the limit and [`REQUEST`] at most,
    and fails without being made when nothing is left. Between two tries
    [`PAUSE`] is waited, and no try is begun that the limit leaves no time
    for.
    """
    deadline = clock() + limit

    def within(url: str) -> Answer:
        left = deadline - clock()
        if left <= 0:
            raise TimeoutError("the time to check what is served is over")
        return ask(url, min(REQUEST, left))

    while True:
        try:
            problems = once(within)
        except (OSError, ValueError) as error:
            problems = [f"what is served could not be checked: {error}"]
        if not problems or deadline - clock() <= PAUSE:
            return problems
        sleep(PAUSE)


def main(argv: list[str]) -> int:
    if len(argv) != 3 or not all(given.startswith("https://") for given in argv[1:]):
        print(__doc__, file=sys.stderr)
        return 2
    origin = argv[1].rstrip("/")

    # A request's timeout bounds each wait for the network, not an answer that
    # trickles in: the limit holds for that too, where the system has alarms.
    def over(_signal: int, _frame: object) -> None:
        raise TimeoutError("the time to check what is served is over")

    if hasattr(signal, "SIGALRM"):
        signal.signal(signal.SIGALRM, over)
        signal.alarm(int(LIMIT))

    problems = until_served(
        lambda ask: check(origin, argv[2], ROOT / "app", ROOT / "crate" / "inka-core" / "issuer-keys", ask),
        fetch,
        time.monotonic,
        time.sleep,
    )
    if hasattr(signal, "SIGALRM"):
        signal.alarm(0)
    if not problems:
        print(
            f"{origin} is served with the headers of app/_headers, its settings and its issuer keys, "
            "which list the key the issuer signs with"
        )
        return 0
    for problem in problems:
        print(f"::error title=App deploy::{problem}")
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
