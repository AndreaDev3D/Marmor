import bpy, bmesh, math, sys, os
from mathutils import Vector, Matrix, Euler

OUT = os.path.dirname(os.path.abspath(__file__))
P = 1.0 / 276.0
bpy.ops.wm.read_factory_settings(use_empty=True)
scn = bpy.context.scene

def mat(name, col, metal, rough, emit=None, strength=0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes.get("Principled BSDF")
    b.inputs["Base Color"].default_value = (*col, 1)
    b.inputs["Metallic"].default_value = metal
    b.inputs["Roughness"].default_value = rough
    if emit:
        b.inputs["Emission Color"].default_value = (*emit, 1)
        b.inputs["Emission Strength"].default_value = strength
    return m

CREAM = mat("PaintedCream", (0.70, 0.66, 0.56), 0.15, 0.65)
DARK = mat("DarkSteel", (0.16, 0.16, 0.17), 0.85, 0.5)
STEEL = mat("Steel", (0.33, 0.33, 0.34), 0.9, 0.4)
RUST = mat("RustedIron", (0.17, 0.15, 0.14), 0.75, 0.7)
VENT = mat("VentGrey", (0.45, 0.44, 0.42), 0.6, 0.5)
COPPER = mat("CopperOrange", (0.80, 0.36, 0.10), 0.9, 0.35)
BLACK = mat("Soot", (0.02, 0.02, 0.02), 0.0, 0.9)
GLOW = mat("FireGlow", (1.0, 0.35, 0.05), 0.0, 0.5, (1.0, 0.35, 0.05), 6.0)
LED = mat("BlueLED", (0.2, 0.7, 1.0), 0.0, 0.3, (0.2, 0.7, 1.0), 8.0)
AMBER = mat("AmberLED", (1.0, 0.5, 0.1), 0.0, 0.3, (1.0, 0.5, 0.1), 5.0)
HOSE = mat("BraidedHose", (0.38, 0.38, 0.40), 0.8, 0.45)
HAZ = mat("HazardOrange", (0.95, 0.55, 0.08), 0.1, 0.6)
GLASS = mat("GaugeFace", (0.85, 0.85, 0.82), 0.0, 0.2)
SCREEN = mat("Screen", (0.03, 0.05, 0.07), 0.2, 0.2)

objs = []

def finish(o, m, smooth=True):
    o.data.materials.clear()
    o.data.materials.append(m)
    objs.append(o)
    if smooth:
        o.data.shade_smooth()
        o.data.set_sharp_from_angle(angle=math.radians(35))
    return o

def apply_mods(o):
    bpy.context.view_layer.objects.active = o
    for md in list(o.modifiers):
        bpy.ops.object.modifier_apply(modifier=md.name)

def box(name, c, s, m, bevel=0.0, seg=1, rot=None):
    bpy.ops.mesh.primitive_cube_add(size=1, location=c)
    o = bpy.context.object
    o.name = name
    o.scale = s
    if rot:
        o.rotation_euler = rot
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if bevel > 0:
        b = o.modifiers.new("b", "BEVEL")
        b.width = bevel
        b.segments = seg
        b.limit_method = 'NONE'
        apply_mods(o)
    return finish(o, m)

def cyl(name, c, r, d, m, axis='Z', verts=24, rot=None, fill='NGON'):
    bpy.ops.mesh.primitive_cylinder_add(vertices=verts, radius=r, depth=d, location=c, end_fill_type=fill)
    o = bpy.context.object
    o.name = name
    if axis == 'X':
        o.rotation_euler = (0, math.pi / 2, 0)
    elif axis == 'Y':
        o.rotation_euler = (math.pi / 2, 0, 0)
    if rot:
        o.rotation_euler = rot
    return finish(o, m)

def tube(name, c, r, d, wall, m, verts=32):
    bpy.ops.mesh.primitive_cylinder_add(vertices=verts, radius=r, depth=d, location=c, end_fill_type='NOTHING')
    o = bpy.context.object
    o.name = name
    s = o.modifiers.new("s", "SOLIDIFY")
    s.thickness = wall
    s.offset = -1
    s.use_even_offset = True
    apply_mods(o)
    return finish(o, m)

def pipe(name, pts, r, m, bend=0.06):
    # round corners
    pts = [Vector(p) for p in pts]
    out = [pts[0]]
    for i in range(1, len(pts) - 1):
        a, b, c = pts[i - 1], pts[i], pts[i + 1]
        d1 = (b - a).normalized(); d2 = (c - b).normalized()
        br = min(bend, (b - a).length * 0.5, (c - b).length * 0.5)
        p0 = b - d1 * br; p2 = b + d2 * br
        for k in range(7):
            t = k / 6
            out.append((1 - t) ** 2 * p0 + 2 * (1 - t) * t * b + t * t * p2)
    out.append(pts[-1])
    cu = bpy.data.curves.new(name, 'CURVE')
    cu.dimensions = '3D'
    sp = cu.splines.new('POLY')
    sp.points.add(len(out) - 1)
    for i, p in enumerate(out):
        sp.points[i].co = (*p, 1)
    cu.bevel_depth = r
    cu.bevel_resolution = 3
    cu.use_fill_caps = True
    o = bpy.data.objects.new(name, cu)
    scn.collection.objects.link(o)
    bpy.context.view_layer.objects.active = o
    o.select_set(True)
    bpy.ops.object.convert(target='MESH')
    o = bpy.context.object
    return finish(o, m)

def prism(name, quad, y0, y1, m):
    # quad: 4 (x,z) points, extruded along y
    bm = bmesh.new()
    vs = [bm.verts.new((x, y0, z)) for x, z in quad] + [bm.verts.new((x, y1, z)) for x, z in quad]
    bm.faces.new(vs[0:4][::-1]); bm.faces.new(vs[4:8])
    for i in range(4):
        j = (i + 1) % 4
        bm.faces.new((vs[i], vs[j], vs[j + 4], vs[i + 4]))
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new(name); bm.to_mesh(me)
    o = bpy.data.objects.new(name, me); scn.collection.objects.link(o)
    return finish(o, m, smooth=False)

# ---------------- dimensions
BX, BY = 0.543, 0.66          # body half sizes
Z0, Z1 = 0.217, 1.406         # body bottom/top
FY = -BY                      # front face y

# feet & base
for sx in (-1, 1):
    for sy in (-1, 1):
        cyl("Foot", (sx * 0.485, sy * 0.58, 0.0325), 0.12, 0.065, DARK, verts=8)
box("BaseFrame", (0, 0, 0.141), (1.246, 1.43, 0.152), RUST, bevel=0.02)
box("BaseTrim", (0, 0, 0.205), (1.20, 1.38, 0.025), DARK, bevel=0.008)
# hazard stripes on base front
hw, hz0, hz1 = 0.32, 0.105, 0.193
yb = -0.715
box("HazardBack", (0, yb - 0.004, 0.149), (0.66, 0.012, 0.10), BLACK)
n = 8
step = 2 * hw / n
for i in range(n):
    x0 = -hw + i * step + 0.01
    w = step * 0.5
    sl = (hz1 - hz0)
    q = [(x0, hz0), (x0 + w, hz0), (min(x0 + w + sl, hw), hz1), (min(x0 + sl, hw), hz1)]
    q = [(max(min(x, hw), -hw), z) for x, z in q]
    prism("HazardStripe", q, yb - 0.012, yb - 0.008, HAZ)

# body
box("Body", (0, 0, (Z0 + Z1) / 2), (2 * BX, 2 * BY, Z1 - Z0), CREAM, bevel=0.015, seg=2)
# top seam
box("TopSeam", (0, 0.0, Z1), (2 * BX - 0.04, 0.012, 0.006), DARK)
for sx in (-1, 1):
    box("SideSeam", (sx * BX, 0.0, Z1 - 0.05), (0.006, 0.012, 0.1), DARK)

# corner caps
for sx in (-1, 1):
    for sy in (-1, 1):
        s = (0.27, 0.27, 0.30)
        box("CornerCapTop", (sx * (BX - s[0] / 2 + 0.025), sy * (BY - s[1] / 2 + 0.025), Z1 - s[2] / 2 + 0.025), s, DARK, bevel=0.07)
        s = (0.25, 0.25, 0.24)
        box("CornerCapBot", (sx * (BX - s[0] / 2 + 0.025), sy * (BY - s[1] / 2 + 0.025), Z0 + s[2] / 2 - 0.0), s, DARK, bevel=0.06)

# front: door
DZ = 0.848
box("DoorFrame", (0, FY - 0.02, DZ), (0.725, 0.04, 0.62), DARK, bevel=0.06)
box("DoorPanel", (0, FY - 0.045, DZ), (0.62, 0.02, 0.52), RUST, bevel=0.045)
box("WindowFrame", (0, FY - 0.055, 0.942), (0.33, 0.02, 0.20), DARK, bevel=0.02)
box("WindowGlow", (0, FY - 0.06, 0.942), (0.27, 0.02, 0.15), GLOW)
for i in range(5):
    box("WindowBar", (-0.108 + i * 0.054, FY - 0.072, 0.942), (0.018, 0.012, 0.16), DARK)
for z in (1.06, 0.717):
    cyl("Hinge", (-0.39, FY - 0.04, z), 0.028, 0.13, STEEL, verts=16)
    box("HingeLeaf", (-0.33, FY - 0.055, z), (0.12, 0.012, 0.07), STEEL, bevel=0.005)
# latch
box("LatchBlock", (0.37, FY - 0.05, 0.85), (0.07, 0.04, 0.14), STEEL, bevel=0.01)
cyl("LatchPivot", (0.27, FY - 0.07, 0.844), 0.035, 0.05, STEEL, axis='Y', verts=16)
ang = math.radians(-55)
L = 0.2
cx, cz = 0.27 - math.sin(-ang) * 0 , 0.844
dx, dz = math.cos(math.radians(235)) * L, math.sin(math.radians(235)) * L
box("LatchLever", (0.27 + dx / 2, FY - 0.09, 0.844 + dz / 2), (L, 0.025, 0.035), STEEL, bevel=0.008,
    rot=(0, -math.atan2(dz, dx), 0))
cyl("LatchGrip", (0.27 + dx, FY - 0.09, 0.844 + dz), 0.025, 0.05, DARK, axis='Y', verts=12)
# bar to latch block
box("LatchBar", (0.33, FY - 0.075, 0.844), (0.12, 0.02, 0.03), STEEL, bevel=0.005)

# ash drawer
box("DrawerPlate", (0, FY - 0.015, 0.348), (0.66, 0.03, 0.21), DARK, bevel=0.03)
box("DrawerFace", (0, FY - 0.032, 0.348), (0.58, 0.012, 0.15), RUST, bevel=0.01)
pipe("DrawerHandle", [(-0.17, FY - 0.03, 0.35), (-0.17, FY - 0.08, 0.35), (0.17, FY - 0.08, 0.35), (0.17, FY - 0.03, 0.35)], 0.016, STEEL, bend=0.03)

# bolts
def bolt(p, axis):
    cyl("Bolt", p, 0.014, 0.014, STEEL, axis=axis, verts=8)
for x in (-0.44, -0.2, 0.2, 0.44):
    bolt((x, FY - 0.005, 1.33), 'Y')
for x in (-0.44, 0.44):
    for z in (0.55, 0.75, 0.95, 1.15):
        bolt((x, FY - 0.005, z), 'Y')
for x, z in ((-0.33, 1.12), (0.33, 1.12), (-0.33, 0.58), (0.33, 0.58)):
    bolt((x, FY - 0.045, z), 'Y')
for x in (-0.28, 0.28):
    bolt((x, FY - 0.035, 0.42), 'Y'); bolt((x, FY - 0.035, 0.28), 'Y')
for sx in (-1, 1):
    for y in (-0.4, -0.15, 0.15, 0.4):
        bolt((sx * (BX + 0.005), y, 1.33), 'X')
        bolt((sx * (BX + 0.005), y, 0.30), 'X')
for x in (-0.4, 0.4):
    for y in (-0.35, 0.0, 0.35):
        bolt((x, y + 0.05, Z1 + 0.004), 'Z')

# ---- right side (+X)
RX = BX
CY, CZ = -0.27, 0.764
box("ControlBox", (RX + 0.06, CY, CZ), (0.12, 0.34, 0.31), DARK, bevel=0.025)
box("ControlScreen", (RX + 0.122, CY + 0.02, CZ + 0.07), (0.01, 0.22, 0.08), SCREEN)
for i in range(4):
    box("LED", (RX + 0.128, CY - 0.07 + i * 0.03, CZ + 0.08), (0.008, 0.018, 0.012), LED)
box("LEDAmber", (RX + 0.128, CY + 0.1, CZ + 0.08), (0.008, 0.02, 0.02), AMBER)
cyl("Knob", (RX + 0.135, CY + 0.06, CZ - 0.05), 0.03, 0.03, STEEL, axis='X', verts=16)
box("KnobLever", (RX + 0.155, CY + 0.06, CZ - 0.05), (0.012, 0.012, 0.07), DARK)
for i in range(3):
    box("Label", (RX + 0.123, CY - 0.09, CZ - 0.02 - i * 0.025), (0.004, 0.08, 0.008), STEEL)
# front face of control box: LEDs + gauge (seen from front)
for i in range(3):
    box("LEDFront", (RX + 0.05, CY - 0.172, CZ + 0.08 - i * 0.03), (0.012, 0.008, 0.018), LED)
cyl("GaugeRim", (RX + 0.06, CY - 0.175, CZ - 0.08), 0.04, 0.02, STEEL, axis='Y', verts=20)
cyl("GaugeFace", (RX + 0.06, CY - 0.186, CZ - 0.08), 0.032, 0.005, GLASS, axis='Y', verts=20)

VY, VZ = 0.246, 0.75
box("VentBoxR", (RX + 0.065, VY, VZ), (0.13, 0.435, 0.50), VENT, bevel=0.035)
box("VentRecessR", (RX + 0.13, VY, VZ - 0.01), (0.01, 0.30, 0.30), DARK, bevel=0.01)
for i in range(8):
    box("LouverR", (RX + 0.137, VY, VZ - 0.13 + i * 0.034), (0.012, 0.28, 0.014), STEEL, rot=(0, math.radians(30), 0))

PX = RX + 0.04
pipe("HoseR1", [(PX, CY + 0.06, CZ + 0.15), (PX, CY + 0.06, 1.134), (PX, 0.373, 1.134), (RX - 0.01, 0.373, 1.134)], 0.03, HOSE, bend=0.08)
cyl("HoseFlangeR", (RX + 0.015, 0.373, 1.134), 0.05, 0.03, STEEL, axis='X', verts=16)
pipe("HoseR2", [(PX, CY - 0.06, CZ - 0.15), (PX, CY - 0.06, 0.337), (PX, 0.156, 0.337), (PX, 0.156, VZ - 0.24)], 0.03, HOSE, bend=0.08)
for p in ((PX, -0.05, 1.134), (PX, -0.05, 0.337)):
    box("ClampR", p, (0.075, 0.03, 0.075), COPPER, bevel=0.01)

# ---- left side (-X)
LX = -BX
box("VentBoxL", (LX - 0.065, 0.235, 0.79), (0.13, 0.33, 0.40), VENT, bevel=0.035)
box("VentRecessL", (LX - 0.13, 0.235, 0.79), (0.01, 0.22, 0.26), DARK, bevel=0.01)
for i in range(7):
    box("LouverL", (LX - 0.137, 0.235, 0.69 + i * 0.033), (0.012, 0.2, 0.013), STEEL, rot=(0, math.radians(-30), 0))
box("VentFrontFins", (LX - 0.065, 0.235 - 0.168, 0.79), (0.08, 0.01, 0.3), DARK, bevel=0.004)
LPX = LX - 0.06
pipe("HoseL", [(LX - 0.01, -0.25, 1.15), (LPX, -0.25, 1.15), (LPX, -0.25, 0.39), (LX - 0.01, -0.25, 0.39)], 0.028, HOSE, bend=0.07)
for z in (1.15, 0.39):
    cyl("HoseFlangeL", (LX - 0.012, -0.25, z), 0.045, 0.025, STEEL, axis='X', verts=16)
box("ClampL", (LPX, -0.25, 0.8), (0.07, 0.07, 0.03), COPPER, bevel=0.01)
# back panel
box("BackPanel", (0, BY + 0.015, 0.78), (0.6, 0.03, 0.55), DARK, bevel=0.03)
for x in (-0.25, 0.25):
    for z in (0.55, 1.0):
        bolt((x, BY + 0.032, z), 'Y')

# ---- hopper (top front)
HY = -0.36
bm = bmesh.new()
def ring(w, d, z):
    return [bm.verts.new((sx * w / 2, HY + sy * d / 2, z)) for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
b0 = ring(0.40, 0.36, Z1); t0 = ring(0.50, 0.46, Z1 + 0.11)
bm.faces.new(b0[::-1])
for i in range(4):
    j = (i + 1) % 4
    bm.faces.new((b0[i], b0[j], t0[j], t0[i]))
me = bpy.data.meshes.new("Hopper"); bm.to_mesh(me)
ho = bpy.data.objects.new("Hopper", me); scn.collection.objects.link(ho)
sd = ho.modifiers.new("s", "SOLIDIFY"); sd.thickness = 0.025; sd.offset = 1
apply_mods(ho)
finish(ho, STEEL)
box("HopperRim", (0, HY, Z1 + 0.11), (0.53, 0.49, 0.02), DARK, bevel=0.006)
# hide inner rim overlap: make rim a frame
bpy.data.objects.remove(objs.pop(), do_unlink=True)
for sx in (-1, 1):
    box("HopperRimS", (sx * 0.255, HY, Z1 + 0.115), (0.03, 0.49, 0.02), DARK, bevel=0.005)
for sy in (-1, 1):
    box("HopperRimF", (0, HY + sy * 0.235, Z1 + 0.115), (0.48, 0.03, 0.02), DARK, bevel=0.005)
box("HopperSoot", (0, HY, Z1 + 0.015), (0.38, 0.34, 0.01), BLACK)
# lid hinged at back, slightly open
hy = HY + 0.23
lid = box("HopperLid", (0, 0, 0), (0.46, 0.30, 0.025), STEEL, bevel=0.008)
lid.data.transform(Matrix.Translation((0, -0.15, 0)))
lid.location = (0, hy, Z1 + 0.14)
lid.rotation_euler = (math.radians(-15), 0, 0)
box("LidHandle", (0, -0.29, 0.02), (0.14, 0.03, 0.02), DARK, bevel=0.005).parent = lid
objs[-1].matrix_parent_inverse = Matrix.Identity(4)
for sx in (-1, 1):
    cyl("LidHinge", (sx * 0.15, hy, Z1 + 0.135), 0.018, 0.07, DARK, axis='X', verts=12)

# ---- chimney
CHY = 0.30
cyl("ChimneyFlange", (0, CHY, Z1 + 0.04), 0.17, 0.08, DARK, verts=8)
tube("ChimneyRing", (0, CHY, Z1 + 0.085), 0.135, 0.02, 0.02, COPPER, verts=8)
cyl("ChimneyLower", (0, CHY, 1.55), 0.115, 0.14, DARK, verts=32)
tube("ChimneySleeve", (0, CHY, 1.746), 0.175, 0.318, 0.012, STEEL, verts=40)
cyl("SleeveCap", (0, CHY, 1.592), 0.17, 0.01, DARK, verts=40)
for z in (1.605, 1.888):
    tube("SleeveBand", (0, CHY, z), 0.181, 0.035, 0.01, COPPER, verts=40)
tube("ChimneyTop", (0, CHY, 1.98), 0.138, 0.14, 0.015, DARK, verts=32)
cyl("ChimneyInside", (0, CHY, 1.96), 0.125, 0.01, BLACK, verts=32)
rows = 4
for rI in range(rows):
    z = 1.66 + rI * 0.06
    for k in range(14):
        a = (k + 0.5 * (rI % 2)) / 14 * 2 * math.pi
        r = 0.176
        o = cyl("Perf", (r * math.cos(a), CHY + r * math.sin(a), z), 0.017, 0.006, BLACK, verts=10)
        o.rotation_euler = (0, math.pi / 2, 0)
        o.rotation_euler.rotate(Euler((0, 0, a)))

# ---- join per material-ish: keep separate objects but apply transforms
bpy.ops.object.select_all(action='DESELECT')
for o in scn.objects:
    if o.type == 'MESH':
        o.select_set(True)
bpy.context.view_layer.objects.active = [o for o in scn.objects if o.type == 'MESH'][0]
bpy.ops.object.parent_clear(type='CLEAR_KEEP_TRANSFORM')
bpy.ops.object.transform_apply(location=False, rotation=True, scale=True)

# join everything into one object named Furnace
bpy.ops.object.join()
fur = bpy.context.object
fur.name = "Furnace"
bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
bpy.ops.object.mode_set(mode='EDIT')
bpy.ops.mesh.select_all(action='SELECT')
bpy.ops.mesh.remove_doubles(threshold=0.0001)
bpy.ops.object.mode_set(mode='OBJECT')
# center
import numpy as np
co = np.array([v.co[:] for v in fur.data.vertices])
mn, mx = co.min(0), co.max(0)
off = Vector((-(mn[0] + mx[0]) / 2, -(mn[1] + mx[1]) / 2, -mn[2]))
fur.data.transform(Matrix.Translation(off))
print("SIZE", mx - mn, "TRIS", sum(len(p.vertices) - 2 for p in fur.data.polygons))

bpy.ops.export_scene.gltf(filepath=os.path.join(OUT, "model.glb"), export_format='GLB', use_selection=False)

# ---------------- previews
if "--render" in sys.argv:
    scn.render.engine = 'BLENDER_EEVEE'
    scn.render.resolution_x = 700; scn.render.resolution_y = 700
    w = bpy.data.worlds.new("w"); scn.world = w
    w.use_nodes = True
    w.node_tree.nodes["Background"].inputs[0].default_value = (0.8, 0.8, 0.82, 1)
    w.node_tree.nodes["Background"].inputs[1].default_value = 0.8
    sun = bpy.data.objects.new("sun", bpy.data.lights.new("sun", 'SUN'))
    sun.data.energy = 3.5
    sun.rotation_euler = (math.radians(50), 0, math.radians(-35))
    scn.collection.objects.link(sun)
    cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam")); scn.collection.objects.link(cam)
    scn.camera = cam
    tgt = Vector((0, 0, 1.0))
    views = {"front": (0, -6, 1.0), "side": (6, 0, 1.0), "top": (0, 0, 7), "iso": (4.5, -4.5, 4.0), "back": (-4, 4.5, 3.0)}
    for nme, p in views.items():
        cam.location = p
        d = tgt - Vector(p) if nme != "top" else Vector((0, 0, -1))
        cam.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
        if nme == "top":
            cam.rotation_euler = (0, 0, 0)
            cam.location = (0, 0, 7)
        cam.data.type = 'ORTHO'
        cam.data.ortho_scale = 2.4
        if nme == "front" or nme == "side":
            cam.location = (p[0], p[1], 1.03)
            cam.rotation_euler = (Vector((0, 0, 1.03)) - Vector(cam.location)).to_track_quat('-Z', 'Y').to_euler()
        if nme in ("iso", "back"):
            cam.data.ortho_scale = 3.0
        scn.render.filepath = os.path.join(OUT, "prev_" + nme + ".png")
        bpy.ops.render.render(write_still=True)
