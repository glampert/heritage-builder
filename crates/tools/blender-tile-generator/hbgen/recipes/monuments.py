"""Heritage monuments (docs/plans/monuments.md): a monument is built in stages, and
its tile has a variation per stage, `stage_0` (the ground laid out) to `stage_N`
(finished). Each variation shows the stages finished so far, and the stage under
way in scaffolding (decision Q6: one tile, the scaffold drawn into each stage's
sprite). Rendered with the engine camera: a footprint of G cells spans [-G/2, G/2]
on x and y at z = 0; the front faces are +X (screen lower right) and -Y (screen
lower left).

The Temple of Learning (Campaign I's mission 7), after Hanoi's Temple of
Literature: a walled compound on an axis running back from its gate on the front
right face (+X). Its four stages: the gate; the courtyards (the outer wall, the
cross wall and its middle gate, the paths, lawns and trees); the hall at the back
(the great hall on its terrace and the two side halls); the stele garden in the
front courtyard (the square pond, the stele houses either side of it and the
pavilion over the cross wall's gate).

The Temple of Learning is modelled on 6x6 and the Imperial Citadel on 8x8, each grown
evenly to its footprint (8x8 and 10x10) as it's built.

The Imperial Citadel (Campaign I's mission 10), 10x10: see its section below.
"""

import math

from .overlays import _scaffold_face
from .services import _brick_pallet, _timber_stack

YARD_Z = 0.05
WALL_H = 0.3        # the compound's walls
SCAF_R = 0.02       # a scaffold pole's radius


def _scale_model(B, factor):
    """Scales the model about the footprint's middle at ground level, evenly on every axis: a
    monument is modelled on a smaller footprint, then grown to the one it's placed on."""
    for o in B.col.all_objects:
        o.location *= factor
        o.scale *= factor


def _materials(B):
    B.M.flat("lacquer", "8e2416", rough=0.6)     # red lacquered columns and doors
    B.M.flat("stele", "8a8578", rough=0.85)      # the steles' grey stone
    B.M.flat("ochre", "c99a4a", rough=0.9)       # the compound's washed walls


# ----------------------------------------------
# Pieces
# ----------------------------------------------

def _roof(B, name, cx, cy, z0, w, d, h, top_w, top_d, eave, tip=0.05):
    """A hipped tile roof over a w x d plan: its eave, its slopes up to a ridge of
    top_w x top_d, a ridge cap, and small upturned tips at the eave's corners (the
    Builder's pagoda roof has tips sized for a small building's)."""
    B.frustum(name + "_eave", cx, cy, z0 - 0.04, w + eave * 2, d + eave * 2, w, d, 0.04, "roof")
    B.frustum(name, cx, cy, z0, w, d, max(top_w, 0.04), max(top_d, 0.04), h, "roof")
    B.box(name + "_cap", cx, cy, z0 + h, max(top_w, 0.04) + 0.03, max(top_d, 0.04) + 0.03, 0.035, "ridge")
    ex, ey = w / 2 + eave, d / 2 + eave
    for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
        t = B.box(name + "_tip", cx + sx * ex, cy + sy * ey, z0 - 0.04, tip, tip, tip * 1.6, "ridge")
        t.rotation_euler = (math.radians(-18 * sy), math.radians(18 * sx), 0)


def _wall(B, name, x0, y0, x1, y1, h=WALL_H, t=0.1):
    """A washed wall from (x0, y0) to (x1, y1), along x or y, with a tiled coping."""
    along_x = abs(x1 - x0) >= abs(y1 - y0)
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    length = abs(x1 - x0) if along_x else abs(y1 - y0)
    w, d = (length, t) if along_x else (t, length)
    B.box(name + "_footing", cx, cy, YARD_Z, w + 0.03, d + 0.03, 0.04, "stoneDark")
    B.box(name, cx, cy, YARD_Z + 0.04, w, d, h - 0.04, "ochre")
    if h >= WALL_H:
        bw, bd = (length + 0.02, t + 0.07) if along_x else (t + 0.07, length + 0.02)
        tw, td = (length, 0.02) if along_x else (0.02, length)
        B.frustum(name + "_coping", cx, cy, YARD_Z + h, bw, bd, tw, td, 0.05, "roofSmallX" if along_x else "roofSmallY")


def _scaffold_round(B, name, x0, x1, y0, y1, top, levels, off=0.08):
    """Bamboo scaffolding on all four sides of the box x0..x1, y0..y1, up to `top`."""
    Z = YARD_Z
    _scaffold_face(B, name + "_e", y0 - off, y1 + off, x1 + off, 'Y', Z, top, levels, SCAF_R, 0.12, -1)
    _scaffold_face(B, name + "_s", x0 - off, x1 + off, y0 - off, 'X', Z, top, levels, SCAF_R, 0.12, +1)
    _scaffold_face(B, name + "_w", y0 - off, y1 + off, x0 - off, 'Y', Z, top, levels, SCAF_R, 0.12, +1, braces=False)
    _scaffold_face(B, name + "_n", x0 - off, x1 + off, y1 + off, 'X', Z, top, levels, SCAF_R, 0.12, -1, braces=False)


def _stake_line(B, points):
    """The ground laid out: stakes at the points and a string between each and the next."""
    z = YARD_Z + 0.07
    for x, y in points:
        B.box("stake", x, y, YARD_Z, 0.03, 0.03, 0.1, "woodDark")
    for (x0, y0), (x1, y1) in zip(points, points[1:] + points[:1]):
        B.pole("string", (x0, y0, z), (x1, y1, z), 0.006, "rope", verts=6)


def _stone_blocks(B, x, y, n=3):
    for i in range(n):
        B.box("stone_block", x + (i % 2) * 0.13, y + (i // 2) * 0.13, YARD_Z + (0.07 if i == 2 else 0), 0.12, 0.12, 0.07,
              "stone")


def _arch(B, x, y, z, w, h):
    """A dark doorway on the +X face of a wall at x: a block and a rounded top."""
    B.box("arch", x, y, z, 0.03, w, h, "archDark")
    B.cylinder("arch_top", x, y, z + h - w / 2, w / 2, 0.03, "archDark", verts=12, axis='X')


# ----------------------------------------------
# The gate (stage 1)
# ----------------------------------------------

GATE_X, GATE_W, GATE_D = 2.55, 1.5, 0.48     # its middle on the axis, its width along y and depth along x


def _gate(B, under_way=False):
    """The Văn Miếu gate: a brick gatehouse with three arched passages, two storeys
    of tiled roof; under way, its brick body half up inside scaffolding."""
    Z = YARD_Z
    x, w, d = GATE_X, GATE_W, GATE_D
    B.box("gate_footing", x, 0, Z, d + 0.08, w + 0.08, 0.05, "stoneDark")
    z0 = Z + 0.05
    if under_way:
        B.box("gate_body", x, 0, z0, d, w, 0.22, "brick")
        _scaffold_round(B, "gate_scaf", x - d / 2, x + d / 2, -w / 2, w / 2, z0 + 0.72, (z0 + 0.3, z0 + 0.6))
        _brick_pallet(B, x - 0.55, -0.6, Z, h=0.1)
        _brick_pallet(B, x - 0.55, -0.35, Z, h=0.07)
        _timber_stack(B, x - 0.6, 0.55, Z, 0.5, rows=2, per_row=4, axis='Y')
        return
    body_h = 0.46
    B.box("gate_body", x, 0, z0, d, w, body_h, "brick")
    for y, aw, ah in ((0.0, 0.3, 0.32), (-0.48, 0.2, 0.24), (0.48, 0.2, 0.24)):
        _arch(B, x + d / 2 + 0.005, y, z0, aw, ah)
    B.box("gate_band", x, 0, z0 + body_h - 0.04, d + 0.02, w + 0.02, 0.04, "stone")
    zr = z0 + body_h
    _roof(B, "gate_roof", x, 0, zr, d, w, 0.14, d * 0.5, w * 0.75, 0.08)
    # The upper storey: a small lacquered loft and a second roof.
    zu = zr + 0.14
    B.box("gate_loft", x, 0, zu, d * 0.55, w * 0.5, 0.18, "woodDark")
    for yy in (-w * 0.25 + 0.03, 0.0, w * 0.25 - 0.03):
        B.box("gate_loft_post", x + d * 0.275, yy, zu, 0.035, 0.035, 0.18, "lacquer")
    _roof(B, "gate_roof_upper", x, 0, zu + 0.18, d * 0.6, w * 0.6, 0.16, 0.04, w * 0.4, 0.07)


# ----------------------------------------------
# The courtyards (stage 2)
# ----------------------------------------------

OUTER = 2.78        # the outer wall's half width
CROSS_X = 0.75      # the cross wall between the front courtyard and the hall's


def _courtyards(B, under_way=False):
    """The outer wall round the compound (open where the gate stands), the cross
    wall with its middle gate, the paths, lawns and trees; under way, the walls a
    third up with scaffolding along the front, and no paths yet."""
    h = WALL_H * 0.35 if under_way else WALL_H
    o, gate_half = OUTER, GATE_W / 2
    # The outer wall: the front (+X) in two runs either side of the gate, and the other three sides.
    _wall(B, "wall_front_l", o, -o, o, -gate_half, h)
    _wall(B, "wall_front_r", o, gate_half, o, o, h)
    _wall(B, "wall_left", -o, -o, o, -o, h)
    _wall(B, "wall_right", -o, o, o, o, h)
    _wall(B, "wall_back", -o, -o, -o, o, h)
    # The cross wall, open in its middle.
    _wall(B, "wall_cross_l", CROSS_X, -o, CROSS_X, -0.3, h)
    _wall(B, "wall_cross_r", CROSS_X, 0.3, CROSS_X, o, h)
    if under_way:
        Z = YARD_Z
        top = Z + 0.5
        _scaffold_face(B, "wall_scaf_s", 0.2, 2.5, -o - 0.1, 'X', Z, top, (Z + 0.25, Z + 0.45), SCAF_R, 0.12, +1)
        _scaffold_face(B, "wall_scaf_e", -2.5, -1.0, o + 0.1, 'Y', Z, top, (Z + 0.25, Z + 0.45), SCAF_R, 0.12, -1)
        for x, y in ((1.6, -2.2), (1.85, -2.2), (-0.5, -2.2)):
            _brick_pallet(B, x, y, Z, h=0.1)
        _timber_stack(B, -1.4, 1.9, Z, 0.6, rows=2, per_row=4, axis='X')
        return
    Z = YARD_Z
    # Lawns in each courtyard and a paved path down the axis.
    for name, x0, x1 in (("lawn_front", CROSS_X + 0.1, o - 0.1), ("lawn_back", -o + 0.1, CROSS_X - 0.1)):
        B.box(name, (x0 + x1) / 2, 0, Z, x1 - x0, 2 * o - 0.2, 0.01, "grass")
    B.box("path", 0.0, 0, Z + 0.01, 2 * o - 0.1, 0.36, 0.012, "pave")
    # Trees in the courtyards' corners.
    for x, y, s in ((2.25, -2.3, 0.32), (2.25, 2.3, 0.3), (1.15, -2.35, 0.28), (1.15, 2.35, 0.3),
                    (0.3, -2.4, 0.3), (0.3, 2.4, 0.3)):
        B.tree(x, y, Z + 0.01, s)


# ----------------------------------------------
# The hall (stage 3)
# ----------------------------------------------

HALL_X, HALL_W, HALL_D = -1.45, 1.45, 2.7    # the great hall: its middle, depth along x and width along y


def _hall(B, under_way=False):
    """The great hall on its stone terrace, red columns along its front and a
    double-eaved roof, an urn before it, and a long side hall either side; under
    way, the terrace and the columns standing inside scaffolding."""
    Z = YARD_Z
    x, w, d = HALL_X, HALL_W, HALL_D
    B.box("hall_terrace", x, 0, Z, w + 0.3, d + 0.3, 0.12, "stone")
    B.box("hall_steps", x + w / 2 + 0.22, 0, Z, 0.16, 0.7, 0.07, "stone")
    z0 = Z + 0.12
    col_h = 0.42
    cols_y = [-d / 2 + 0.1 + i * (d - 0.2) / 6 for i in range(7)]
    for yy in cols_y:
        B.cylinder("hall_col", x + w / 2 - 0.06, yy, z0, 0.035, col_h, "lacquer", verts=10)
    if under_way:
        for yy in cols_y[::3]:
            B.cylinder("hall_col_back", x - w / 2 + 0.06, yy, z0, 0.035, col_h, "lacquer", verts=10)
        _scaffold_round(B, "hall_scaf", x - w / 2, x + w / 2, -d / 2, d / 2, z0 + 0.95, (z0 + 0.4, z0 + 0.8))
        _timber_stack(B, -0.4, -1.95, Z, 0.7, rows=3, per_row=5, axis='X')
        _timber_stack(B, -0.4, 1.95, Z, 0.7, rows=2, per_row=4, axis='X')
        for y in (-1.0, -0.7):
            B.box("tiles", 0.0, y, Z, 0.16, 0.12, 0.09, "tiles")
        return
    # Walls behind the colonnade, doors on its front.
    B.box("hall_body", x - 0.07, 0, z0, w - 0.2, d - 0.1, col_h, "woodDark")
    for yy in (-0.62, 0.0, 0.62):
        B.box("hall_door", x + w / 2 - 0.165, yy, z0, 0.02, 0.36, 0.3, "lacquer")
    B.box("hall_beam", x + w / 2 - 0.06, 0, z0 + col_h - 0.05, 0.06, d - 0.1, 0.05, "lacquer")
    zr = z0 + col_h
    _roof(B, "hall_roof", x, 0, zr, w, d, 0.2, w * 0.62, d * 0.8, 0.14, tip=0.07)
    zu = zr + 0.2
    B.box("hall_clerestory", x, 0, zu, w * 0.62, d * 0.8, 0.12, "woodDark")
    _roof(B, "hall_roof_upper", x, 0, zu + 0.12, w * 0.66, d * 0.84, 0.3, 0.04, d * 0.55, 0.1, tip=0.07)
    # A bronze urn before the steps.
    B.cylinder("urn_base", 0.15, 0, Z + 0.012, 0.09, 0.03, "stoneDark", verts=12)
    B.cylinder("urn", 0.15, 0, Z + 0.042, 0.07, 0.12, "gold", verts=14, r2=0.09)
    # The side halls along the back courtyard's sides, their doors facing the axis.
    for side in (-1, 1):
        y = side * 2.2
        B.box("side_hall_base", -1.1, y, Z, 2.3, 0.6, 0.05, "stoneDark")
        B.box("side_hall", -1.1, y, Z + 0.05, 2.2, 0.5, 0.3, "plaster")
        for xx in (-2.0, -1.4, -0.8, -0.2):
            B.box("side_hall_col", xx, y - side * 0.26, Z + 0.05, 0.035, 0.035, 0.3, "lacquer")
        B.gable_roof("side_hall_roof", -1.1, y, Z + 0.35, 2.3, 0.62, 0.22, axis='X', overhang=0.06, m="roofSmallX")


# ----------------------------------------------
# The stele garden (stage 4)
# ----------------------------------------------

POND_X, POND_W, POND_D = 1.65, 0.8, 1.0      # the Well of Heavenly Clarity: its middle and size


def _stele_house(B, name, y, under_way=False):
    """A long open stele house along the pond's side: turtle steles in a row under
    a tiled roof on posts; under way, the posts and the turtles' plinths only."""
    Z = YARD_Z
    x0, x1 = 1.05, 2.25
    B.box(name + "_floor", (x0 + x1) / 2, y, Z, x1 - x0 + 0.1, 0.42, 0.04, "stone")
    zf = Z + 0.04
    for xx in (x0, (x0 + x1) / 2, x1):
        for dy in (-0.17, 0.17):
            B.box(name + "_post", xx, y + dy, zf, 0.035, 0.035, 0.3, "lacquer")
    steles = [x0 + 0.12 + i * (x1 - x0 - 0.24) / 4 for i in range(5)]
    for xx in steles:
        B.box(name + "_turtle", xx, y, zf, 0.14, 0.1, 0.05, "stoneDark")
        if not under_way:
            B.box(name + "_stele", xx, y, zf + 0.05, 0.035, 0.12, 0.2, "stele")
    if not under_way:
        B.gable_roof(name + "_roof", (x0 + x1) / 2, y, zf + 0.3, x1 - x0 + 0.16, 0.5, 0.16, axis='X', overhang=0.05,
                     m="roofSmallX")


def _stele_garden(B, under_way=False):
    """The square pond with its stone kerb, a stele house either side, and the
    two-storey pavilion over the cross wall's gate; under way, the pond dug and
    dry, the stele houses' posts up, the pavilion's base in scaffolding."""
    Z = YARD_Z
    x, w, d = POND_X, POND_W, POND_D
    B.box("pond_kerb", x, 0, Z, w + 0.12, d + 0.12, 0.05, "stone")
    B.box("pond", x, 0, Z + 0.035, w, d, 0.02, "earth" if under_way else "water")
    for side in (-1, 1):
        _stele_house(B, "stele_house_" + ("l" if side < 0 else "r"), side * 1.35, under_way)
    # The pavilion over the cross wall's middle gate.
    px = CROSS_X
    B.box("pavilion_base", px, 0, Z, 0.42, 0.62, 0.34, "brick")
    if under_way:
        _scaffold_round(B, "pavilion_scaf", px - 0.21, px + 0.21, -0.31, 0.31, Z + 0.95, (Z + 0.4, Z + 0.75))
        _stone_blocks(B, 2.0, -0.55)
        _stone_blocks(B, 2.0, 0.42)
        return
    _arch(B, px + 0.215, 0, Z, 0.2, 0.24)
    zp = Z + 0.34
    B.box("pavilion_floor", px, 0, zp, 0.5, 0.7, 0.03, "woodDark")
    B.box("pavilion", px, 0, zp + 0.03, 0.34, 0.5, 0.22, "lacquer")
    for yy in (-0.12, 0.12):
        B.cylinder("pavilion_window", px + 0.172, yy, zp + 0.1, 0.05, 0.01, "gold", verts=12, axis='X')
    _roof(B, "pavilion_roof", px, 0, zp + 0.25, 0.4, 0.56, 0.2, 0.04, 0.3, 0.08)


# ----------------------------------------------
# The monument
# ----------------------------------------------

TEMPLE_MODEL_CELLS = 6   # the footprint the temple is modelled on
TEMPLE_CELLS = 8         # the footprint it's placed on: the model grown to fit it


def build_temple_of_learning(B, stage=4, **_):
    """8x8: the Temple of Learning after `stage` of its four stages, the next one
    under way in scaffolding (stage 0: the ground laid out, the gate begun). Modelled
    on 6x6 and grown evenly to 8x8."""
    _materials(B)
    # Bare earth while the ground is worked, paving once the courtyards are laid.
    B.box("yard", 0, 0, 0, 6.0, 6.0, YARD_Z, "pave" if stage >= 2 else "earth")
    builders = (_gate, _courtyards, _hall, _stele_garden)
    for index, build in enumerate(builders):
        if index < stage:
            build(B)
        elif index == stage:
            build(B, under_way=True)
    if stage == 0:
        # The compound staked out: its outline and its axis.
        o = OUTER
        _stake_line(B, [(o, -o), (o, o), (-o, o), (-o, -o)])
        _stake_line(B, [(CROSS_X, -o), (CROSS_X, o)])
    _scale_model(B, TEMPLE_CELLS / TEMPLE_MODEL_CELLS)
    return TEMPLE_CELLS


# ----------------------------------------------
# The Imperial Citadel (Campaign I's mission 10)
# ----------------------------------------------
#
# After Thăng Long's Imperial Citadel: a square walled enclosure inside a moat, modelled on 8x8 and
# placed on 10x10. Its five
# stages: the walls and moat (brick ramparts with merlons and corner bastions, the moat with its
# stone kerbs and a bridge at each gate); the gates (Đoan Môn on the front right face, five arches
# under a two-storey pavilion, and a smaller three-arched gate on the front left face); the flag
# tower in the right corner (three brick tiers, an octagonal column, its lookout and the flag); the
# throne hall at the back (Kính Thiên on its two terraces, the dragon steps up its front, a double
# roof); and the gardens (lawns, paths from the gates, a lotus pond, trees and a kiosk).

CIT_R = 3.2          # the walls' line, from the middle
CIT_WALL_T = 0.34    # their thickness
CIT_WALL_H = 0.42    # their height
MOAT_IN, MOAT_OUT = 3.48, 3.88
FRONT_GATE = 0.8     # half the front gate's opening, along y
SIDE_GATE = 0.6      # half the side gate's opening, along x

# The wall's runs: (name, x0, y0, x1, y1, outward), open where the gates stand.
CIT_WALLS = (
    ("front_l", CIT_R, -CIT_R, CIT_R, -FRONT_GATE, +1),
    ("front_r", CIT_R, FRONT_GATE, CIT_R, CIT_R, +1),
    ("back", -CIT_R, -CIT_R, -CIT_R, CIT_R, -1),
    ("right", -CIT_R, CIT_R, CIT_R, CIT_R, +1),
    ("left_b", -CIT_R, -CIT_R, -SIDE_GATE, -CIT_R, -1),
    ("left_f", SIDE_GATE, -CIT_R, CIT_R, -CIT_R, -1),
)


def _arch_y(B, x, y, z, w, h):
    """A dark doorway on the -Y face of a wall at y: a block and a rounded top."""
    B.box("arch", x, y, z, w, 0.03, h, "archDark")
    B.cylinder("arch_top", x, y, z + h - w / 2, w / 2, 0.03, "archDark", verts=12, axis='Y')


def _rampart(B, name, x0, y0, x1, y1, out, h=CIT_WALL_H, merlons=True):
    """A brick rampart from (x0, y0) to (x1, y1), along x or y, on a stone footing; with its
    walk and a row of merlons along its outer edge (`out`: +1 or -1 on the axis across it)."""
    along_x = abs(x1 - x0) >= abs(y1 - y0)
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    length = abs(x1 - x0) if along_x else abs(y1 - y0)
    t = CIT_WALL_T
    w, d = (length, t) if along_x else (t, length)
    B.box(name + "_footing", cx, cy, YARD_Z, w + 0.06, d + 0.06, 0.05, "stoneDark")
    B.box(name, cx, cy, YARD_Z + 0.05, w, d, h - 0.05, "brick")
    if not merlons:
        return
    top = YARD_Z + h
    B.box(name + "_walk", cx, cy, top, w, d, 0.025, "stone")
    n = max(1, int(length / 0.24))
    for i in range(n):
        a = -length / 2 + (i + 0.5) * length / n
        if along_x:
            B.box(name + "_merlon", cx + a, cy + out * (t / 2 - 0.04), top + 0.025, 0.1, 0.07, 0.07, "brick")
        else:
            B.box(name + "_merlon", cx + out * (t / 2 - 0.04), cy + a, top + 0.025, 0.07, 0.1, 0.07, "brick")


def _moat(B, under_way=False):
    """The moat round the walls with its stone kerbs; under way, dug and dry."""
    a, b = MOAT_IN, MOAT_OUT
    mid, wide, span = (a + b) / 2, b - a, 2 * b
    m = "clay" if under_way else "water"
    for name, cx, cy, w, d in (("moat_e", mid, 0, wide, span), ("moat_w", -mid, 0, wide, span),
                               ("moat_n", 0, mid, span, wide), ("moat_s", 0, -mid, span, wide)):
        B.box(name, cx, cy, YARD_Z, w, d, 0.012, m)
    for name, r in (("kerb_in", a - 0.025), ("kerb_out", b + 0.025)):
        length = 2 * r + 0.05
        B.box(name + "_e", r, 0, YARD_Z, 0.05, length, 0.04, "stone")
        B.box(name + "_w", -r, 0, YARD_Z, 0.05, length, 0.04, "stone")
        B.box(name + "_n", 0, r, YARD_Z, length, 0.05, 0.04, "stone")
        B.box(name + "_s", 0, -r, YARD_Z, length, 0.05, 0.04, "stone")


def _walls_and_moat(B, under_way=False):
    """The ramparts and corner bastions, the moat, and a bridge over it at each gate; under way,
    the walls a third up with scaffolding along the front faces, the moat dug."""
    Z = YARD_Z
    _moat(B, under_way)
    h = CIT_WALL_H * 0.35 if under_way else CIT_WALL_H
    for name, x0, y0, x1, y1, out in CIT_WALLS:
        _rampart(B, "wall_" + name, x0, y0, x1, y1, out, h, merlons=not under_way)
    for sx in (-1, 1):
        for sy in (-1, 1):
            bh = h + (0 if under_way else 0.1)
            B.box("bastion", sx * CIT_R, sy * CIT_R, Z, 0.62, 0.62, bh, "brick")
            if not under_way:
                B.box("bastion_cap", sx * CIT_R, sy * CIT_R, Z + bh, 0.66, 0.66, 0.04, "stone")
    if under_way:
        top = Z + 0.55
        levels = (Z + 0.25, Z + 0.48)
        _scaffold_face(B, "wall_scaf_e", -2.8, -1.1, CIT_R + 0.26, 'Y', Z, top, levels, SCAF_R, 0.12, -1)
        _scaffold_face(B, "wall_scaf_s", 1.0, 2.8, -CIT_R - 0.26, 'X', Z, top, levels, SCAF_R, 0.12, +1)
        for x, y in ((2.4, -2.5), (2.65, -2.5), (2.4, 1.6)):
            _brick_pallet(B, x, y, Z, h=0.1)
        _stone_blocks(B, 1.6, -2.6)
        _stone_blocks(B, -2.4, 2.5)
        return
    # A stone bridge over the moat at each gate, with its parapets.
    a, b = MOAT_IN, MOAT_OUT
    span = b - a + 0.18
    B.box("bridge_e", (a + b) / 2, 0, Z, span, 0.8, 0.06, "stone")
    B.box("bridge_s", 0, -(a + b) / 2, Z, 0.7, span, 0.06, "stone")
    for sgn in (-1, 1):
        B.box("bridge_e_parapet", (a + b) / 2, sgn * 0.38, Z + 0.06, span, 0.04, 0.05, "stoneDark")
        B.box("bridge_s_parapet", sgn * 0.33, -(a + b) / 2, Z + 0.06, 0.04, span, 0.05, "stoneDark")


FRONT_D, FRONT_W, FRONT_H = 0.62, 1.9, 0.56     # Đoan Môn's base: depth along x, width along y, height


def _gates(B, under_way=False):
    """Đoan Môn on the front right face: a brick base with five arched passages and a lacquered
    pavilion with a double roof on it; the side gate on the front left face, three arches under a
    roof. Under way, their bases half up in scaffolding."""
    Z = YARD_Z
    x, y = CIT_R, -CIT_R
    B.box("doan_mon_footing", x, 0, Z, FRONT_D + 0.08, FRONT_W + 0.08, 0.05, "stoneDark")
    B.box("side_gate_footing", 0, y, Z, 1.3, 0.62, 0.05, "stoneDark")
    z0 = Z + 0.05
    if under_way:
        B.box("doan_mon_body", x, 0, z0, FRONT_D, FRONT_W, 0.24, "brick")
        _scaffold_round(B, "doan_mon_scaf", x - FRONT_D / 2, x + FRONT_D / 2, -FRONT_W / 2, FRONT_W / 2, z0 + 0.8,
                        (z0 + 0.32, z0 + 0.64))
        B.box("side_gate_body", 0, y, z0, 1.2, 0.52, 0.2, "brick")
        _brick_pallet(B, 2.3, -1.0, Z, h=0.1)
        _brick_pallet(B, 2.3, -1.25, Z, h=0.07)
        _timber_stack(B, 2.2, 1.1, Z, 0.6, rows=2, per_row=4, axis='Y')
        return
    B.box("doan_mon_body", x, 0, z0, FRONT_D, FRONT_W, FRONT_H, "brick")
    for yy, aw, ah in ((0.0, 0.3, 0.36), (-0.42, 0.2, 0.27), (0.42, 0.2, 0.27), (-0.76, 0.15, 0.2), (0.76, 0.15, 0.2)):
        _arch(B, x + FRONT_D / 2 + 0.005, yy, z0, aw, ah)
    B.box("doan_mon_band", x, 0, z0 + FRONT_H - 0.04, FRONT_D + 0.02, FRONT_W + 0.02, 0.04, "stone")
    zt = z0 + FRONT_H
    B.box("doan_mon_hall", x, 0, zt, 0.4, 1.2, 0.2, "woodDark")
    for yy in (-0.55, -0.28, 0.0, 0.28, 0.55):
        B.box("doan_mon_post", x + 0.2, yy, zt, 0.035, 0.035, 0.2, "lacquer")
    _roof(B, "doan_mon_roof", x, 0, zt + 0.2, 0.46, 1.3, 0.14, 0.06, 0.9, 0.09)
    zu = zt + 0.34
    B.box("doan_mon_loft", x, 0, zu, 0.26, 0.7, 0.13, "woodDark")
    _roof(B, "doan_mon_roof_upper", x, 0, zu + 0.13, 0.32, 0.8, 0.16, 0.04, 0.5, 0.08)
    # The side gate.
    B.box("side_gate_body", 0, y, z0, 1.2, 0.52, 0.46, "brick")
    for xx, aw, ah in ((0.0, 0.26, 0.3), (-0.36, 0.16, 0.22), (0.36, 0.16, 0.22)):
        _arch_y(B, xx, y - 0.265, z0, aw, ah)
    B.box("side_gate_band", 0, y, z0 + 0.42, 1.22, 0.54, 0.04, "stone")
    _roof(B, "side_gate_roof", 0, y, z0 + 0.46, 0.9, 0.36, 0.14, 0.5, 0.04, 0.08)


FLAG_X, FLAG_Y = 2.2, 2.2      # the flag tower, in the right corner


def _flag_tower(B, under_way=False):
    """Three brick tiers, each smaller, an octagonal column with its windows, the lookout on top
    and the flag on its pole; under way, two tiers up inside scaffolding."""
    Z = YARD_Z
    x, y = FLAG_X, FLAG_Y
    tiers = ((1.0, 0.26), (0.78, 0.24), (0.56, 0.22))
    z = Z
    for i, (size, h) in enumerate(tiers[:2] if under_way else tiers):
        B.box(f"flag_tier_{i}", x, y, z, size, size, h, "brick")
        B.box(f"flag_tier_{i}_cap", x, y, z + h, size + 0.04, size + 0.04, 0.03, "stone")
        z += h + 0.03
    B.box("flag_door", x + 0.505, y, Z, 0.02, 0.14, 0.18, "archDark")
    if under_way:
        _scaffold_round(B, "flag_scaf", x - 0.39, x + 0.39, y - 0.39, y + 0.39, z + 0.4, (z - 0.12, z + 0.22))
        _brick_pallet(B, x - 0.95, y - 0.3, Z, h=0.1)
        _stone_blocks(B, x - 1.0, y + 0.25)
        return
    col_h = 0.72
    B.cylinder("flag_column", x, y, z, 0.15, col_h, "stone", verts=8, r2=0.13)
    for zz in (z + 0.2, z + 0.46):
        B.box("flag_window", x + 0.145, y, zz, 0.02, 0.05, 0.08, "archDark")
        B.box("flag_window", x, y - 0.145, zz, 0.05, 0.02, 0.08, "archDark")
    zl = z + col_h
    B.cylinder("flag_lookout", x, y, zl, 0.21, 0.1, "stone", verts=8)
    B.cylinder("flag_lookout_cap", x, y, zl + 0.1, 0.23, 0.03, "stoneDark", verts=8)
    zp = zl + 0.13
    B.pole("flag_pole", (x, y, zp), (x, y, zp + 0.48), 0.014, "woodDark")
    B.box("flag", x, y - 0.17, zp + 0.3, 0.015, 0.32, 0.17, "banner")


THRONE_X = -1.6      # the throne hall's terraces: their middle along x


def _throne_hall(B, under_way=False):
    """Kính Thiên: the throne hall on two stone terraces, the dragon steps up their front, red
    columns along its front and a double roof with gilt finials; under way, the terraces and the
    columns standing inside scaffolding."""
    Z = YARD_Z
    x = THRONE_X
    B.box("throne_terrace", x, 0, Z, 2.4, 3.4, 0.14, "stone")
    B.box("throne_terrace_upper", x - 0.1, 0, Z + 0.14, 1.9, 2.9, 0.14, "pave")
    B.box("throne_steps_low", x + 1.3, 0, Z, 0.2, 0.72, 0.07, "stone")
    B.box("throne_steps_up", x + 0.95, 0, Z + 0.14, 0.2, 0.72, 0.07, "stone")
    for sgn in (-1, 1):
        B.pole("throne_dragon_rail", (x + 1.42, sgn * 0.39, Z + 0.08), (x + 0.82, sgn * 0.39, Z + 0.36), 0.03,
               "stoneDark")
    xh, w, d = x - 0.2, 1.3, 2.5
    z0 = Z + 0.28
    col_h = 0.46
    cols = [-d / 2 + 0.1 + i * (d - 0.2) / 8 for i in range(9)]
    for yy in cols:
        B.cylinder("throne_col", xh + w / 2 - 0.06, yy, z0, 0.038, col_h, "lacquer", verts=10)
    if under_way:
        for yy in cols[::4]:
            B.cylinder("throne_col_back", xh - w / 2 + 0.06, yy, z0, 0.038, col_h, "lacquer", verts=10)
        _scaffold_round(B, "throne_scaf", xh - w / 2, xh + w / 2, -d / 2, d / 2, z0 + 1.0, (z0 + 0.42, z0 + 0.84))
        _timber_stack(B, 0.4, -2.1, Z, 0.8, rows=3, per_row=5, axis='X')
        _timber_stack(B, 0.4, 2.0, Z, 0.7, rows=2, per_row=4, axis='X')
        for yy in (-1.2, -0.9):
            B.box("tiles", 0.6, yy, Z, 0.16, 0.12, 0.09, "tiles")
        return
    B.box("throne_body", xh - 0.07, 0, z0, w - 0.2, d - 0.1, col_h, "woodDark")
    for yy in (-0.8, -0.4, 0.0, 0.4, 0.8):
        B.box("throne_door", xh + w / 2 - 0.165, yy, z0, 0.02, 0.3, 0.32, "lacquer")
    B.box("throne_beam", xh + w / 2 - 0.06, 0, z0 + col_h - 0.05, 0.06, d - 0.1, 0.05, "lacquer")
    zr = z0 + col_h
    _roof(B, "throne_roof", xh, 0, zr, w, d, 0.22, w * 0.6, d * 0.8, 0.16, tip=0.08)
    zu = zr + 0.22
    B.box("throne_clerestory", xh, 0, zu, w * 0.6, d * 0.8, 0.13, "woodDark")
    _roof(B, "throne_roof_upper", xh, 0, zu + 0.13, w * 0.66, d * 0.84, 0.32, 0.04, d * 0.55, 0.11, tip=0.08)
    for sgn in (-1, 1):
        B.box("throne_finial", xh, sgn * d * 0.275, zu + 0.13 + 0.32, 0.06, 0.06, 0.1, "gold")


def _gardens(B, under_way=False):
    """Lawns in the courtyards, paved paths from the gates to the throne hall, a lotus pond, trees
    along the walls and a kiosk; under way, the beds dug, the pond dry, saplings and stone."""
    Z = YARD_Z
    beds = ((0.25, 2.85, -2.85, -0.45), (0.25, 1.5, 0.45, 2.85), (-2.85, -0.35, -2.85, -1.95),
            (-2.85, -0.35, 1.95, 2.85))
    for x0, x1, y0, y1 in beds:
        B.box("garden_bed", (x0 + x1) / 2, (y0 + y1) / 2, Z, x1 - x0, y1 - y0, 0.012, "earth" if under_way else "grass")
    px, py, pw, pd = 1.6, -1.7, 1.0, 0.8
    B.box("pond_kerb", px, py, Z, pw + 0.1, pd + 0.1, 0.045, "stone")
    B.box("pond", px, py, Z + 0.03, pw, pd, 0.02, "earth" if under_way else "water")
    if under_way:
        for x, y in ((2.6, -2.6), (1.0, -2.6), (-1.3, -2.5), (-2.5, 2.5), (0.6, 2.6)):
            B.tree(x, y, Z + 0.012, 0.12)
        _stone_blocks(B, 0.6, -0.9)
        _stone_blocks(B, -0.6, 2.1)
        return
    B.box("path_front", 1.35, 0, Z, 3.1, 0.42, 0.014, "pave")
    B.box("path_side", 0, -1.6, Z, 0.4, 2.7, 0.014, "pave")
    for x, y in ((1.35, -1.85), (1.85, -1.55), (1.45, -1.5), (1.9, -1.9)):
        B.cylinder("lotus", x, y, Z + 0.05, 0.05, 0.01, "leaf", verts=8)
    for x, y, s in ((2.65, -2.65, 0.3), (2.65, -1.0, 0.26), (1.0, -2.65, 0.28), (-1.3, -2.5, 0.3), (-2.55, -2.5, 0.3),
                    (-2.55, 2.5, 0.3), (-0.8, 2.6, 0.26), (0.7, 2.65, 0.28), (2.65, 0.95, 0.24)):
        B.tree(x, y, Z + 0.012, s)
    kx, ky = -1.9, 2.4
    B.cylinder("kiosk_base", kx, ky, Z, 0.3, 0.06, "stone", verts=6)
    for i in range(6):
        a = math.radians(60 * i + 30)
        B.box("kiosk_post", kx + 0.22 * math.cos(a), ky + 0.22 * math.sin(a), Z + 0.06, 0.03, 0.03, 0.24, "lacquer")
    B.cone("kiosk_roof", kx, ky, Z + 0.3, 0.36, 0.02, 0.22, "roof", verts=6)


CITADEL_MODEL_CELLS = 8  # the footprint the citadel is modelled on
CITADEL_CELLS = 10       # the footprint it's placed on: the model grown to fit it


def build_imperial_citadel(B, stage=5, **_):
    """10x10: the Imperial Citadel after `stage` of its five stages, the next one under way in
    scaffolding (stage 0: the ground laid out, the walls and moat begun). Modelled on 8x8 and
    grown evenly to 10x10."""
    _materials(B)
    B.M.flat("banner", "c8281c", rough=0.7)   # the flag
    B.box("yard", 0, 0, 0, 8.0, 8.0, YARD_Z, "earth" if stage == 0 else "yard")
    builders = (_walls_and_moat, _gates, _flag_tower, _throne_hall, _gardens)
    for index, build in enumerate(builders):
        if index < stage:
            build(B)
        elif index == stage:
            build(B, under_way=True)
    if stage == 0:
        # The throne hall's terraces and the axis from the front gate staked out.
        _stake_line(B, [(-0.4, -1.7), (-0.4, 1.7), (-2.8, 1.7), (-2.8, -1.7)])
        _stake_line(B, [(2.9, 0), (-0.4, 0)])
    _scale_model(B, CITADEL_CELLS / CITADEL_MODEL_CELLS)
    return CITADEL_CELLS


# ----------------------------------------------
# The quarry (docs/plans/monuments.md, §6)
# ----------------------------------------------

def build_quarry(B, **_):
    """2x2: where stone is cut, beside rock. A rough outcrop of grey rock in the back corner, its
    front cut back in pale steps, cut blocks stacked on pallets in the yard, a timber derrick
    lifting a block on its rope, and a small tool shed by the front left edge."""
    _materials(B)
    B.M.noise("quarryRock", "5c5a53", "9c978a", scale=9, bump_s=0.7)
    B.M.noise("cutStone", "8c8676", "b0aa98", scale=14, bump_s=0.2)
    Z = YARD_Z
    B.box("yard", 0, 0, 0, 2.0, 2.0, Z, "yard")
    # The outcrop: rough rock tapering up in the back corner (-x, +y), uneven boulders round it.
    for x, y, bw, bd, tw, td, h in ((-0.62, 0.62, 0.8, 0.8, 0.42, 0.46, 0.58), (-0.82, 0.2, 0.38, 0.42, 0.18, 0.2, 0.36),
                                    (-0.25, 0.82, 0.44, 0.34, 0.2, 0.16, 0.4), (-0.86, 0.86, 0.3, 0.3, 0.12, 0.12, 0.7)):
        B.frustum("outcrop", x, y, Z, bw, bd, tw, td, h, "quarryRock")
    # Its front cut back in two pale steps, the cut faces square.
    B.box("cut_step", -0.38, 0.42, Z, 0.36, 0.32, 0.22, "cutStone")
    B.box("cut_step", -0.5, 0.5, Z + 0.22, 0.26, 0.24, 0.16, "cutStone")
    for x, y, r in ((-0.05, 0.3, 0.07), (-0.6, -0.05, 0.06), (0.25, 0.75, 0.05)):
        B.frustum("loose_rock", x, y, Z, r * 2, r * 1.6, r, r * 0.8, r * 1.2, "quarryRock")
    # Cut blocks on pallets in the yard, toward the front.
    for x, y, layers in ((0.4, -0.3, 2), (0.68, -0.3, 3), (0.4, -0.6, 1), (0.68, 0.05, 2)):
        B.box("pallet", x, y, Z, 0.24, 0.24, 0.02, "woodDark")
        for k in range(layers):
            B.box("block", x, y, Z + 0.02 + k * 0.1, 0.2, 0.2, 0.1, "cutStone")
    # The derrick: a mast braced by two legs, its jib reaching over the cut, a block on its rope.
    mx, my = 0.15, 0.35
    B.pole("derrick_mast", (mx, my, Z), (mx, my, Z + 1.05), 0.025, "woodDark")
    B.pole("derrick_leg", (mx + 0.28, my + 0.25, Z), (mx, my, Z + 0.75), 0.018, "woodDark")
    B.pole("derrick_leg", (mx + 0.25, my - 0.3, Z), (mx, my, Z + 0.75), 0.018, "woodDark")
    tip = (mx - 0.45, my + 0.15, Z + 0.95)
    B.pole("derrick_jib", (mx, my, Z + 0.3), tip, 0.02, "wood")
    B.pole("derrick_stay", (mx, my, Z + 1.05), tip, 0.006, "rope", verts=6)
    B.pole("derrick_rope", tip, (tip[0], tip[1], Z + 0.62), 0.006, "rope", verts=6)
    B.box("lifted_block", tip[0], tip[1], Z + 0.5, 0.16, 0.16, 0.12, "cutStone")
    # The tool shed by the front left edge (-y): a plank hut under a small tile roof.
    hx, hy = -0.45, -0.68
    B.box("shed", hx, hy, Z, 0.42, 0.32, 0.24, "wood")
    B.box("shed_door", hx + 0.212, hy - 0.04, Z, 0.01, 0.12, 0.17, "archDark")
    B.gable_roof("shed_roof", hx, hy, Z + 0.24, 0.42, 0.32, 0.14, axis='X', overhang=0.05, m="roofSmallX")
    for i, x in enumerate((0.0, 0.12)):
        B.pole("tool_handle", (x, -0.86, Z), (x + 0.03, -0.84, Z + 0.24), 0.008, "woodDark")
        B.box("tool_head", x + 0.03, -0.84, Z + 0.22, 0.06 if i == 0 else 0.03, 0.015, 0.03, "stoneDark")
    B.box("chips", 0.0, 0.0, Z, 0.5, 0.4, 0.012, "cutStone")
    return 2


# ----------------------------------------------
# The guilds (docs/plans/monuments.md, §4)
# ----------------------------------------------

def _guild_hall(B, roof_m, wall_m):
    """The guild's hall at the back (-x): a plastered hall on a stone base under a tile gable roof,
    its door and windows on its front face (+x), a signboard over the door."""
    Z = YARD_Z
    hx, hy, hw, hd, hh = -0.5, 0.25, 0.8, 1.3, 0.44
    B.box("hall_base", hx, hy, Z, hw + 0.06, hd + 0.06, 0.05, "stoneDark")
    B.box("hall", hx, hy, Z + 0.05, hw, hd, hh, wall_m)
    for yy in (hy - hd / 2 + 0.02, hy + hd / 2 - 0.02):
        for xx in (hx - hw / 2 + 0.02, hx + hw / 2 - 0.02):
            B.box("hall_post", xx, yy, Z + 0.05, 0.05, 0.05, hh, "woodDark")
    B.box("door", hx + hw / 2 + 0.005, hy - 0.2, Z + 0.05, 0.02, 0.22, 0.29, "archDark")
    B.box("sign", hx + hw / 2 + 0.02, hy - 0.2, Z + 0.37, 0.02, 0.3, 0.08, "lacquer")
    for wy in (hy + 0.25, hy - 0.55):
        B.box("window", hx + hw / 2 + 0.005, wy, Z + 0.2, 0.02, 0.14, 0.1, "archDark")
    B.gable_roof("hall_roof", hx, hy, Z + 0.05 + hh, hw, hd, 0.34, axis='Y', overhang=0.08, m=roof_m)


def build_carpenters_guild(B, **_):
    """2x2: the carpenters' guild. Its hall at the back; in the yard an open shed over stacked beams,
    a sawhorse with a log being sawn, and the frame of a roof truss under assembly, its joints
    pegged, the guild's test piece."""
    _materials(B)
    Z = YARD_Z
    B.box("yard", 0, 0, 0, 2.0, 2.0, Z, "yard")
    _guild_hall(B, "roofSmallY", "plaster")
    # The open shed along the back right edge (+y), beams stacked under it.
    sx0, sx1, sy = 0.05, 0.92, 0.75
    for xx in (sx0, (sx0 + sx1) / 2, sx1):
        for yy in (sy - 0.17, sy + 0.18):
            B.box("shed_post", xx, yy, Z, 0.045, 0.045, 0.36 if yy > sy else 0.3, "woodDark")
    roof = B.box("shed_roof", (sx0 + sx1) / 2, sy + 0.01, Z + 0.33, sx1 - sx0 + 0.14, 0.46, 0.03, "roofSmallX")
    roof.rotation_euler = (math.radians(-8), 0, 0)
    _timber_stack(B, (sx0 + sx1) / 2, sy, Z, 0.66, rows=3, per_row=5, axis='X')
    # The roof truss under assembly: two rafters on a tie beam and a king post, on trestles.
    tx, ty, tz = 0.45, -0.2, Z + 0.12
    for yy in (ty - 0.3, ty + 0.3):
        B.box("trestle", tx, yy, Z, 0.05, 0.08, 0.12, "woodDark")
    B.pole("tie_beam", (tx, ty - 0.42, tz), (tx, ty + 0.42, tz), 0.02, "wood")
    B.pole("rafter", (tx, ty - 0.42, tz), (tx, ty, tz + 0.3), 0.018, "wood")
    B.pole("rafter", (tx, ty + 0.42, tz), (tx, ty, tz + 0.3), 0.018, "wood")
    B.pole("king_post", (tx, ty, tz), (tx, ty, tz + 0.3), 0.016, "wood")
    # A sawhorse with a log, a saw on it, by the front left edge.
    for sx in (-0.15, 0.05):
        for sy_ in (-1, 1):
            B.pole("sawhorse", (sx, -0.7 + sy_ * 0.05, Z), (sx, -0.7, Z + 0.12), 0.01, "woodDark")
    B.cylinder("sawlog", -0.05, -0.7, Z + 0.1, 0.03, 0.4, "trunk", verts=8, axis='X')
    B.box("saw", -0.02, -0.66, Z + 0.15, 0.16, 0.01, 0.04, "stoneDark")
    return 2


def build_masons_guild(B, **_):
    """2x2: the masons' guild. Its hall at the back; in the yard cut blocks on pallets, a small
    derrick, and a stele being carved on its turtle, the guild's test piece, under a little roof."""
    _materials(B)
    B.M.noise("cutStone", "8c8676", "b0aa98", scale=14, bump_s=0.2)
    Z = YARD_Z
    B.box("yard", 0, 0, 0, 2.0, 2.0, Z, "pave")
    _guild_hall(B, "roofSmallY", "stone")
    # The stele on its turtle, under a small open roof, by the front corner.
    px, py = 0.55, -0.45
    B.box("stele_turtle", px, py, Z, 0.24, 0.16, 0.07, "stoneDark")
    B.box("stele", px, py, Z + 0.07, 0.05, 0.14, 0.3, "stele")
    for dx in (-0.15, 0.15):
        for dy in (-0.15, 0.15):
            B.box("stele_post", px + dx, py + dy, Z, 0.03, 0.03, 0.42, "lacquer")
    B.gable_roof("stele_roof", px, py, Z + 0.42, 0.34, 0.34, 0.12, axis='Y', overhang=0.04, m="roofSmallY")
    # Cut blocks on pallets along the back right edge (+y).
    for x, y, layers in ((0.1, 0.72, 2), (0.36, 0.72, 3), (0.62, 0.72, 1), (0.62, 0.42, 2)):
        B.box("pallet", x, y, Z, 0.24, 0.24, 0.02, "woodDark")
        for k in range(layers):
            B.box("block", x, y, Z + 0.02 + k * 0.1, 0.2, 0.2, 0.1, "cutStone")
    # A small derrick lifting a block.
    mx, my = 0.15, 0.1
    B.pole("derrick_mast", (mx, my, Z), (mx, my, Z + 0.8), 0.02, "woodDark")
    tip = (mx + 0.32, my + 0.1, Z + 0.72)
    B.pole("derrick_jib", (mx, my, Z + 0.25), tip, 0.016, "wood")
    B.pole("derrick_rope", tip, (tip[0], tip[1], Z + 0.38), 0.005, "rope", verts=6)
    B.box("lifted_block", tip[0], tip[1], Z + 0.27, 0.14, 0.14, 0.11, "cutStone")
    # Tools on a bench by the front left edge.
    B.box("bench", -0.1, -0.75, Z, 0.5, 0.14, 0.1, "wood")
    for i, x in enumerate((-0.25, -0.12, 0.02)):
        B.box("tool", x, -0.75, Z + 0.1, 0.08 if i != 1 else 0.03, 0.03, 0.02, "stoneDark")
    return 2
