#!/usr/bin/env python3
"""
Migrates Heritage Builder save files from v21 to v22.

v22 (docs/plans/defence.md, Phase 4: garrisons, fortresses and their militia):
- the simulation's defence (`sim.defence`) gains `garrisons` (each garrison's and fortress's
  militia, by its cell): none, since a v21 game has no garrisons.
`save_version` is bumped to 22.

Usage:
    python3 crates/tools/save-migration-scripts/v21_to_v22.py [save.json ...]

With no arguments, migrates every saves/*.json. Files are rewritten in place.
The migration is idempotent: a v22 save is skipped. A save older than v21 is
rejected with a message to run the earlier scripts first.
"""
import glob
import json
import os
import sys

FROM_VERSION = 21
CURRENT_VERSION = 22


def migrate(data):
    sim = data.get("sim")
    if not isinstance(sim, dict):
        raise ValueError("save has no `sim` object")
    defence = sim.get("defence")
    if not isinstance(defence, dict):
        raise ValueError("save's sim has no `defence` object")

    counts = {"garrisons": 0}
    if "garrisons" not in defence:
        defence["garrisons"] = []
        counts["garrisons"] = 1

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
