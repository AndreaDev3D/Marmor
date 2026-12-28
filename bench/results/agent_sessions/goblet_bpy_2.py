import bpy, bmesh, math, sys, os
from mathutils import Vector, Matrix

OUT = os.path.dirname(os.path.abspath(__file__))
bpy.ops.wm.read_factory_settings(use_empty=True)

# ---------- materials ----------
def mat(name, col, metal, rough, transm=0.0, ior=1.5):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*col, 1)
    b.inputs["Metallic"].default_value = metal
    b.inputs["Roughness"].default_value = rough
    b.inputs["IOR"].default_value = ior
    if transm:
        b.inputs["Transmission Weight"].default_value = transm
    return m

SILVER = mat("Silver", (0.86, 0.87, 0.89), 1.0, 0.2)
GOLD = mat("Gold", (1.0, 0.64, 0.22), 1.0, 0.25)
RUBY = mat("Ruby", (0.30, 0.0, 0.006), 0.0, 0.08, transm=0.0, ior=1.6)

# ---------- helpers ----------
def make_obj(name, verts, faces, material, smooth=True, sharp_deg=35):
    me = bpy.data.meshes.new(name)
    me.from_pydata([tuple(v) for v in verts], [], faces)
    bm = bmesh.new(); bm.from_mesh(me)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-7)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(me); bm.free()
    me.materials.append(material)
    if smooth:
        me.shade_smooth()
        me.set_sharp_from_angle(angle=math.radians(sharp_deg))
    else:
        me.shade_flat()
    ob = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(ob)
    return ob

def lathe(name, prof, segs, material, closed=False, frame=None, smooth=True, sharp_deg=35, phase=0.0):
    verts, faces, rings = [], [], []
    for (r, z) in prof:
        if not closed and r < 1e-9:
            rings.append([len(verts)]); verts.append(Vector((0, 0, z)))
        else:
            ring = []
            for i in range(segs):
                a = 2 * math.pi * i / segs + phase
                ring.append(len(verts)); verts.append(Vector((r * math.cos(a), r * math.sin(a), z)))
            rings.append(ring)
    n = len(rings)
    pairs = [(i, i + 1) for i in range(n - 1)]
    if closed:
        pairs.append((n - 1, 0))
    for i, j in pairs:
        A, B = rings[i], rings[j]
        for k in range(segs):
            k2 = (k + 1) % segs
            if len(A) == 1:
                faces.append((A[0], B[k], B[k2]))
            elif len(B) == 1:
                faces.append((A[k], A[k2], B[0]))
            else:
                faces.append((A[k], A[k2], B[k2], B[k]))
    if frame is not None:
        verts = [frame @ v for v in verts]
    return make_obj(name, verts, faces, material, smooth, sharp_deg)

def circle_prof(rc, zc, rad, n=12):
    return [(rc + rad * math.cos(2 * math.pi * i / n), zc + rad * math.sin(2 * math.pi * i / n)) for i in range(n)]

def ring(name, rc, zc, rad, material, segs=64, n=12):
    return lathe(name, circle_prof(rc, zc, rad, n), segs, material, closed=True)

def sphere(name, center, rad, material, seg=12, rings=8):
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=seg, v_segments=rings, radius=rad)
    bmesh.ops.translate(bm, verts=bm.verts, vec=center)
    me = bpy.data.meshes.new(name); bm.to_mesh(me); bm.free()
    me.materials.append(material); me.shade_smooth()
    ob = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(ob)
    return ob

# ---------- body profile ----------
foot_stem = [
    (0.0, 0.0), (0.046, 0.0), (0.0472, 0.0012), (0.0472, 0.0050), (0.0460, 0.0062),
    (0.0440, 0.0068), (0.0380, 0.0078), (0.0365, 0.0090), (0.0365, 0.0115), (0.0350, 0.0128),
    (0.0300, 0.0150), (0.0240, 0.0180), (0.0180, 0.0222), (0.0130, 0.0272), (0.0100, 0.0320),
    (0.0090, 0.0350), (0.0100, 0.0372), (0.0090, 0.0392), (0.0076, 0.0430), (0.0070, 0.0500),
    (0.0074, 0.0545), (0.0095, 0.0575), (0.0140, 0.0605), (0.0175, 0.0635), (0.0190, 0.0670),
    (0.0175, 0.0705), (0.0140, 0.0735), (0.0095, 0.0765), (0.0074, 0.0795), (0.0070, 0.0850),
    (0.0074, 0.0915), (0.0088, 0.0960), (0.0120, 0.0995), (0.0125, 0.1015), (0.0110, 0.1040),
    (0.0120, 0.1070),
]
bowl_outer = [
    (0.0160, 0.1100), (0.0230, 0.1140), (0.0295, 0.1195), (0.0350, 0.1265), (0.0393, 0.1350),
    (0.0425, 0.1450), (0.0447, 0.1560), (0.0461, 0.1680), (0.0470, 0.1800), (0.0477, 0.1920),
    (0.0483, 0.2040), (0.0489, 0.2140), (0.0490, 0.2160),
]
bowl_inner = [
    (0.0465, 0.2165), (0.0462, 0.2130), (0.0457, 0.2040), (0.0450, 0.1920), (0.0442, 0.1800),
    (0.0431, 0.1680), (0.0414, 0.1560), (0.0389, 0.1450), (0.0352, 0.1355), (0.0300, 0.1280),
    (0.0230, 0.1225), (0.0140, 0.1190), (0.0, 0.1180),
]
foot_stem = [(r * 1.12 if 0.033 < z < 0.1 else r, z) for r, z in foot_stem]
SEG = 72
lathe("Goblet_Body", foot_stem + bowl_outer + bowl_inner, SEG, SILVER, sharp_deg=40)

# gold trims
ring("Rim", 0.04775, 0.2172, 0.0022, GOLD, SEG)
ring("Rim_Band", 0.0486, 0.2080, 0.0011, GOLD, SEG, 8)
ring("Gem_Band_Low", 0.0466, 0.1650, 0.0010, GOLD, SEG, 8)
ring("Knop_Ring", 0.0212, 0.0670, 0.0019, GOLD, 48)
ring("Collar_Ring", 0.0124, 0.1005, 0.0013, GOLD, 40)
ring("Stem_Ring_Low", 0.0111, 0.0372, 0.0012, GOLD, 40)
ring("Foot_Ring", 0.0470, 0.0031, 0.0016, GOLD, SEG)
ring("Foot_Step_Ring", 0.0366, 0.0102, 0.0012, GOLD, SEG)

# ---------- surface sampling on outer bowl ----------
def surf(z):
    pts = bowl_outer
    for (r0, z0), (r1, z1) in zip(pts, pts[1:]):
        if z0 <= z <= z1:
            t = (z - z0) / (z1 - z0)
            r = r0 + (r1 - r0) * t
            dr, dz = r1 - r0, z1 - z0
            L = math.hypot(dr, dz)
            return r, (dz / L, -dr / L)  # radius, outward normal (nr, nz)
    raise ValueError(z)

# ---------- gems with settings ----------
GZ = 0.1855
for i in range(6):
    a = 2 * math.pi * i / 6
    r, (nr, nz) = surf(GZ)
    nrm = Vector((nr * math.cos(a), nr * math.sin(a), nz)).normalized()
    tan = Vector((-math.sin(a), math.cos(a), 0))
    up = nrm.cross(tan)
    org = Vector((r * math.cos(a), r * math.sin(a), GZ)) - nrm * 0.0006
    F = Matrix((
        (tan.x, up.x, nrm.x, org.x),
        (tan.y, up.y, nrm.y, org.y),
        (tan.z, up.z, nrm.z, org.z),
        (0, 0, 0, 1))) @ Matrix.Scale(1.2, 4)
    bezel = [(0.0, 0.0), (0.0074, 0.0), (0.0080, 0.0012), (0.0080, 0.0030), (0.0074, 0.0040),
             (0.0066, 0.0036), (0.0063, 0.0024), (0.0, 0.0024)]
    lathe(f"Setting_{i}", bezel, 40, GOLD, frame=F, sharp_deg=50)
    # beaded outer ring on bezel
    lathe(f"Setting_Bead_{i}", circle_prof(0.0084, 0.0010, 0.0009, 8), 40, GOLD, closed=True, frame=F)
    gem = [(0.0, 0.0018), (0.0062, 0.0018), (0.0064, 0.0030), (0.0056, 0.0050),
           (0.0036, 0.0068), (0.0, 0.0074)]
    lathe(f"Ruby_{i}", gem, 12, RUBY, frame=F, smooth=False, phase=math.pi / 12)
    for k in range(4):
        b = math.pi / 4 + k * math.pi / 2
        p = F @ Vector((0.0063 * math.cos(b), 0.0063 * math.sin(b), 0.0044))
        sphere(f"Prong_{i}_{k}", p, 0.0011, GOLD, 10, 6)
    # small gold boss between gems
    a2 = a + math.pi / 6
    p = Vector(((r + 0.0002) * math.cos(a2), (r + 0.0002) * math.sin(a2), GZ))
    sphere(f"Boss_{i}", p, 0.0022, GOLD, 14, 8)

# ---------- leaf band ----------
def leaf(name, theta0, zb, length, wmax, hmax, nu=18, nv=16):
    verts, faces = [], []
    ring_idx = []
    for iu in range(nu + 1):
        u = iu / nu
        if iu == 0 or iu == nu:
            z = zb + u * length
            r, (nr, nz) = surf(z)
            h = -0.0004 + 0.002 * u ** 3
            ring_idx.append([len(verts)])
            verts.append(Vector(((r + h * nr) * math.cos(theta0), (r + h * nr) * math.sin(theta0), z + h * nz)))
            continue
        # leaf outline: broad lower half, pointed tip, lobed edge
        W = wmax * (math.sin(math.pi * u) ** 0.75) * (1.0 - 0.45 * u)
        W *= 1.0 + 0.16 * math.cos(u * math.pi * 7)
        H = hmax * (math.sin(math.pi * u) ** 0.5)
        curl = 0.0022 * u ** 3
        rr = []
        for iv in range(nv):
            ph = 2 * math.pi * iv / nv
            s = W * math.cos(ph)
            sp = math.sin(ph)
            if sp >= 0:
                rib = 0.45 * H * math.exp(-(math.cos(ph) / 0.22) ** 2)
                h = H * 0.55 * sp + rib
            else:
                h = 0.0008 * sp
            h += curl - 0.0003
            z = zb + u * length
            r, (nr, nz) = surf(z)
            th = theta0 + s / r
            R = r + h * nr
            rr.append(len(verts))
            verts.append(Vector((R * math.cos(th), R * math.sin(th), z + h * nz)))
        ring_idx.append(rr)
    for A, B in zip(ring_idx, ring_idx[1:]):
        for k in range(nv):
            k2 = (k + 1) % nv
            if len(A) == 1:
                faces.append((A[0], B[k], B[k2]))
            elif len(B) == 1:
                faces.append((A[k], A[k2], B[0]))
            else:
                faces.append((A[k], A[k2], B[k2], B[k]))
    return make_obj(name, verts, faces, GOLD, True, 60)

NL = 12
for i in range(NL):
    t = 2 * math.pi * i / NL
    leaf(f"Leaf_{i}", t, 0.1185, 0.0400, 0.0085, 0.0018)
    leaf(f"Leaf_Small_{i}", t + math.pi / NL, 0.1170, 0.0270, 0.0050, 0.0014)

# beaded band above leaves
NB = 48
for i in range(NB):
    a = 2 * math.pi * i / NB
    r, _ = surf(0.1610)
    sphere(f"Bead_{i}", Vector((r * math.cos(a), r * math.sin(a), 0.1610)), 0.0011, GOLD, 8, 5)

# ---------- join per material to keep the scene tidy ----------
def join(names_prefix, newname):
    obs = [o for o in bpy.context.scene.objects if any(o.name.startswith(p) for p in names_prefix)]
    bpy.ops.object.select_all(action='DESELECT')
    for o in obs: o.select_set(True)
    bpy.context.view_layer.objects.active = obs[0]
    bpy.ops.object.join()
    obs[0].name = newname
    return obs[0]

join(["Leaf_"], "Leaf_Band")
join(["Bead_"], "Bead_Band")
join(["Setting_", "Prong_", "Boss_"], "Gem_Settings")
join(["Ruby_"], "Rubies")
join(["Rim", "Gem_Band_Low", "Knop_Ring", "Collar_Ring", "Stem_Ring_Low", "Foot_Ring", "Foot_Step_Ring"], "Gold_Trims")

tris = 0
for o in bpy.context.scene.objects:
    if o.type == 'MESH':
        o.data.calc_loop_triangles()
        tris += len(o.data.loop_triangles)
print("TRIANGLES", tris)
mn = [1e9] * 3; mx = [-1e9] * 3
for o in bpy.context.scene.objects:
    for v in o.data.vertices:
        w = o.matrix_world @ v.co
        for k in range(3):
            mn[k] = min(mn[k], w[k]); mx[k] = max(mx[k], w[k])
print("BBOX", mn, mx)

bpy.ops.export_scene.gltf(filepath=os.path.join(OUT, "model.glb"), export_format='GLB')

# ---------- preview renders ----------
if "--render" in sys.argv:
    sc = bpy.context.scene
    sc.render.engine = 'CYCLES'
    sc.cycles.samples = 48
    sc.cycles.use_denoising = True
    sc.render.resolution_x = 700
    sc.render.resolution_y = 900
    world = bpy.data.worlds.new("W"); sc.world = world
    world.use_nodes = True
    bg = world.node_tree.nodes["Background"]
    sky = world.node_tree.nodes.new("ShaderNodeTexGradient")
    ramp = world.node_tree.nodes.new("ShaderNodeValToRGB")
    mapn = world.node_tree.nodes.new("ShaderNodeMapping")
    tc = world.node_tree.nodes.new("ShaderNodeTexCoord")
    mapn.inputs["Rotation"].default_value = (0, -math.pi / 2, 0)
    world.node_tree.links.new(tc.outputs["Generated"], mapn.inputs[0])
    world.node_tree.links.new(mapn.outputs[0], sky.inputs[0])
    world.node_tree.links.new(sky.outputs["Fac"], ramp.inputs[0])
    world.node_tree.links.new(ramp.outputs[0], bg.inputs[0])
    ramp.color_ramp.elements[0].color = (0.05, 0.045, 0.04, 1)
    ramp.color_ramp.elements[1].color = (0.9, 0.92, 1.0, 1)
    bg.inputs[1].default_value = 0.45
    bpy.ops.mesh.primitive_plane_add(size=3)
    pl = bpy.context.object
    pm = mat("Floor", (0.25, 0.22, 0.2), 0, 0.6); pl.data.materials.append(pm)
    def area(loc, energy, size):
        bpy.ops.object.light_add(type='AREA', location=loc)
        l = bpy.context.object; l.data.energy = energy; l.data.size = size
        d = Vector((0, 0, 0.11)) - Vector(loc)
        l.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
    area((0.5, -0.6, 0.6), 22, 0.4)
    area((-0.6, -0.3, 0.3), 8, 0.6)
    area((0.0, 0.6, 0.5), 15, 0.5)
    bpy.ops.object.camera_add()
    cam = bpy.context.object; sc.camera = cam
    cam.data.lens = 70
    views = {"front": (0.0, -0.75, 0.30, 0.105), "high": (0.35, -0.45, 0.52, 0.12),
             "close": (0.1, -0.30, 0.20, 0.16)}
    for nm, (x, y, z, tz) in views.items():
        cam.location = (x, y, z)
        d = Vector((0, 0, tz)) - cam.location
        cam.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
        sc.render.filepath = os.path.join(OUT, f"render_{nm}.png")
        bpy.ops.render.render(write_still=True)
