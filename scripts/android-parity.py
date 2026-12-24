#!/usr/bin/env python3
"""Count the rows of .docs/android-parity.md by status, and reject malformed ones."""

import collections
import pathlib
import sys

STATUSES = ["done", "stage 1", "stage 2", "stage 3", "n/a"]
path = pathlib.Path(__file__).resolve().parent.parent / ".docs" / "android-parity.md"

counts = collections.Counter()
section = None
for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
    if line.startswith("## "):
        section = line[3:]
    if section is None or not line.startswith("| ") or line.startswith("| Feature |"):
        continue
    cells = [cell.strip() for cell in line.strip("|").split("|")]
    if len(cells) != 3 or cells[1] not in STATUSES:
        sys.exit(f"{path.name}:{number}: not `| feature | status | note |`")
    if cells[1] == "n/a" and not cells[2]:
        sys.exit(f"{path.name}:{number}: `n/a` needs its reason")
    counts[cells[1]] += 1

for status in STATUSES:
    print(f"{status:8} {counts[status]:3}")
print(f"{'total':8} {sum(counts.values()):3}")
