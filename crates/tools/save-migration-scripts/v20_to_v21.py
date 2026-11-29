#!/usr/bin/env python3
"""
Migrates Heritage Builder save files from v20 to v21.

v21 (docs/plans/defence.md, Phase 3: towers and the watchtower):
- the simulation's defence (`sim.defence`) gains `towers` (each tower's reload and tally, by its
  cell) and `arrows` (the arrows in flight): none, since a v20 game has no towers.
`save_version` is bumped to 21.

Usage:
    python3 crates/tools/save-migration-scripts/v20_to_v21.py [save.json ...]

With no arguments, migrates every saves/*.json. Files are rewritten in place.
The migration is idempotent: a v21 save is skipped. A save older than v20 is
rejected with a message to run the earlier scripts first.
"""
import glob
import json
import os
import sys

FROM_VERSION = 20
CURRENT_VERSION = 21


def migrate(data):
    sim = data.get("sim")
    if not isinstance(sim, dict):
        raise ValueError("save has no `sim` object")
    defence = sim.get("defence")
    if not isinstance(defence, dict):
        raise ValueError("save's sim has no `defence` object")

    counts = {"towers": 0, "arrows": 0}
    if "towers" not in defence:
        defence["towers"] = []
        counts["towers"] = 1
    if "arrows" not in defence:
        defence["arrows"] = []
        counts["arrows"] = 1

    data["save_version"] = CURRENT_VERSION
    return counts


def main(argv):
    paths = argv[1:]
    if not paths:
        here = os.path.dirname(os.path.abspath(__file__))
        saves_dir = os.path.join(here, "..", "..", "..", "saves")
        paths = sorted(glob.glob(os.path.join(saves_dir, "*.json")))

    if not paths:
        print("No save files found.")
        return

    for path in paths:
        with open(path) as f:
            data = json.load(f)

        version = data.get("save_version", 0)
        if version >= CURRENT_VERSION:
            print(f"skip (already v{version}): {path}")
            continue
        if version < FROM_VERSION:
            print(f"ERROR (v{version}, run the v{version}_to_v{version + 1}.py script first): {path}")
            continue

        try:
            counts = migrate(data)
        except ValueError as err:
            print(f"ERROR ({err}): {path}")
            continue

        with open(path, "w") as f:
            json.dump(data, f, indent=2)
            f.write("\n")
        print(f"migrated -> v{CURRENT_VERSION} ({counts}): {path}")


if __name__ == "__main__":
    main(sys.argv)
