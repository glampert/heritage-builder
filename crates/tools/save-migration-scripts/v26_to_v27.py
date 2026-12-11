#!/usr/bin/env python3
"""
Migrates Heritage Builder save files from v26 to v27.

v27 (docs/plans/missions-1-5.md, Phase 6: a festival's costs taken as it's planned):
- a planned festival (`sim.faith.plan`, when the save has one) gains what was taken for it
  (`paid`): null, so a plan made before v27 pays as it's held, as it did.
`save_version` is bumped to 27.

Usage:
    python3 crates/tools/save-migration-scripts/v26_to_v27.py [save.json ...]

With no arguments, migrates every saves/*.json. Files are rewritten in place.
The migration is idempotent: a v27 save is skipped. A save older than v26 is
rejected with a message to run the earlier scripts first.
"""
import glob
import json
import os
import sys

FROM_VERSION = 26
CURRENT_VERSION = 27


def migrate(data):
    plan = data.get("sim", {}).get("faith", {}).get("plan")
    added = isinstance(plan, dict) and "paid" not in plan
    if added:
        plan["paid"] = None

    data["save_version"] = CURRENT_VERSION
    return {"plans": int(added)}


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
