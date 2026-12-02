"""The monuments' specialists (docs/plans/monuments.md, Phase 3; catalog/monuments.json): the
carpenter and the mason a guild sends to work on a monument's site.

Drawn as the walkers and the militia are (walkers.py's cel shading, ink and shadow, the same 1x1
frame, the figure's feet on the cell's centre: iso_offset y 16), each a whole unit from Blender in
every direction (unit-movement.md, Q5): `walk_<dir>` (8 frames, `step`), `idle_<dir>` (2, `breath`)
and `work_<dir>` (4, `work`: the tool raised, coming down, striking, lifted again), for the five
directions rendered, se, e, ne, n and s, the others mirrored.
- the carpenter (unit config 'Carpenter'): a brown tunic to the hips with a dark belt, olive
  trousers, the conical hat, an adze over his right shoulder as he walks, swung down at a beam as he
  works;
- the mason (unit config 'Mason'): a grey tunic and a cream apron, a cloth wrap on his head, a
  mallet in his right hand and a chisel in his left, the mallet brought down on the chisel as he
  works.
The figures are built here rather than with walkers.person, so these sprites' hashes don't move the
walkers'.
"""

import math

from mathutils import Vector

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

SPECIALIST_COLOURS = {
    "tunicTimber": "7a4e2a", "beltDark": "2e2218", "tunicStone": "6c6c66", "apron": "d8ccae",
    "headCloth": "b8ae94", "toolWood": "6a4628", "toolIron": "4a4a4e", "chisel": "a8a8a0", "beam": "9a7448", "blockStone": "a09a8a",
}

# The working arm through a stroke: the upper arm's angle from hanging straight down and the elbow's
# bend, in degrees (_rot_y: a negative angle swings a hanging limb forward, +X): raised over the head,
# coming down, striking low before him, lifted again.
WORK_POSES = [(-165.0, -25.0), (-110.0, -35.0), (-50.0, -30.0), (-120.0, -45.0)]


def _materials(B):
    for name, hexc in {**COLOURS, **SPECIALIST_COLOURS}.items():
        _cel(B, name, hexc)
    _shadow_material(B)


def _body(B, s, walking, step, steps, breath, working, tunic, belt):
    """Legs, tunic, belt, neck and head, facing +X; returns (hip_z, shoulder_z, head_z, t)."""
    t = 2 * math.pi * step / steps
    lift = s * (BOB * (1 + math.cos(2 * t)) / 2 if walking else 0.006 * breath)
    hip_z = 0.4 * s + lift
    thigh, shin = 0.2 * s, 0.2 * s
    coat_len = 0.3
    swing = LEG_SWING * (1.0 - 0.4 * coat_len)
    for side, sgn in (("l", 1), ("r", -1)):
        if walking:
            a = sgn * math.sin(t) * swing
            bend = KNEE_BEND * max(0.0, sgn * math.cos(t))
        elif working:
            a, bend = sgn * 12.0, 10.0      # feet apart, knees a little bent
        else:
            a, bend = 0.0, 0.0
        hip = Vector((0.0, sgn * 0.045 * s, hip_z))
        knee = hip + _rot_y((0, 0, -thigh), a)
        foot = knee + _rot_y((0, 0, -shin), a - bend)
        _limb(B, "leg_" + side, hip, knee, foot, 0.032 * s, 0.026 * s, "trousersOlive")
        B.box("foot_" + side, foot.x + 0.02 * s, foot.y, foot.z - 0.012 * s, 0.07 * s, 0.035 * s, 0.018 * s, "sandal")
    shoulder_z = hip_z + 0.32 * s
    torso = B.cylinder("torso", 0.0, 0.0, hip_z - 0.02 * s, 0.064 * s, 0.34 * s, tunic, verts=16, r2=0.076 * s)
    torso.scale = (1.0, 1.3, 1.0)
    length = coat_len * (thigh + shin)
    skirt = B.cylinder("tunic_skirt", 0.0, 0.0, hip_z - length, 0.1 * s, length + 0.02 * s, tunic, verts=16, r2=0.075 * s)
    skirt.scale = (1.3, 1.12, 1.0)
    band = B.cylinder("belt", 0.0, 0.0, hip_z - 0.012 * s, 0.075 * s, 0.035 * s, belt, verts=16)
    band.scale = (1.05, 1.32, 1.0)
    head_z = shoulder_z + 0.1 * s
    B.cylinder("neck", 0.0, 0.0, shoulder_z - 0.01 * s, 0.03 * s, 0.05 * s, "skin", verts=8)
    _ball(B, "head", 0.006 * s, 0.0, head_z, 0.064 * s, "skin", sz=1.12)
    _ball(B, "hair", -0.014 * s, 0.0, head_z + 0.014 * s, 0.062 * s, "hair", sz=1.05)
    return hip_z, shoulder_z, head_z, t


def _arm(B, side, sh, a, bend, s, m):
    elbow = sh + _rot_y((0, 0, -0.15 * s), a)
    hand = elbow + _rot_y((0, 0, -0.14 * s), a + bend)
    _limb(B, "arm_" + side, sh, elbow, hand, 0.026 * s, 0.022 * s, m)
    _ball(B, "hand_" + side, hand.x, hand.y, hand.z, 0.022 * s, "skin")
    return elbow, hand


def _working_arm(B, sh, work, s, m):
    """The right arm through a stroke; returns (elbow, hand, the tool's direction from the hand)."""
    a, bend = WORK_POSES[work]
    elbow, hand = _arm(B, "r", sh, a, bend, s, m)
    along = (hand - elbow).normalized()
    # The tool's head reaches on past the hand, turned a little down from the forearm's line.
    tool = (along + Vector((0.0, 0.0, -0.35))).normalized()
    return elbow, hand, tool


def carpenter_figure(B, walking=True, step=0, steps=WALK_STEPS, breath=0, work=None):
    """The carpenter facing +X at the origin, walking, standing, or swinging his adze (`work` 0 to 3)
    at a beam lying before him."""
    s = 1.0
    _, shoulder_z, head_z, t = _body(B, s, walking, step, steps, breath, work is not None, "tunicTimber", "beltDark")
    h = B.cone("hat", -0.012 * s, 0.0, head_z + 0.055 * s, 0.112 * s, 0.005 * s, 0.085 * s, "hat", verts=20)
    h.rotation_euler = (0.0, math.radians(-16.0), 0.0)
    sh_l = Vector((0.0, 0.11 * s, shoulder_z - 0.03 * s))
    sh_r = Vector((0.0, -0.11 * s, shoulder_z - 0.03 * s))
    if work is None:
        a_l = (-math.sin(t) * ARM_SWING) if walking else 3.0
        _arm(B, "l", sh_l, a_l, -18.0, s, "tunicTimber")
        # The adze over his right shoulder, its blade behind him.
        _, hand = _arm(B, "r", sh_r, -35.0, -110.0, s, "tunicTimber")
        butt = hand + Vector((0.03 * s, 0.0, -0.05 * s))
        top = hand + Vector((-0.2 * s, 0.0, 0.17 * s))
        B.pole("adze_haft", butt, top, 0.01 * s, "toolWood", verts=6)
        B.box("adze_blade", top.x - 0.02 * s, top.y, top.z - 0.045 * s, 0.03 * s, 0.03 * s, 0.07 * s, "toolIron")
        return
    # Working: both hands on the haft, the beam lying across before him.
    B.box("beam", 0.3 * s, 0.0, 0.0, 0.08 * s, 0.34 * s, 0.07 * s, "beam")
    _, hand, tool = _working_arm(B, sh_r, work, s, "tunicTimber")
    sh = Vector((sh_l.x, sh_l.y, sh_l.z))
    _limb(B, "arm_l", sh, (sh + hand) / 2 + Vector((0.03 * s, 0.04 * s, -0.03 * s)), hand + Vector((0.0, 0.03 * s, 0.0)),
          0.026 * s, 0.022 * s, "tunicTimber")
    head = hand + tool * 0.24 * s
    B.pole("adze_haft", hand - tool * 0.05 * s, head, 0.01 * s, "toolWood", verts=6)
    B.pole("adze_blade", head, head + Vector((0.0, 0.0, -0.06 * s)) + tool * 0.02 * s, 0.016 * s, "toolIron", verts=4)


def mason_figure(B, walking=True, step=0, steps=WALK_STEPS, breath=0, work=None):
    """The mason facing +X at the origin, walking, standing, or striking his chisel with his mallet
    (`work` 0 to 3) on a block before him."""
    s = 1.0
    _, shoulder_z, head_z, t = _body(B, s, walking, step, steps, breath, work is not None, "tunicStone", "beltDark")
    # A cream apron down his front, a cloth wrapped round his head.
    apron = B.box("apron", 0.07 * s, 0.0, 0.26 * s, 0.02 * s, 0.13 * s, 0.26 * s, "apron")
    apron.rotation_euler = (0.0, math.radians(-6.0), 0.0)
    _ball(B, "head_cloth", -0.008 * s, 0.0, head_z + 0.04 * s, 0.07 * s, "headCloth", sz=0.62)
    sh_l = Vector((0.0, 0.11 * s, shoulder_z - 0.03 * s))
    sh_r = Vector((0.0, -0.11 * s, shoulder_z - 0.03 * s))
    if work is None:
        a_l = (-math.sin(t) * ARM_SWING) if walking else 3.0
        _, hand_l = _arm(B, "l", sh_l, a_l, -18.0, s, "tunicStone")
        B.pole("chisel", hand_l, hand_l + Vector((0.02 * s, 0.0, -0.08 * s)), 0.008 * s, "chisel", verts=4)
        a_r = (math.sin(t) * ARM_SWING) if walking else -3.0
        _, hand = _arm(B, "r", sh_r, a_r, -40.0, s, "tunicStone")
        B.pole("mallet_haft", hand, hand + Vector((0.09 * s, 0.0, -0.02 * s)), 0.008 * s, "toolWood", verts=5)
        B.cylinder("mallet_head", hand.x + 0.1 * s, hand.y, hand.z - 0.06 * s, 0.025 * s, 0.07 * s, "toolWood", verts=10)
        return
    # Working: a block on a stand before him, his chisel held to it, the mallet in his raised right hand.
    B.box("stand", 0.3 * s, 0.0, 0.0, 0.14 * s, 0.14 * s, 0.17 * s, "beam")
    B.box("block", 0.3 * s, 0.0, 0.17 * s, 0.16 * s, 0.16 * s, 0.13 * s, "blockStone")
    chisel_tip = Vector((0.23 * s, 0.02 * s, 0.31 * s))
    _, hand_l = _arm(B, "l", sh_l, -55.0, -45.0, s, "tunicStone")
    B.pole("chisel", hand_l, chisel_tip, 0.008 * s, "chisel", verts=4)
    _, hand, tool = _working_arm(B, sh_r, work, s, "tunicStone")
    head = hand + tool * 0.1 * s
    B.pole("mallet_haft", hand, head, 0.008 * s, "toolWood", verts=5)
    B.cylinder("mallet_head", head.x, head.y, head.z - 0.035 * s, 0.026 * s, 0.07 * s, "toolWood", verts=10)


def _build(B, figure, facing, step, steps, breath, work):
    if facing not in FACINGS:
        raise ValueError(f"specialist facing must be one of {sorted(FACINGS)}, got {facing!r}")
    _materials(B)
    if work is not None:
        figure(B, walking=False, work=work)
    else:
        figure(B, walking=breath is None, step=step, steps=steps, breath=breath or 0)
    _turn(B, FACINGS[facing])
    shadow(B, 0.18, 0.12, 0.04)
    return 1


def build_carpenter(B, facing="se", step=0, steps=WALK_STEPS, breath=None, work=None, **_):
    """The carpenter: walking (`step`), standing (`breath`) or working (`work` 0 to 3), turned to
    `facing`."""
    return _build(B, carpenter_figure, facing, step, steps, breath, work)


def build_mason(B, facing="se", step=0, steps=WALK_STEPS, breath=None, work=None, **_):
    """The mason: walking (`step`), standing (`breath`) or working (`work` 0 to 3), turned to
    `facing`."""
    return _build(B, mason_figure, facing, step, steps, breath, work)
