import bpy, bmesh, math, sys, os
from mathutils import Vector

D = os.path.dirname(os.path.abspath(__file__))
bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene

def mat(name, col, met, rough, emit=None):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*col, 1)
    b.inputs["Metallic"].default_value = met
    b.inputs["Roughness"].default_value = rough
    if emit:
        b.inputs["Emission Color"].default_value = (*emit, 1)
        b.inputs["Emission Strength"].default_value = 3.0
    return m

M_BODY = mat("PaintedPanel", (0.70, 0.66, 0.57), 0.1, 0.7)
M_STEEL = mat("DarkSteel", (0.16, 0.16, 0.17), 0.85, 0.5)
M_GREY = mat("GreyMetal", (0.32, 0.32, 0.33), 0.8, 0.45)
M_LIGHT = mat("LightMetal", (0.55, 0.55, 0.55), 0.85, 0.35)
M_ORANGE = mat("Copper", (0.85, 0.38, 0.12), 0.9, 0.35)
M_HAZ = mat("HazardOrange", (0.85, 0.42, 0.05), 0.1, 0.6)
M_BLACK = mat("Black", (0.02, 0.02, 0.02), 0.2, 0.8)
M_GLOW = mat("FireGlow", (1.0, 0.35, 0.05), 0.0, 0.5, emit=(1.0, 0.35, 0.05))
M_LED = mat("LEDCyan", (0.2, 0.8, 1.0), 0.0, 0.3, emit=(0.2, 0.8, 1.0))
M_RUST = mat("Rust", (0.35, 0.15, 0.06), 0.3, 0.85)
M_HOSE = mat("BraidedHose", (0.30, 0.30, 0.31), 0.9, 0.55)
M_GLASS = mat("GaugeFace", (0.85, 0.85, 0.8), 0.0, 0.2)

objs = []

def fin(o, m, smooth=False):
    o.data.materials.append(m)
    if smooth:
        for p in o.data.polygons:
            p.use_smooth = True
    objs.append(o)
    return o

def box(name, loc, size, m, bev=0.01, seg=1, rot=None):
    bpy.ops.mesh.primitive_cube_add(size=1, location=loc)
    o = bpy.context.object
    o.name = name
    o.scale = size
    if rot:
        o.rotation_euler = rot
    bpy.ops.object.transform_apply(location=False, rotation=True, scale=True)
    if bev > 0:
        md = o.modifiers.new("b", "BEVEL")
        md.width = bev
        md.segments = seg
        md.limit_method = 'ANGLE'
        bpy.ops.object.modifier_apply(modifier="b")
    return fin(o, m, smooth=False)

def cyl(name, loc, r, h, m, verts=24, rot=None, smooth=True, r2=None):
    if r2 is None:
        bpy.ops.mesh.primitive_cylinder_add(vertices=verts, radius=r, depth=h, location=loc)
    else:
        bpy.ops.mesh.primitive_cone_add(vertices=verts, radius1=r, radius2=r2, depth=h, location=loc)
    o = bpy.context.object
    o.name = name
    if rot:
        o.rotation_euler = rot
        bpy.ops.object.transform_apply(location=False, rotation=True, scale=False)
    fin(o, m, smooth)
    if smooth:
        o.data.set_sharp_from_angle(angle=math.radians(40)) if hasattr(o.data, "set_sharp_from_angle") else None
    return o

def tube(name, pts, r, m, res=10):
    cu = bpy.data.curves.new(name, 'CURVE')
    cu.dimensions = '3D'
    sp = cu.splines.new('POLY')
    sp.points.add(len(pts) - 1)
    for i, p in enumerate(pts):
        sp.points[i].co = (*p, 1)
    cu.bevel_depth = r
    cu.bevel_resolution = 3
    cu.use_fill_caps = True
    o = bpy.data.objects.new(name, cu)
    sc.collection.objects.link(o)
    bpy.context.view_layer.objects.active = o
    for ob in bpy.context.selected_objects:
        ob.select_set(False)
    o.select_set(True)
    bpy.ops.object.convert(target='MESH')
    o = bpy.context.object
    fin(o, m, True)
    return o

def rounded(pts, rad, n=4):
    """fillet a polyline's corners"""
    out = [pts[0]]
    for i in range(1, len(pts) - 1):
        p0, p1, p2 = Vector(pts[i-1]), Vector(pts[i]), Vector(pts[i+1])
        a = (p0 - p1).normalized(); b = (p2 - p1).normalized()
        s = p1 + a * rad; e = p1 + b * rad
        for k in range(n + 1):
            t = k / n
            q = (1-t)**2 * s + 2*(1-t)*t * p1 + t*t * e
            out.append(tuple(q))
    out.append(pts[-1])
    return out

# ---------------- dimensions ----------------
W, Dp = 1.16, 1.34          # body width (X), depth (Y)
Z0, Z1 = 0.22, 1.44         # body bottom/top
ZC = (Z0 + Z1) / 2
FY = -Dp / 2                # front face y
RX = W / 2

# feet
for sx in (-1, 1):
    for sy in (-1, 1):
        cyl("Foot", (sx * 0.47, sy * 0.56, 0.035), 0.12, 0.07, M_STEEL, verts=20)
        cyl("FootCap", (sx * 0.47, sy * 0.56, 0.075), 0.095, 0.015, M_GREY, verts=20)

# base frame
box("BaseFrame", (0, 0, 0.15), (1.26, 1.46, 0.14), M_GREY, bev=0.015)
box("BaseTrim", (0, 0, 0.215), (1.22, 1.42, 0.02), M_STEEL, bev=0.005)
# hazard plate front
box("HazardPlate", (0, -0.731, 0.145), (0.66, 0.01, 0.085), M_BLACK, bev=0.0)
for i in range(8):
    x = -0.29 + i * 0.083
    box("HazardStripe", (x, -0.738, 0.145), (0.035, 0.008, 0.09), M_HAZ, bev=0.0,
        rot=(0, math.radians(35), 0))
# trim stripes to plate: keep simple (stripes inside plate height)

# body
box("Body", (0, 0, ZC), (W, Dp, Z1 - Z0), M_BODY, bev=0.02, seg=2)
# top seam
box("TopSeam", (0, 0.02, Z1 + 0.001), (W - 0.1, 0.012, 0.006), M_GREY, bev=0)
# vertical edge posts (dark corner strips)
for sx in (-1, 1):
    for sy in (-1, 1):
        box("CornerPost", (sx * (RX - 0.02), sy * (Dp / 2 - 0.02), ZC), (0.07, 0.07, Z1 - Z0 - 0.3), M_GREY, bev=0.012)
# corner caps (chunky chamfered blocks), top and bottom
def corner_cap(x, y, z, top):
    bpy.ops.mesh.primitive_cube_add(size=1, location=(x, y, z))
    o = bpy.context.object
    o.scale = (0.2, 0.2, 0.22)
    bpy.ops.object.transform_apply(scale=True)
    bm = bmesh.new(); bm.from_mesh(o.data)
    # chamfer the outer vertical edge & outer top edge strongly
    sx, sy = (1 if x > 0 else -1), (1 if y > 0 else -1)
    sz = 1 if top else -1
    vs = [v for v in bm.verts if v.co.x * sx > 0 and v.co.y * sy > 0 and v.co.z * sz > 0]
    bmesh.ops.bevel(bm, geom=vs, offset=0.07, segments=1, affect='VERTICES')
    edges = [e for e in bm.edges if all((v.co.x * sx > 0.05 or v.co.y * sy > 0.05) and v.co.z * sz > 0.05 for v in e.verts)]
    bm.to_mesh(o.data); bm.free()
    md = o.modifiers.new("b", "BEVEL"); md.width = 0.012; md.limit_method = 'ANGLE'
    bpy.ops.object.modifier_apply(modifier="b")
    o.name = "CornerCap"
    fin(o, M_GREY)
    # bolts on cap
    for (fx, fy) in ((0, -1), (1, 0)):
        pass
for sx in (-1, 1):
    for sy in (-1, 1):
        corner_cap(sx * (RX - 0.07), sy * (Dp / 2 - 0.07), Z1 - 0.09, True)
        corner_cap(sx * (RX - 0.07), sy * (Dp / 2 - 0.07), Z0 + 0.09, False)

# bolts
def bolt(loc, axis, r=0.014):
    rot = {'y': (math.radians(90), 0, 0), 'x': (0, math.radians(90), 0), 'z': None}[axis]
    cyl("Bolt", loc, r, 0.016, M_LIGHT, verts=8, rot=rot)

for x in (-0.42, -0.25, 0.25, 0.42):
    bolt((x, FY - 0.004, Z1 - 0.07), 'y')
    bolt((x, FY - 0.004, Z0 + 0.36), 'y')
for z in (0.55, 0.8, 1.05):
    for x in (-0.5, 0.5):
        bolt((x, FY - 0.004, z), 'y')
for y in (-0.38, -0.15, 0.15, 0.38):
    for sx in (-1, 1):
        bolt((sx * (RX + 0.004), y, Z1 - 0.07), 'x')
        bolt((sx * (RX + 0.004), y, Z0 + 0.1), 'x')
for x in (-0.38, 0.38):
    for y in (-0.42, -0.05, 0.1, 0.45):
        bolt((x, y, Z1 + 0.004), 'z')

# ---------------- front door ----------------
DZ0, DZ1 = 0.55, 1.17
DZC = (DZ0 + DZ1) / 2
box("DoorFrame", (-0.02, FY - 0.015, DZC), (0.76, 0.03, DZ1 - DZ0), M_STEEL, bev=0.06, seg=1)
box("Door", (-0.02, FY - 0.04, DZC), (0.66, 0.03, DZ1 - DZ0 - 0.08), M_GREY, bev=0.04, seg=1)
box("DoorRust", (-0.08, FY - 0.056, DZ0 + 0.07), (0.3, 0.004, 0.03), M_RUST, bev=0.0)
# window
box("WindowFrame", (-0.05, FY - 0.06, 0.995), (0.34, 0.02, 0.2), M_STEEL, bev=0.015)
box("WindowGlow", (-0.05, FY - 0.071, 0.995), (0.28, 0.01, 0.14), M_GLOW, bev=0.0)
for i in range(4):
    box("WindowBar", (-0.05 - 0.105 + i * 0.07, FY - 0.077, 0.995), (0.018, 0.012, 0.15), M_STEEL, bev=0.0)
# hinges
for z in (1.04, 0.72):
    box("HingePlate", (-0.37, FY - 0.06, z), (0.1, 0.02, 0.09), M_GREY, bev=0.008)
    cyl("HingePin", (-0.41, FY - 0.07, z), 0.022, 0.12, M_LIGHT, verts=12)
# latch
cyl("LatchHub", (0.24, FY - 0.07, 0.86), 0.045, 0.04, M_LIGHT, verts=16, rot=(math.radians(90), 0, 0))
box("LatchLever", (0.19, FY - 0.09, 0.79), (0.04, 0.025, 0.2), M_LIGHT, bev=0.01, rot=(0, math.radians(-40), 0))
box("LatchKeeper", (0.36, FY - 0.06, 0.86), (0.06, 0.03, 0.12), M_GREY, bev=0.008)
for (x, z) in ((-0.3, 1.1), (0.26, 1.1), (-0.3, 0.62), (0.26, 0.62)):
    bolt((x, FY - 0.057, z), 'y', 0.012)

# ash drawer
box("DrawerFrame", (0.0, FY - 0.012, 0.36), (0.68, 0.025, 0.2), M_STEEL, bev=0.02)
box("Drawer", (0.0, FY - 0.03, 0.36), (0.62, 0.02, 0.15), M_GREY, bev=0.015)
tube("DrawerHandle", rounded([(-0.17, FY - 0.04, 0.37), (-0.17, FY - 0.08, 0.37), (0.17, FY - 0.08, 0.37), (0.17, FY - 0.04, 0.37)], 0.025), 0.013, M_LIGHT)
for x in (-0.28, 0.28):
    bolt((x, FY - 0.045, 0.36), 'y', 0.011)

# ---------------- hopper (top front) ----------------
HY = -0.33
HX = -0.04
def hopper():
    bm = bmesh.new()
    w0, d0, w1, d1, h = 0.44, 0.48, 0.34, 0.38, 0.14
    outer = [(-w0/2, -d0/2), (w0/2, -d0/2), (w0/2, d0/2), (-w0/2, d0/2)]
    t = 0.03
    top_o = [bm.verts.new((x, y, h)) for x, y in outer]
    top_i = [bm.verts.new((x * (w0 - 2*t) / w0, y * (d0 - 2*t) / d0, h)) for x, y in outer]
    bot_o = [bm.verts.new((x * w1 / w0, y * d1 / d0, 0)) for x, y in outer]
    bot_i = [bm.verts.new((x * (w1 - 2*t) / w0 * 0.9, y * (d1 - 2*t) / d0 * 0.9, 0.03)) for x, y in outer]
    for i in range(4):
        j = (i + 1) % 4
        bm.faces.new((top_o[i], top_o[j], top_i[j], top_i[i]))
        bm.faces.new((bot_o[j], bot_o[i], top_o[i], top_o[j]))
        bm.faces.new((top_i[i], top_i[j], bot_i[j], bot_i[i]))
    bm.faces.new(list(reversed(bot_o)))
    bm.faces.new(bot_i)
    bm.normal_update()
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new("Hopper"); bm.to_mesh(me); bm.free()
    o = bpy.data.objects.new("Hopper", me); sc.collection.objects.link(o)
    o.location = (HX, HY, Z1)
    fin(o, M_GREY)
hopper()
box("HopperDark", (HX, HY, Z1 + 0.035), (0.26, 0.3, 0.01), M_BLACK, bev=0)
# lid hinged open at back, tilted
_a = math.radians(28)
_hy, _hz = HY + 0.24, Z1 + 0.14
box("HopperLid", (HX, _hy + 0.16 * math.cos(_a), _hz + 0.16 * math.sin(_a)), (0.42, 0.32, 0.025), M_GREY, bev=0.01, rot=(_a, 0, 0))
box("LidHandle", (HX, _hy + 0.28 * math.cos(_a), _hz + 0.28 * math.sin(_a) + 0.025), (0.14, 0.025, 0.03), M_LIGHT, bev=0.006, rot=(_a, 0, 0))
for x in (-0.12, 0.12):
    cyl("LidHinge", (HX + x, HY + 0.22, Z1 + 0.14), 0.018, 0.06, M_LIGHT, verts=10, rot=(0, math.radians(90), 0))

# ---------------- chimney ----------------
CY = 0.33
CX = -0.02
# octagonal flange
cyl("ChimneyFlange", (CX, CY, Z1 + 0.02), 0.2, 0.04, M_STEEL, verts=8, smooth=False)
cyl("ChimneyFlangeRing", (CX, CY, Z1 + 0.045), 0.16, 0.012, M_ORANGE, verts=8, smooth=False)
cyl("ChimneyCollar", (CX, CY, Z1 + 0.11), 0.135, 0.15, M_STEEL, verts=32)
cyl("ChimneyRingLow", (CX, CY, Z1 + 0.195), 0.17, 0.03, M_ORANGE, verts=32)
PZ0, PZ1 = Z1 + 0.21, Z1 + 0.48
cyl("ChimneyPerforated", (CX, CY, (PZ0 + PZ1) / 2), 0.17, PZ1 - PZ0, M_LIGHT, verts=40)
cyl("ChimneyRingHigh", (CX, CY, PZ1 + 0.015), 0.17, 0.03, M_ORANGE, verts=32)
cyl("ChimneyTop", (CX, CY, PZ1 + 0.1), 0.14, 0.17, M_STEEL, verts=32)
cyl("ChimneyLip", (CX, CY, PZ1 + 0.19), 0.145, 0.02, M_GREY, verts=32)
cyl("ChimneyHole", (CX, CY, PZ1 + 0.2), 0.115, 0.006, M_BLACK, verts=24)
# perforation holes (dark discs)
rows = 4
for rI in range(rows):
    z = PZ0 + 0.04 + rI * (PZ1 - PZ0 - 0.08) / (rows - 1)
    n = 14
    for k in range(n):
        a = (k + 0.5 * (rI % 2)) * 2 * math.pi / n
        x = CX + math.cos(a) * 0.171
        y = CY + math.sin(a) * 0.171
        bpy.ops.mesh.primitive_cylinder_add(vertices=8, radius=0.019, depth=0.006, location=(x, y, z))
        o = bpy.context.object
        o.rotation_euler = (0, math.radians(90), a)
        bpy.ops.object.transform_apply(rotation=True)
        o.name = "Perforation"
        fin(o, M_BLACK)

# ---------------- left side (-X): louver box + hose ----------------
LX = -RX
box("LouverBox", (LX - 0.07, 0.1, 0.78), (0.14, 0.4, 0.46), M_GREY, bev=0.03)
box("LouverPlate", (LX - 0.145, 0.1, 0.78), (0.01, 0.3, 0.36), M_STEEL, bev=0.0)
for i in range(7):
    box("Louver", (LX - 0.152, 0.1, 0.65 + i * 0.043), (0.02, 0.26, 0.018), M_LIGHT, bev=0.004)
# front-face louver visible in front view
for i in range(6):
    box("LouverFront", (LX - 0.09, 0.1 - 0.205, 0.68 + i * 0.04), (0.08, 0.012, 0.016), M_STEEL, bev=0.0)
tube("LeftHose", rounded([(LX, -0.3, 1.18), (LX - 0.09, -0.3, 1.18), (LX - 0.09, -0.3, 0.4), (LX, -0.3, 0.4)], 0.07), 0.025, M_HOSE)
box("LeftHoseClamp", (LX - 0.09, -0.3, 0.45), (0.065, 0.065, 0.03), M_ORANGE, bev=0.005)

# ---------------- right side (+X): control box, vent, hoses ----------------
box("ControlBox", (RX + 0.06, -0.3, 0.77), (0.12, 0.34, 0.3), M_GREY, bev=0.025)
box("ControlFace", (RX + 0.123, -0.3, 0.77), (0.01, 0.29, 0.25), M_STEEL, bev=0.0)
for i in range(3):
    box("LED", (RX + 0.13, -0.4 + i * 0.035, 0.85), (0.01, 0.025, 0.02), M_LED, bev=0)
cyl("RedLight", (RX + 0.13, -0.2, 0.85), 0.014, 0.012, M_ORANGE, verts=10, rot=(0, math.radians(90), 0))
cyl("Knob", (RX + 0.14, -0.25, 0.71), 0.035, 0.03, M_LIGHT, verts=16, rot=(0, math.radians(90), 0))
box("KnobBar", (RX + 0.16, -0.25, 0.71), (0.015, 0.015, 0.07), M_BLACK, bev=0)
for i in range(3):
    box("Label", (RX + 0.13, -0.38, 0.74 - i * 0.025), (0.005, 0.08, 0.008), M_LIGHT, bev=0)
# front-facing LEDs & gauge on control box front (seen in front view)
for i in range(3):
    box("LEDFront", (RX + 0.06, -0.473, 0.85 - i * 0.03), (0.02, 0.01, 0.018), M_LED, bev=0)
cyl("Gauge", (RX + 0.06, -0.48, 0.67), 0.04, 0.02, M_LIGHT, verts=16, rot=(math.radians(90), 0, 0))
cyl("GaugeFace", (RX + 0.06, -0.491, 0.67), 0.032, 0.004, M_GLASS, verts=16, rot=(math.radians(90), 0, 0))

box("VentBox", (RX + 0.07, 0.24, 0.82), (0.14, 0.44, 0.4), M_GREY, bev=0.04, seg=2)
box("VentPlate", (RX + 0.145, 0.24, 0.81), (0.01, 0.3, 0.27), M_STEEL, bev=0)
for i in range(7):
    box("VentSlat", (RX + 0.152, 0.24, 0.71 + i * 0.035), (0.02, 0.27, 0.014), M_LIGHT, bev=0.003)

tube("RightHoseTop", rounded([(RX + 0.06, -0.34, 0.92), (RX + 0.06, -0.34, 1.1), (RX + 0.06, 0.38, 1.1), (RX, 0.38, 1.1)], 0.08), 0.022, M_HOSE)
cyl("HoseFitting", (RX + 0.02, 0.38, 1.1), 0.035, 0.05, M_LIGHT, verts=12, rot=(0, math.radians(90), 0))
tube("RightHoseBottom", rounded([(RX + 0.06, -0.36, 0.62), (RX + 0.06, -0.36, 0.4), (RX + 0.06, 0.24, 0.4), (RX + 0.06, 0.24, 0.62)], 0.08), 0.022, M_HOSE)
for (y, z) in ((0.05, 1.1), (-0.15, 0.4)):
    box("HoseClamp", (RX + 0.04, y, z), (0.04, 0.035, 0.07), M_ORANGE, bev=0.005)

# rust streaks on body
for (x, y, z, sx, sy, sz) in [(-0.3, FY - 0.001, 0.5, 0.12, 0.002, 0.03), (0.35, FY - 0.001, 0.5, 0.15, 0.002, 0.025),
                              (RX + 0.001, -0.05, 0.3, 0.002, 0.2, 0.03), (-RX - 0.001, -0.4, 0.32, 0.002, 0.2, 0.03),
                              (0.4, FY - 0.001, 1.3, 0.1, 0.002, 0.02)]:
    box("RustStreak", (x, y, z), (sx, sy, sz), M_RUST, bev=0)

# ---------------- finalize ----------------
for o in objs:
    if o.type == 'MESH':
        bpy.context.view_layer.objects.active = o
for o in bpy.data.objects:
    o.select_set(False)

# merge per material for a clean export
bymat = {}
for o in objs:
    bymat.setdefault(o.data.materials[0].name, []).append(o)
final = []
for name, lst in bymat.items():
    for o in bpy.data.objects:
        o.select_set(False)
    for o in lst:
        o.select_set(True)
    bpy.context.view_layer.objects.active = lst[0]
    bpy.ops.object.join()
    ob = bpy.context.object
    ob.name = name
    final.append(ob)

# centre on XY, ground at z=0
mn = Vector((1e9,) * 3); mx = Vector((-1e9,) * 3)
for o in final:
    for v in o.data.vertices:
        w = o.matrix_world @ v.co
        mn = Vector(map(min, mn, w)); mx = Vector(map(max, mx, w))
off = Vector((-(mn.x + mx.x) / 2, -(mn.y + mx.y) / 2, -mn.z))
for o in final:
    o.location += off
print("BBOX", mx - mn)
tris = sum(len(p.vertices) - 2 for o in final for p in o.data.polygons)
print("TRIS", tris)

for o in final:
    o.select_set(True)
bpy.ops.export_scene.gltf(filepath=os.path.join(D, "model.glb"), export_format='GLB', use_selection=True, export_apply=True)

# ---------------- preview renders ----------------
if "--render" in sys.argv:
    sc.render.engine = 'BLENDER_EEVEE'
    sc.render.resolution_x = 700; sc.render.resolution_y = 700
    w = bpy.data.worlds.new("w"); sc.world = w
    w.use_nodes = True
    w.node_tree.nodes["Background"].inputs[0].default_value = (0.8, 0.8, 0.82, 1)
    w.node_tree.nodes["Background"].inputs[1].default_value = 0.8
    ld = bpy.data.lights.new("sun", 'SUN'); ld.energy = 3
    lo = bpy.data.objects.new("sun", ld); sc.collection.objects.link(lo)
    lo.rotation_euler = (math.radians(50), math.radians(10), math.radians(-30))
    cd = bpy.data.cameras.new("cam"); cd.type = 'ORTHO'; cd.ortho_scale = 2.4
    cam = bpy.data.objects.new("cam", cd); sc.collection.objects.link(cam); sc.camera = cam
    views = {"front": ((0, -6, 1.05), (math.radians(90), 0, 0)),
             "side": ((6, 0, 1.05), (math.radians(90), 0, math.radians(90))),
             "top": ((0, 0, 7), (0, 0, 0)),
             "iso": ((3.6, -3.6, 4.2), (math.radians(58), 0, math.radians(45)))}
    for k, (loc, rot) in views.items():
        cam.location = loc; cam.rotation_euler = rot
        cd.ortho_scale = 2.4 if k != "iso" else 2.9
        sc.render.filepath = os.path.join(D, "prev_" + k + ".png")
        bpy.ops.render.render(write_still=True)
