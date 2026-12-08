#!/usr/bin/env python3
"""
Migrates Heritage Builder save files from v25 to v26.

v26 (docs/plans/missions-1-5.md, Phase 1: mission events):
- the campaign's progress (`campaign_progress`, when the save has one) gains the ids of the mission
  events fired so far (`events_fired`): none, so a mission under way sends its events from the start.
`save_version` is bumped to 26.

Usage:
    python3 crates/tools/save-migration-scripts/v25_to_v26.py [save.json ...]

With no arguments, migrates every saves/*.json. Files are rewritten in place.
The migration is idempotent: a v26 save is skipped. A save older than v25 is
rejected with a message to run the earlier scripts first.
"""
import glob
import json
import os
import sys

FROM_VERSION = 25
CURRENT_VERSION = 26


def migrate(data):
    progress = data.get("campaign_progress")
    added = isinstance(progress, dict) and "events_fired" not in progress
    if added:
        progress["events_fired"] = []

    data["save_version"] = CURRENT_VERSION
    return {"events_fired": int(added)}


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
