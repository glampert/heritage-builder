"""Bridges (docs/plans/defence.md, §7 and Phase 6): the wooden bridge the player draws with the
road tool across narrow water, a canal or a river up to four cells wide, from land to land along a
grid axis, as in Pharaoh and Caesar.

A bridge is a terrain tile drawn in 1x1 pieces, as roads are, over the water cells it crosses; the
engine draws the water's own sprite under each piece (its shores, the dry canal's dulling), so a
piece is only the timber: no ground, transparent between its piles. Its variations are its axis and
its part: `ns_*` runs along the engine's x (north is +x, the upper-right edge on screen; +Y here),
`ew_*` along its y (east is -y, the lower-right edge; +X here). The part is where the piece stands
in its span: `<axis>_middle`, an end with land beyond it on one side (`ns_north`, `ns_south`,
`ew_east`, `ew_west`: the side the land is on), or `<axis>_single` for a span of one cell, land at
both ends.

Every piece is a cut of the same bridge: a plank deck on two stringers, carried on a trestle of two
piles at the cell's middle, a hand rail on posts along each side. At an end the deck slopes down to
the land at the cell's edge, and the rail stops at a heavier post before the slope. The deck reaches
the cell's edges along its axis, open there (B.outline_border = False), so two pieces meet. It's
modelled along +Y and turned a quarter for the ew pieces. As a terrain tile its sprite is drawn from
its top corner, so each variation's iso_offset (in the catalog) lifts it by its height above the
ground diamond.
"""

import math

import bmesh
import bpy
from mathutils import Matrix

DECK_Z = 0.1        # the deck's top above the water, in cells: about 4 logical px
DECK_W = 0.56       # the deck's width across the bridge
DECK_T = 0.025      # the planks' thickness
LAND_Z = 0.012      # where an end's slope meets the land at the cell's edge
SLOPE_FROM = 0.12   # where an end's slope starts, from the cell's middle towards its land
RAIL_H = 0.085      # the hand rail's height over the deck
RAIL_X = DECK_W / 2 - 0.02

AXES = ("ns", "ew")
PARTS = {
    "ns": ("north", "south", "middle", "single"),
    "ew": ("east", "west", "middle", "single"),
}


def _deck_z(y, land_hi, land_lo):
    """The deck's top at y along the bridge (-0.5 to 0.5), sloping to the land at an end."""
    if land_hi and y > SLOPE_FROM:
        t = (y - SLOPE_FROM) / (0.5 - SLOPE_FROM)
        return DECK_Z + (LAND_Z - DECK_Z) * t
    if land_lo and y < -SLOPE_FROM:
        t = (-SLOPE_FROM - y) / (0.5 - SLOPE_FROM)
        return DECK_Z + (LAND_Z - DECK_Z) * t
    return DECK_Z


def _deck(B, land_hi, land_lo):
    """The plank deck: a slab along Y following _deck_z, open at both cut ends."""
    me = bpy.data.meshes.new("deck"); bm = bmesh.new()
    ys = sorted({-0.5, 0.5, -SLOPE_FROM, SLOPE_FROM} | {-0.5 + k / 10 for k in range(11)})
    w = DECK_W / 2
    tops = []
    bottoms = []
    for y in ys:
        z = _deck_z(y, land_hi, land_lo)
        tops.append((bm.verts.new((-w, y, z)), bm.verts.new((w, y, z))))
        bottoms.append((bm.verts.new((-w, y, z - DECK_T)), bm.verts.new((w, y, z - DECK_T))))
    for i in range(len(ys) - 1):
        (tl0, tr0), (tl1, tr1) = tops[i], tops[i + 1]
        (bl0, br0), (bl1, br1) = bottoms[i], bottoms[i + 1]
        bm.faces.new((tl0, tr0, tr1, tl1))           # top
        bm.faces.new((bl1, br1, br0, bl0))           # underside
        bm.faces.new((tl0, tl1, bl1, bl0))           # the west side
        bm.faces.new((tr1, tr0, br0, br1))           # the east side
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(me); bm.free()
    o = bpy.data.objects.new("deck", me); bpy.context.scene.collection.objects.link(o)
    B._add(o, "plank")
    # The seams between the planks, across the deck.
    for k in range(10):
        y = -0.45 + k * 0.1
        z = _deck_z(y, land_hi, land_lo)
        B.box("deck_seam", 0, y, z - 0.002, DECK_W - 0.01, 0.007, 0.004, "woodDark")
    return o


def _stringers(B, land_hi, land_lo):
    """Two beams under the deck along its edges, as far as the deck stands clear of the water."""
    lo = -SLOPE_FROM if land_lo else -0.5
    hi = SLOPE_FROM if land_hi else 0.5
    for x in (-DECK_W / 2 + 0.05, DECK_W / 2 - 0.05):
        B.box("stringer", x, (lo + hi) / 2, DECK_Z - DECK_T - 0.04, 0.045, hi - lo, 0.04, "woodDark")


def _trestle(B, y):
    """Two piles from the water up to the stringers at y, with a cap beam across."""
    for x in (-DECK_W / 2 + 0.05, DECK_W / 2 - 0.05):
        B.cylinder("pile", x, y, 0, 0.028, DECK_Z - DECK_T - 0.035, "woodDark", verts=8)
    B.box("pile_cap", 0, y, DECK_Z - DECK_T - 0.05, DECK_W + 0.04, 0.05, 0.03, "woodDark")


def _rails(B, land_hi, land_lo):
    """A hand rail on posts along each side, over the level deck; at an end, a heavier post where the
    slope starts. Open at a cut end, so the rails of two pieces meet."""
    lo = -SLOPE_FROM if land_lo else -0.5
    hi = SLOPE_FROM if land_hi else 0.5
    for x in (-RAIL_X, RAIL_X):
        B.box("rail", x, (lo + hi) / 2, DECK_Z + RAIL_H - 0.018, 0.022, hi - lo, 0.018, "wood")
        B.box("rail_low", x, (lo + hi) / 2, DECK_Z + RAIL_H * 0.45, 0.014, hi - lo, 0.012, "wood")
        posts = [-0.25, 0.25]
        for y in posts:
            if lo < y < hi:
                B.box("rail_post", x, y, DECK_Z, 0.026, 0.026, RAIL_H, "woodDark")
        if land_hi:
            B.box("newel", x, SLOPE_FROM, DECK_Z - 0.01, 0.04, 0.04, RAIL_H + 0.03, "woodDark")
        if land_lo:
            B.box("newel", x, -SLOPE_FROM, DECK_Z - 0.01, 0.04, 0.04, RAIL_H + 0.03, "woodDark")


def _turn(B, degrees):
    turn = Matrix.Rotation(math.radians(degrees), 4, 'Z')
    bpy.context.view_layer.update()   # new objects' matrix_world holds their scale only after this
    for o in B.col.objects:
        o.matrix_world = turn @ o.matrix_world


def build_bridge(B, axis="ns", part="middle", **_):
    """One 1x1 piece of a wooden bridge over water (see the module doc): `axis` ns or ew, `part`
    middle, single, or the side its land is on (north or south for ns, east or west for ew)."""
    if axis not in AXES:
        raise ValueError(f"bridge axis must be one of {AXES}, got {axis!r}")
    if part not in PARTS[axis]:
        raise ValueError(f"a {axis} bridge's part must be one of {PARTS[axis]}, got {part!r}")
    B.outline_border = False
    B.M.wood("plank", "9a7448", "7a5634", scale=9)

    # Modelled along +Y: land at +Y is the north (ns) or the east (ew, turned below).
    land_hi = part in ("north", "east", "single")
    land_lo = part in ("south", "west", "single")
    _deck(B, land_hi, land_lo)
    _stringers(B, land_hi, land_lo)
    _rails(B, land_hi, land_lo)
    if part == "single":
        _trestle(B, 0.0)
    elif land_hi:
        _trestle(B, -0.25)
    elif land_lo:
        _trestle(B, 0.25)
    else:
        _trestle(B, 0.0)

    if axis == "ew":
        _turn(B, -90.0)   # +Y (the north) to +X (the east)
    return 1
