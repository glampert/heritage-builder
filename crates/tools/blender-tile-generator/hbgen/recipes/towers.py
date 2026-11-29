"""Towers (docs/plans/defence.md, Phase 3): the tower that shoots raiders from on or beside a wall,
the watchtower that sees them coming, and the arrow a tower looses.

Rendered with the engine camera as services.py's buildings are: a 1x1 footprint spans [-0.5, 0.5]
on x and y at z = 0; the front faces are +X (screen lower right) and -Y (screen lower left).

The tower stands in a wall's line or against it, so it has no yard; it comes in its wall's tier
(its variations, picked as it's placed: crates/game/src/tile/wall.rs): brick on a stone plinth with
loopholes and a crenellated deck for a city wall, timber stockade logs for a palisade, a rammed-earth
mound under a plastered storey for a rampart; each with a roof over its deck and an archer in a
conical hat drawing his bow at its front corner. The watchtower stands on its own: a tall lookout on
four splayed stilts with a ladder up its front, a thatched roof over its deck, a signal drum, a
lookout and a red pennant, taller and lighter than the fire watch's lookout.

The arrow is an overlay the renderer draws at its point in flight (tile/rendering.rs): one variation
per direction it points on screen (e, ne, n, nw, w, sw, s, se; e is the screen's right, n its up), the
shaft lying in the camera's image plane with its middle on the cell's centre on the ground, the point
the renderer puts where the arrow is.
"""

import math

from mathutils import Euler, Matrix, Vector

from . import defence

ARROW_DIRECTIONS = {"e": 0, "ne": 45, "n": 90, "nw": 135, "w": 180, "sw": 225, "s": 270, "se": 315}


def _materials(B):
    B.M.flat("archerCloth", "34486a", rough=0.9)      # an indigo jacket
    B.M.flat("trousers", "2a2420", rough=0.9)
    B.M.flat("skin", "c08a5c", rough=0.8)
    B.M.flat("hat", "d8c48a", rough=0.9)              # a palm-leaf conical hat
    B.M.flat("bow", "5a3418", rough=0.7)
    B.M.flat("bowstring", "e8e0cc", rough=0.9)
    B.M.flat("drumSkin", "d8c8a0", rough=0.8)
    B.M.flat("iron", "3c3c40", rough=0.6)
    B.M.flat("fletch", "ece4d2", rough=0.9)


def _figure(B, x, y, z, facing_deg, bow=False, s=1.0):
    """A small figure standing at (x, y, z) facing `facing_deg` (0 is +X, counter-clockwise): his
    jacket and head under a conical hat, a bow drawn before him if `bow`."""
    a = math.radians(facing_deg)
    fx, fy = math.cos(a), math.sin(a)          # forward
    sx, sy = -fy, fx                           # his left
    B.cylinder("trousers", x, y, z, 0.026 * s, 0.07 * s, "trousers", verts=8)
    B.cylinder("jacket", x, y, z + 0.07 * s, 0.034 * s, 0.085 * s, "archerCloth", verts=10, r2=0.028 * s)
    B.dome("head", x, y, z + 0.155 * s, 0.025 * s, 0.05 * s, "skin", segments=10, rings=5)
    B.cone("hat", x, y, z + 0.178 * s, 0.062 * s, 0.0, 0.038 * s, "hat", verts=14)
    if not bow:
        return
    # The bow upright before him, held out in his left hand, the string drawn back to his cheek.
    grip = Vector((x + fx * 0.07 * s, y + fy * 0.07 * s, z + 0.12 * s))
    arm_from = Vector((x + sx * 0.02 * s, y + sy * 0.02 * s, z + 0.13 * s))
    B.pole("arm", arm_from, grip, 0.009 * s, "archerCloth", verts=6)
    tips = []
    for k in range(-3, 4):
        t = k / 3.0
        bend = 0.035 * s * (1.0 - t * t)
        tips.append(Vector((grip.x + fx * bend, grip.y + fy * bend, grip.z + t * 0.1 * s)))
    for p0, p1 in zip(tips, tips[1:]):
        B.pole("bow", p0, p1, 0.007 * s, "bow", verts=5)
    nock = Vector((x + fx * 0.012 * s, y + fy * 0.012 * s, z + 0.135 * s))
    for end in (tips[0], tips[-1]):
        B.pole("bowstring", end, nock, 0.0025 * s, "bowstring", verts=4)


# ----------------------------------------------------------------------------------
# The tower
# ----------------------------------------------------------------------------------

TIERS = ("city_wall", "palisade", "rampart")


def _hipped_roof(B, z, w, m="roof", tips=True):
    """A hipped roof whose eaves span w at height z, with upturned tips at its corners."""
    B.frustum("roof_eave", 0, 0, z - 0.04, w, w, w - 0.1, w - 0.1, 0.04, m)
    B.frustum("roof", 0, 0, z, w - 0.1, w - 0.1, 0.08, 0.08, 0.2, m)
    B.box("roof_cap", 0, 0, z + 0.2, 0.1, 0.1, 0.04, "ridge")
    if tips:
        h = w / 2 - 0.03
        for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
            tip = B.box("roof_tip", sx * h, sy * h, z - 0.04, 0.04, 0.04, 0.07, "ridge")
            tip.rotation_euler = (math.radians(-14 * sy), math.radians(14 * sx), 0)


def _posts(B, deck, roof_z, p=0.2, m="woodDark"):
    for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
        B.box("post", sx * p, sy * p, deck, 0.04, 0.04, roof_z - deck, m)


def _archer_and_banner(B, deck, roof_z):
    # The archer at the front corner, drawing on what comes at the wall, and a red banner on a pole
    # at the back corner.
    _figure(B, 0.21, -0.21, deck, -45.0, bow=True, s=1.25)
    B.pole("banner_pole", (-0.3, 0.3, deck), (-0.3, 0.3, roof_z + 0.36), 0.012, "woodDark")
    B.box("banner", -0.3, 0.3 + 0.07, roof_z + 0.22, 0.01, 0.13, 0.12, "lantern")


def _brick_tower(B):
    # A city wall's: brick on a stone plinth, loopholes, brick merlons, a tiled pavilion roof.
    B.box("plinth", 0, 0, 0, 0.8, 0.8, 0.06, "stone")
    body_h = 0.6
    B.frustum("body", 0, 0, 0.06, 0.72, 0.72, 0.64, 0.64, body_h, "brick")
    top = 0.06 + body_h
    B.box("band", 0, 0, top - 0.04, 0.68, 0.68, 0.04, "stone")
    for z in (0.2, 0.42):
        for (lx, ly, w, d) in ((0.335, 0.0, 0.012, 0.04), (0.0, -0.335, 0.04, 0.012),
                               (-0.335, 0.0, 0.012, 0.04), (0.0, 0.335, 0.04, 0.012)):
            B.box("loophole", lx, ly, z, w, d, 0.09, "archDark")
    B.box("deck", 0, 0, top, 0.74, 0.74, 0.04, "stone")
    deck = top + 0.04
    e = 0.34
    for k in range(-2, 3):
        t = k * 0.16
        for (mx, my) in ((t, -e), (t, e), (-e, t), (e, t)):
            if abs(mx) == e and abs(my) == e:
                continue
            B.box("merlon", mx, my, deck, 0.07, 0.07, 0.08, "brick")
    for (cx, cy) in ((e, e), (e, -e), (-e, e), (-e, -e)):
        B.box("corner_merlon", cx, cy, deck, 0.08, 0.08, 0.1, "brick")
    roof_z = deck + 0.46
    _posts(B, deck, roof_z)
    _hipped_roof(B, roof_z, 0.62)
    _archer_and_banner(B, deck, roof_z)


def _timber_tower(B):
    # A palisade's: a stockade of sharpened logs round a square, lashed with two rails, running on
    # above a plank deck as its breastwork, and a thatched roof on posts.
    body_h, half, rise = 0.56, 0.31, 0.13
    step = 0.062
    n = int(round(2 * half / step))
    seen = set()
    for k in range(n + 1):
        t = -half + k * step
        for (x, y) in ((t, -half), (t, half), (-half, t), (half, t)):
            key = (round(x, 3), round(y, 3))
            if key in seen:
                continue
            seen.add(key)
            h = body_h + rise + 0.015 * math.sin(9.1 * (x - y) + 0.7)
            B.cylinder("log", x, y, 0.0, 0.031, h, "stake", verts=7)
            B.cone("log_tip", x, y, h, 0.031, 0.0, 0.07, "stakeTip", verts=7)
    for z in (0.14, 0.4):
        for (x0, y0, x1, y1) in ((-half, -half - 0.035, half, -half - 0.035), (half + 0.035, -half, half + 0.035, half),
                                 (-half, half + 0.035, half, half + 0.035), (-half - 0.035, -half, -half - 0.035, half)):
            B.box("rail", (x0 + x1) / 2, (y0 + y1) / 2, z, abs(x1 - x0) + 0.03, abs(y1 - y0) + 0.03, 0.03, "lashing")
    B.box("deck", 0, 0, body_h, 0.6, 0.6, 0.04, "wood")
    deck = body_h + 0.04
    roof_z = deck + 0.46
    _posts(B, deck, roof_z, m="stake")
    _hipped_roof(B, roof_z, 0.64, m="bamboo", tips=False)
    _archer_and_banner(B, deck, roof_z)


def _earthen_tower(B):
    # A rampart's: a mound of rammed earth, battered, on a bank of grass, faced with an ochre plaster
    # band, a timber fighting deck with a plank breastwork and stakes, a tiled roof on posts.
    B.frustum("mound", 0, 0, 0.0, 0.84, 0.84, 0.66, 0.66, 0.42, "earthBank")
    B.box("mound_top", 0, 0, 0.42, 0.66, 0.66, 0.03, "earthTop")
    B.frustum("upper", 0, 0, 0.45, 0.6, 0.6, 0.58, 0.58, 0.16, "plaster")
    for (lx, ly, w, d) in ((0.296, 0.0, 0.012, 0.05), (0.0, -0.296, 0.05, 0.012)):
        B.box("loophole", lx, ly, 0.5, w, d, 0.07, "archDark")
    top = 0.61
    B.box("deck", 0, 0, top, 0.74, 0.74, 0.04, "wood")
    deck = top + 0.04
    e = 0.35
    for (x0, y0, x1, y1) in ((-e, -e, e, -e), (e, -e, e, e), (e, e, -e, e), (-e, e, -e, -e)):
        B.box("breastwork", (x0 + x1) / 2, (y0 + y1) / 2, deck, abs(x1 - x0) + 0.025, abs(y1 - y0) + 0.025, 0.08, "woodDark")
    for k in range(-2, 3):
        t = k * 0.16
        for (x, y) in ((t, -e), (e, t)):
            B.cylinder("stake", x, y, deck + 0.08, 0.016, 0.06, "stake", verts=6)
            B.cone("stake_tip", x, y, deck + 0.14, 0.016, 0.0, 0.035, "stakeTip", verts=6)
    roof_z = deck + 0.46
    _posts(B, deck, roof_z)
    _hipped_roof(B, roof_z, 0.62)
    _archer_and_banner(B, deck, roof_z)


def build_tower(B, tier="city_wall", **_):
    """1x1: the tower in the look of the wall it stands on or beside (`tier`, one of TIERS): brick
    for a city wall, timber for a palisade, rammed earth under timber for a rampart; each with a
    fighting deck under a roof on posts, an archer drawing his bow at its front corner and a red
    banner."""
    if tier not in TIERS:
        raise ValueError(f"tower tier must be one of {TIERS}, got {tier!r}")
    _materials(B)
    defence._materials(B)
    {"city_wall": _brick_tower, "palisade": _timber_tower, "rampart": _earthen_tower}[tier](B)
    return 1


# ----------------------------------------------------------------------------------
# The watchtower
# ----------------------------------------------------------------------------------

def _ladder(B, foot, top, width=0.1, rungs=9, r=0.01, m="woodDark"):
    """A ladder from foot to top (x, y, z points), its rails `width` apart across x."""
    (fx, fy, fz), (tx, ty, tz) = foot, top
    for s in (-1, 1):
        B.pole("ladder_rail", (fx + s * width / 2, fy, fz), (tx + s * width / 2, ty, tz), r, m)
    for i in range(1, rungs + 1):
        t = i / (rungs + 1)
        x, y, z = fx + (tx - fx) * t, fy + (ty - fy) * t, fz + (tz - fz) * t
        B.pole("ladder_rung", (x - width / 2, y, z), (x + width / 2, y, z), r * 0.8, m)


def build_watchtower(B, **_):
    """1x1: a tall timber lookout on four splayed stilts with stone footings, braced on its faces, a
    ladder up its front, a railed deck under a thatched roof, a lookout and a signal drum on it, and
    a red pennant over all."""
    _materials(B)
    B.box("yard", 0, 0, 0, 1.0, 1.0, 0.04, "yard")
    foot, head, deck_z = 0.36, 0.2, 1.12
    corners = ((-1, -1), (1, -1), (1, 1), (-1, 1))
    for sx, sy in corners:
        B.box("footing", sx * foot, sy * foot, 0.04, 0.1, 0.1, 0.05, "stone")
        B.pole("stilt", (sx * foot, sy * foot, 0.09), (sx * head, sy * head, deck_z + 0.02), 0.022, "wood", verts=8)
    # Braces across each face, in two storeys.
    def at(sx, sy, z):
        t = (z - 0.05) / (deck_z - 0.03)
        r = foot + (head - foot) * t
        return (sx * r, sy * r, z)
    for (ax, ay), (bx, by) in zip(corners, corners[1:] + corners[:1]):
        for z0, z1 in ((0.12, 0.55), (0.55, 1.02)):
            B.pole("brace", at(ax, ay, z0), at(bx, by, z1), 0.009, "woodDark", verts=5)
            B.pole("brace", at(bx, by, z0), at(ax, ay, z1), 0.009, "woodDark", verts=5)
        B.pole("ring", at(ax, ay, 0.55), at(bx, by, 0.55), 0.011, "woodDark", verts=5)
    _ladder(B, (0.02, -0.46, 0.04), (0.02, -0.25, deck_z))
    # The deck and its railing.
    d = 0.27
    B.box("deck", 0, 0, deck_z, 2 * d, 2 * d, 0.035, "wood")
    rail_z = deck_z + 0.12
    for (x0, y0), (x1, y1) in (((-d, -d), (d, -d)), ((d, -d), (d, d)), ((d, d), (-d, d)), ((-d, d), (-d, -d))):
        B.box("rail", (x0 + x1) / 2, (y0 + y1) / 2, rail_z, abs(x1 - x0) + 0.02, abs(y1 - y0) + 0.02, 0.02, "woodDark")
    for sx, sy in corners:
        B.box("rail_post", sx * d, sy * d, deck_z + 0.035, 0.025, 0.025, 0.26, "woodDark")
    # The lookout, gazing out over the front corner, and the drum hung at the back to sound the alarm.
    _figure(B, 0.08, -0.08, deck_z + 0.035, -45.0, bow=False, s=1.1)
    B.cylinder("drum", -0.12, 0.12, deck_z + 0.08, 0.065, 0.1, "lantern", verts=14)
    B.cylinder("drum_skin", -0.12, 0.12, deck_z + 0.18, 0.06, 0.006, "drumSkin", verts=14)
    # A thatched roof, steep, with a ridge cap.
    roof_z = deck_z + 0.3
    B.frustum("thatch_eave", 0, 0, roof_z - 0.03, 0.7, 0.7, 0.62, 0.62, 0.03, "bamboo")
    B.frustum("thatch", 0, 0, roof_z, 0.62, 0.62, 0.06, 0.06, 0.3, "bamboo")
    B.box("thatch_cap", 0, 0, roof_z + 0.3, 0.07, 0.07, 0.03, "ridge")
    # The pennant.
    B.pole("pennant_pole", (0, 0, roof_z + 0.3), (0, 0, roof_z + 0.56), 0.01, "woodDark")
    B.box("pennant", 0.0, 0.07, roof_z + 0.46, 0.008, 0.14, 0.08, "lantern")
    return 1


# ----------------------------------------------------------------------------------
# The arrow
# ----------------------------------------------------------------------------------

def build_arrow(B, direction="e", **_):
    """1x1 overlay: an arrow pointing `direction` on screen (one of ARROW_DIRECTIONS), lying in the
    camera's image plane, its middle on the cell's centre on the ground."""
    if direction not in ARROW_DIRECTIONS:
        raise ValueError(f"arrow direction must be one of {sorted(ARROW_DIRECTIONS)}, got {direction!r}")
    import bpy
    B.outline_border = False
    _materials(B)
    length = 0.28
    # Along +X, then turned into the image plane: the shaft, its iron head, two fins of fletching.
    B.pole("shaft", (-length / 2, 0, 0), (length / 2 - 0.05, 0, 0), 0.011, "wood", verts=6)
    B.cone("head", length / 2 - 0.03, 0, -0.03, 0.026, 0.0, 0.06, "iron", verts=6)
    for s in (1, -1):
        B.box("fletch", -length / 2 + 0.035, s * 0.016, -0.004, 0.06, 0.026, 0.008, "fletch")
    # The head points along +X once its cone (built along +Z) is laid down that way.
    bpy.context.view_layer.update()
    for o in B.col.objects:
        if o.name.startswith("head"):
            o.rotation_euler = (0, math.radians(90), 0)
    bpy.context.view_layer.update()

    rot = Euler((math.radians(60), 0, math.radians(45))).to_matrix()
    right, up, back = rot @ Vector((1, 0, 0)), rot @ Vector((0, 1, 0)), rot @ Vector((0, 0, 1))
    angle = math.radians(ARROW_DIRECTIONS[direction])
    along = right * math.cos(angle) + up * math.sin(angle)
    side = back.cross(along)
    turn = Matrix((
        (along.x, side.x, back.x, 0.0),
        (along.y, side.y, back.y, 0.0),
        (along.z, side.z, back.z, 0.0),
        (0.0, 0.0, 0.0, 1.0),
    ))
    for o in B.col.objects:
        o.matrix_world = turn @ o.matrix_world
    return 1
