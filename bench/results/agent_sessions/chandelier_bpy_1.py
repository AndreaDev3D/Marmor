import bpy, math, sys
from mathutils import Vector, Matrix

argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
RENDER = "render" in argv

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
MODEL = []

# ---------------- materials ----------------
def mat(name, col, metal, rough, emit=None, strength=0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*col, 1)
    b.inputs["Metallic"].default_value = metal
    b.inputs["Roughness"].default_value = rough
    if emit:
        b.inputs["Emission Color"].default_value = (*emit, 1)
        b.inputs["Emission Strength"].default_value = strength
    return m

IRON = mat("WroughtIron", (0.022, 0.02, 0.019), 0.8, 0.62)
IRON2 = mat("IronBurnished", (0.035, 0.03, 0.026), 0.85, 0.45)
WAX = mat("CandleWax", (0.85, 0.78, 0.62), 0.0, 0.45)
WICK = mat("Wick", (0.02, 0.015, 0.01), 0.0, 0.9)
FLAME = mat("Flame", (1.0, 0.62, 0.18), 0.0, 0.5, (1.0, 0.55, 0.12), 6.0)

def make_obj(name, verts, faces, material, sharp_angle=40):
    me = bpy.data.meshes.new(name)
    me.from_pydata([tuple(v) for v in verts], [], faces)
    me.validate()
    for p in me.polygons:
        p.use_smooth = True
    try:
        me.set_sharp_from_angle(angle=math.radians(sharp_angle))
    except Exception as e:
        print("sharp fail", e)
    me.materials.append(material)
    ob = bpy.data.objects.new(name, me)
    scene.collection.objects.link(ob)
    MODEL.append(ob)
    return ob

# ---------------- primitives ----------------
def lathe(profile, segs=32):
    """profile list of (r,z) from axis to axis; first and last r must be 0."""
    verts, faces = [], []
    rings = []
    for (r, z) in profile:
        if r < 1e-9:
            verts.append((0, 0, z)); rings.append([len(verts) - 1])
        else:
            idx = []
            for i in range(segs):
                a = 2 * math.pi * i / segs
                verts.append((r * math.cos(a), r * math.sin(a), z)); idx.append(len(verts) - 1)
            rings.append(idx)
    for A, B in zip(rings[:-1], rings[1:]):
        if len(A) == 1 and len(B) == 1:
            continue
        if len(A) == 1:
            for i in range(segs):
                faces.append((A[0], B[i], B[(i + 1) % segs]))
        elif len(B) == 1:
            for i in range(segs):
                faces.append((A[i], B[0], A[(i + 1) % segs]))
        else:
            for i in range(segs):
                j = (i + 1) % segs
                faces.append((A[i], B[i], B[j], A[j]))
    # orient outward: profile goes bottom->top along outer side, ok
    return verts, faces

def sweep(pts, radii, sides=10, closed=False):
    pts = [Vector(p) for p in pts]
    n = len(pts)
    if not isinstance(radii, (list, tuple)):
        radii = [radii] * n
    tans = []
    for i in range(n):
        if closed:
            t = pts[(i + 1) % n] - pts[i - 1]
        else:
            t = pts[min(i + 1, n - 1)] - pts[max(i - 1, 0)]
        tans.append(t.normalized())
    up = Vector((0, 0, 1)) if abs(tans[0].z) < 0.9 else Vector((1, 0, 0))
    nrm = (up - tans[0] * up.dot(tans[0])).normalized()
    verts, faces = [], []
    for i in range(n):
        t = tans[i]
        nrm = (nrm - t * nrm.dot(t)).normalized()
        b = t.cross(nrm)
        for k in range(sides):
            a = 2 * math.pi * k / sides
            verts.append(tuple(pts[i] + radii[i] * (math.cos(a) * nrm + math.sin(a) * b)))
    segs = n if closed else n - 1
    for i in range(segs):
        i2 = (i + 1) % n
        for k in range(sides):
            k2 = (k + 1) % sides
            faces.append((i * sides + k, i * sides + k2, i2 * sides + k2, i2 * sides + k))
    if not closed:
        c0 = len(verts); verts.append(tuple(pts[0] - tans[0] * radii[0] * 0.3))
        c1 = len(verts); verts.append(tuple(pts[-1] + tans[-1] * radii[-1] * 0.3))
        last = (n - 1) * sides
        for k in range(sides):
            k2 = (k + 1) % sides
            faces.append((c0, k2, k))
            faces.append((c1, last + k, last + k2))
    return verts, faces

def catmull(ctrl, per=10):
    P = [ctrl[0]] + list(ctrl) + [ctrl[-1]]
    out = []
    for i in range(1, len(P) - 2):
        p0, p1, p2, p3 = [Vector(p) for p in P[i - 1:i + 3]]
        for s in range(per):
            t = s / per
            t2, t3 = t * t, t * t * t
            out.append(0.5 * ((2 * p1) + (-p0 + p2) * t + (2 * p0 - 5 * p1 + 4 * p2 - p3) * t2 + (-p0 + 3 * p1 - 3 * p2 + p3) * t3))
    out.append(Vector(ctrl[-1]))
    return out

def transform(verts, M):
    return [tuple(M @ Vector(v)) for v in verts]

# ---------------- central column ----------------
col_prof = [(0, 0), (0.006, 0.002), (0.011, 0.009), (0.016, 0.02), (0.018, 0.031), (0.016, 0.042),
            (0.01, 0.051), (0.008, 0.058), (0.015, 0.064), (0.02, 0.07), (0.015, 0.078), (0.014, 0.088),
            (0.025, 0.1), (0.038, 0.113), (0.05, 0.13), (0.056, 0.15), (0.053, 0.168), (0.044, 0.182),
            (0.042, 0.188), (0.05, 0.192), (0.058, 0.198), (0.058, 0.205), (0.054, 0.208), (0.054, 0.237),
            (0.058, 0.24), (0.058, 0.247), (0.048, 0.253), (0.034, 0.262), (0.026, 0.276), (0.027, 0.295),
            (0.034, 0.318), (0.04, 0.345), (0.04, 0.365), (0.034, 0.39), (0.023, 0.415), (0.018, 0.44),
            (0.019, 0.452), (0.03, 0.457), (0.031, 0.468), (0.02, 0.474), (0.016, 0.49), (0.016, 0.52),
            (0.022, 0.535), (0.028, 0.55), (0.028, 0.56), (0.02, 0.57), (0.008, 0.576), (0, 0.578)]
v, f = lathe(col_prof, 40)
make_obj("Column", v, f, IRON2, 35)

# top eye on column
def eye(z_center, radius, wire, rot_z=0, name="Eye"):
    pts = [(radius * math.cos(2 * math.pi * i / 24), 0, z_center + radius * math.sin(2 * math.pi * i / 24)) for i in range(24)]
    v, f = sweep(pts, wire, 10, closed=True)
    v = transform(v, Matrix.Rotation(rot_z, 4, 'Z'))
    return make_obj(name, v, f, IRON)

COL_TOP = 0.578
eye(COL_TOP + 0.016, 0.016, 0.0055, 0, "ColumnEye")

# ---------------- arms ----------------
ARM_R = 0.0085
arm_ctrl = [(0.035, 0.222), (0.085, 0.262), (0.14, 0.27), (0.19, 0.232), (0.245, 0.168),
            (0.31, 0.142), (0.375, 0.178), (0.42, 0.25), (0.442, 0.32), (0.45, 0.372)]
arm_pts = catmull([(x, 0, z) for x, z in arm_ctrl], 8)

def arm_z_at(r):
    best = None
    for a, b in zip(arm_pts[:-1], arm_pts[1:]):
        if (a.x - r) * (b.x - r) <= 0 and a.x != b.x:
            t = (r - a.x) / (b.x - a.x)
            z = a.z + (b.z - a.z) * t
            if best is None or z < best:
                best = z
    return best

# taper arm slightly toward the end
n = len(arm_pts)
arm_rad = [ARM_R * (1.0 - 0.2 * i / (n - 1)) for i in range(n)]
av, af = sweep(arm_pts, arm_rad, 10)

# lower scroll: spiral from column curling up under the arm
SC = Vector((0.125, 0, 0.0))
R0, R1, turns = 0.075, 0.012, 1.8
def spiral_pts(cz):
    pts = []
    N = 60
    for i in range(N + 1):
        u = i / N
        th = math.pi - u * turns * 2 * math.pi
        R = R0 + (R1 - R0) * u
        pts.append(Vector((SC.x + R * math.cos(th), 0, cz + R * math.sin(th))))
    return pts
# choose centre height so the top of the scroll touches the arm underside
Rtop = R0 + (R1 - R0) * (0.25 / turns)
cz = arm_z_at(SC.x) - ARM_R - 0.006 - Rtop + 0.004
sp = spiral_pts(cz)
print("scroll centre z", cz, "start", sp[0])
sr = [0.006 * (1 - 0.35 * i / (len(sp) - 1)) for i in range(len(sp))]
sv, sf = sweep(sp, sr, 10)

# small outer scroll curl hanging below the drip pan
OC = Vector((0.39, 0, 0.0))
def outer_scroll():
    pts = []
    N = 34
    zc = arm_z_at(0.41)
    for i in range(N + 1):
        u = i / N
        th = math.radians(60) + u * 1.35 * 2 * math.pi
        R = 0.032 + (0.008 - 0.032) * u
        pts.append(Vector((0.405 - 0.032 * math.cos(math.radians(60)) + R * math.cos(th) - 0.0, 0,
                           zc - 0.032 * math.sin(math.radians(60)) + R * math.sin(th))))
    return pts
osp = outer_scroll()
orr = [0.005 * (1 - 0.3 * i / (len(osp) - 1)) for i in range(len(osp))]
ov, of = sweep(osp, orr, 8)

# drip pan, cup, candle, wick, flame (profiles at arm end)
PX = 0.45
PZ = 0.372
pan_prof = [(0, PZ - 0.004), (0.014, PZ - 0.004), (0.035, PZ + 0.0), (0.054, PZ + 0.008), (0.063, PZ + 0.02),
            (0.066, PZ + 0.026), (0.062, PZ + 0.027), (0.056, PZ + 0.017), (0.045, PZ + 0.009),
            (0.02, PZ + 0.004), (0, PZ + 0.004)]
cup_prof = [(0, PZ), (0.019, PZ), (0.02, PZ + 0.02), (0.023, PZ + 0.032), (0.024, PZ + 0.036),
            (0.019, PZ + 0.036), (0.0, PZ + 0.036)]
CB = PZ + 0.028
CT = CB + 0.115
candle_prof = [(0, CB), (0.0145, CB), (0.0145, CT - 0.004), (0.013, CT - 0.0005), (0.009, CT),
               (0.004, CT - 0.002), (0, CT - 0.002)]
wick_prof = [(0, CT - 0.003), (0.0012, CT - 0.003), (0.0012, CT + 0.01), (0.0008, CT + 0.012), (0, CT + 0.012)]
FB = CT + 0.006
flame_prof = [(0, FB), (0.003, FB + 0.001), (0.0055, FB + 0.005), (0.0068, FB + 0.011), (0.0065, FB + 0.017),
              (0.0052, FB + 0.024), (0.0034, FB + 0.031), (0.0016, FB + 0.037), (0, FB + 0.042)]

parts = {
    "Arm": (av, af, IRON), "Scroll": (sv, sf, IRON), "OuterScroll": (ov, of, IRON),
}
lv = {}
for nm, prof, segs, m in [("DripPan", pan_prof, 32, IRON2), ("CandleCup", cup_prof, 24, IRON2),
                          ("Candle", candle_prof, 24, WAX), ("Wick", wick_prof, 6, WICK),
                          ("Flame", flame_prof, 16, FLAME)]:
    v, f = lathe(prof, segs)
    v = [(x + PX, y, z) for x, y, z in v]
    parts[nm] = (v, f, m)

for k in range(8):
    M = Matrix.Rotation(2 * math.pi * k / 8 + math.pi / 8, 4, 'Z')
    for nm, (v, f, m) in parts.items():
        ang = 50 if nm in ("Candle", "DripPan", "CandleCup") else 60
        make_obj(f"{nm}_{k+1}", transform(v, M), f, m, ang)

# ---------------- tie ring ----------------
RING_R = 0.31
rz = arm_z_at(RING_R)
print("ring z", rz)
rpts = [(RING_R * math.cos(2 * math.pi * i / 96), RING_R * math.sin(2 * math.pi * i / 96), rz - 0.001) for i in range(96)]
v, f = sweep(rpts, 0.0075, 10, closed=True)
make_obj("TieRing", v, f, IRON)
# collars where ring meets each arm
for k in range(8):
    a = 2 * math.pi * k / 8 + math.pi / 8
    prof = [(0, -0.009), (0.0105, -0.009), (0.012, -0.006), (0.012, 0.006), (0.0105, 0.009), (0, 0.009)]
    v, f = lathe(prof, 16)
    # orient collar axis along ring tangent (y) at the ring point
    M = Matrix.Rotation(a, 4, 'Z') @ Matrix.Translation((RING_R, 0, rz)) @ Matrix.Rotation(math.pi / 2, 4, 'X')
    make_obj(f"RingCollar_{k+1}", transform(v, M), f, IRON2, 50)

# ---------------- chain ----------------
WIRE = 0.0055
HW = 0.014     # half width of link centreline
HL = 0.017     # half straight length
pitch = 2 * HL + 2 * HW - 4 * WIRE

def link_pts():
    pts = []
    for i in range(10):  # right straight + top semicircle etc.
        pass
    N = 14
    for i in range(N + 1):
        a = -math.pi / 2 + math.pi * i / N  # not used
    # stadium in x-z plane, long axis z
    seq = []
    for i in range(N):  # top semicircle
        a = math.pi * i / N
        seq.append((HW * math.cos(a), 0, HL + HW * math.sin(a)))
    for i in range(1, 4):
        seq.append((-HW, 0, HL - 2 * HL * i / 4))
    for i in range(N):
        a = math.pi + math.pi * i / N
        seq.append((HW * math.cos(a), 0, -HL + HW * math.sin(a)))
    for i in range(1, 4):
        seq.append((HW, 0, -HL + 2 * HL * i / 4))
    # first point top semicircle start (HW,0,HL) - ensure straight segment
    return seq

PLATE_BOT = 1.152
EYE_Z = PLATE_BOT - 0.014          # ceiling eye centre
start_inner = COL_TOP + 0.016 + 0.016 - WIRE    # inner top of column eye ... link bottom inner rests here
end_inner = EYE_Z - 0.014 + WIRE
span = end_inner - start_inner
# link inner bottom at start_inner - ... approx: links count
nlinks = max(1, round((span + 2 * WIRE + 0.0) / pitch))
print("links", nlinks, "pitch", pitch, "span", span)
lp = link_pts()
lv_, lf_ = sweep(lp, WIRE, 8, closed=True)
# place links evenly between column eye and ceiling eye
link_len_in = 2 * HL + 2 * HW - 2 * WIRE  # inner length
z0 = start_inner - WIRE     # bottom of first link's wire centre sits inside column eye
z1 = end_inner + WIRE
step = (z1 - z0 - (2 * HL + 2 * HW)) / max(1, nlinks - 1) if nlinks > 1 else 0
for i in range(nlinks):
    zc = z0 + HL + HW + i * step
    M = Matrix.Translation((0, 0, zc)) @ Matrix.Rotation(math.pi / 2 if i % 2 == 0 else 0, 4, 'Z')
    make_obj(f"ChainLink_{i+1:02d}", transform(lv_, M), lf_, IRON, 60)

# ---------------- ceiling plate ----------------
plate_prof = [(0, PLATE_BOT), (0.012, PLATE_BOT), (0.02, PLATE_BOT + 0.004), (0.026, PLATE_BOT + 0.01),
              (0.05, PLATE_BOT + 0.02), (0.09, PLATE_BOT + 0.03), (0.115, PLATE_BOT + 0.036),
              (0.125, PLATE_BOT + 0.04), (0.128, 1.192), (0.13, 1.2), (0, 1.2)]
v, f = lathe(plate_prof, 48)
make_obj("CeilingPlate", v, f, IRON2, 35)
eye(EYE_Z, 0.014, 0.0055, math.pi / 2 if nlinks % 2 == 0 else 0, "CeilingEye")

# ---------------- normalise placement ----------------
import mathutils
minz = min((ob.matrix_world @ Vector(c)).z for ob in MODEL for c in ob.bound_box)
maxz = max((ob.matrix_world @ Vector(c)).z for ob in MODEL for c in ob.bound_box)
for ob in MODEL:
    ob.location.z -= minz
xs = [(ob.matrix_world @ Vector(c)) for ob in MODEL for c in ob.bound_box]
print("BOUNDS x", min(p.x for p in xs), max(p.x for p in xs), "y", min(p.y for p in xs), max(p.y for p in xs), "z", minz, maxz)
tris = sum(sum(len(p.vertices) - 2 for p in ob.data.polygons) for ob in MODEL)
print("TRIS", tris, "OBJECTS", len(MODEL))

for ob in bpy.data.objects:
    ob.select_set(ob in MODEL)
bpy.context.view_layer.update()
bpy.ops.export_scene.gltf(filepath=bpy.path.abspath("//") + "model.glb" if bpy.data.filepath else "model.glb",
                          export_format='GLB', use_selection=True, export_apply=True)

# ---------------- preview renders ----------------
if RENDER:
    try:
        scene.render.engine = 'BLENDER_EEVEE'
    except Exception:
        scene.render.engine = 'BLENDER_EEVEE_NEXT'
    scene.render.resolution_x = 900
    scene.render.resolution_y = 1000
    world = bpy.data.worlds.new("W"); scene.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs[0].default_value = (0.55, 0.55, 0.58, 1)
    world.node_tree.nodes["Background"].inputs[1].default_value = 0.8
    bpy.ops.mesh.primitive_plane_add(size=6)
    gp = bpy.context.object
    gp.data.materials.append(mat("Ground", (0.5, 0.48, 0.45), 0, 0.8))
    def light(name, loc, energy, size=2):
        ld = bpy.data.lights.new(name, 'AREA'); ld.energy = energy; ld.size = size
        lo = bpy.data.objects.new(name, ld); scene.collection.objects.link(lo)
        lo.location = loc
        d = Vector((0, 0, 0.6)) - Vector(loc)
        lo.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
    light("Key", (2.5, -2.5, 3), 900)
    light("Fill", (-3, -1, 1.5), 300)
    light("Rim", (0, 3, 2.5), 500)
    cam_d = bpy.data.cameras.new("Cam"); cam = bpy.data.objects.new("Cam", cam_d)
    scene.collection.objects.link(cam); scene.camera = cam
    views = {"front": ((0, -3.4, 0.75), (0, 0, 0.6), 60),
             "persp": ((2.2, -2.4, 1.6), (0, 0, 0.55), 60),
             "low": ((1.2, -1.6, 0.15), (0, 0, 0.45), 35),
             "top": ((0.01, -0.3, 3.0), (0, 0, 0.4), 35),
             "detail": ((0.75, -0.75, 0.55), (0.2, -0.2, 0.33), 50),
             "chain": ((0.35, -0.45, 1.0), (0, 0, 0.9), 50)}
    sel = argv[1:] if len(argv) > 1 else list(views)
    for nm in sel:
        loc, tgt, lens = views[nm]
        cam.location = loc; cam_d.lens = lens
        cam.rotation_euler = (Vector(tgt) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
        import os
        scene.render.filepath = os.path.join(os.getcwd(), f"render_{nm}.png")
        bpy.ops.render.render(write_still=True)
