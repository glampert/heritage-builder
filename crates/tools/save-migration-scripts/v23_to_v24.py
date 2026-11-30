#!/usr/bin/env python3
"""
Migrates Heritage Builder save files from v23 to v24.

v24 (docs/plans/defence.md, Phase 6: water defences and bridges):
- a raid can come by water: each scheduled raid (`sim.defence.scheduled`) gains `by_water`, false;
- each raid under way (`sim.defence.under_way`) gains `by_water` (false), `boats` (none),
  `launched` (its raiders that came in so far, as `spawned`) and `boats_sunk` (0);
- each raid in the log (`sim.defence.log`) gains `by_water` (false) and `boats_sunk` (0).
`save_version` is bumped to 24.

Usage:
    python3 crates/tools/save-migration-scripts/v23_to_v24.py [save.json ...]

With no arguments, migrates every saves/*.json. Files are rewritten in place.
The migration is idempotent: a v24 save is skipped. A save older than v23 is
rejected with a message to run the earlier scripts first.
"""
import glob
import json
import os
import sys

FROM_VERSION = 23
CURRENT_VERSION = 24


def migrate(data):
    sim = data.get("sim")
    if not isinstance(sim, dict):
        raise ValueError("save has no `sim` object")
    defence = sim.get("defence")
    if not isinstance(defence, dict):
        raise ValueError("save's sim has no `defence` object")

    counts = {"scheduled": 0, "under_way": 0, "log": 0}
    for raid in defence.get("scheduled", []):
        if "by_water" not in raid:
            raid["by_water"] = False
            counts["scheduled"] += 1
    for raid in defence.get("under_way", []):
        if "by_water" not in raid:
            raid["by_water"] = False
            raid["boats"] = []
            raid["launched"] = raid.get("spawned", 0)
            raid["boats_sunk"] = 0
            counts["under_way"] += 1
    for record in defence.get("log", []):
        if "by_water" not in record:
            record["by_water"] = False
            record["boats_sunk"] = 0
            counts["log"] += 1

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
