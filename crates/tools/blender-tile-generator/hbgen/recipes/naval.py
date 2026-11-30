"""Water defences (docs/plans/defence.md, §7 and Phase 6): the river stakes, and the raiders' boat.

River stakes are a 1x1 building that stands on open water: sharpened stakes driven slanting into
the river bed, their points out of the water, roped together, no ground (the engine draws the river
under them). Its variations are the same cluster cut differently, picked at random as it's placed.

The raiders' boat is a unit rendered as the trade ship is (trade.py): a long, low war boat with a
square sail on one mast, oars along each side, shields on its gunwale and raiders at the oars, in
the five facings the engine mirrors into eight, with a two-frame bob. It's modelled with its bow on +X
and turned to each facing; its frame is a 2x2 footprint's, as the ship's.
"""

import math

import bpy
from mathutils import Matrix

from .trade import SHIP_FACINGS


def _transform_all(B, matrix):
    bpy.context.view_layer.update()   # new objects' matrix_world holds their scale only after this
    for o in B.col.objects:
        o.matrix_world = matrix @ o.matrix_world


# ----------------------------------------------------------------------------
# River stakes
# ----------------------------------------------------------------------------

def _stake(B, x, y, lean, heading, h=0.48, r=0.04):
    """A sharpened stake from below the water up out of it, leaning `lean` degrees towards `heading`."""
    stake = B.cylinder("stake", 0, 0, -0.06, r, h, "stakeWood", verts=7, r2=r * 0.85)
    tip = B.cylinder("stake_tip", 0, 0, h - 0.06, r * 0.85, 0.1, "stakeTip", verts=7, r2=0.003)
    turn = Matrix.Translation((x, y, 0)) @ Matrix.Rotation(math.radians(heading), 4, 'Z') @ Matrix.Rotation(
        math.radians(lean), 4, 'Y')
    bpy.context.view_layer.update()
    for o in (stake, tip):
        o.matrix_world = turn @ o.matrix_world
    return stake


def build_river_stakes(B, **_):
    """1x1: two rows of sharpened stakes driven into the river bed across the cell, leaning downstream
    (+X) with their points well out of the water, roped together near the waterline, and a little foam
    round their feet."""
    B.M.wood("stakeWood", "6a4a2c", "4a3018", scale=12)
    B.M.flat("stakeTip", "d8c294", rough=0.8)
    B.M.flat("foam", "dfe8e4", rough=0.6)
    rng = B.rng
    rows = []
    for row_x, count in ((-0.2, 5), (0.12, 4)):
        row = []
        for k in range(count):
            y = -0.34 + (k + (0.5 if count == 4 else 0.0)) * 0.17 + rng.uniform(-0.02, 0.02)
            x = row_x + rng.uniform(-0.04, 0.04)
            row.append((x, y))
            _stake(B, x, y, lean=rng.uniform(24, 34), heading=rng.uniform(-12, 12), h=rng.uniform(0.42, 0.55))
        rows.append(row)
    for row in rows:
        for (x0, y0), (x1, y1) in zip(row, row[1:]):
            B.pole("lashing", (x0, y0, 0.08), (x1, y1, 0.08), 0.009, "rope", verts=5)
    for row in rows:
        for x, y in row:
            B.cylinder("foam", x, y, 0.0, 0.07, 0.006, "foam", verts=10)
    return 1


# ----------------------------------------------------------------------------
# The raiders' boat
# ----------------------------------------------------------------------------
# Its hull's sections, stern to bow: (x, half beam, gunwale height, bilge height). Long and low, both
# ends rising a little.
HULL = ((-0.7, 0.07, 0.16, 0.06), (-0.5, 0.16, 0.11, 0.02), (-0.15, 0.19, 0.1, 0.0), (0.2, 0.19, 0.1, 0.0),
        (0.5, 0.15, 0.11, 0.02), (0.72, 0.05, 0.17, 0.07))


def _boat_hull(B):
    import bmesh
    me = bpy.data.meshes.new("hull")
    bm = bmesh.new()
    rings = []
    for x, beam, deck, bilge in HULL:
        rings.append([bm.verts.new(p) for p in ((x, -beam, deck), (x, -beam * 0.8, bilge), (x, 0, -0.02),
                                                (x, beam * 0.8, bilge), (x, beam, deck))])
    for a, b in zip(rings, rings[1:]):
        for i in range(4):
            bm.faces.new((a[i], b[i], b[i + 1], a[i + 1]))
    bm.faces.new(rings[0][::-1])
    bm.faces.new(rings[-1])
    bm.to_mesh(me)
    bm.free()
    o = bpy.data.objects.new("hull", me)
    bpy.context.scene.collection.objects.link(o)
    B._add(o, "boatHull")
    for (x0, b0, d0, _), (x1, b1, d1, _) in zip(HULL, HULL[1:]):
        B.box("floor", (x0 + x1) / 2, 0, min(d0, d1) - 0.06, x1 - x0, min(b0, b1) * 1.7, 0.015, "woodDark")
        for s in (-1, 1):
            B.pole("gunwale", (x0, s * b0, d0), (x1, s * b1, d1), 0.012, "woodDark", verts=6)


def _rower(B, x, s):
    """A raider at his oar on side `s`: a seated body, a head in a dark wrap, and the oar out over the
    water."""
    y = s * 0.08
    B.box("rower_body", x, y, 0.06, 0.07, 0.07, 0.1, "raiderCloth")
    B.cylinder("rower_head", x, y, 0.16, 0.028, 0.05, "skin", verts=8)
    B.cylinder("rower_wrap", x, y, 0.19, 0.03, 0.02, "raiderWrap", verts=8)
    B.pole("oar", (x - 0.02, y, 0.14), (x + 0.06, s * 0.42, -0.01), 0.008, "wood", verts=5)
    B.box("oar_blade", x + 0.06, s * 0.42, -0.02, 0.05, 0.02, 0.03, "wood")


def build_raider_boat(B, facing="se", bob=0, **_):
    """A raiders' war boat: a long, low dark hull, a square red-brown sail on one mast, round shields on
    its gunwale, three raiders a side at the oars and one at the steering oar. `facing` as the trade
    ship's; `bob` 1 lifts it a little, the second frame of its idle and its rowing."""
    if facing not in SHIP_FACINGS:
        raise ValueError(f"boat facing must be one of {sorted(SHIP_FACINGS)}, got {facing!r}")
    B.M.wood("boatHull", "3e2a18", "2a1c10", scale=10)
    B.M.noise("boatSail", "7a3022", "5c2418", scale=6, bump_s=0.2)
    B.M.flat("shield", "b08a3c", rough=0.6)
    B.M.flat("shieldBoss", "3a3a3a", rough=0.5)
    B.M.flat("raiderCloth", "4a4e5a", rough=0.8)
    B.M.flat("raiderWrap", "2a2420", rough=0.8)
    B.M.flat("skin", "a87550", rough=0.7)

    _boat_hull(B)
    for x in (-0.3, 0.0, 0.3):
        for s in (-1, 1):
            _rower(B, x, s)
    # The steersman at the stern with his steering oar.
    B.box("steer_body", -0.55, 0, 0.08, 0.07, 0.07, 0.12, "raiderCloth")
    B.cylinder("steer_head", -0.55, 0, 0.2, 0.028, 0.05, "skin", verts=8)
    B.pole("steering_oar", (-0.58, 0.05, 0.18), (-0.78, 0.12, -0.02), 0.01, "wood", verts=5)
    # Shields along each gunwale.
    for x in (-0.38, -0.15, 0.08, 0.31):
        for s in (-1, 1):
            B.cylinder("shield", x, s * 0.19, 0.11, 0.045, 0.012, "shield", verts=12, axis='Y')
            B.cylinder("shield_boss", x, s * 0.2, 0.135, 0.012, 0.008, "shieldBoss", verts=8, axis='Y')
    # The mast and its square sail across the hull.
    B.cylinder("mast", 0.12, 0, 0.05, 0.016, 0.62, "woodDark", verts=8)
    B.box("yard", 0.12, 0, 0.62, 0.02, 0.48, 0.018, "woodDark")
    B.box("sail", 0.12, 0, 0.3, 0.01, 0.44, 0.32, "boatSail")
    B.pole("stay", (0.12, 0, 0.66), (0.72, 0, 0.17), 0.004, "rope", verts=5)

    if bob:
        _transform_all(B, Matrix.Translation((0, 0, 0.015)) @ Matrix.Rotation(math.radians(-1.5), 4, 'Y'))
    _transform_all(B, Matrix.Rotation(math.radians(SHIP_FACINGS[facing]), 4, 'Z'))
    return 2
