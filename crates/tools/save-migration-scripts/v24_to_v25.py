#!/usr/bin/env python3
"""
Migrates Heritage Builder save files from v24 to v25.

v25 (docs/plans/monuments.md, Phase 0: monuments' data and state):
- the simulation gains its monuments (`sim.monuments`): none offered and none placed, since only a
  mission's start offers them.
`save_version` is bumped to 25.

Usage:
    python3 crates/tools/save-migration-scripts/v24_to_v25.py [save.json ...]

With no arguments, migrates every saves/*.json. Files are rewritten in place.
The migration is idempotent: a v25 save is skipped. A save older than v24 is
rejected with a message to run the earlier scripts first.
"""
import glob
import json
import os
import sys

FROM_VERSION = 24
CURRENT_VERSION = 25


def migrate(data):
    sim = data.get("sim")
    if not isinstance(sim, dict):
        raise ValueError("save has no `sim` object")

    added = "monuments" not in sim
    if added:
        sim["monuments"] = {"offered": [], "placed": []}

    data["save_version"] = CURRENT_VERSION
    return {"monuments": int(added)}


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
