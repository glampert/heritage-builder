"""The militia and where they come from (docs/plans/defence.md, Phase 4; catalog/militia.json).

Buildings, rendered with the engine camera as services.py's are (a footprint of G cells spans
[-G/2, G/2] on x and y at z = 0; the front faces are +X, the screen's lower right, and -Y, its lower
left):
- the garrison (2x2): a long plastered barracks hall under a tiled gable roof at the back, a drill
  yard in front with straw targets, a rack of spears and round rattan shields, a drum on its stand
  and a red banner;
- the fortress (3x3): a square brick fort on a stone plinth, low curtain walls with corner bastions
  and a gate tower in its front face, a two-storey keep under a double hipped roof in its middle,
  banners on its bastions;
- the weapons workshop (2x2): a smithy, its brick workshop and chimney at the back, an open shed in
  front over the forge's glowing hearth, an anvil on its stump and the bellows, racks of finished
  spears and bows, iron bars and a stack of wood.

Units, drawn as the walkers and the raider are (walkers.py's cel shading, ink and shadow, the same
1x1 frame, the figure's feet on the cell's centre: iso_offset y 16), each a whole unit from Blender
in every direction (unit-movement.md, Q5): `walk_<dir>` (8 frames, `step`), `idle_<dir>` (2,
`breath`) and the five directions rendered, se, e, ne, n and s, the others mirrored; and `fall` (4,
toppling backwards), played once.
- the spearman (unit config 'Militia'), an Đại Việt militiaman: a black tunic to mid-thigh with a red
  sash, olive trousers in leg wraps, a dark lacquered helmet, a round rattan shield on his left arm,
  a spear with a red tassel; `strike_<dir>` (4: the spear drawn back, thrust, held out, recovered);
- the archer (unit config 'Archer'), dressed as the spearman in a brown tunic, a quiver on his
  back, a bow in his left hand; `shoot_<dir>` (4: nocked, half drawn, full draw at his cheek,
  loosed), the draw-and-loose frames the plan asks for (§4a).
The figures are built here rather than with walkers.person, so these sprites' hashes don't move the
walkers'.
"""

import math

from mathutils import Matrix, Vector

from .walkers import (
    ARM_SWING,
    BOB,
    COLOURS,
    FACINGS,
    KNEE_BEND,
    LEG_SWING,
    WALK_STEPS,
    _ball,
    _cel,
    _limb,
    _rot_y,
    _shadow_material,
    _turn,
    shadow,
)

MILITIA_COLOURS = {
    "tunicBlack": "26262c", "tunicBrown": "6a4a2c", "sashRed": "b8402a", "trousersOlive": "6a6444",
    "legWrap": "4a4030", "helmet": "2e2824", "helmetRim": "5a4a34", "rattan": "c49a5a", "rattanDark": "7a5a30",
    "shaft": "5a3a20", "blade": "b4b4ac", "tassel": "c8302a", "bow": "4e2c14", "string": "e8e0cc",
    "quiver": "5a3a1e", "fletch": "ece4d2",
}

# A spearman's right arm through a thrust: the upper arm's angle from hanging straight down and the
# elbow's bend, in degrees (_rot_y: a negative angle swings a hanging limb forward, +X, a positive one
# back): drawn back by his hip, thrust, held out, recovered.
THRUST_POSES = [(30.0, -120.0), (-50.0, -50.0), (-88.0, -2.0), (-25.0, -85.0)]
# How far a falling militiaman has toppled (degrees from upright) in each frame of his fall.
FALL_ANGLES = [16.0, 40.0, 66.0, 86.0]
# The archer's drawing hand through a shot, as (forward, down from the shoulder) in units of the
# figure's scale: nocked by the grip, half drawn, at full draw by his cheek, loosed past it.
DRAW_HANDS = [(0.24, 0.0), (0.13, -0.02), (0.035, -0.05), (-0.045, -0.06)]


def _materials(B):
    for name, hexc in {**COLOURS, **MILITIA_COLOURS}.items():
        _cel(B, name, hexc)
    _shadow_material(B)


def _rotate_all(B, matrix):
    import bpy
    bpy.context.view_layer.update()
    for o in B.col.objects:
        o.matrix_world = matrix @ o.matrix_world


# ----------------------------------------------------------------------------------
# The figures
# ----------------------------------------------------------------------------------

def _body(B, s, walking, step, steps, breath, braced, tunic):
    """The legs, tunic, sash, neck, head and helmet, facing +X; returns (hip_z, shoulder_z, t), t the
    stride's phase."""
    t = 2 * math.pi * step / steps
    lift = s * (BOB * (1 + math.cos(2 * t)) / 2 if walking else 0.006 * breath)
    hip_z = 0.4 * s + lift
    thigh, shin = 0.2 * s, 0.2 * s
    coat_len = 0.35
    swing = LEG_SWING * (1.0 - 0.4 * coat_len)
    for side, sgn in (("l", 1), ("r", -1)):
        if walking:
            a = sgn * math.sin(t) * swing
            bend = KNEE_BEND * max(0.0, sgn * math.cos(t))
        elif braced:
            a, bend = sgn * 14.0, 6.0
        else:
            a, bend = 0.0, 0.0
        hip = Vector((0.0, sgn * 0.045 * s, hip_z))
        knee = hip + _rot_y((0, 0, -thigh), a)
        foot = knee + _rot_y((0, 0, -shin), a - bend)
        _limb(B, "leg_" + side, hip, knee, foot, 0.034 * s, 0.03 * s, "trousersOlive")
        # Leg wraps over the shins, sandals.
        _limb(B, "wrap_" + side, knee + (foot - knee) * 0.35, knee + (foot - knee) * 0.7, foot, 0.031 * s, 0.029 * s, "legWrap")
        B.box("foot_" + side, foot.x + 0.02 * s, foot.y, foot.z - 0.012 * s, 0.07 * s, 0.035 * s, 0.018 * s, "sandal")

    shoulder_z = hip_z + 0.32 * s
    torso = B.cylinder("torso", 0.0, 0.0, hip_z - 0.02 * s, 0.07 * s, 0.34 * s, tunic, verts=16, r2=0.08 * s)
    torso.scale = (1.0, 1.3, 1.0)
    length = coat_len * (thigh + shin)
    skirt = B.cylinder("tunic_skirt", 0.0, 0.0, hip_z - length, 0.1 * s, length + 0.02 * s, tunic, verts=16, r2=0.078 * s)
    skirt.scale = (1.3, 1.15, 1.0)
    band = B.cylinder("sash", 0.0, 0.0, hip_z - 0.015 * s, 0.08 * s, 0.045 * s, "sashRed", verts=16)
    band.scale = (1.05, 1.32, 1.0)
    B.pole("sash_end", (0.07 * s, 0.03 * s, hip_z), (0.085 * s, 0.035 * s, hip_z - 0.11 * s), 0.014 * s, "sashRed", verts=5)

    head_z = shoulder_z + 0.1 * s
    B.cylinder("neck", 0.0, 0.0, shoulder_z - 0.01 * s, 0.03 * s, 0.05 * s, "skin", verts=8)
    _ball(B, "head", 0.006 * s, 0.0, head_z, 0.064 * s, "skin", sz=1.12)
    # A dark lacquered helmet, round with a low peak, its rim lighter.
    B.dome("helmet", -0.004 * s, 0.0, head_z + 0.012 * s, 0.07 * s, 0.075 * s, "helmet", segments=14, rings=6)
    B.cylinder("helmet_rim", -0.004 * s, 0.0, head_z + 0.004 * s, 0.076 * s, 0.014 * s, "helmetRim", verts=14)
    B.cone("helmet_peak", -0.004 * s, 0.0, head_z + 0.08 * s, 0.018 * s, 0.0, 0.035 * s, "helmetRim", verts=8)
    return hip_z, shoulder_z, t


def _arm(B, side, sh, a, bend, s, m):
    elbow = sh + _rot_y((0, 0, -0.15 * s), a)
    hand = elbow + _rot_y((0, 0, -0.14 * s), a + bend)
    _limb(B, "arm_" + side, sh, elbow, hand, 0.028 * s, 0.023 * s, m)
    _ball(B, "hand_" + side, hand.x, hand.y, hand.z, 0.022 * s, "skin")
    return elbow, hand


def _spear(B, a, b, s):
    """A spear from its butt `a` to its point `b`: the shaft, the blade and the red tassel below it."""
    a, b = Vector(a), Vector(b)
    along = (b - a).normalized()
    neck = b - along * 0.09 * s
    B.pole("spear_shaft", a, neck, 0.011 * s, "shaft", verts=6)
    B.pole("spear_blade", neck, b, 0.016 * s, "blade", verts=4)
    _ball(B, "tassel", neck.x - along.x * 0.02 * s, neck.y, neck.z - along.z * 0.02 * s - 0.02 * s, 0.024 * s, "tassel", sz=1.4)


def _shield(B, at, s):
    """A round rattan shield, facing +X, at `at` (its centre)."""
    B.cylinder("shield", at.x, at.y, at.z - 0.085 * s, 0.085 * s, 0.018 * s, "rattan", verts=18, axis='X')
    B.cylinder("shield_boss", at.x + 0.012 * s, at.y, at.z - 0.025 * s, 0.025 * s, 0.01 * s, "rattanDark", verts=10, axis='X')


def spearman_figure(B, walking=True, step=0, steps=WALK_STEPS, breath=0, strike=None):
    """The spearman facing +X at the origin, walking (`step` of `steps`), standing (`breath` 0 or
    1) or thrusting his spear (`strike` 0 to 3)."""
    s = 1.0
    _, shoulder_z, t = _body(B, s, walking, step, steps, breath, strike is not None, "tunicBlack")
    # His left arm holds the shield before him; his right the spear: upright as he walks and stands,
    # level as he thrusts.
    sh_l = Vector((0.0, 0.11 * s, shoulder_z - 0.03 * s))
    a_l = (-25.0 - math.sin(t) * ARM_SWING * 0.3) if walking else (-40.0 if strike is not None else -25.0)
    _, hand_l = _arm(B, "l", sh_l, a_l, -55.0, s, "tunicBlack")
    _shield(B, hand_l + Vector((0.03 * s, 0.01 * s, 0.0)), s)

    sh_r = Vector((0.0, -0.11 * s, shoulder_z - 0.03 * s))
    if strike is None:
        a_r = (-12.0 + math.sin(t) * ARM_SWING * 0.4) if walking else -12.0
        _, hand = _arm(B, "r", sh_r, a_r, -70.0, s, "tunicBlack")
        # Upright, leaning a little forward.
        lean = Vector((0.08, 0.0, 1.0)).normalized()
        _spear(B, hand - lean * 0.32 * s, hand + lean * 0.5 * s, s)
    else:
        a_r, bend = THRUST_POSES[strike]
        _, hand = _arm(B, "r", sh_r, a_r, bend, s, "tunicBlack")
        forward = Vector((1.0, 0.0, -0.08)).normalized()
        _spear(B, hand - forward * 0.34 * s, hand + forward * 0.42 * s, s)


def _bow(B, grip, s, drawn_to=None):
    """A bow held upright at `grip`, its belly to -X; its string to `drawn_to` (drawn), else straight."""
    tips = []
    for k in range(-4, 5):
        u = k / 4.0
        bend = 0.05 * s * (1.0 - u * u)
        tips.append(Vector((grip.x - 0.05 * s + bend, grip.y, grip.z + u * 0.19 * s)))
    for p0, p1 in zip(tips, tips[1:]):
        B.pole("bow", p0, p1, 0.008 * s, "bow", verts=5)
    if drawn_to is None:
        B.pole("bowstring", tips[0], tips[-1], 0.0028 * s, "string", verts=4)
    else:
        for end in (tips[0], tips[-1]):
            B.pole("bowstring", end, drawn_to, 0.0028 * s, "string", verts=4)


def _quiver(B, shoulder_z, s):
    """The quiver slung across his back, its arrows' fletching over his right shoulder."""
    a = Vector((-0.085 * s, 0.04 * s, shoulder_z - 0.25 * s))
    b = Vector((-0.1 * s, -0.06 * s, shoulder_z + 0.05 * s))
    B.pole("quiver", a, b, 0.03 * s, "quiver", verts=8)
    for dy in (-0.012, 0.0, 0.012):
        B.pole("quiver_fletch", b, b + Vector((-0.01 * s, dy * s - 0.01 * s, 0.06 * s)), 0.008 * s, "fletch", verts=4)


def archer_figure(B, walking=True, step=0, steps=WALK_STEPS, breath=0, shoot=None):
    """The archer facing +X at the origin, walking, standing or shooting (`shoot` 0 to 3: nocked,
    half drawn, at full draw, loosed)."""
    s = 1.0
    _, shoulder_z, t = _body(B, s, walking, step, steps, breath, shoot is not None, "tunicBrown")
    _quiver(B, shoulder_z, s)
    sh_l = Vector((0.0, 0.11 * s, shoulder_z - 0.03 * s))
    sh_r = Vector((0.0, -0.11 * s, shoulder_z - 0.03 * s))
    if shoot is None:
        # The bow carried upright in his left hand, his right arm swinging.
        a_l = (-math.sin(t) * ARM_SWING * 0.5) if walking else 3.0
        _, hand_l = _arm(B, "l", sh_l, a_l, -20.0, s, "tunicBrown")
        _bow(B, hand_l + Vector((0.02 * s, 0.0, 0.0)), s)
        a_r = (math.sin(t) * ARM_SWING) if walking else -3.0
        _arm(B, "r", sh_r, a_r, -18.0, s, "tunicBrown")
        return
    # Shooting: his bow arm held out level before him, the bow upright at its end; his drawing hand
    # by the string, back to his cheek, then flung back as he looses.
    z = shoulder_z - 0.01 * s
    elbow_l = Vector((0.14 * s, 0.07 * s, z))
    grip = Vector((0.29 * s, 0.02 * s, z + 0.01 * s))
    _limb(B, "arm_l", sh_l, elbow_l, grip, 0.028 * s, 0.023 * s, "tunicBrown")
    _ball(B, "hand_l", grip.x, grip.y, grip.z, 0.022 * s, "skin")
    forward, down = DRAW_HANDS[shoot]
    hand = Vector((forward * s, -0.035 * s, z + 0.01 * s - down * s))
    elbow_r = Vector((min(forward, 0.1) * s - 0.1 * s, -0.12 * s, z + 0.02 * s))
    _limb(B, "arm_r", sh_r, elbow_r, hand, 0.028 * s, 0.023 * s, "tunicBrown")
    _ball(B, "hand_r", hand.x, hand.y, hand.z, 0.022 * s, "skin")
    loosed = shoot == 3
    nock = Vector((max(hand.x, grip.x - 0.27 * s), grip.y, grip.z))
    _bow(B, grip, s, drawn_to=None if loosed else nock)
    if not loosed:
        # The arrow on the string, its head past the grip.
        B.pole("arrow", nock, Vector((grip.x + 0.06 * s, grip.y, grip.z)), 0.005 * s, "shaft", verts=4)
        B.cone("arrow_head", grip.x + 0.06 * s, grip.y, grip.z - 0.008 * s, 0.01 * s, 0.0, 0.03 * s, "blade", verts=4)


def build_militia(B, facing="se", step=0, steps=WALK_STEPS, breath=None, strike=None, fall=None, **_):
    """The spearman: walking (`step`), standing (`breath`), thrusting (`strike` 0 to 3) or falling
    (`fall` 0 to 3, toppling backwards), turned to `facing`."""
    return _build_unit(B, spearman_figure, facing, step, steps, breath, fall, strike=strike)


def build_archer(B, facing="se", step=0, steps=WALK_STEPS, breath=None, shoot=None, fall=None, **_):
    """The archer: walking (`step`), standing (`breath`), shooting (`shoot` 0 to 3) or falling (`fall`
    0 to 3), turned to `facing`."""
    return _build_unit(B, archer_figure, facing, step, steps, breath, fall, shoot=shoot)


def _build_unit(B, figure, facing, step, steps, breath, fall, **pose):
    if facing not in FACINGS:
        raise ValueError(f"militia facing must be one of {sorted(FACINGS)}, got {facing!r}")
    _materials(B)
    acting = any(value is not None for value in pose.values())
    if fall is not None:
        figure(B, walking=False)
        angle = math.radians(FALL_ANGLES[fall])
        # Backwards about his heels, lifted a little so his back rests on the ground, not under it.
        topple = Matrix.Translation((0.0, 0.0, 0.07 * math.sin(angle))) @ Matrix.Rotation(-angle, 4, 'Y')
        _rotate_all(B, topple)
    elif acting:
        figure(B, walking=False, **pose)
    else:
        figure(B, walking=breath is None, step=step, steps=steps, breath=breath or 0)
    _turn(B, FACINGS[facing])
    if fall is not None:
        shadow(B, 0.3, 0.2, up=0.05)
    else:
        shadow(B, 0.18, 0.12, 0.04)
    return 1


# ----------------------------------------------------------------------------------
# The buildings
# ----------------------------------------------------------------------------------

def _building_materials(B):
    B.M.flat("bow", "4e2c14", rough=0.7)
    B.M.flat("rattan", "c49a5a", rough=0.9)
    B.M.flat("rattanDark", "7a5a30", rough=0.9)
    B.M.flat("straw", "d6be78", rough=0.95)
    B.M.flat("iron", "3c3c40", rough=0.6)
    B.M.flat("steel", "b4b4ac", rough=0.4)
    B.M.flat("drumSkin", "d8c8a0", rough=0.8)
    B.M.flat("leather", "6a4428", rough=0.8)
    B.M.flat("coal", "1c1816", rough=0.95)


def _banner(B, x, y, z, h=0.5, s=1.0):
    B.pole("banner_pole", (x, y, z), (x, y, z + h), 0.012 * s, "woodDark")
    B.box("banner", x, y + 0.08 * s, z + h - 0.2 * s, 0.01, 0.15 * s, 0.17 * s, "lantern")


def _spear_rack(B, x, y, z, along_y=True, n=5):
    """A rack of spears leaning upright between two posts and a rail, along Y (or X)."""
    w = 0.08 * (n - 1)
    for e in (-1, 1):
        px, py = (x, y + e * (w / 2 + 0.04)) if along_y else (x + e * (w / 2 + 0.04), y)
        B.box("rack_post", px, py, z, 0.035, 0.035, 0.24, "woodDark")
    rx, ry = (0.035, w + 0.12) if along_y else (w + 0.12, 0.035)
    B.box("rack_rail", x, y, z + 0.22, rx, ry, 0.025, "woodDark")
    for i in range(n):
        o = -w / 2 + i * 0.08
        sx, sy = (x - 0.03, y + o) if along_y else (x + o, y - 0.03)
        B.pole("rack_spear", (sx, sy, z), (sx + 0.02, sy, z + 0.48), 0.009, "woodDark", verts=5)
        B.cone("rack_blade", sx + 0.02, sy, z + 0.48, 0.014, 0.0, 0.06, "steel", verts=4)


def _target(B, x, y, z):
    """A straw training target on a post: a bundle and a crossbar for arms."""
    B.box("target_post", x, y, z, 0.035, 0.035, 0.34, "woodDark")
    B.cylinder("target_body", x, y, z + 0.16, 0.06, 0.2, "straw", verts=10)
    B.dome("target_head", x, y, z + 0.36, 0.045, 0.06, "straw", segments=10, rings=4)
    B.box("target_arms", x, y, z + 0.29, 0.03, 0.24, 0.03, "straw")


def _drum(B, x, y, z):
    for e in (-1, 1):
        B.pole("drum_leg", (x + e * 0.06, y - 0.05, z), (x, y, z + 0.16), 0.01, "woodDark", verts=5)
        B.pole("drum_leg", (x + e * 0.06, y + 0.05, z), (x, y, z + 0.16), 0.01, "woodDark", verts=5)
    B.cylinder("drum", x, y, z + 0.14, 0.075, 0.12, "lantern", verts=14)
    B.cylinder("drum_skin", x, y, z + 0.26, 0.07, 0.006, "drumSkin", verts=14)


def build_garrison(B, **_):
    """2x2: a plastered barracks hall under a tiled gable roof along the back-left edge, a drill yard
    in front with two straw targets, a rack of spears and rattan shields, a drum on its stand, a red
    banner, and a low stake fence along the back-right edge."""
    _building_materials(B)
    Z = 0.05
    B.box("yard", 0, 0, 0, 2.0, 2.0, Z, "yard")
    # The hall: along the back-left edge (-x), its doors facing +x onto the yard.
    hx, hy, hw, hd, hh = -0.56, 0.08, 0.7, 1.7, 0.4
    B.box("hall_base", hx, hy, Z, hw + 0.06, hd + 0.06, 0.05, "stoneDark")
    B.box("hall", hx, hy, Z + 0.05, hw, hd, hh, "plaster")
    for yy in (hy - hd / 2 + 0.02, hy - 0.28, hy + 0.28, hy + hd / 2 - 0.02):
        for xx in (hx - hw / 2 + 0.02, hx + hw / 2 - 0.02):
            B.box("hall_post", xx, yy, Z + 0.05, 0.05, 0.05, hh, "woodDark")
    for dy in (-0.56, 0.0, 0.56):
        B.box("door", hx + hw / 2 + 0.005, hy + dy, Z + 0.05, 0.02, 0.18, 0.27, "archDark")
        B.box("lintel", hx + hw / 2 + 0.01, hy + dy, Z + 0.32, 0.03, 0.26, 0.035, "woodDark")
    for wx in (hx - 0.12, hx + 0.12):
        B.box("window", wx, hy - hd / 2 - 0.005, Z + 0.2, 0.14, 0.02, 0.1, "archDark")
    B.gable_roof("hall_roof", hx, hy, Z + 0.05 + hh, hw, hd, 0.3, axis='Y', overhang=0.08, m="roofSmallY")
    # A veranda along its front on posts, under a lean-to.
    for yy in (hy - 0.78, hy - 0.28, hy + 0.28, hy + 0.78):
        B.box("veranda_post", hx + hw / 2 + 0.2, yy, Z, 0.04, 0.04, 0.3, "woodDark")
    import bpy
    lean = B.box("veranda_roof", hx + hw / 2 + 0.13, hy, Z + 0.29, 0.3, hd + 0.04, 0.03, "roofSmallX")
    lean.rotation_euler = (0, math.radians(14), 0)
    bpy.context.view_layer.update()
    # The drill yard: two straw targets, a rack of spears with shields beside it, a drum, a banner.
    _target(B, 0.45, -0.25, Z)
    _target(B, 0.45, 0.25, Z)
    _spear_rack(B, 0.15, -0.78, Z, along_y=False, n=6)
    for sx in (0.55, 0.72):
        B.cylinder("rack_shield", sx, -0.86, Z + 0.06, 0.075, 0.018, "rattan", verts=16, axis='Y')
    _drum(B, 0.78, 0.68, Z)
    _banner(B, 0.86, -0.86, Z, h=0.78)
    # A low stake fence along the back-right edge (+y), the hall's end closing it.
    for i in range(12):
        x = -0.12 + i * 0.09
        B.cylinder("fence_stake", x, 0.95, Z, 0.022, 0.2, "woodDark", verts=6)
        B.cone("fence_tip", x, 0.95, Z + 0.2, 0.022, 0.0, 0.04, "woodDark", verts=6)
    B.box("fence_rail", 0.38, 0.95, Z + 0.12, 1.02, 0.03, 0.025, "woodDark")
    return 2


def _bastion(B, x, y, z, w, h):
    B.box("bastion_plinth", x, y, z, w + 0.06, w + 0.06, 0.06, "stone")
    B.box("bastion", x, y, z + 0.06, w, w, h, "brick")
    B.box("bastion_cap", x, y, z + 0.06 + h, w + 0.04, w + 0.04, 0.03, "stone")
    e = w / 2 - 0.03
    for k in (-1, 0, 1):
        t = k * (w / 3)
        for (mx, my) in ((x + t, y - e), (x + t, y + e), (x - e, y + t), (x + e, y + t)):
            B.box("bastion_merlon", mx, my, z + 0.09 + h, 0.06, 0.06, 0.07, "brick")


def _curtain(B, x0, y0, x1, y1, z, h, t=0.16):
    """A straight curtain wall from (x0, y0) to (x1, y1): a stone plinth, brick, a coping, merlons."""
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    along_x = abs(x1 - x0) > abs(y1 - y0)
    length = abs(x1 - x0) if along_x else abs(y1 - y0)
    w, d = (length, t) if along_x else (t, length)
    B.box("curtain_plinth", cx, cy, z, w + (0 if along_x else 0.04), d + (0.04 if along_x else 0), 0.05, "stone")
    B.box("curtain", cx, cy, z + 0.05, w, d, h, "brick")
    B.box("curtain_cap", cx, cy, z + 0.05 + h, w + (0 if along_x else 0.03), d + (0.03 if along_x else 0), 0.025, "stone")
    n = int(length / 0.14)
    for i in range(n):
        u = -length / 2 + (i + 0.5) * length / n
        if i % 2:
            continue
        mx, my = (cx + u, cy) if along_x else (cx, cy + u)
        B.box("merlon", mx, my, z + 0.075 + h, 0.07 if along_x else t * 0.6, t * 0.6 if along_x else 0.07, 0.06, "brick")


def build_city_fortress(B, **_):
    """3x3: a square brick fort on a stone plinth: low curtain walls between four corner bastions,
    a gate tower in its front (+x) face over the road in, a two-storey keep under a double hipped
    roof in its middle, a red banner on each bastion and a drum by the keep."""
    _building_materials(B)
    Z = 0.05
    B.box("yard", 0, 0, 0, 3.0, 3.0, Z, "yard")
    e = 1.3          # the bastions' centres
    bw, bh = 0.42, 0.5
    wh = 0.3
    # Curtain walls (the front ones low, so the keep shows over them), the front one with a gap for
    # the gate tower.
    _curtain(B, -e, -e, -e, e, Z, wh)        # back-left (-x)
    _curtain(B, -e, e, e, e, Z, wh)          # back-right (+y)
    _curtain(B, -e, -e, e, -e, Z, wh * 0.8)  # front-left (-y)
    _curtain(B, e, -e, e, -0.32, Z, wh * 0.8)
    _curtain(B, e, 0.32, e, e, Z, wh * 0.8)
    for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
        _bastion(B, sx * e, sy * e, Z, bw, bh)
        _banner(B, sx * e, sy * e, Z + 0.15 + bh, h=0.42)
    # The gate tower over the front gap: two brick piers, a passage, a small pavilion on top.
    for py in (-0.24, 0.24):
        B.box("gate_pier", e, py, Z, 0.3, 0.16, 0.46, "brick")
    B.box("gate_lintel", e, 0.0, Z + 0.32, 0.3, 0.64, 0.14, "brick")
    B.box("gate_passage", e + 0.152, 0.0, Z, 0.01, 0.32, 0.3, "archDark")
    B.box("gate_deck", e, 0.0, Z + 0.46, 0.36, 0.7, 0.03, "stone")
    for px, py in ((e - 0.13, -0.28), (e + 0.13, -0.28), (e + 0.13, 0.28), (e - 0.13, 0.28)):
        B.box("gate_post", px, py, Z + 0.49, 0.035, 0.035, 0.22, "woodDark")
    B.gable_roof("gate_roof", e, 0.0, Z + 0.71, 0.3, 0.62, 0.18, axis='Y', overhang=0.06, m="roofSmallY")
    # The road in through the gate.
    B.box("gate_road", e - 0.4, 0.0, Z, 0.5, 0.3, 0.008, "pave")
    # The keep: a stone base, two storeys of plastered walls with dark posts, a double hipped roof.
    kx, ky, kw = -0.1, 0.05, 1.0
    B.box("keep_base", kx, ky, Z, kw + 0.16, kw + 0.16, 0.1, "stone")
    B.box("keep", kx, ky, Z + 0.1, kw, kw, 0.42, "plaster")
    for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
        B.box("keep_post", kx + sx * (kw / 2 - 0.02), ky + sy * (kw / 2 - 0.02), Z + 0.1, 0.05, 0.05, 0.42, "woodDark")
    B.box("keep_door", kx + kw / 2 + 0.005, ky, Z + 0.1, 0.02, 0.22, 0.28, "archDark")
    for wy in (ky - 0.3, ky + 0.3):
        B.box("keep_window", kx + kw / 2 + 0.005, wy, Z + 0.26, 0.02, 0.12, 0.1, "archDark")
    for wx in (kx - 0.25, kx + 0.25):
        B.box("keep_window", wx, ky - kw / 2 - 0.005, Z + 0.26, 0.12, 0.02, 0.1, "archDark")
    B.frustum("keep_roof_eave", kx, ky, Z + 0.52, kw + 0.3, kw + 0.3, kw + 0.06, kw + 0.06, 0.12, "roof")
    B.box("keep_upper", kx, ky, Z + 0.64, kw * 0.62, kw * 0.62, 0.26, "plaster")
    for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
        B.box("keep_upper_post", kx + sx * (kw * 0.31 - 0.02), ky + sy * (kw * 0.31 - 0.02), Z + 0.64, 0.04, 0.04, 0.26, "woodDark")
    B.box("keep_upper_window", kx + kw * 0.31 + 0.005, ky, Z + 0.72, 0.02, 0.14, 0.09, "archDark")
    B.frustum("keep_roof_eave2", kx, ky, Z + 0.88, kw * 0.86, kw * 0.86, kw * 0.7, kw * 0.7, 0.06, "roof")
    B.frustum("keep_roof", kx, ky, Z + 0.94, kw * 0.7, kw * 0.7, 0.12, 0.12, 0.3, "roof")
    B.box("keep_ridge", kx, ky, Z + 1.24, 0.14, 0.14, 0.05, "ridge")
    for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
        tip = B.box("keep_tip", kx + sx * (kw / 2 + 0.12), ky + sy * (kw / 2 + 0.12), Z + 0.55, 0.05, 0.05, 0.1, "ridge")
        tip.rotation_euler = (math.radians(-16 * sy), math.radians(16 * sx), 0)
    _drum(B, 0.72, 0.62, Z)
    _spear_rack(B, 0.7, -0.62, Z, along_y=True, n=5)
    return 3


def build_weapons_workshop(B, **_):
    """2x2: a smithy. A brick workshop with its chimney along the back-left edge; in the yard before
    it the forge, a brick hearth under a hood and its own stack, its mouth glowing towards the
    street, the bellows beside it and an anvil on its stump; a rack of finished spears and a frame of
    hung bows along the back-right edge, iron bars and a stack of wood at the front."""
    _building_materials(B)
    Z = 0.05
    B.box("yard", 0, 0, 0, 2.0, 2.0, Z, "yard")
    # The workshop along the back-left edge (-x), its door onto the yard.
    wx, wy, ww, wd, wh = -0.58, 0.12, 0.72, 1.5, 0.4
    B.box("shop_base", wx, wy, Z, ww + 0.06, wd + 0.06, 0.05, "stoneDark")
    B.box("shop", wx, wy, Z + 0.05, ww, wd, wh, "brick")
    B.box("shop_door", wx + ww / 2 + 0.005, wy + 0.35, Z + 0.05, 0.02, 0.2, 0.27, "archDark")
    B.box("shop_window", wx + ww / 2 + 0.005, wy - 0.05, Z + 0.22, 0.02, 0.14, 0.1, "archDark")
    B.box("shop_window", wx, wy - wd / 2 - 0.005, Z + 0.22, 0.16, 0.02, 0.1, "archDark")
    B.gable_roof("shop_roof", wx, wy, Z + 0.05 + wh, ww, wd, 0.28, axis='Y', overhang=0.08, m="roofSmallY")
    cx, cy = wx - 0.12, wy + 0.5
    B.box("chimney", cx, cy, Z + 0.3, 0.16, 0.16, 0.72, "brick")
    B.box("chimney_cap", cx, cy, Z + 1.02, 0.2, 0.2, 0.04, "stone")
    B.box("chimney_hole", cx, cy, Z + 1.06, 0.1, 0.1, 0.005, "archDark")
    # The forge in the open yard: a brick hearth, its mouth glowing on its front faces, a hood over
    # it narrowing to a short stack.
    hx, hy = 0.2, -0.3
    B.box("hearth", hx, hy, Z, 0.36, 0.34, 0.2, "brick")
    B.box("hearth_mouth", hx + 0.181, hy, Z + 0.04, 0.01, 0.16, 0.1, "archDark")
    B.box("hearth_glow", hx + 0.186, hy, Z + 0.05, 0.01, 0.12, 0.07, "fire")
    B.box("hearth_mouth", hx, hy - 0.171, Z + 0.04, 0.14, 0.01, 0.1, "archDark")
    B.box("hearth_glow", hx, hy - 0.176, Z + 0.05, 0.1, 0.01, 0.07, "fire")
    B.box("hearth_top", hx, hy, Z + 0.2, 0.38, 0.36, 0.03, "stone")
    B.box("hearth_coals", hx - 0.04, hy + 0.04, Z + 0.23, 0.18, 0.16, 0.02, "coal")
    B.box("hearth_embers", hx - 0.04, hy + 0.04, Z + 0.245, 0.12, 0.1, 0.012, "fire")
    for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
        B.box("hood_post", hx + sx * 0.15, hy + sy * 0.14, Z + 0.23, 0.03, 0.03, 0.2, "woodDark")
    B.frustum("hood", hx, hy, Z + 0.43, 0.36, 0.34, 0.12, 0.12, 0.16, "brick")
    B.box("stack", hx, hy, Z + 0.59, 0.12, 0.12, 0.22, "brick")
    B.box("stack_hole", hx, hy, Z + 0.81, 0.07, 0.07, 0.005, "archDark")
    # The bellows by its left side, the anvil on its stump before it with a hammer, a quench tub.
    B.box("bellows", hx - 0.3, hy - 0.06, Z, 0.18, 0.13, 0.08, "leather")
    B.box("bellows_board", hx - 0.3, hy - 0.06, Z + 0.08, 0.2, 0.14, 0.02, "woodDark")
    B.pole("bellows_pipe", (hx - 0.2, hy - 0.06, Z + 0.06), (hx - 0.18, hy - 0.06, Z + 0.1), 0.012, "iron", verts=6)
    ax, ay = hx + 0.42, hy - 0.06
    B.cylinder("stump", ax, ay, Z, 0.075, 0.13, "trunk", verts=10)
    B.box("anvil_foot", ax, ay, Z + 0.13, 0.08, 0.06, 0.03, "iron")
    B.box("anvil", ax, ay, Z + 0.16, 0.17, 0.08, 0.05, "iron")
    B.cone("anvil_horn", ax + 0.11, ay, Z + 0.185, 0.026, 0.0, 0.06, "iron", verts=6).rotation_euler = (0, math.radians(90), 0)
    B.pole("hammer", (ax - 0.04, ay - 0.07, Z + 0.22), (ax + 0.06, ay - 0.08, Z + 0.22), 0.008, "woodDark", verts=5)
    B.box("hammer_head", ax + 0.06, ay - 0.08, Z + 0.21, 0.03, 0.04, 0.025, "iron")
    B.cylinder("tub", hx + 0.1, hy - 0.42, Z, 0.08, 0.1, "woodDark", verts=12)
    B.cylinder("tub_water", hx + 0.1, hy - 0.42, Z + 0.1, 0.07, 0.006, "steel", verts=12)
    # Along the back-right edge: a rack of finished spears and a frame of hung bows.
    _spear_rack(B, 0.1, 0.84, Z, along_y=False, n=6)
    for x in (0.52, 0.86):
        B.box("bow_frame", x, 0.84, Z, 0.025, 0.025, 0.36, "woodDark")
    B.box("bow_frame_rail", 0.69, 0.84, Z + 0.33, 0.38, 0.025, 0.02, "woodDark")
    for gx in (0.6, 0.76):
        # A bow hung from the rail, its string straight down its back.
        points = [(gx + 0.03 * (1 - (u / 3) ** 2), 0.82, Z + 0.2 + (u / 3) * 0.12) for u in range(-3, 4)]
        for p0, p1 in zip(points, points[1:]):
            B.pole("hung_bow", p0, p1, 0.008, "bow", verts=4)
        B.pole("hung_string", points[0], points[-1], 0.0025, "drumSkin", verts=4)
    # At the front: iron bars on a pallet and a stack of wood.
    B.box("bar_pallet", 0.72, 0.3, Z, 0.36, 0.22, 0.02, "woodDark")
    for i in range(4):
        B.box("iron_bar", 0.72, 0.23 + i * 0.045, Z + 0.02 + (i % 2) * 0.022, 0.3, 0.035, 0.022, "iron")
    for i in range(3):
        for j in range(3 - i):
            B.cylinder("log", -0.25 + (j - (2 - i) / 2) * 0.07, -0.82, Z + i * 0.06, 0.035, 0.4, "trunk", verts=8, axis='X')
    return 2
