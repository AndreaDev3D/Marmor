import bpy, bmesh, math, os, sys
from mathutils import Vector, Matrix

OUT = os.path.dirname(os.path.abspath(__file__))
RENDER = '--render' in sys.argv

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene

# ---------------- materials ----------------
def mat(name, col, metal, rough, emit=None, strength=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes.get('Principled BSDF')
    b.inputs['Base Color'].default_value = (*col, 1)
    b.inputs['Metallic'].default_value = metal
    b.inputs['Roughness'].default_value = rough
    if emit:
        b.inputs['Emission Color'].default_value = (*emit, 1)
        b.inputs['Emission Strength'].default_value = strength
    return m

M_IRON = mat('WroughtIron', (0.028, 0.026, 0.025), 0.85, 0.62)
M_IRON_PAN = mat('IronPan', (0.05, 0.045, 0.04), 0.8, 0.5)
M_WAX = mat('CandleWax', (0.86, 0.80, 0.66), 0.0, 0.45)
M_WICK = mat('Wick', (0.02, 0.018, 0.015), 0.0, 0.9)
M_FLAME = mat('Flame', (1.0, 0.62, 0.18), 0.0, 0.3, emit=(1.0, 0.55, 0.12), strength=6.0)

objs = []

def make_obj(name, verts, faces, material, sharp_deg=45.0):
    me = bpy.data.meshes.new(name)
    me.from_pydata([tuple(v) for v in verts], [], faces)
    bm = bmesh.new()
    bm.from_mesh(me)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-7)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    thr = math.radians(sharp_deg)
    for f in bm.faces:
        f.smooth = True
    for e in bm.edges:
        if e.is_manifold and e.calc_face_angle(0) > thr:
            e.smooth = False
    bm.to_mesh(me)
    bm.free()
    me.materials.append(material)
    ob = bpy.data.objects.new(name, me)
    scene.collection.objects.link(ob)
    objs.append(ob)
    return ob

# ---------------- helpers ----------------
def lathe(name, profile, material, segs=32, cx=0.0, cy=0.0, sharp=45.0):
    """profile: list of (r, z); first and last must have r == 0 (poles)."""
    verts, faces = [], []
    verts.append((cx, cy, profile[0][1]))
    rings = []
    for r, z in profile[1:-1]:
        ring = []
        for i in range(segs):
            a = 2 * math.pi * i / segs
            ring.append(len(verts))
            verts.append((cx + r * math.cos(a), cy + r * math.sin(a), z))
        rings.append(ring)
    top = len(verts)
    verts.append((cx, cy, profile[-1][1]))
    for i in range(segs):
        j = (i + 1) % segs
        faces.append((0, rings[0][j], rings[0][i]))
        faces.append((top, rings[-1][i], rings[-1][j]))
    for k in range(len(rings) - 1):
        a, b = rings[k], rings[k + 1]
        for i in range(segs):
            j = (i + 1) % segs
            faces.append((a[i], a[j], b[j], b[i]))
    return make_obj(name, verts, faces, material, sharp)

def sweep(name, pts, radii, material, sides=10, closed=False):
    pts = [Vector(p) for p in pts]
    n = len(pts)
    if not hasattr(radii, '__len__'):
        radii = [radii] * n
    tans = []
    for i in range(n):
        if closed:
            t = pts[(i + 1) % n] - pts[i - 1]
        else:
            t = pts[min(i + 1, n - 1)] - pts[max(i - 1, 0)]
        tans.append(t.normalized())
    # initial normal
    t0 = tans[0]
    ref = Vector((0, 0, 1)) if abs(t0.z) < 0.9 else Vector((1, 0, 0))
    nrm = t0.cross(ref).normalized()
    verts, faces, rings = [], [], []
    for i in range(n):
        if i > 0:
            q = tans[i - 1].rotation_difference(tans[i])
            nrm = (q @ nrm)
            nrm = (nrm - tans[i] * nrm.dot(tans[i])).normalized()
        bin_ = tans[i].cross(nrm)
        ring = []
        for s in range(sides):
            a = 2 * math.pi * s / sides
            d = nrm * math.cos(a) + bin_ * math.sin(a)
            ring.append(len(verts))
            verts.append(pts[i] + d * radii[i])
        rings.append(ring)
    segN = n if closed else n - 1
    for k in range(segN):
        a, b = rings[k], rings[(k + 1) % n]
        for s in range(sides):
            t = (s + 1) % sides
            faces.append((a[s], a[t], b[t], b[s]))
    if not closed:
        c0 = len(verts); verts.append(pts[0] - tans[0] * radii[0] * 0.35)
        c1 = len(verts); verts.append(pts[-1] + tans[-1] * radii[-1] * 0.35)
        for s in range(sides):
            t = (s + 1) % sides
            faces.append((c0, rings[0][t], rings[0][s]))
            faces.append((c1, rings[-1][s], rings[-1][t]))
    return make_obj(name, verts, faces, material, 70.0)

def catmull(ctrl, samples=8):
    pts = []
    P = [ctrl[0]] + list(ctrl) + [ctrl[-1]]
    for i in range(1, len(P) - 2):
        p0, p1, p2, p3 = [Vector(x) for x in P[i - 1:i + 3]]
        for s in range(samples):
            t = s / samples
            t2, t3 = t * t, t * t * t
            pts.append(0.5 * ((2 * p1) + (-p0 + p2) * t + (2 * p0 - 5 * p1 + 4 * p2 - p3) * t2
                              + (-p0 + 3 * p1 - 3 * p2 + p3) * t3))
    pts.append(Vector(ctrl[-1]))
    return pts

def spiral(center, r0, r1, a0, turns, direction, n):
    pts = []
    for i in range(n + 1):
        t = i / n
        a = a0 + direction * 2 * math.pi * turns * t
        r = r0 * (r1 / r0) ** t
        pts.append(Vector((center[0] + r * math.cos(a), center[1] + r * math.sin(a))))
    return pts

def to3d(rz_pts, theta):
    c, s = math.cos(theta), math.sin(theta)
    return [Vector((p[0] * c, p[0] * s, p[1])) for p in rz_pts]

# ---------------- central column ----------------
column_profile = [
    (0, 0.0), (0.006, 0.003), (0.013, 0.015), (0.019, 0.032), (0.021, 0.045), (0.018, 0.06),
    (0.011, 0.074), (0.010, 0.09), (0.016, 0.095), (0.032, 0.100), (0.034, 0.106), (0.032, 0.112),
    (0.017, 0.118), (0.016, 0.135), (0.024, 0.16), (0.040, 0.19), (0.052, 0.225), (0.055, 0.245),
    (0.050, 0.268), (0.036, 0.285), (0.030, 0.295), (0.050, 0.302), (0.054, 0.310), (0.050, 0.318),
    (0.030, 0.325), (0.024, 0.345), (0.023, 0.37), (0.030, 0.395), (0.046, 0.405), (0.048, 0.415),
    (0.048, 0.445), (0.046, 0.455), (0.030, 0.465), (0.021, 0.485), (0.016, 0.515), (0.018, 0.535),
    (0.026, 0.548), (0.028, 0.556), (0.026, 0.564), (0.012, 0.570), (0.011, 0.598), (0.008, 0.603), (0, 0.604)]
lathe('Column', column_profile, M_IRON, segs=36, sharp=40)

# eye at top of column
eye_r, eye_w = 0.011, 0.004
eye_c = Vector((0, 0, 0.604 + eye_r))
eye_pts = [eye_c + Vector((eye_r * math.cos(a), 0, eye_r * math.sin(a)))
           for a in [2 * math.pi * i / 24 for i in range(24)]]
sweep('ColumnEye', eye_pts, eye_w, M_IRON, sides=8, closed=True)

# ---------------- arms ----------------
N_ARMS = 8
arm_ctrl = [(0.030, 0.425), (0.080, 0.432), (0.135, 0.410), (0.185, 0.355), (0.235, 0.285),
            (0.290, 0.240), (0.345, 0.232), (0.392, 0.262), (0.418, 0.320), (0.425, 0.380), (0.425, 0.402)]
arm_rz = catmull(arm_ctrl, 7)
arm_rad = [0.0085 - 0.0015 * (i / (len(arm_rz) - 1)) for i in range(len(arm_rz))]

# lowest point of the arm (for the tie ring and lower scroll)
low = min(arm_rz, key=lambda p: p.y)

# outer scroll curls down and inward beneath the arm's lowest bend
osc_r0 = 0.040
osc_c = (low.x - 0.005, low.y - osc_r0)
outer_scroll = spiral(osc_c, osc_r0, 0.008, math.pi / 2 + 0.12, 1.45, 1, 64)
outer_rad = [0.0075 * (1 - 0.55 * i / 64) for i in range(65)]

# inner scroll springs from the column and curls outward under the arm
isc_r0 = 0.045
isc_c = (0.030 + isc_r0 - 0.004, 0.335)
inner_scroll = spiral(isc_c, isc_r0, 0.007, math.pi, 1.5, -1, 64)
inner_rad = [0.0072 * (1 - 0.5 * i / 64) for i in range(65)]

# small C-scroll on top of arm near column
top_scroll = spiral((0.105, 0.465), 0.030, 0.006, -math.pi / 2 - 0.35, 1.3, 1, 40)
top_rad = [0.0055 * (1 - 0.45 * i / 40) for i in range(41)]

cup_r = arm_ctrl[-1][0]
for k in range(N_ARMS):
    th = 2 * math.pi * k / N_ARMS
    sweep(f'Arm_{k}', to3d(arm_rz, th), arm_rad, M_IRON, sides=10)
    sweep(f'ArmScrollOuter_{k}', to3d(outer_scroll, th), outer_rad, M_IRON, sides=8)
    sweep(f'ArmScrollInner_{k}', to3d(inner_scroll, th), inner_rad, M_IRON, sides=8)
    sweep(f'ArmScrollTop_{k}', to3d(top_scroll, th), top_rad, M_IRON, sides=8)
    cx, cy = cup_r * math.cos(th), cup_r * math.sin(th)
    pan = [(0, 0.396), (0.012, 0.396), (0.028, 0.401), (0.045, 0.412), (0.056, 0.424), (0.060, 0.431),
           (0.058, 0.436), (0.054, 0.433), (0.044, 0.423), (0.028, 0.416), (0.016, 0.414), (0.0155, 0.448),
           (0.0185, 0.450), (0.0185, 0.455), (0.0140, 0.455), (0.0140, 0.432), (0, 0.432)]
    lathe(f'DripPan_{k}', pan, M_IRON_PAN, segs=32, cx=cx, cy=cy, sharp=40)
    candle = [(0, 0.432), (0.0128, 0.432), (0.0128, 0.560), (0.0124, 0.566), (0.0108, 0.570),
              (0.0070, 0.5685), (0.0030, 0.5670), (0, 0.5665)]
    lathe(f'Candle_{k}', candle, M_WAX, segs=24, cx=cx, cy=cy, sharp=50)
    wick = [(0, 0.564), (0.0012, 0.564), (0.0012, 0.578), (0.0006, 0.5805), (0, 0.581)]
    lathe(f'Wick_{k}', wick, M_WICK, segs=8, cx=cx, cy=cy, sharp=80)
    flame = []
    fz0, fh, fw = 0.5715, 0.040, 0.0065
    for i in range(13):
        t = i / 12
        rr = fw * math.sin(math.pi * t ** 0.75) * (1 - t) ** 0.25 if 0 < t < 1 else 0
        flame.append((rr, fz0 + fh * t))
    lathe(f'Flame_{k}', flame, M_FLAME, segs=16, cx=cx, cy=cy, sharp=89)

# tie ring through the lowest bends of the arms
ring_R = low.x
ring_pts = [Vector((ring_R * math.cos(a), ring_R * math.sin(a), low.y))
            for a in [2 * math.pi * i / 96 for i in range(96)]]
sweep('TieRing', ring_pts, 0.0065, M_IRON, sides=10, closed=True)

# ---------------- ceiling plate ----------------
TOP = 1.20
plate = [(0, TOP - 0.035), (0.010, TOP - 0.035), (0.016, TOP - 0.032), (0.030, TOP - 0.026), (0.055, TOP - 0.018),
         (0.078, TOP - 0.010), (0.088, TOP - 0.006), (0.092, TOP - 0.003), (0.092, TOP), (0, TOP)]
lathe('CeilingPlate', plate, M_IRON, segs=48, sharp=40)
loop_r = 0.010
loop_c = Vector((0, 0, TOP - 0.035 - loop_r + 0.002))
loop_pts = [loop_c + Vector((0, loop_r * math.cos(a), loop_r * math.sin(a)))
            for a in [2 * math.pi * i / 24 for i in range(24)]]
sweep('PlateLoop', loop_pts, 0.004, M_IRON, sides=8, closed=True)

# ---------------- chain ----------------
wire = 0.0042
a_end = 0.0095
top_z = loop_c.z - loop_r + wire          # inner bottom of plate loop -> top bar centreline of first link
bot_z = eye_c.z + eye_r - wire            # inner top of column eye -> bottom bar centreline of last link
span = top_z - bot_z
# link: centreline height Hc = L + 2a ; pitch = Hc - 2*wire ; span = n*Hc - (n-1)*2*wire
n_links = 11
Hc = (span + (n_links - 1) * 2 * wire) / n_links
L = Hc - 2 * a_end
for i in range(n_links):
    cz = top_z - Hc / 2 - i * (Hc - 2 * wire)
    pts = []
    m = 8
    for s in range(m + 1):  # top arc
        a = math.pi * s / m
        pts.append((a_end * math.cos(a), L / 2 + a_end * math.sin(a)))
    for s in range(1, 4):
        pts.append((-a_end, L / 2 - L * s / 4))
    for s in range(m + 1):  # bottom arc
        a = math.pi + math.pi * s / m
        pts.append((a_end * math.cos(a), -L / 2 + a_end * math.sin(a)))
    for s in range(1, 4):
        pts.append((a_end, -L / 2 + L * s / 4))
    if i % 2 == 0:   # plane XZ -> interlocks with plate loop (YZ)
        p3 = [Vector((x, 0, cz + z)) for x, z in pts]
    else:
        p3 = [Vector((0, x, cz + z)) for x, z in pts]
    sweep(f'ChainLink_{i:02d}', p3, wire, M_IRON, sides=8, closed=True)
# last link must cross the column eye (XZ plane) -> make the eye match
last_plane_xz = (n_links - 1) % 2 == 0
if last_plane_xz:
    eye = bpy.data.objects['ColumnEye']
    for v in eye.data.vertices:
        v.co = Vector((v.co.y, v.co.x, v.co.z))

# ---------------- centre & export ----------------
mn = Vector((1e9,) * 3); mx = Vector((-1e9,) * 3)
for o in objs:
    for v in o.data.vertices:
        for j in range(3):
            mn[j] = min(mn[j], v.co[j]); mx[j] = max(mx[j], v.co[j])
off = Vector((-(mn.x + mx.x) / 2, -(mn.y + mx.y) / 2, -mn.z))
for o in objs:
    for v in o.data.vertices:
        v.co += off
tris = sum(sum(len(p.vertices) - 2 for p in o.data.polygons) for o in objs)
print('BBOX', mn + off, mx + off, 'TRIS', tris, 'OBJS', len(objs))

bpy.ops.object.select_all(action='DESELECT')
for o in objs:
    o.select_set(True)
bpy.ops.export_scene.gltf(filepath=os.path.join(OUT, 'model.glb'), export_format='GLB',
                          use_selection=True, export_apply=True)

# ---------------- preview renders ----------------
if RENDER:
    try:
        scene.render.engine = 'BLENDER_EEVEE'
    except Exception:
        scene.render.engine = 'BLENDER_EEVEE_NEXT'
    scene.render.resolution_x = 900
    scene.render.resolution_y = 1000
    world = bpy.data.worlds.new('W'); scene.world = world
    world.use_nodes = True
    world.node_tree.nodes['Background'].inputs[0].default_value = (0.55, 0.57, 0.6, 1)
    world.node_tree.nodes['Background'].inputs[1].default_value = 0.6
    bpy.ops.mesh.primitive_plane_add(size=8)
    bpy.context.object.data.materials.append(mat('Floor', (0.5, 0.48, 0.45), 0, 0.8))
    def light(name, typ, loc, energy, size=1.0):
        ld = bpy.data.lights.new(name, typ); ld.energy = energy
        if typ == 'AREA': ld.size = size
        lo = bpy.data.objects.new(name, ld); scene.collection.objects.link(lo)
        lo.location = loc
        lo.rotation_euler = (Vector((0, 0, 0.6)) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
    light('Key', 'AREA', (2.5, -2.5, 2.5), 900, 2)
    light('Fill', 'AREA', (-3, -1.5, 1.5), 300, 3)
    light('Rim', 'AREA', (0, 3, 2.5), 500, 2)
    cd = bpy.data.cameras.new('Cam'); cam = bpy.data.objects.new('Cam', cd)
    scene.collection.objects.link(cam); scene.camera = cam
    views = {'front': ((0.0, -3.4, 0.9), (0, 0, 0.6), 50),
             'three': ((1.6, -1.6, 0.85), (0, 0, 0.38), 50),
             'top': ((0.0, -0.8, 1.6), (0, 0, 0.35), 40),
             'close': ((0.65, -0.55, 0.55), (0.3, -0.05, 0.4), 60)}
    for nm, (loc, tgt, lens) in views.items():
        cam.location = loc; cd.lens = lens
        cam.rotation_euler = (Vector(tgt) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
        scene.render.filepath = os.path.join(OUT, f'render_{nm}.png')
        bpy.ops.render.render(write_still=True)
