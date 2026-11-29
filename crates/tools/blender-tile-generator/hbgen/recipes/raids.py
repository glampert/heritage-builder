"""Raiders and the fallen (docs/plans/defence.md, Phase 2; catalog/raids.json).

The raider is a Vijara pirate in Đại Long's look for every realm (decision Q11): bare-chested, a red
head wrap, an indigo sarong to the knee with an ochre sash, barefoot, a curved blade in his right
hand. He is a whole unit from Blender in every direction (unit-movement.md, Q5): `walk_<dir>` (8
frames, `step`), `idle_<dir>` (2, `breath`), `strike_<dir>` (4, `strike`: the blade raised over his
head and brought down) for the five directions rendered, se, e, ne, n and s, the others mirrored;
and `fall` (4, `fall`: toppling backwards onto the ground), played once, facing se.

The fallen is the one body the city's hand-made walkers leave when a raider kills them (decision Q20):
a figure lying under a pale cloth, one frame.

Both are drawn as the walkers are (walkers.py: the same cel shading, ink and shadow, and the same
1x1 frame, the model's origin, its feet, on the cell's centre: iso_offset y 16). The figure is
built here rather than with walkers.person, so these sprites' hashes don't move the walkers'.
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

RAIDER_COLOURS = {
    "raiderWrap": "a8322a", "raiderCloth": "2e3654", "raiderSash": "c89a3a", "hilt": "3a2618", "steel": "c4c4bc",
    "fallenCloth": "d6cdb6",
}

# The right arm through a strike: the upper arm's angle from hanging straight down and the elbow's bend,
# in degrees (_rot_y: a positive angle swings a hanging limb back, -X, a negative one forward): raised
# behind the head, over it, chopping forward, and on down.
STRIKE_POSES = [(165.0, -25.0), (200.0, 0.0), (250.0, 30.0), (300.0, 30.0)]
# How far a falling raider has toppled (degrees from upright) in each frame of his fall.
FALL_ANGLES = [16.0, 40.0, 66.0, 86.0]


def _materials(B):
    for name, hexc in {**COLOURS, **RAIDER_COLOURS}.items():
        _cel(B, name, hexc)
    _shadow_material(B)


def _rotate_all(B, matrix):
    import bpy
    bpy.context.view_layer.update()
    for o in B.col.objects:
        o.matrix_world = matrix @ o.matrix_world


def raider_figure(B, walking=True, step=0, steps=WALK_STEPS, breath=0, strike=None):
    """The raider facing +X at the origin, walking (`step` of `steps`), standing (`breath` 0 or 1) or
    striking (`strike` 0 to 3)."""
    s = 1.0
    t = 2 * math.pi * step / steps
    lift = s * (BOB * (1 + math.cos(2 * t)) / 2 if walking else 0.006 * breath)
    hip_z = 0.4 * s + lift
    thigh, shin = 0.2 * s, 0.2 * s
    coat_len = 0.45

    # Legs: bare below the sarong, the stride as the walkers'; a striker stands braced, feet apart.
    swing = LEG_SWING * (1.0 - 0.4 * coat_len)
    for side, sgn in (("l", 1), ("r", -1)):
        if walking:
            a = sgn * math.sin(t) * swing
            bend = KNEE_BEND * max(0.0, sgn * math.cos(t))
        elif strike is not None:
            a, bend = sgn * 14.0, 6.0
        else:
            a, bend = 0.0, 0.0
        hip = Vector((0.0, sgn * 0.045 * s, hip_z))
        knee = hip + _rot_y((0, 0, -thigh), a)
        foot = knee + _rot_y((0, 0, -shin), a - bend)
        _limb(B, "leg_" + side, hip, knee, foot, 0.032 * s, 0.026 * s, "skin")
        B.box("foot_" + side, foot.x + 0.02 * s, foot.y, foot.z - 0.012 * s, 0.07 * s, 0.035 * s, 0.018 * s, "skin")

    # The bare torso, the sarong to the knee, the sash at the waist.
    shoulder_z = hip_z + 0.32 * s
    torso = B.cylinder("torso", 0.0, 0.0, hip_z - 0.02 * s, 0.062 * s, 0.34 * s, "skin", verts=16, r2=0.078 * s)
    torso.scale = (1.0, 1.3, 1.0)
    length = coat_len * (thigh + shin) * 0.95
    sk = B.cylinder("sarong", 0.0, 0.0, hip_z - length, 0.11 * s, length + 0.02 * s, "raiderCloth", verts=16, r2=0.07 * s)
    sk.scale = (1.35, 1.1, 1.0)
    band = B.cylinder("sash", 0.0, 0.0, hip_z - 0.015 * s, 0.072 * s, 0.045 * s, "raiderSash", verts=16)
    band.scale = (1.05, 1.32, 1.0)

    # Arms: the left swings against the legs (forward, guarding, as he strikes); the right holds the
    # blade forward as he walks, and raises and brings it down as he strikes.
    for side, sgn in (("l", 1), ("r", -1)):
        if side == "r":
            if strike is not None:
                a, bend = STRIKE_POSES[strike]
            else:
                # Held forward, the blade before him.
                a, bend = (-15.0 - math.sin(t) * ARM_SWING * 0.4) if walking else -15.0, -65.0
        else:
            a = (-sgn * math.sin(t) * ARM_SWING) if walking else (-35.0 if strike is not None else 3.0)
            bend = -40.0 if strike is not None else 18.0
        sh = Vector((0.0, sgn * 0.11 * s, shoulder_z - 0.03 * s))
        elbow = sh + _rot_y((0, 0, -0.15 * s), a)
        hand = elbow + _rot_y((0, 0, -0.14 * s), a + bend)
        _limb(B, "arm_" + side, sh, elbow, hand, 0.027 * s, 0.022 * s, "skin")
        _ball(B, "hand_" + side, hand.x, hand.y, hand.z, 0.022 * s, "skin")
        if side == "r":
            # The blade, on along the forearm and curving: a hilt in the fist, a crossguard, the steel.
            along = (hand - elbow).normalized()
            curve = _rot_y(tuple(along), -18.0) if strike is None else _rot_y(tuple(along), 14.0)
            B.pole("hilt", hand - along * 0.04 * s, hand + along * 0.03 * s, 0.012 * s, "hilt", verts=6)
            guard = hand + along * 0.035 * s
            B.pole("guard", guard + Vector((0, 0.03 * s, 0)), guard - Vector((0, 0.03 * s, 0)), 0.008 * s, "hilt", verts=5)
            mid = guard + along * 0.12 * s
            B.pole("blade", guard, mid, 0.014 * s, "steel", verts=6)
            B.pole("blade", mid, mid + curve * 0.12 * s, 0.011 * s, "steel", verts=6)

    # Neck, head and the red head wrap, its tail hanging behind.
    head_z = shoulder_z + 0.1 * s
    B.cylinder("neck", 0.0, 0.0, shoulder_z - 0.01 * s, 0.03 * s, 0.05 * s, "skin", verts=8)
    _ball(B, "head", 0.006 * s, 0.0, head_z, 0.064 * s, "skin", sz=1.12)
    _ball(B, "hair", -0.014 * s, 0.0, head_z + 0.014 * s, 0.062 * s, "hair", sz=1.05)
    _ball(B, "wrap", -0.008 * s, 0.0, head_z + 0.04 * s, 0.072 * s, "raiderWrap", sz=0.6)
    B.pole("wrap_tail", (-0.06 * s, 0.0, head_z + 0.03 * s), (-0.1 * s, 0.0, head_z - 0.09 * s), 0.016 * s, "raiderWrap", verts=6)


def build_raider(B, facing="se", step=0, steps=WALK_STEPS, breath=None, strike=None, fall=None, **_):
    """The raider: walking (`step`), standing (`breath`), striking (`strike` 0 to 3) or falling
    (`fall` 0 to 3, toppling backwards), turned to `facing`."""
    if facing not in FACINGS:
        raise ValueError(f"raider facing must be one of {sorted(FACINGS)}, got {facing!r}")
    _materials(B)
    if fall is not None:
        raider_figure(B, walking=False)
        angle = math.radians(FALL_ANGLES[fall])
        # Backwards about his heels, lifted a little so his back rests on the ground, not under it.
        topple = Matrix.Translation((0.0, 0.0, 0.07 * math.sin(angle))) @ Matrix.Rotation(-angle, 4, 'Y')
        _rotate_all(B, topple)
    elif strike is not None:
        raider_figure(B, walking=False, strike=strike)
    else:
        raider_figure(B, walking=breath is None, step=step, steps=steps, breath=breath or 0)
    _turn(B, FACINGS[facing])
    if fall is not None:
        shadow(B, 0.3, 0.2, up=0.05)
    else:
        shadow(B, 0.18, 0.12, 0.04)
    return 1


def build_fallen(B, **_):
    """One of the city's people struck down, lying under a pale cloth: a long low shape, the head's
    round at one end, the feet's at the other."""
    _materials(B)
    # Legs, the shoulders' hump and the head under the cloth, lying on the ground.
    _ball(B, "legs", -0.12, 0.0, 0.04, 0.1, "fallenCloth", sz=0.42, sx=1.7)
    _ball(B, "body", 0.1, 0.0, 0.055, 0.12, "fallenCloth", sz=0.55, sx=1.15)
    _ball(B, "head", 0.27, 0.0, 0.07, 0.07, "fallenCloth", sz=0.95)
    for sgn in (1, -1):
        _ball(B, "feet", -0.28, sgn * 0.04, 0.05, 0.034, "fallenCloth", sz=1.1)
    _turn(B, 20.0)
    shadow(B, 0.34, 0.18, 0.0)
    return 1
