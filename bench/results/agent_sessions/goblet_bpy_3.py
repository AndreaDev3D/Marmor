import bpy, bmesh, math, sys, os
from mathutils import Vector, Matrix

OUT = os.path.dirname(os.path.abspath(__file__))
SEG = 72

bpy.ops.wm.read_factory_settings(use_empty=True)

# ---------------- materials ----------------
def mat(name, col, metal, rough, transm=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes.get("Principled BSDF")
    b.inputs["Base Color"].default_value = (*col, 1)
    b.inputs["Metallic"].default_value = metal
    b.inputs["Roughness"].default_value = rough
    if transm:
        b.inputs["Transmission Weight"].default_value = transm
        b.inputs["IOR"].default_value = 1.77
    return m

SILVER = mat("Silver", (0.90, 0.90, 0.92), 1.0, 0.2)
GOLD = mat("Gold", (1.0, 0.72, 0.30), 1.0, 0.24)
RUBY = mat("Ruby", (0.30, 0.0, 0.01), 0.0, 0.03)

# ---------------- helpers ----------------
def catmull(pts, n=6):
    out = []
    P = [pts[0]] + pts + [pts[-1]]
    for i in range(1, len(P) - 2):
        p0, p1, p2, p3 = [Vector(p) for p in P[i - 1:i + 3]]
        for k in range(n):
            t = k / n
            t2, t3 = t * t, t * t * t
            v = 0.5 * ((2 * p1) + (-p0 + p2) * t + (2 * p0 - 5 * p1 + 4 * p2 - p3) * t2
                       + (-p0 + 3 * p1 - 3 * p2 + p3) * t3)
            out.append((v.x, v.y))
    out.append(tuple(pts[-1]))
    return out

def revolve_into(bm, prof, seg, M=Matrix(), mats=None, closed=False, mat_default=0):
    rings = []
    for (r, z) in prof:
        if r < 1e-7:
            rings.append([bm.verts.new(M @ Vector((0, 0, z)))])
        else:
            ring = []
            for j in range(seg):
                a = 2 * math.pi * j / seg
                ring.append(bm.verts.new(M @ Vector((r * math.cos(a), r * math.sin(a), z))))
            rings.append(ring)
    n = len(rings)
    faces = []
    for i in range(n if closed else n - 1):
        A, B = rings[i], rings[(i + 1) % n]
        mi = mats[i] if mats else mat_default
        if len(A) == 1 and len(B) == 1:
            continue
        for j in range(seg):
            j2 = (j + 1) % seg
            if len(A) == 1:
                vs = (A[0], B[j], B[j2])
            elif len(B) == 1:
                vs = (A[j], A[j2], B[0])
            else:
                vs = (A[j], A[j2], B[j2], B[j])
            f = bm.faces.new(vs)
            f.material_index = mi
            faces.append(f)
    return faces

def make_obj(name, bm, materials, sharp_angle=None, smooth=True):
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-7)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    for m in materials:
        me.materials.append(m)
    for p in me.polygons:
        p.use_smooth = smooth
    if smooth and sharp_angle is not None:
        me.set_sharp_from_angle(angle=math.radians(sharp_angle))
    ob = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(ob)
    return ob

# ---------------- bowl ----------------
outer_ctrl = [(0.012, 0.098), (0.020, 0.1012), (0.0285, 0.1075), (0.0355, 0.116), (0.0405, 0.127),
              (0.0438, 0.141), (0.0456, 0.158), (0.0466, 0.178), (0.0476, 0.197), (0.0490, 0.2135)]
inner_ctrl = [(0.0464, 0.2135), (0.0450, 0.197), (0.0440, 0.178), (0.0429, 0.158), (0.0410, 0.141),
              (0.0376, 0.128), (0.0325, 0.1185), (0.0255, 0.1110), (0.0170, 0.1062), (0.0080, 0.1042),
              (0.0, 0.1038)]
outer = catmull(outer_ctrl, 6)
inner = catmull(inner_ctrl, 5)

def bowl_r(z):
    for (r0, z0), (r1, z1) in zip(outer, outer[1:]):
        if z0 <= z <= z1:
            t = (z - z0) / (z1 - z0) if z1 > z0 else 0
            return r0 + (r1 - r0) * t
    return outer[-1][0]

def bowl_slope(z):
    e = 0.0005
    return (bowl_r(z + e) - bowl_r(z - e)) / (2 * e)

bm = bmesh.new()
revolve_into(bm, [(0, 0.098)] + outer + inner, SEG)
bowl = make_obj("Bowl", bm, [SILVER], 40)

# gold rim bead
rim = []
for k in range(20):
    a = 2 * math.pi * k / 20
    rim.append((0.0477 + 0.0031 * math.cos(a), 0.2166 + 0.0034 * math.sin(a)))
bm = bmesh.new()
revolve_into(bm, rim, SEG, closed=True)
make_obj("Rim", bm, [GOLD], 60)

# ---------------- stem ----------------
stem_prof = [(0, 0.0235), (0.0112, 0.0235), (0.0112, 0.0270), (0.0095, 0.0285), (0.0085, 0.0300),
             (0.0072, 0.0340), (0.0064, 0.0400), (0.0066, 0.0450), (0.0080, 0.0480), (0.0094, 0.0490),
             (0.0094, 0.0505)]
knop = catmull([(0.0094, 0.0505), (0.0135, 0.0535), (0.0175, 0.0580), (0.0192, 0.0625),
                (0.0175, 0.0670), (0.0135, 0.0715), (0.0094, 0.0745)], 5)
stem_top = [(0.0094, 0.0760), (0.0080, 0.0770), (0.0066, 0.0800), (0.0064, 0.0850), (0.0072, 0.0905),
            (0.0090, 0.0945), (0.0125, 0.0970), (0.0128, 0.1000), (0, 0.1000)]
prof = stem_prof + knop + stem_top
mats = []
i_knop0 = len(stem_prof) - 2
i_knop1 = len(stem_prof) + len(knop)
for i in range(len(prof) - 1):
    mats.append(1 if (i_knop0 <= i <= i_knop1 or i < 2) else 0)
bm = bmesh.new()
revolve_into(bm, prof, SEG, mats=mats)
make_obj("Stem", bm, [SILVER, GOLD], 35)

# ---------------- foot ----------------
foot = [(0, 0.0), (0.0500, 0.0), (0.0512, 0.0012), (0.0512, 0.0042), (0.0500, 0.0054),
        (0.0470, 0.0058), (0.0455, 0.0068), (0.0448, 0.0095), (0.0435, 0.0108), (0.0380, 0.0112),
        (0.0365, 0.0122), (0.0360, 0.0140), (0.0345, 0.0150)]
foot += catmull([(0.0345, 0.0150), (0.0270, 0.0165), (0.0200, 0.0190), (0.0145, 0.0220), (0.0110, 0.0240)], 5)[1:]
foot += [(0, 0.0240)]
mats = []
for i in range(len(foot) - 1):
    r0, z0 = foot[i]
    r1, z1 = foot[i + 1]
    mats.append(1 if (1 <= i <= 3) or (8 <= i <= 11) else 0)
bm = bmesh.new()
revolve_into(bm, foot, SEG, mats=mats)
make_obj("Foot", bm, [SILVER, GOLD], 35)

# ---------------- surface frames ----------------
def frame(phi, z, off=0.0):
    s = bowl_slope(z)
    nr, nz = 1.0, -s
    L = math.hypot(nr, nz)
    nr, nz = nr / L, nz / L
    c, si = math.cos(phi), math.sin(phi)
    N = Vector((nr * c, nr * si, nz))
    T = Vector((-si, c, 0))
    Y = N.cross(T)
    r = bowl_r(z)
    P = Vector((r * c, r * si, z)) + N * off
    M = Matrix((
        (T.x, Y.x, N.x, P.x),
        (T.y, Y.y, N.y, P.y),
        (T.z, Y.z, N.z, P.z),
        (0, 0, 0, 1)))
    return M

# ---------------- gems + settings ----------------
GEM_Z = 0.180
bm_set = bmesh.new()
bm_gem = bmesh.new()
bm_bead = bmesh.new()
bezel = [(0, -0.0018), (0.0080, -0.0018), (0.0082, 0.0012), (0.0078, 0.0022), (0.0071, 0.0024),
         (0.0066, 0.0018), (0.0064, 0.0010), (0, 0.0010)]
gem = [(0, 0.0003), (0.0064, 0.0003), (0.0064, 0.0016), (0.0050, 0.0036), (0.0030, 0.0049), (0, 0.0049)]

def sphere_into(bm, M, rad, u=10, v=6):
    prof = [(rad * math.sin(math.pi * k / v), -rad * math.cos(math.pi * k / v)) for k in range(v + 1)]
    prof[0] = (0, prof[0][1]); prof[-1] = (0, prof[-1][1])
    revolve_into(bm, prof, u, M)

for k in range(6):
    phi = 2 * math.pi * k / 6 + math.pi / 6
    M = frame(phi, GEM_Z)
    revolve_into(bm_set, bezel, 32, M)
    revolve_into(bm_gem, gem, 12, M)
    # prongs / beaded collar around bezel
    for p in range(12):
        a = 2 * math.pi * p / 12
        loc = Matrix.Translation((0.0093 * math.cos(a), 0.0093 * math.sin(a), 0.0002))
        sphere_into(bm_set, M @ loc, 0.0011, 6, 4)
    # small gold drop below each gem
    for dz, rr in ((-0.0135, 0.0016), (-0.0170, 0.0011)):
        M2 = frame(phi, GEM_Z + dz)
        sphere_into(bm_set, M2, rr, 10, 6)

make_obj("GemSettings", bm_set, [GOLD], 50)
gems = make_obj("Gems", bm_gem, [RUBY], smooth=False)

# ---------------- leaf band ----------------
def leaf_into(bm, phi0, z0, length, width, thick, nu=14, nv=8, flip=False):
    top = [[None] * (nv + 1) for _ in range(nu + 1)]
    bot = [[None] * (nv + 1) for _ in range(nu + 1)]
    for i in range(nu + 1):
        u = i / nu
        w = width * max(math.sin(math.pi * (u ** 0.55)), 0.0) ** 0.6 + 0.00025
        # lobed edge
        w *= 1.0 - 0.2 * abs(math.sin(u * math.pi * 3.5)) * (1 - u)
        hu = max(math.sin(math.pi * min(u, 0.999)), 0.0) ** 0.5
        curl = 0.0
        zc = z0 + (length * u if not flip else -length * u)
        for j in range(nv + 1):
            v = -1 + 2 * j / nv
            z = zc
            rS = bowl_r(z)
            ang = phi0 + (w * v) / rS
            h_top = thick * hu * (0.55 * (1 - v * v) * (0.75 + 0.25 * abs(v)) + 0.45 * math.exp(-(v / 0.15) ** 2)) + curl - 0.0006
            h_bot = -0.0006
            def P(h):
                r = rS + h
                return Vector((r * math.cos(ang), r * math.sin(ang), z))
            top[i][j] = bm.verts.new(P(h_top if 0 < j < nv else h_bot + curl * 0))
            if 0 < j < nv:
                bot[i][j] = bm.verts.new(P(h_bot))
            else:
                bot[i][j] = top[i][j]
    def face(vs):
        u = []
        for x in vs:
            if x not in u:
                u.append(x)
        if len(u) >= 3:
            bm.faces.new(u)
    for i in range(nu):
        for j in range(nv):
            face((top[i][j], top[i + 1][j], top[i + 1][j + 1], top[i][j + 1]))
            face((bot[i][j], bot[i][j + 1], bot[i + 1][j + 1], bot[i + 1][j]))
    for i in (0, nu):
        for j in range(nv):
            face((top[i][j], top[i][j + 1], bot[i][j + 1], bot[i][j]))

bm_leaf = bmesh.new()
NL = 12
for k in range(NL):
    phi = 2 * math.pi * k / NL
    leaf_into(bm_leaf, phi, 0.1185, 0.032, 0.0092, 0.0024, 16, 12)
    leaf_into(bm_leaf, phi + math.pi / NL, 0.1190, 0.021, 0.0058, 0.0016, 12, 8)
make_obj("LeafBand", bm_leaf, [GOLD], 70)

# bead band below leaves
for k in range(40):
    phi = 2 * math.pi * k / 40
    sphere_into(bm_bead, frame(phi, 0.1175), 0.0013, 8, 5)
make_obj("BeadBand", bm_bead, [GOLD], 70)

# ---------------- stats & export ----------------
goblet = [o for o in bpy.context.scene.objects if o.type == 'MESH']
tris = 0
for o in goblet:
    o.data.calc_loop_triangles()
    tris += len(o.data.loop_triangles)
print("TRIANGLES", tris)
mn = [min((o.matrix_world @ v.co)[i] for o in goblet for v in o.data.vertices) for i in range(3)]
mx = [max((o.matrix_world @ v.co)[i] for o in goblet for v in o.data.vertices) for i in range(3)]
print("BOUNDS", mn, mx)
# manifold check
for o in goblet:
    bm = bmesh.new(); bm.from_mesh(o.data)
    nm = sum(1 for e in bm.edges if not e.is_manifold)
    print("NONMANIFOLD", o.name, nm)
    bm.free()

for o in bpy.context.scene.objects:
    o.select_set(o in goblet)
bpy.ops.export_scene.gltf(filepath=os.path.join(OUT, "model.glb"), export_format='GLB',
                          use_selection=True, export_apply=True)

# ---------------- render ----------------
if "--render" in sys.argv:
    sc = bpy.context.scene
    sc.render.engine = 'BLENDER_EEVEE'
    sc.render.resolution_x = 900
    sc.render.resolution_y = 1000
    w = bpy.data.worlds.new("W"); sc.world = w; w.use_nodes = True
    nt = w.node_tree
    bg = nt.nodes["Background"]
    tc = nt.nodes.new("ShaderNodeTexCoord")
    sep = nt.nodes.new("ShaderNodeSeparateXYZ")
    ramp = nt.nodes.new("ShaderNodeValToRGB")
    nt.links.new(tc.outputs["Generated"], sep.inputs[0])
    nt.links.new(sep.outputs[2], ramp.inputs[0])
    nt.links.new(ramp.outputs[0], bg.inputs[0])
    ramp.color_ramp.elements[0].position = 0.45
    ramp.color_ramp.elements[0].color = (0.05, 0.045, 0.04, 1)
    ramp.color_ramp.elements[1].position = 0.75
    ramp.color_ramp.elements[1].color = (0.9, 0.9, 0.95, 1)
    bg.inputs[1].default_value = 0.8
    bpy.ops.mesh.primitive_plane_add(size=3)
    pl = bpy.context.object
    pm = mat("Floor", (0.12, 0.1, 0.09), 0.0, 0.6); pl.data.materials.append(pm)
    def light(name, loc, energy, size):
        L = bpy.data.lights.new(name, 'AREA'); L.energy = energy; L.size = size
        o = bpy.data.objects.new(name, L); sc.collection.objects.link(o); o.location = loc
        d = Vector((0, 0, 0.11)) - Vector(loc)
        o.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
    light("Key", (0.6, -0.6, 0.8), 60, 0.6)
    light("Fill", (-0.7, -0.4, 0.4), 25, 1.0)
    light("Back", (0.0, 0.8, 0.6), 40, 0.6)
    cam = bpy.data.objects.new("Cam", bpy.data.cameras.new("Cam")); sc.collection.objects.link(cam)
    sc.camera = cam; cam.data.lens = 70
    views = {"front": (0.0, -0.62, 0.22), "angle": (0.42, -0.42, 0.32), "top": (0.12, -0.25, 0.55),
             "close": (0.15, -0.28, 0.19)}
    for nm_, loc in views.items():
        cam.location = loc
        tgt = Vector((0, 0, 0.11)) if nm_ != "close" else Vector((0, 0, 0.16))
        cam.data.lens = 70 if nm_ != "close" else 90
        cam.rotation_euler = (tgt - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
        sc.render.filepath = os.path.join(OUT, "render_%s.png" % nm_)
        bpy.ops.render.render(write_still=True)
