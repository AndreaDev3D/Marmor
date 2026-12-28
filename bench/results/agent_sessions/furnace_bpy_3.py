import bpy, bmesh, math, sys, os
from mathutils import Vector

OUT = os.path.dirname(os.path.abspath(__file__))
bpy.ops.wm.read_factory_settings(use_empty=True)

def mat(name, col, metal, rough, emit=None):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*col, 1)
    b.inputs["Metallic"].default_value = metal
    b.inputs["Roughness"].default_value = rough
    if emit:
        b.inputs["Emission Color"].default_value = (*emit, 1)
        b.inputs["Emission Strength"].default_value = 8.0
    return m

M_BODY = mat("PaintedPanel", (0.62, 0.58, 0.50), 0.1, 0.6)
M_DARK = mat("DarkSteel", (0.16, 0.16, 0.17), 0.85, 0.45)
M_MID = mat("GreySteel", (0.32, 0.32, 0.33), 0.8, 0.4)
M_RUST = mat("RustySteel", (0.22, 0.17, 0.14), 0.6, 0.7)
M_COPPER = mat("Copper", (0.85, 0.42, 0.15), 1.0, 0.35)
M_GLOW = mat("FireGlow", (1.0, 0.35, 0.05), 0.0, 0.5, emit=(1.0, 0.33, 0.03))
M_HOLE = mat("HoleBlack", (0.02, 0.02, 0.02), 0.0, 0.9)
M_LED = mat("LedBlue", (0.2, 0.8, 1.0), 0.0, 0.3, emit=(0.2, 0.8, 1.0))
M_HAZ_Y = mat("HazardOrange", (0.9, 0.5, 0.05), 0.1, 0.5)
M_HAZ_K = mat("HazardBlack", (0.03, 0.03, 0.03), 0.1, 0.5)
M_GLASS = mat("GaugeFace", (0.85, 0.85, 0.8), 0.0, 0.2)
M_HOSE = mat("BraidedHose", (0.35, 0.35, 0.37), 0.9, 0.35)

objs = []

def finish(o, m, smooth=False):
    o.data.materials.clear()
    o.data.materials.append(m)
    bpy.context.view_layer.objects.active = o
    for ob in bpy.context.selected_objects:
        ob.select_set(False)
    o.select_set(True)
    for mod in list(o.modifiers):
        bpy.ops.object.modifier_apply(modifier=mod.name)
    if smooth:
        bpy.ops.object.shade_smooth_by_angle(angle=math.radians(40))
    else:
        bpy.ops.object.shade_flat()
    objs.append(o)
    return o

def box(name, size, loc, m, bevel=0.0, segs=2, rot=None):
    bpy.ops.mesh.primitive_cube_add(size=1, location=loc)
    o = bpy.context.object
    o.name = name
    o.scale = size
    if rot:
        o.rotation_euler = rot
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if bevel > 0:
        b = o.modifiers.new("b", "BEVEL")
        b.width = bevel
        b.segments = segs
        b.limit_method = 'ANGLE'
    return finish(o, m, smooth=bevel > 0 and segs > 1)

def cyl(name, r, depth, loc, m, verts=32, rot=None, r2=None, bevel=0.0):
    if r2 is None:
        bpy.ops.mesh.primitive_cylinder_add(vertices=verts, radius=r, depth=depth, location=loc)
    else:
        bpy.ops.mesh.primitive_cone_add(vertices=verts, radius1=r, radius2=r2, depth=depth, location=loc)
    o = bpy.context.object
    o.name = name
    if rot:
        o.rotation_euler = rot
        bpy.ops.object.transform_apply(location=False, rotation=True, scale=False)
    if bevel > 0:
        b = o.modifiers.new("b", "BEVEL")
        b.width = bevel
        b.segments = 2
        b.limit_method = 'ANGLE'
    return finish(o, m, smooth=True)

def tube(name, r_out, r_in, depth, loc, m, verts=32):
    """closed hollow tube along Z"""
    bm = bmesh.new()
    top_o, top_i, bot_o, bot_i = [], [], [], []
    for i in range(verts):
        a = 2 * math.pi * i / verts
        c, s = math.cos(a), math.sin(a)
        bot_o.append(bm.verts.new((r_out * c, r_out * s, -depth / 2)))
        top_o.append(bm.verts.new((r_out * c, r_out * s, depth / 2)))
        bot_i.append(bm.verts.new((r_in * c, r_in * s, -depth / 2)))
        top_i.append(bm.verts.new((r_in * c, r_in * s, depth / 2)))
    for i in range(verts):
        j = (i + 1) % verts
        bm.faces.new((bot_o[i], bot_o[j], top_o[j], top_o[i]))
        bm.faces.new((top_i[i], top_i[j], bot_i[j], bot_i[i]))
        bm.faces.new((top_o[i], top_o[j], top_i[j], top_i[i]))
        bm.faces.new((bot_i[i], bot_i[j], bot_o[j], bot_o[i]))
    me = bpy.data.meshes.new(name)
    bm.normal_update()
    bm.to_mesh(me)
    o = bpy.data.objects.new(name, me)
    bpy.context.collection.objects.link(o)
    o.location = loc
    for p in me.polygons:
        p.use_smooth = True
    return finish(o, m, smooth=True)

def prism(name, pts, depth, loc, m, axis='Y', bevel=0.0):
    """2D polygon (u,v) extruded; axis Y: u->x v->z ; axis X: u->y v->z ; axis Z: u->x v->y"""
    bm = bmesh.new()
    def P(u, v, w):
        if axis == 'Y':
            return (u, w, v)
        if axis == 'X':
            return (w, u, v)
        return (u, v, w)
    f = [bm.verts.new(P(u, v, -depth / 2)) for u, v in pts]
    b = [bm.verts.new(P(u, v, depth / 2)) for u, v in pts]
    bm.faces.new(f)
    bm.faces.new(list(reversed(b)))
    n = len(pts)
    for i in range(n):
        j = (i + 1) % n
        bm.faces.new((f[i], f[j], b[j], b[i]))
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    o = bpy.data.objects.new(name, me)
    bpy.context.collection.objects.link(o)
    o.location = loc
    if bevel > 0:
        bv = o.modifiers.new("b", "BEVEL")
        bv.width = bevel
        bv.segments = 1
        bv.limit_method = 'ANGLE'
    return finish(o, m)

def octo(w, h, c):
    x, z = w / 2, h / 2
    return [(-x + c, -z), (x - c, -z), (x, -z + c), (x, z - c), (x - c, z), (-x + c, z), (-x, z - c), (-x, -z + c)]

def hose(name, pts, r, m, clamp_at=()):
    cu = bpy.data.curves.new(name, 'CURVE')
    cu.dimensions = '3D'
    cu.bevel_depth = r
    cu.bevel_resolution = 3
    cu.use_fill_caps = True
    sp = cu.splines.new('BEZIER')
    sp.bezier_points.add(len(pts) - 1)
    for bp, p in zip(sp.bezier_points, pts):
        bp.co = p
        bp.handle_left_type = 'VECTOR'
        bp.handle_right_type = 'VECTOR'
    cu.resolution_u = 2
    o = bpy.data.objects.new(name, cu)
    bpy.context.collection.objects.link(o)
    # round corners via bevel of polyline: use poly with fillet points instead
    bpy.context.view_layer.objects.active = o
    for ob in bpy.context.selected_objects:
        ob.select_set(False)
    o.select_set(True)
    bpy.ops.object.convert(target='MESH')
    o = bpy.context.object
    return finish(o, m, smooth=True)

def fillet(pts, rad=0.08, n=5):
    """round the corners of a polyline"""
    out = [Vector(pts[0])]
    for i in range(1, len(pts) - 1):
        p0, p1, p2 = Vector(pts[i - 1]), Vector(pts[i]), Vector(pts[i + 1])
        d0 = (p0 - p1).normalized()
        d2 = (p2 - p1).normalized()
        a = p1 + d0 * rad
        b = p1 + d2 * rad
        for k in range(n + 1):
            t = k / n
            q = (1 - t) ** 2 * a + 2 * (1 - t) * t * p1 + t * t * b
            out.append(q)
    out.append(Vector(pts[-1]))
    return out

def rivet(loc, axis, r=0.014):
    rot = {'X': (0, math.pi / 2, 0), 'Y': (math.pi / 2, 0, 0), 'Z': None}[axis]
    return cyl("Rivet", r, 0.016, loc, M_MID, verts=8, rot=rot)

# ---------------- dimensions ----------------
W, D = 1.10, 1.30           # body width (x) and depth (y)
Z0, Z1 = 0.215, 1.41         # body bottom/top
hx, hy = W / 2, D / 2
FY = -hy                      # front face y

# feet
for sx in (-1, 1):
    for sy in (-1, 1):
        box("Foot", (0.24, 0.24, 0.10), (sx * 0.47, sy * 0.54, 0.05), M_DARK, bevel=0.02)
# base plate
box("BasePlate", (1.26, 1.45, 0.12), (0, 0, 0.155), M_RUST, bevel=0.015)
# hazard stripe on base front
box("HazardBack", (0.64, 0.01, 0.07), (0, -0.726, 0.155), M_HAZ_K)
for i in range(8):
    x = -0.28 + i * 0.08
    box("HazardStripe", (0.035, 0.012, 0.075), (x, -0.728, 0.155), M_HAZ_Y, rot=(0, math.radians(35), 0))

# main body
box("Body", (W, D, Z1 - Z0), (0, 0, (Z0 + Z1) / 2), M_BODY, bevel=0.02)
# horizontal seam on top (top view middle line)
box("TopSeam", (W - 0.04, 0.012, 0.006), (0, 0.02, Z1 + 0.002), M_MID)

# lower dark band (front & back) and bottom corner blocks
box("LowerBandFront", (W - 0.02, 0.02, 0.24), (0, FY - 0.005, Z0 + 0.12), M_RUST, bevel=0.01)
box("LowerBandBack", (W - 0.02, 0.02, 0.24), (0, hy + 0.005, Z0 + 0.12), M_RUST, bevel=0.01)

# corner caps (top and bottom)
for sx in (-1, 1):
    for sy in (-1, 1):
        for zc, hgt in ((Z1 - 0.12, 0.26), (Z0 + 0.12, 0.25)):
            box("CornerCap", (0.27, 0.27, hgt + 0.03), (sx * (hx - 0.105), sy * (hy - 0.105), zc), M_DARK, bevel=0.055, segs=1)
            # rivets on caps front/back and sides
            rivet((sx * (hx - 0.07), sy * (hy + 0.032), zc + (0.07 if zc > 1 else -0.06)), 'Y')
            rivet((sx * (hx + 0.032), sy * (hy - 0.07), zc + (0.07 if zc > 1 else -0.06)), 'X')

# rivets across body faces
for x in (-0.38, -0.2, 0.2, 0.38):
    rivet((x, FY - 0.003, 1.37), 'Y')
    rivet((x, hy + 0.003, 1.37), 'Y')
for z in (0.55, 0.85, 1.15):
    rivet((-0.48, FY - 0.003, z), 'Y')
    rivet((0.48, FY - 0.003, z), 'Y')
for y in (-0.32, 0.0, 0.32):
    for sx in (-1, 1):
        rivet((sx * (hx + 0.003), y, 1.37), 'X')
        rivet((sx * (hx + 0.003), y, 0.48), 'X')
for x in (-0.38, 0.38):
    for y in (-0.45, -0.05, 0.12, 0.5):
        rivet((x, y, Z1 + 0.003), 'Z')

# ---------------- front door ----------------
DZ = 0.85
prism("DoorFrame", octo(0.72, 0.64, 0.09), 0.03, (0, FY - 0.015, DZ), M_DARK, bevel=0.008)
prism("Door", octo(0.62, 0.54, 0.07), 0.035, (0, FY - 0.045, DZ), M_RUST, bevel=0.01)
# window
prism("WindowFrame", octo(0.34, 0.22, 0.03), 0.02, (-0.01, FY - 0.07, DZ + 0.09), M_DARK, bevel=0.004)
box("WindowGlow", (0.28, 0.01, 0.16), (-0.01, FY - 0.081, DZ + 0.09), M_GLOW)
for i in range(5):
    box("WindowBar", (0.018, 0.016, 0.17), (-0.13 + i * 0.06, FY - 0.085, DZ + 0.09), M_DARK)
# hinges (left)
for z in (DZ + 0.13, DZ - 0.13):
    box("HingeLeaf", (0.12, 0.02, 0.07), (-0.30, FY - 0.07, z), M_MID, bevel=0.005)
    cyl("HingePin", 0.022, 0.10, (-0.37, FY - 0.07, z), M_MID, verts=12)
# latch (right)
cyl("LatchHub", 0.04, 0.03, (0.19, FY - 0.075, DZ - 0.02), M_MID, verts=16, rot=(math.pi / 2, 0, 0))
box("LatchLever", (0.05, 0.03, 0.24), (0.14, FY - 0.09, DZ - 0.10), M_MID, bevel=0.01, rot=(0, math.radians(-40), 0))
box("LatchKeeper", (0.05, 0.04, 0.12), (0.33, FY - 0.07, DZ), M_MID, bevel=0.008)
rivet((0.33, FY - 0.092, DZ + 0.03), 'Y')
rivet((0.33, FY - 0.092, DZ - 0.03), 'Y')
for x, z in ((-0.22, DZ - 0.22), (0.22, DZ - 0.22), (0.22, DZ + 0.22), (-0.2, DZ + 0.22)):
    rivet((x, FY - 0.065, z), 'Y')

# ash drawer
box("DrawerPanel", (0.64, 0.035, 0.19), (0, FY - 0.03, 0.345), M_DARK, bevel=0.01)
box("DrawerInset", (0.56, 0.01, 0.13), (0, FY - 0.05, 0.345), M_RUST, bevel=0.004)
box("HandleBar", (0.32, 0.025, 0.025), (0, FY - 0.11, 0.345), M_MID, bevel=0.01)
for x in (-0.16, 0.16):
    box("HandlePost", (0.025, 0.07, 0.025), (x, FY - 0.08, 0.345), M_MID, bevel=0.008)
for x in (-0.29, 0.29):
    for z in (0.29, 0.40):
        rivet((x, FY - 0.05, z), 'Y')

# ---------------- chimney ----------------
CX, CY = -0.02, 0.30
prism("ChimneyFlange", octo(0.36, 0.36, 0.1), 0.06, (CX, CY, Z1 + 0.03), M_DARK, axis='Z', bevel=0.01)
tube("ChimneyCopperRing", 0.15, 0.10, 0.03, (CX, CY, Z1 + 0.06), M_COPPER)
cyl("ChimneyPipe", 0.13, 0.30, (CX, CY, Z1 + 0.20), M_DARK)
cyl("ChimneyCollar", 0.155, 0.03, (CX, CY, 1.63), M_COPPER)
tube("ChimneySleeve", 0.165, 0.11, 0.26, (CX, CY, 1.77), M_MID, verts=40)
tube("ChimneyCollarTop", 0.165, 0.11, 0.025, (CX, CY, 1.91), M_COPPER, verts=40)
tube("ChimneyTop", 0.135, 0.115, 0.16, (CX, CY, 1.98), M_DARK)
cyl("ChimneySoot", 0.116, 0.02, (CX, CY, 1.93), M_HOLE, verts=24)
# perforations as dark discs on the sleeve
for row in range(5):
    z = 1.68 + row * 0.045
    n = 18
    for k in range(n):
        a = 2 * math.pi * (k + 0.5 * (row % 2)) / n
        x = CX + 0.166 * math.cos(a)
        y = CY + 0.166 * math.sin(a)
        o = cyl("Perf", 0.014, 0.006, (x, y, z), M_HOLE, verts=8, rot=(math.pi / 2, 0, a + math.pi / 2))

# ---------------- hopper (top front) ----------------
HY = -0.40
bm_pts_out = 0.34
def hopper():
    bm = bmesh.new()
    # tapered open box built from 2 rings, wall thickness
    def ring(w, d, z):
        return [bm.verts.new((x, y, z)) for x, y in ((-w, -d), (w, -d), (w, d), (-w, d))]
    ob = ring(0.13, 0.11, 0.0)
    ot = ring(0.17, 0.15, 0.13)
    it = ring(0.15, 0.13, 0.13)
    ib = ring(0.11, 0.09, 0.02)
    def quadloop(a, b):
        for i in range(4):
            j = (i + 1) % 4
            bm.faces.new((a[i], a[j], b[j], b[i]))
    quadloop(ob, ot)
    quadloop(ot, it)
    quadloop(it, ib)
    bm.faces.new(list(reversed(ob)))
    bm.faces.new(ib)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new("Hopper")
    bm.to_mesh(me)
    o = bpy.data.objects.new("Hopper", me)
    bpy.context.collection.objects.link(o)
    o.location = (0, HY, Z1)
    return finish(o, M_MID)
hopper()
cyl("HopperThroat", 0.1, 0.01, (0, HY, Z1 + 0.025), M_HOLE, verts=4, rot=(0, 0, math.pi / 4))
# lid, propped open at back
la = math.radians(25)
hy0, hz0 = HY + 0.16, Z1 + 0.13
box("HopperLid", (0.34, 0.014, 0.26), (0, hy0 + math.sin(la) * 0.13, hz0 + math.cos(la) * 0.13), M_DARK, bevel=0.004, rot=(-la, 0, 0))
box("LidGrip", (0.10, 0.03, 0.025), (0, hy0 + math.sin(la) * 0.25 - 0.02, hz0 + math.cos(la) * 0.25), M_MID, bevel=0.006, rot=(-la, 0, 0))
for x in (-0.12, 0.12):
    cyl("LidHinge", 0.018, 0.06, (x, hy0, hz0), M_MID, verts=12, rot=(0, math.pi / 2, 0))

# ---------------- +X side (control box + vent box + hoses) ----------------
SX = hx
# control box
box("CtrlBox", (0.08, 0.34, 0.32), (SX + 0.04, -0.29, 0.75), M_DARK, bevel=0.02)
box("CtrlScreen", (0.01, 0.12, 0.05), (SX + 0.083, -0.34, 0.84), M_HOLE)
for i in range(3):
    box("CtrlLED", (0.008, 0.022, 0.03), (SX + 0.088, -0.375 + i * 0.03, 0.84), M_LED)
cyl("CtrlLampR", 0.012, 0.01, (SX + 0.085, -0.2, 0.84), M_COPPER, verts=10, rot=(0, math.pi / 2, 0))
cyl("CtrlKnob", 0.035, 0.03, (SX + 0.095, -0.24, 0.68), M_MID, verts=16, rot=(0, math.pi / 2, 0))
box("CtrlKnobGrip", (0.03, 0.015, 0.06), (SX + 0.115, -0.24, 0.68), M_DARK, bevel=0.005)
for y in (-0.43, -0.15):
    for z in (0.62, 0.88):
        rivet((SX + 0.082, y, z), 'X', r=0.01)
# vent box
box("VentBox", (0.10, 0.44, 0.52), (SX + 0.05, 0.22, 0.74), M_MID, bevel=0.03)
box("VentInset", (0.02, 0.32, 0.32), (SX + 0.10, 0.22, 0.73), M_HOLE)
for i in range(8):
    box("VentSlat", (0.025, 0.32, 0.018), (SX + 0.106, 0.22, 0.60 + i * 0.037), M_MID, rot=(0, math.radians(-25), 0))
# hoses on +X side
HX = SX + 0.04
p1 = fillet([(HX, -0.36, 0.91), (HX, -0.36, 1.12), (HX, 0.36, 1.12), (HX, 0.36, 1.0)], 0.09)
hose("HoseTop", p1, 0.025, M_HOSE)
p2 = fillet([(HX, -0.36, 0.59), (HX, -0.36, 0.37), (HX, 0.16, 0.37), (HX, 0.16, 0.48)], 0.09)
hose("HoseBottom", p2, 0.025, M_HOSE)
cyl("HoseCapEnd", 0.04, 0.05, (HX + 0.01, 0.36, 1.12), M_MID, verts=16, rot=(0, math.pi / 2, 0))
for loc in ((HX, -0.02, 1.12), (HX, -0.10, 0.37)):
    box("HoseClamp", (0.07, 0.035, 0.09), (loc[0] - 0.01, loc[1], loc[2]), M_COPPER, bevel=0.006)

# ---------------- -X side (grille box + hose) ----------------
NX = -hx
box("SideGrilleBox", (0.10, 0.36, 0.42), (NX - 0.05, 0.12, 0.79), M_MID, bevel=0.03)
box("SideGrilleInset", (0.02, 0.22, 0.28), (NX - 0.10, 0.12, 0.79), M_HOLE)
for i in range(7):
    box("SideGrilleSlat", (0.02, 0.24, 0.018), (NX - 0.105, 0.12, 0.68 + i * 0.037), M_MID)
NHX = NX - 0.04
p3 = fillet([(NHX, -0.10, 1.12), (NHX, -0.32, 1.12), (NHX, -0.32, 0.48), (NHX, -0.10, 0.48)], 0.09)
hose("HoseLeft", p3, 0.025, M_HOSE)
for z in (1.12, 0.48):
    cyl("HosePort", 0.035, 0.06, (NX - 0.02, -0.10, z), M_MID, verts=16, rot=(0, math.pi / 2, 0))
box("HoseClampL", (0.07, 0.09, 0.035), (NHX - 0.01, -0.32, 0.80), M_COPPER, bevel=0.006)

# -------------- +X front side: small control/gauge plate seen in front view --------------
box("GaugePlate", (0.04, 0.10, 0.30), (SX + 0.02, -0.56, 0.84), M_MID, bevel=0.01)
cyl("Gauge", 0.04, 0.02, (SX + 0.02, -0.62, 0.72), M_MID, verts=20, rot=(math.pi / 2, 0, 0))
cyl("GaugeFace", 0.032, 0.005, (SX + 0.02, -0.632, 0.72), M_GLASS, verts=20, rot=(math.pi / 2, 0, 0))
for i in range(3):
    box("FrontLED", (0.02, 0.008, 0.025), (SX + 0.02, -0.612, 0.92 - i * 0.035), M_LED)

# ---------------- join per object kept, export ----------------
tris = 0
dg = bpy.context.evaluated_depsgraph_get()
for o in objs:
    me = o.data
    me.calc_loop_triangles()
    tris += len(me.loop_triangles)
print("TRIS", tris)

# group under an empty
root = bpy.data.objects.new("Furnace", None)
bpy.context.collection.objects.link(root)
for o in objs:
    o.parent = root

bpy.ops.object.select_all(action='SELECT')
bpy.ops.export_scene.gltf(filepath=os.path.join(OUT, "model.glb"), export_format='GLB', use_selection=False, export_apply=True)

# ---------------- preview renders ----------------
if "--render" in sys.argv:
    sc = bpy.context.scene
    sc.render.engine = 'BLENDER_EEVEE'
    sc.render.resolution_x = 700
    sc.render.resolution_y = 700
    world = bpy.data.worlds.new("w")
    sc.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs[0].default_value = (0.8, 0.8, 0.82, 1)
    world.node_tree.nodes["Background"].inputs[1].default_value = 0.8
    bpy.ops.object.light_add(type='SUN', rotation=(math.radians(50), math.radians(10), math.radians(-30)))
    bpy.context.object.data.energy = 3.0
    cam_d = bpy.data.cameras.new("cam")
    cam = bpy.data.objects.new("cam", cam_d)
    sc.collection.objects.link(cam)
    sc.camera = cam
    tgt = Vector((0, 0, 1.0))
    views = {"front": Vector((0, -6, 1.0)), "side": Vector((6, 0, 1.0)), "top": Vector((0, -0.001, 7)),
             "iso": Vector((4.2, -4.2, 3.6)), "back": Vector((-4, 4.5, 2.5))}
    for n, p in views.items():
        cam.location = p
        cam.rotation_euler = (tgt - p).to_track_quat('-Z', 'Y').to_euler()
        cam_d.type = 'ORTHO'
        cam_d.ortho_scale = 2.4
        sc.render.filepath = os.path.join(OUT, "render_" + n + ".png")
        bpy.ops.render.render(write_still=True)
