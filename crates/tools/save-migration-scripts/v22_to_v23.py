#!/usr/bin/env python3
"""
Migrates Heritage Builder save files from v22 to v23.

v23 (docs/plans/defence.md, Phase 5: ratings, goals, failure and the UI):
- the ratings' failure switches (`sim.ratings.fails_on`) gain `city_falls` (whether raiders
  destroying the palace lose the game): false, since no v22 game could be lost that way.
`save_version` is bumped to 23.

Usage:
    python3 crates/tools/save-migration-scripts/v22_to_v23.py [save.json ...]

With no arguments, migrates every saves/*.json. Files are rewritten in place.
The migration is idempotent: a v23 save is skipped. A save older than v22 is
rejected with a message to run the earlier scripts first.
"""
import glob
import json
import os
import sys

FROM_VERSION = 22
CURRENT_VERSION = 23


def migrate(data):
    sim = data.get("sim")
    if not isinstance(sim, dict):
        raise ValueError("save has no `sim` object")
    ratings = sim.get("ratings")
    if not isinstance(ratings, dict):
        raise ValueError("save's sim has no `ratings` object")
    fails_on = ratings.get("fails_on")
    if not isinstance(fails_on, dict):
        raise ValueError("save's ratings have no `fails_on` object")

    counts = {"city_falls": 0}
    if "city_falls" not in fails_on:
        fails_on["city_falls"] = False
        counts["city_falls"] = 1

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
