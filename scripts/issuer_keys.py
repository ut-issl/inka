#!/usr/bin/env python3
"""Ask whether a file of issuer keys lists a key, or the key the issuer signs with.

    python3 scripts/issuer_keys.py lists "ssh-ed25519 AAAA..." < issuer-keys
    python3 scripts/issuer_keys.py lists-current https://issuer.inka-project.org/issuer-key < issuer-keys

The file is `crate/inka-core/issuer-keys` as a release ships it, or as the
application opened directly serves it at `/issuer-keys`: one OpenSSH public
key per line, with lines that start with `#` and blank lines passed over. A
key is its type and its base64 body; a comment after them is not part of it,
in the file or in the key asked about.

`lists` exits 0 when the key is listed and 1 when it is not, or when the key
asked about does not read as one. `.github/workflows/issuer-keys.yaml` asks
it before an issuer key is promoted, of the latest release and of the
application: the issuer does not sign with a key either of them does not
trust yet (docs/en/design/issuer.md, Replacing the issuer key).

`lists-current` asks the issuer, at the address of its `GET /issuer-key`,
which key it signs with now, and exits 0 when the file lists that key. It
exits 1 when the file does not, and also when the issuer cannot be asked or
does not name a current key: what cannot be checked is not passed.
`.github/workflows/app-deploy.yaml` asks it before it deploys, of the issuer
keys the bundle's core was built with, so that deploying an older build of
the application again cannot serve a core that refuses the certificates the
issuer gives.
"""

from __future__ import annotations

import json
import sys
import urllib.request


def key_of(line: str) -> str | None:
    """The key a line names, as `<type> <body>`; none for a comment, a blank line, or a line that names no key."""
    stripped = line.strip()
    if not stripped or stripped.startswith("#"):
        return None
    fields = stripped.split()
    if len(fields) < 2:
        return None
    return f"{fields[0]} {fields[1]}"


def lists(text: str, key: str) -> bool:
    """Whether the issuer keys in `text` list `key`."""
    wanted = key_of(key)
    if wanted is None:
        return False
    return any(key_of(line) == wanted for line in text.splitlines())


def current_of(answer: str) -> str | None:
    """The key the issuer signs with, from the answer of its `GET /issuer-key`; none when it names none."""
    try:
        state = json.loads(answer)
    except ValueError:
        return None
    if not isinstance(state, dict) or not isinstance(state.get("current"), dict):
        return None
    key = state["current"].get("public_key")
    return key_of(key) if isinstance(key, str) else None


def lists_current(text: str, answer: str) -> tuple[bool, str]:
    """Whether the issuer keys in `text` list the key the issuer's `answer` names as current, and what to say of it."""
    current = current_of(answer)
    if current is None:
        return False, "The issuer did not name the key it signs with."
    if not lists(text, current):
        return False, (
            f"These issuer keys do not list the key the issuer signs with, {current}: "
            "an application built with them would refuse the certificates the issuer gives."
        )
    return True, f"The issuer signs with {current}, which these issuer keys list."


def ask(url: str) -> str:
    """The answer of the issuer at `url`."""
    request = urllib.request.Request(url, headers={"User-Agent": "inka-app-deploy"})
    with urllib.request.urlopen(request, timeout=20) as answer:  # noqa: S310 (an https address given by the workflow)
        return answer.read().decode()


def main(argv: list[str]) -> int:
    if len(argv) == 3 and argv[1] == "lists":
        return 0 if lists(sys.stdin.read(), argv[2]) else 1
    if len(argv) == 3 and argv[1] == "lists-current" and argv[2].startswith("https://"):
        try:
            answer = ask(argv[2])
        except (OSError, ValueError) as error:
            print(f"::error title=Issuer keys::The issuer could not be asked which key it signs with: {error}")
            return 1
        listed, message = lists_current(sys.stdin.read(), answer)
        print(message if listed else f"::error title=Issuer keys::{message}")
        return 0 if listed else 1
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
