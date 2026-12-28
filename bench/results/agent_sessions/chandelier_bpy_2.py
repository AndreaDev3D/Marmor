import bpy, bmesh, math, os, sys
from mathutils import Vector

OUT = os.path.dirname(os.path.abspath(__file__))
bpy.ops.wm.read_factory_settings(use_empty=True)
scn = bpy.context.scene

# ---------------- materials ----------------
def mat(name, col, metal, rough, emit=None, strength=0.0):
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

IRON = mat("WroughtIron", (0.045, 0.040, 0.036), 0.85, 0.58)
WAX = mat("CandleWax", (0.93, 0.85, 0.66), 0.0, 0.45)
WICK = mat("Wick", (0.02, 0.018, 0.015), 0.0, 0.9)
FLAME = mat("Flame", (1.0, 0.62, 0.18), 0.0, 0.5, (1.0, 0.55, 0.12), 6.0)

TRIS = [0]

def make_obj(name, verts, faces, material, sharp_deg=38):
    me = bpy.data.meshes.new(name)
    me.from_pydata([tuple(v) for v in verts], [], faces)
    me.update()
    bm = bmesh.new()
    bm.from_mesh(me)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-7)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(me)
    bm.free()
    me.polygons.foreach_set("use_smooth", [True] * len(me.polygons))
    me.set_sharp_from_angle(angle=math.radians(sharp_deg))
    me.materials.append(material)
    ob = bpy.data.objects.new(name, me)
    scn.collection.objects.link(ob)
    TRIS[0] += sum(len(p.vertices) - 2 for p in me.polygons)
    return ob

# ---------------- primitives ----------------
def lathe(profile, seg, cx=0.0, cy=0.0):
    verts, faces, rings = [], [], []
    for r, z in profile:
        if r < 1e-7:
            rings.append([len(verts)])
            verts.append(Vector((cx, cy, z)))
        else:
            idx = []
            for i in range(seg):
                a = 2 * math.pi * i / seg
                idx.append(len(verts))
                verts.append(Vector((cx + r * math.cos(a), cy + r * math.sin(a), z)))
            rings.append(idx)
    for A, B in zip(rings[:-1], rings[1:]):
        if len(A) == 1 and len(B) == 1:
            continue
        if len(A) == 1:
            for i in range(seg):
                faces.append((A[0], B[i], B[(i + 1) % seg]))
        elif len(B) == 1:
            for i in range(seg):
                faces.append((A[i], A[(i + 1) % seg], B[0]))
        else:
            for i in range(seg):
                j = (i + 1) % seg
                faces.append((A[i], A[j], B[j], B[i]))
    return verts, faces

def sweep(pts, radii, sides, closed=False, caps=True):
    n = len(pts)
    if closed:
        tans = [(pts[(i + 1) % n] - pts[i - 1]).normalized() for i in range(n)]
    else:
        tans = []
        for i in range(n):
            a = pts[max(i - 1, 0)]
            b = pts[min(i + 1, n - 1)]
            tans.append((b - a).normalized())
    T = tans[0]
    ref = Vector((0, 0, 1)) if abs(T.z) < 0.9 else Vector((1, 0, 0))
    N = T.cross(ref).normalized()
    verts, faces = [], []
    for i in range(n):
        T = tans[i]
        N = (N - T * N.dot(T)).normalized()
        B = T.cross(N)
        r = radii[i] if isinstance(radii, list) else radii
        for k in range(sides):
            a = 2 * math.pi * k / sides
            verts.append(pts[i] + r * (math.cos(a) * N + math.sin(a) * B))
    rng = n if closed else n - 1
    for i in range(rng):
        i2 = (i + 1) % n
        for k in range(sides):
            k2 = (k + 1) % sides
            faces.append((i * sides + k, i * sides + k2, i2 * sides + k2, i2 * sides + k))
    if not closed and caps:
        c0 = len(verts); verts.append(pts[0])
        c1 = len(verts); verts.append(pts[-1])
        for k in range(sides):
            k2 = (k + 1) % sides
            faces.append((c0, k2, k))
            faces.append((c1, (n - 1) * sides + k, (n - 1) * sides + k2))
    return verts, faces

def catmull(ctrl, per):
    P = [ctrl[0]] + ctrl + [ctrl[-1]]
    out = []
    for i in range(1, len(P) - 2):
        p0, p1, p2, p3 = P[i - 1], P[i], P[i + 1], P[i + 2]
        for s in range(per):
            t = s / per
            t2, t3 = t * t, t * t * t
            out.append(tuple(0.5 * ((2 * p1[k]) + (-p0[k] + p2[k]) * t +
                        (2 * p0[k] - 5 * p1[k] + 4 * p2[k] - p3[k]) * t2 +
                        (-p0[k] + 3 * p1[k] - 3 * p2[k] + p3[k]) * t3) for k in range(2)))
    out.append(ctrl[-1])
    return out

def spiral(c, r0, a0, direction, turns, n, shrink=0.8):
    pts = []
    for i in range(n + 1):
        t = i / n
        a = a0 + direction * t * turns * 2 * math.pi
        r = r0 * (1 - shrink * t)
        pts.append((c[0] + r * math.cos(a), c[1] + r * math.sin(a)))
    return pts

def to3d(uz, theta):
    c, s = math.cos(theta), math.sin(theta)
    return [Vector((u * c, u * s, z)) for u, z in uz]

def torus_pts(R, n, center, axis='z'):
    pts = []
    for i in range(n):
        a = 2 * math.pi * i / n
        x, y = R * math.cos(a), R * math.sin(a)
        if axis == 'z':
            pts.append(Vector((center[0] + x, center[1] + y, center[2])))
        elif axis == 'y':  # loop in XZ plane
            pts.append(Vector((center[0] + x, center[1], center[2] + y)))
        else:  # loop in YZ plane
            pts.append(Vector((center[0], center[1] + x, center[2] + y)))
    return pts

def interp_z(curve, u):
    for (u0, z0), (u1, z1) in zip(curve[:-1], curve[1:]):
        if u0 <= u <= u1:
            t = (u - u0) / (u1 - u0)
            return z0 + t * (z1 - z0)
    return curve[-1][1]

# ---------------- central column ----------------
col_profile = [
    (0.0, 0.000), (0.006, 0.002), (0.012, 0.010), (0.016, 0.022),  # finial point
    (0.022, 0.032), (0.025, 0.042), (0.022, 0.052), (0.013, 0.060),  # ball
    (0.011, 0.068), (0.018, 0.074), (0.018, 0.080), (0.012, 0.084),  # bead
    (0.020, 0.094), (0.036, 0.110), (0.045, 0.130), (0.046, 0.150),  # urn
    (0.040, 0.172), (0.028, 0.190), (0.018, 0.204), (0.014, 0.214),
    (0.022, 0.222), (0.022, 0.230), (0.014, 0.236),  # bead
    (0.016, 0.262), (0.024, 0.290), (0.034, 0.312), (0.050, 0.328),  # hub flare
    (0.054, 0.336), (0.054, 0.390), (0.048, 0.396), (0.040, 0.398),
    (0.030, 0.404), (0.016, 0.414), (0.013, 0.430),
    (0.022, 0.438), (0.022, 0.446), (0.013, 0.452),  # bead
    (0.016, 0.466), (0.027, 0.490), (0.031, 0.510), (0.027, 0.530),  # baluster
    (0.016, 0.548), (0.011, 0.560),
    (0.020, 0.568), (0.020, 0.576), (0.011, 0.582),  # bead
    (0.016, 0.592), (0.014, 0.604), (0.008, 0.610), (0.0, 0.612),
]
make_obj("Column", *lathe(col_profile, 40), IRON, sharp_deg=50)

# top eye for chain (loop in XZ plane)
EYE_R, EYE_W = 0.017, 0.0055
eye_c = (0.0, 0.0, 0.612 + EYE_R - 0.004)
make_obj("ColumnEye", *sweep(torus_pts(EYE_R, 32, eye_c, 'y'), EYE_W, 10, closed=True), IRON)

# ---------------- arms ----------------
ARM_R = 0.0085
arm_ctrl = [(0.030, 0.362), (0.080, 0.372), (0.130, 0.350), (0.180, 0.282),
            (0.240, 0.215), (0.310, 0.192), (0.375, 0.222), (0.424, 0.290),
            (0.448, 0.355), (0.460, 0.400), (0.461, 0.412)]
arm_uz = catmull(arm_ctrl, 8)
RING_U = 0.372
RING_Z = interp_z(arm_uz, RING_U)

# inner scroll under the level part, curling toward the hub
s1_u = 0.092
s1_r0 = 0.040
s1_c = (s1_u, interp_z(arm_uz, s1_u) - s1_r0)
scroll1 = spiral(s1_c, s1_r0, math.pi / 2, +1, 1.55, 54, 0.78)
# small scroll hanging under the belly
s2_u = 0.262
s2_r0 = 0.032
s2_c = (s2_u, interp_z(arm_uz, s2_u) - s2_r0)
scroll2 = spiral(s2_c, s2_r0, math.pi / 2, -1, 1.5, 44, 0.75)

def taper(n, r0, r1):
    return [r0 + (r1 - r0) * i / (n - 1) for i in range(n)]

END_U, END_Z = arm_ctrl[-1]
for k in range(8):
    th = 2 * math.pi * k / 8 + math.pi / 8
    make_obj(f"Arm_{k}", *sweep(to3d(arm_uz, th), ARM_R, 10), IRON)
    for nm, sp in (("ScrollA", scroll1), ("ScrollB", scroll2)):
        p3 = to3d(sp, th)
        make_obj(f"{nm}_{k}", *sweep(p3, taper(len(p3), 0.0072, 0.0050), 8), IRON)
        tip = p3[-1]
        bv, bf = lathe([(0.0, -0.0075)] + [(0.0075 * math.sin(math.pi * i / 6), -0.0075 * math.cos(math.pi * i / 6)) for i in range(1, 6)] + [(0.0, 0.0075)], 10)
        make_obj(f"{nm}Tip_{k}", [v + tip for v in bv], bf, IRON)
    cx, cy = END_U * math.cos(th), END_U * math.sin(th)
    z0 = END_Z - 0.012
    # bobeche cup under pan
    cup = [(0.0, z0), (0.011, z0), (0.013, z0 + 0.006), (0.020, z0 + 0.016), (0.026, z0 + 0.022), (0.027, z0 + 0.026), (0.0, z0 + 0.026)]
    make_obj(f"Cup_{k}", *lathe(cup, 24, cx, cy), IRON)
    zp = z0 + 0.024
    pan = [(0.0, zp), (0.030, zp), (0.050, zp + 0.004), (0.058, zp + 0.012), (0.059, zp + 0.016),
           (0.055, zp + 0.016), (0.048, zp + 0.008), (0.030, zp + 0.006), (0.0, zp + 0.006)]
    make_obj(f"DripPan_{k}", *lathe(pan, 36, cx, cy), IRON, sharp_deg=45)
    zs = zp + 0.006
    sock = [(0.0, zs), (0.022, zs), (0.020, zs + 0.006), (0.019, zs + 0.026), (0.022, zs + 0.030),
            (0.021, zs + 0.033), (0.0175, zs + 0.033), (0.0175, zs + 0.010), (0.0, zs + 0.010)]
    make_obj(f"Socket_{k}", *lathe(sock, 28, cx, cy), IRON, sharp_deg=45)
    zc = zs + 0.010
    ch = 0.118
    candle = [(0.0, zc), (0.0165, zc), (0.0165, zc + ch - 0.006), (0.0158, zc + ch - 0.002),
              (0.0145, zc + ch), (0.009, zc + ch - 0.003), (0.0, zc + ch - 0.004)]
    make_obj(f"Candle_{k}", *lathe(candle, 24, cx, cy), WAX)
    zt = zc + ch - 0.004
    wick = [(0.0, zt - 0.002), (0.0012, zt - 0.002), (0.0012, zt + 0.010), (0.0008, zt + 0.012), (0.0, zt + 0.0125)]
    make_obj(f"Wick_{k}", *lathe(wick, 8, cx, cy), WICK)
    zf = zt + 0.006
    flame = [(0.0, zf), (0.0035, zf + 0.002), (0.0068, zf + 0.008), (0.0078, zf + 0.015), (0.0068, zf + 0.023),
             (0.0045, zf + 0.032), (0.0022, zf + 0.040), (0.0, zf + 0.046)]
    make_obj(f"Flame_{k}", *lathe(flame, 16, cx, cy), FLAME)

# ---------------- tie ring ----------------
make_obj("TieRing", *sweep(torus_pts(RING_U, 160, (0, 0, RING_Z), 'z'), 0.0075, 10, closed=True), IRON)

# ---------------- chain ----------------
d = 0.0095          # wire diameter
W = 0.040           # outer width
NL = 8
TOP = 1.200
PLATE_T = 0.028
CEYE_R = 0.016
# target: top link's upper wire centre so that ceiling eye fits under the plate
ceye_cz = TOP - PLATE_T - CEYE_R + 0.002
target_top_wire = ceye_cz - CEYE_R - (EYE_W + d / 2)
eye_top_wire = eye_c[2] + EYE_R
first_bottom_wire = eye_top_wire - (EYE_W + d / 2)
# top_wire = first_bottom_wire + L - d + (NL-1)*(L-2d)
L = (target_top_wire - first_bottom_wire + d + (NL - 1) * 2 * d) / NL

def link_pts(cz, plane, n=44):
    a = L / 2 - d / 2
    b = W / 2 - d / 2
    straight = 2 * (a - b)
    per = 2 * math.pi * b + 2 * straight
    pts = []
    for i in range(n):
        s = per * i / n
        # walk: right straight up, top arc, left straight down, bottom arc
        if s < straight:
            x, z = b, -(a - b) + s
        elif s < straight + math.pi * b:
            t = (s - straight) / b
            x, z = b * math.cos(t), (a - b) + b * math.sin(t)
        elif s < 2 * straight + math.pi * b:
            x, z = -b, (a - b) - (s - straight - math.pi * b)
        else:
            t = math.pi + (s - 2 * straight - math.pi * b) / b
            x, z = b * math.cos(t), -(a - b) + b * math.sin(t)
        if plane == 'yz':
            pts.append(Vector((0, x, cz + z)))
        else:
            pts.append(Vector((x, 0, cz + z)))
    return pts

c0 = first_bottom_wire + L / 2 - d / 2
for i in range(NL):
    cz = c0 + i * (L - 2 * d)
    plane = 'yz' if i % 2 == 0 else 'xz'
    make_obj(f"ChainLink_{i}", *sweep(link_pts(cz, plane), d / 2, 8, closed=True), IRON)
last_plane_xz = (NL - 1) % 2 == 1
# ceiling eye: perpendicular to last link
make_obj("CeilingEye", *sweep(torus_pts(CEYE_R, 32, (0, 0, ceye_cz), 'x' if last_plane_xz else 'y'), EYE_W, 10, closed=True), IRON)

# ---------------- ceiling plate ----------------
zb = TOP - PLATE_T
plate = [(0.0, zb - 0.010), (0.010, zb - 0.010), (0.016, zb - 0.006), (0.020, zb - 0.002),
         (0.040, zb + 0.004), (0.070, zb + 0.010), (0.088, zb + 0.014), (0.095, zb + 0.018),
         (0.097, zb + 0.024), (0.097, TOP - 0.001), (0.095, TOP), (0.0, TOP)]
make_obj("CeilingPlate", *lathe(plate, 48), IRON, sharp_deg=40)

# ---------------- centre / ground ----------------
objs = [o for o in scn.objects if o.type == 'MESH']
mn = Vector((1e9, 1e9, 1e9)); mx = -mn
for o in objs:
    for v in o.data.vertices:
        for k in range(3):
            mn[k] = min(mn[k], v.co[k]); mx[k] = max(mx[k], v.co[k])
off = Vector((-(mn.x + mx.x) / 2, -(mn.y + mx.y) / 2, -mn.z))
for o in objs:
    o.location = off
print("BBOX size", mx - mn, "offset", off, "TRIS", TRIS[0], "L", L)

bpy.ops.object.select_all(action='DESELECT')
for o in objs:
    o.select_set(True)
bpy.ops.export_scene.gltf(filepath=os.path.join(OUT, "model.glb"), export_format='GLB', use_selection=True)

# ---------------- preview renders ----------------
if "--render" in sys.argv:
    bpy.ops.mesh.primitive_plane_add(size=8)
    bpy.context.object.data.materials.append(mat("Floor", (0.5, 0.48, 0.45), 0, 0.8))
    w = bpy.data.worlds.new("W"); scn.world = w
    w.use_nodes = True
    w.node_tree.nodes["Background"].inputs[0].default_value = (0.55, 0.58, 0.62, 1)
    w.node_tree.nodes["Background"].inputs[1].default_value = 0.6
    sun = bpy.data.objects.new("Sun", bpy.data.lights.new("Sun", 'SUN'))
    sun.data.energy = 3.0
    sun.rotation_euler = (math.radians(40), 0, math.radians(30))
    scn.collection.objects.link(sun)
    try:
        scn.render.engine = 'BLENDER_EEVEE'
    except Exception:
        scn.render.engine = 'BLENDER_EEVEE_NEXT'
    scn.render.resolution_x = 900
    scn.render.resolution_y = 1000
    cam = bpy.data.objects.new("Cam", bpy.data.cameras.new("Cam"))
    scn.collection.objects.link(cam)
    scn.camera = cam
    views = {
        "front": ((1.9, -1.9, 1.0), (0, 0, 0.58), 50),
        "top": ((0.9, -0.9, 1.9), (0, 0, 0.35), 50),
        "arm": ((0.55, -0.75, 0.55), (0.25, -0.15, 0.32), 50),
        "chain": ((0.5, -0.6, 0.95), (0, 0, 0.85), 50),
    }
    for nm, (loc, tgt, lens) in views.items():
        cam.location = loc
        cam.data.lens = lens
        dvec = Vector(tgt) - Vector(loc)
        cam.rotation_euler = dvec.to_track_quat('-Z', 'Y').to_euler()
        scn.render.filepath = os.path.join(OUT, f"render_{nm}.png")
        bpy.ops.render.render(write_still=True)
