import bpy, bmesh, math, sys, os
from mathutils import Vector, Matrix

OUT = os.path.dirname(os.path.abspath(__file__))
bpy.ops.wm.read_factory_settings(use_empty=True)
scn = bpy.context.scene

# ---------------- materials ----------------
def mat(name, col, metal, rough, transm=0.0, coat=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*col, 1)
    b.inputs["Metallic"].default_value = metal
    b.inputs["Roughness"].default_value = rough
    if transm:
        b.inputs["Transmission Weight"].default_value = transm
        b.inputs["IOR"].default_value = 1.77
    if coat:
        b.inputs["Coat Weight"].default_value = coat
    return m

SILVER = mat("Silver", (0.91, 0.91, 0.93), 1.0, 0.18)
GOLD = mat("Gold", (1.0, 0.64, 0.20), 1.0, 0.22)
RUBY = mat("Ruby", (0.42, 0.0, 0.015), 0.0, 0.05, transm=0.15, coat=0.6)

parts = []

def build(name, rings, start_pole=None, end_pole=None, closed=False, material=None, smooth=True, angle=40):
    """rings: list of vertex loops (same length). poles optional."""
    bm = bmesh.new()
    R = [[bm.verts.new(p) for p in ring] for ring in rings]
    n = len(rings[0])
    pairs = list(zip(range(len(R) - 1), range(1, len(R))))
    if closed:
        pairs.append((len(R) - 1, 0))
    for a, b in pairs:
        for i in range(n):
            j = (i + 1) % n
            bm.faces.new((R[a][i], R[a][j], R[b][j], R[b][i]))
    if start_pole is not None:
        v = bm.verts.new(start_pole)
        for i in range(n):
            bm.faces.new((v, R[0][(i + 1) % n], R[0][i]))
    if end_pole is not None:
        v = bm.verts.new(end_pole)
        for i in range(n):
            bm.faces.new((v, R[-1][i], R[-1][(i + 1) % n]))
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-7)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    ob = bpy.data.objects.new(name, me)
    scn.collection.objects.link(ob)
    if material:
        me.materials.append(material)
    for p in me.polygons:
        p.use_smooth = smooth
    if smooth:
        bpy.context.view_layer.objects.active = ob
        for o in bpy.context.selected_objects:
            o.select_set(False)
        ob.select_set(True)
        bpy.ops.object.shade_smooth_by_angle(angle=math.radians(angle))
        ob.select_set(False)
    parts.append(ob)
    return ob

def lathe(name, prof, seg=64, material=None, closed=False, angle=40, mtx=None, smooth=True):
    """prof: list of (r,z). r==0 at ends -> poles."""
    sp = ep = None
    pts = list(prof)
    if not closed and pts[0][0] < 1e-9:
        sp = (0, 0, pts[0][1]); pts = pts[1:]
    if not closed and pts[-1][0] < 1e-9:
        ep = (0, 0, pts[-1][1]); pts = pts[:-1]
    rings = []
    for r, z in pts:
        rings.append([(r * math.cos(2 * math.pi * i / seg), r * math.sin(2 * math.pi * i / seg), z) for i in range(seg)])
    if mtx is not None:
        rings = [[tuple(mtx @ Vector(p)) for p in ring] for ring in rings]
        if sp: sp = tuple(mtx @ Vector(sp))
        if ep: ep = tuple(mtx @ Vector(ep))
    return build(name, rings, sp, ep, closed, material, smooth, angle)

def circle_prof(rc, zc, rad, n=10):
    return [(rc + rad * math.cos(2 * math.pi * i / n), zc + rad * math.sin(2 * math.pi * i / n)) for i in range(n)]

# ---------------- foot ----------------
foot = [(0, 0.0015), (0.0455, 0.0015), (0.0462, 0.003), (0.0462, 0.0052), (0.0445, 0.0062),
        (0.0410, 0.0064), (0.0400, 0.0075), (0.0400, 0.0092), (0.0385, 0.0100), (0.0345, 0.0104),
        (0.0335, 0.0115), (0.0335, 0.0128), (0.0315, 0.0136), (0.0270, 0.0148), (0.0215, 0.0165),
        (0.0170, 0.0190), (0.0135, 0.0225), (0.0110, 0.0270), (0.0090, 0.0310), (0, 0.0310)]
lathe("Foot", foot, 96, SILVER, angle=35)
# gold base band (sits on the ground)
lathe("FootBand", [(0.0440, 0.0), (0.0478, 0.0), (0.0485, 0.0012), (0.0485, 0.0042),
                   (0.0475, 0.0052), (0.0458, 0.0052), (0.0458, 0.0016), (0.0440, 0.0016)],
      96, GOLD, closed=True, angle=35)
# bead rings on steps
lathe("FootBead1", circle_prof(0.0402, 0.0068, 0.0011), 96, GOLD, closed=True)
lathe("FootBead2", circle_prof(0.0337, 0.0108, 0.0010), 96, GOLD, closed=True)
lathe("FootCollar", circle_prof(0.0105, 0.0285, 0.0016, 12), 64, GOLD, closed=True)

# ---------------- stem ----------------
stem = [(0, 0.028), (0.0095, 0.028), (0.0085, 0.034), (0.0072, 0.042), (0.0066, 0.050),
        (0.0068, 0.056), (0.0075, 0.060), (0.0075, 0.072), (0.0068, 0.076), (0.0063, 0.084),
        (0.0065, 0.092), (0.0074, 0.098), (0.0092, 0.104), (0.0120, 0.109), (0, 0.111)]
lathe("Stem", stem, 64, SILVER, angle=40)
# knop
knop = [(0, 0.0560), (0.0085, 0.0565), (0.0105, 0.0580), (0.0112, 0.0595), (0.0145, 0.0620),
        (0.0160, 0.0650), (0.0145, 0.0680), (0.0112, 0.0705), (0.0105, 0.0720), (0.0085, 0.0735), (0, 0.0740)]
lathe("Knop", knop, 64, GOLD, angle=50)
lathe("KnopRing", circle_prof(0.0160, 0.0650, 0.0011), 64, GOLD, closed=True)
lathe("StemCollar", circle_prof(0.0070, 0.0505, 0.0011), 48, GOLD, closed=True)
lathe("StemCollar2", circle_prof(0.0068, 0.0790, 0.0011), 48, GOLD, closed=True)
lathe("BowlCollar", circle_prof(0.0118, 0.1085, 0.0014), 64, GOLD, closed=True)

# ---------------- bowl ----------------
outer = [(0.0, 0.1075), (0.0100, 0.1080), (0.0170, 0.1110), (0.0240, 0.1160), (0.0300, 0.1230),
         (0.0345, 0.1310), (0.0378, 0.1400), (0.0400, 0.1500), (0.0414, 0.1600), (0.0422, 0.1720),
         (0.0425, 0.1850), (0.0426, 0.2000), (0.0428, 0.2100), (0.0432, 0.2150)]
T = 0.0022
inner = [(r - T, z) for r, z in reversed(outer[6:])] + [(0.0335, 0.137), (0.0290, 0.130), (0.022, 0.1235),
                                                       (0.012, 0.1195), (0.0, 0.1185)]
bowl = outer + [(0.0425, 0.2165), (0.0412, 0.2165)] + inner
lathe("Bowl", bowl, 128, SILVER, angle=50)
# gold rim
rim = [(0.0400, 0.2135), (0.0438, 0.2130), (0.0448, 0.2150), (0.0448, 0.2175), (0.0436, 0.2200),
       (0.0414, 0.2200), (0.0402, 0.2185), (0.0398, 0.2160)]
lathe("Rim", rim, 128, GOLD, closed=True, angle=50)

def R_of(z):
    for (r0, z0), (r1, z1) in zip(outer, outer[1:]):
        if z0 <= z <= z1:
            t = (z - z0) / (z1 - z0)
            return r0 + t * (r1 - r0), (r1 - r0) / (z1 - z0)
    return outer[-1][0], 0.0

# rim-side bead band below rim
zb = 0.2055
lathe("UpperBand", circle_prof(R_of(zb)[0] + 0.0002, zb, 0.0009), 128, GOLD, closed=True)

# ---------------- leaf band ----------------
for zc in (0.1305, 0.1595):
    r, _ = R_of(zc)
    lathe("LeafBandBead", circle_prof(r + 0.0002, zc, 0.0012), 128, GOLD, closed=True)

def leaf(name, phi0, zc, tilt, L=0.0105, W=0.0042, Th=0.0010, nu=18, nv=12):
    rings = []
    ct, st = math.cos(tilt), math.sin(tilt)
    def world(x, y, z):
        # rotate in tangent plane
        xr = x * ct - z * st
        zr = x * st + z * ct
        zw = zc + zr
        R, _ = R_of(zw)
        ang = phi0 + xr / R
        rad = R + y
        return (rad * math.cos(ang), rad * math.sin(ang), zw)
    pts_u = [-1 + 2 * (k + 1) / (nu + 1) for k in range(nu)]
    for u in pts_u:
        # leaf outline: wider toward base, pointed tip, slight lobes
        s = (u + 1) / 2
        w = W * math.sin(math.pi * s) ** 0.9 * (1.0 + 0.25 * math.cos(math.pi * s)) * (1 + 0.08 * math.sin(s * 6 * math.pi))
        th = Th * math.sin(math.pi * s) ** 0.5 + 0.0002
        curl = 0.0016 * max(0.0, s - 0.55) ** 2 / 0.2
        ring = []
        for k in range(nv):
            v = 2 * math.pi * k / nv
            cx = math.cos(v)
            sy = math.sin(v)
            x = w * cx
            rib = 0.0005 * math.exp(-(cx * 3) ** 2) if sy > 0 else 0
            # cupped leaf: edges slightly raised compared to centre
            y = 0.0003 + th * 0.5 * (sy + 1) + rib + curl + 0.0006 * cx * cx
            ring.append(world(x, y, u * L))
        rings.append(ring)
    sp = world(0, 0.0004, -L)
    ep = world(0, 0.0004 + 0.0016 * 0.45 ** 2 / 0.2, L)
    return build(name, rings, sp, ep, False, GOLD, True, 60)

NL = 18
for i in range(NL):
    phi = 2 * math.pi * i / NL
    leaf("Leaf", phi, 0.1450, math.radians(10 if i % 2 else -10), W=0.0050)
    # small berry between leaf pairs
    phb = phi + math.pi / NL
    zb2 = 0.1440
    r, _ = R_of(zb2)
    c = Vector((r * math.cos(phb), r * math.sin(phb), zb2))
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=10, v_segments=6, radius=0.0016)
    me = bpy.data.meshes.new("Berry"); bm.to_mesh(me); bm.free()
    ob = bpy.data.objects.new("Berry", me); scn.collection.objects.link(ob)
    ob.location = c; me.materials.append(GOLD)
    for p in me.polygons: p.use_smooth = True
    parts.append(ob)

# ---------------- gems ----------------
NG = 6
zg = 0.1825
bezel = [(0, -0.0020), (0.0058, -0.0020), (0.0064, -0.0008), (0.0065, 0.0010), (0.0061, 0.0016),
         (0.0053, 0.0016), (0.0050, 0.0008), (0, 0.0008)]
gem = [(0, -0.0012), (0.0047, 0.0012), (0.0049, 0.0016), (0.0034, 0.0029), (0, 0.0029)]
for i in range(NG):
    phi = 2 * math.pi * i / NG + math.pi / NG
    r, dr = R_of(zg)
    nrm = Vector((math.cos(phi), math.sin(phi), -dr)).normalized()
    tan = Vector((-math.sin(phi), math.cos(phi), 0))
    yax = nrm.cross(tan)
    base = Vector((r * math.cos(phi), r * math.sin(phi), zg)) + nrm * 0.0006
    M = Matrix(((tan.x, yax.x, nrm.x, base.x), (tan.y, yax.y, nrm.y, base.y),
                (tan.z, yax.z, nrm.z, base.z), (0, 0, 0, 1)))
    lathe("Setting", bezel, 32, GOLD, angle=40, mtx=M)
    # gem: faceted, flat shaded
    lathe("Gem", gem, 12, RUBY, mtx=M, smooth=False)
    # prongs / beads around the setting
    for k in range(8):
        a = 2 * math.pi * k / 8 + math.pi / 8
        p = M @ Vector((0.0075 * math.cos(a), 0.0075 * math.sin(a), -0.0006))
        bm = bmesh.new()
        bmesh.ops.create_uvsphere(bm, u_segments=8, v_segments=5, radius=0.0011)
        me = bpy.data.meshes.new("Bead"); bm.to_mesh(me); bm.free()
        ob = bpy.data.objects.new("Bead", me); scn.collection.objects.link(ob)
        ob.location = p; me.materials.append(GOLD)
        for pp in me.polygons: pp.use_smooth = True
        parts.append(ob)
    # small fleur below/above: tiny gold drops
    for dz, s in ((0.0105, 0.0012), (-0.0105, 0.0012)):
        zz = zg + dz
        rr, _ = R_of(zz)
        bm = bmesh.new()
        bmesh.ops.create_uvsphere(bm, u_segments=10, v_segments=6, radius=s)
        me = bpy.data.meshes.new("Drop"); bm.to_mesh(me); bm.free()
        ob = bpy.data.objects.new("Drop", me); scn.collection.objects.link(ob)
        ob.location = (rr * math.cos(phi), rr * math.sin(phi), zz); me.materials.append(GOLD)
        for pp in me.polygons: pp.use_smooth = True
        parts.append(ob)

# ---------------- stats ----------------
bpy.context.view_layer.update()
tris = 0
zmin, zmax = 1e9, -1e9
for ob in parts:
    me = ob.data
    for p in me.polygons:
        tris += len(p.vertices) - 2
    for v in me.vertices:
        w = ob.matrix_world @ v.co
        zmin = min(zmin, w.z); zmax = max(zmax, w.z)
print("TRIS", tris, "Z", zmin, zmax, "PARTS", len(parts))

# ---------------- export ----------------
for o in bpy.context.selected_objects: o.select_set(False)
for ob in parts: ob.select_set(True)
bpy.ops.export_scene.gltf(filepath=os.path.join(OUT, "model.glb"), export_format='GLB', use_selection=True)

# ---------------- render ----------------
if "--render" in sys.argv:
    try:
        scn.render.engine = 'BLENDER_EEVEE'
    except Exception:
        scn.render.engine = 'BLENDER_EEVEE_NEXT'
    scn.render.resolution_x = scn.render.resolution_y = 800
    w = bpy.data.worlds.new("W"); scn.world = w; w.use_nodes = True
    nt = w.node_tree
    tc = nt.nodes.new("ShaderNodeTexCoord"); sep = nt.nodes.new("ShaderNodeSeparateXYZ")
    ramp = nt.nodes.new("ShaderNodeValToRGB"); mr = nt.nodes.new("ShaderNodeMapRange")
    mr.inputs[1].default_value = -1; mr.inputs[2].default_value = 1
    nt.links.new(tc.outputs["Generated"], sep.inputs[0]); nt.links.new(sep.outputs[2], mr.inputs[0])
    nt.links.new(mr.outputs[0], ramp.inputs[0])
    ramp.color_ramp.elements[0].color = (0.05, 0.045, 0.04, 1)
    ramp.color_ramp.elements[1].color = (1.0, 1.0, 1.0, 1)
    ramp.color_ramp.elements.new(0.52).color = (0.25, 0.25, 0.27, 1)
    bg = nt.nodes["Background"]; nt.links.new(ramp.outputs[0], bg.inputs[0]); bg.inputs[1].default_value = 1.0
    bpy.ops.mesh.primitive_plane_add(size=2)
    gp = bpy.context.active_object
    gm = mat("Ground", (0.3, 0.28, 0.26), 0, 0.6); gp.data.materials.append(gm)
    def light(loc, e, size=0.4):
        ld = bpy.data.lights.new("L", 'AREA'); ld.energy = e; ld.size = size
        lo = bpy.data.objects.new("L", ld); scn.collection.objects.link(lo); lo.location = loc
        d = Vector((0, 0, 0.11)) - Vector(loc)
        lo.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
    light((0.5, -0.5, 0.6), 60); light((-0.6, -0.2, 0.3), 25); light((0.0, 0.6, 0.4), 30)
    cd = bpy.data.cameras.new("C"); cd.lens = 85
    cam = bpy.data.objects.new("C", cd); scn.collection.objects.link(cam); scn.camera = cam
    views = {"front": (0.0, -0.75, 0.25), "high": (0.45, -0.45, 0.55), "close": (0.12, -0.28, 0.24)}
    for nm, loc in views.items():
        cam.location = loc
        tgt = Vector((0, 0, 0.17 if nm == "close" else 0.11))
        cam.rotation_euler = (tgt - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
        scn.render.filepath = os.path.join(OUT, "render_%s.png" % nm)
        bpy.ops.render.render(write_still=True)
