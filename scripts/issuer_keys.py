#!/usr/bin/env python3
"""Ask whether a file of issuer keys lists a key.

    python3 scripts/issuer_keys.py lists "ssh-ed25519 AAAA..." < issuer-keys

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
"""

from __future__ import annotations

import sys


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


def main(argv: list[str]) -> int:
    if len(argv) != 3 or argv[1] != "lists":
        print(__doc__, file=sys.stderr)
        return 2
    return 0 if lists(sys.stdin.read(), argv[2]) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
