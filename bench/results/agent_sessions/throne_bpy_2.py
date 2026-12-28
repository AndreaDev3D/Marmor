import bpy, bmesh, math, sys
from mathutils import Matrix, Vector

bpy.ops.wm.read_factory_settings(use_empty=True)
scn = bpy.context.scene

# ---------------- materials ----------------
def mat(name, col, metal, rough, sheen=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes.get("Principled BSDF")
    b.inputs["Base Color"].default_value = (*col, 1)
    b.inputs["Metallic"].default_value = metal
    b.inputs["Roughness"].default_value = rough
    if sheen:
        try:
            b.inputs["Sheen Weight"].default_value = sheen
        except Exception:
            pass
    return m

OAK = mat("DarkOak", (0.035, 0.017, 0.008), 0.0, 0.45)
OAK2 = mat("DarkOakCarved", (0.026, 0.012, 0.006), 0.0, 0.55)
GOLD = mat("Gold", (0.9, 0.62, 0.22), 1.0, 0.3)
VELVET = mat("RedVelvet", (0.16, 0.003, 0.009), 0.0, 0.9, sheen=0.2)

parts = []

def finish(obj, m, smooth_angle=35, all_smooth=False):
    obj.data.materials.clear()
    obj.data.materials.append(m)
    me = obj.data
    for p in me.polygons: p.material_index = 0
    bm = bmesh.new(); bm.from_mesh(me)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-6)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(me); bm.free()
    me.shade_smooth()
    if not all_smooth:
        me.set_sharp_from_angle(angle=math.radians(smooth_angle))
    parts.append(obj)
    return obj

def new_obj(name, verts, faces):
    me = bpy.data.meshes.new(name)
    me.from_pydata(verts, [], faces)
    me.update()
    o = bpy.data.objects.new(name, me)
    scn.collection.objects.link(o)
    return o

def apply_mods(o):
    bpy.context.view_layer.objects.active = o
    for md in list(o.modifiers):
        bpy.ops.object.modifier_apply(modifier=md.name)

def box(name, x0, x1, y0, y1, z0, z1, m, bev=0.006, seg=2):
    v = [(x0,y0,z0),(x1,y0,z0),(x1,y1,z0),(x0,y1,z0),
         (x0,y0,z1),(x1,y0,z1),(x1,y1,z1),(x0,y1,z1)]
    f = [(0,3,2,1),(4,5,6,7),(0,1,5,4),(1,2,6,5),(2,3,7,6),(3,0,4,7)]
    o = new_obj(name, v, f)
    if bev > 0:
        md = o.modifiers.new("b", 'BEVEL'); md.width = bev; md.segments = seg
        md.limit_method = 'NONE'
        apply_mods(o)
    return finish(o, m)

def lathe(name, prof, m, seg=24, mat_w=Matrix(), rot=0.0, smooth=True):
    """prof: list of (r, z). r==0 at ends -> pole."""
    verts, faces, rings = [], [], []
    for r, z in prof:
        if r < 1e-7:
            rings.append([len(verts)]); verts.append((0, 0, z))
        else:
            ring = []
            for i in range(seg):
                a = rot + 2 * math.pi * i / seg
                ring.append(len(verts)); verts.append((r*math.cos(a), r*math.sin(a), z))
            rings.append(ring)
    for A, B in zip(rings[:-1], rings[1:]):
        if len(A) == 1 and len(B) == 1: continue
        if len(A) == 1:
            for i in range(seg): faces.append((A[0], B[i], B[(i+1) % seg]))
        elif len(B) == 1:
            for i in range(seg): faces.append((A[i], B[0], A[(i+1) % seg]))
        else:
            for i in range(seg): faces.append((A[i], A[(i+1) % seg], B[(i+1) % seg], B[i]))
    if len(rings[0]) > 1: faces.append(tuple(reversed(rings[0])))
    if len(rings[-1]) > 1: faces.append(tuple(rings[-1]))
    verts = [tuple(mat_w @ Vector(v)) for v in verts]
    o = new_obj(name, verts, faces)
    return finish(o, m, smooth_angle=50, all_smooth=False if not smooth else False)

def prism_xz(name, pts, y0, y1, m=None):
    """extrude polygon (x,z) along y. pts CCW seen from -Y"""
    n = len(pts)
    v = [(x, y0, z) for x, z in pts] + [(x, y1, z) for x, z in pts]
    f = [tuple(range(n))[::-1], tuple(range(n, 2*n))]
    for i in range(n):
        j = (i+1) % n
        f.append((i, j, n+j, n+i))
    o = new_obj(name, v, f)
    bm = bmesh.new(); bm.from_mesh(o.data)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(o.data); bm.free()
    if m: finish(o, m)
    return o

def arch_pts(cx, hw, zb, zs, d, n=14):
    r = hw + d
    ta = math.acos(d / r)
    pts = [(cx-hw, zb), (cx+hw, zb)]
    for i in range(n+1):
        t = ta * i / n
        pts.append((cx - d + r*math.cos(t), zs + r*math.sin(t)))
    for i in range(1, n+1):
        t = ta * (1 - i / n)
        pts.append((cx + d - r*math.cos(t), zs + r*math.sin(t)))
    # remove duplicate apex
    out = []
    for p in pts:
        if not out or (Vector(p) - Vector(out[-1])).length > 1e-6: out.append(p)
    return out

def circle_pts(cx, cz, r, n=24):
    return [(cx + r*math.cos(2*math.pi*i/n), cz + r*math.sin(2*math.pi*i/n)) for i in range(n)]

def tube(name, pts3, radius, m, cyclic=False, res=6):
    cu = bpy.data.curves.new(name, 'CURVE'); cu.dimensions = '3D'
    sp = cu.splines.new('POLY'); sp.points.add(len(pts3)-1)
    for p, c in zip(sp.points, pts3): p.co = (*c, 1)
    sp.use_cyclic_u = cyclic
    cu.bevel_depth = radius; cu.bevel_resolution = res // 2; cu.use_fill_caps = True
    o = bpy.data.objects.new(name, cu); scn.collection.objects.link(o)
    bpy.context.view_layer.objects.active = o
    for ob in bpy.context.selected_objects: ob.select_set(False)
    o.select_set(True)
    bpy.ops.object.convert(target='MESH')
    o = bpy.context.view_layer.objects.active
    return finish(o, m, all_smooth=True)

# ---------------- dimensions ----------------
W = 0.9
PX = 0.40           # post centre x
PS = 0.09           # post size
FY, BY = -0.33, 0.31  # front leg y, back post y
SEAT_Z0, SEAT_Z1 = 0.44, 0.52

# plinth
box("Plinth", -0.45, 0.45, -0.40, 0.40, 0.0, 0.07, OAK, bev=0.01, seg=3)
box("PlinthTrim", -0.455, 0.455, -0.405, 0.405, 0.055, 0.07, GOLD, bev=0.004)
box("PlinthTop", -0.44, 0.44, -0.39, 0.39, 0.07, 0.09, OAK2, bev=0.008, seg=2)

# legs (front square legs) and back posts
for sx in (-1, 1):
    x = sx * PX
    box(f"FrontLeg_{sx}", x-0.04, x+0.04, FY-0.04, FY+0.04, 0.09, SEAT_Z0, OAK)
    # gold collar on leg
    box(f"LegBand_{sx}", x-0.044, x+0.044, FY-0.044, FY+0.044, 0.30, 0.32, GOLD, bev=0.003)
    box(f"LegFoot_{sx}", x-0.05, x+0.05, FY-0.05, FY+0.05, 0.09, 0.13, OAK2, bev=0.008)
    # back post
    box(f"BackPost_{sx}", x-PS/2, x+PS/2, BY-PS/2, BY+PS/2, 0.09, 1.70, OAK)
    box(f"PostFoot_{sx}", x-0.055, x+0.055, BY-0.055, BY+0.055, 0.09, 0.13, OAK2, bev=0.008)
    box(f"PostBand_{sx}", x-0.049, x+0.049, BY-0.049, BY+0.049, 0.30, 0.32, GOLD, bev=0.003)
    # capital
    box(f"PostCap_{sx}", x-0.06, x+0.06, BY-0.06, BY+0.06, 1.70, 1.735, OAK2, bev=0.008)
    box(f"PostCapTrim_{sx}", x-0.063, x+0.063, BY-0.063, BY+0.063, 1.705, 1.718, GOLD, bev=0.003)
    # pinnacle: four sided spire
    lathe(f"Pinnacle_{sx}", [(0.05*1.414, 1.735), (0.045*1.414, 1.76), (0.0, 1.955)], OAK,
          seg=4, rot=math.pi/4, mat_w=Matrix.Translation((x, BY, 0)))
    # gablets on each face of pinnacle base
    for k in range(4):
        a = k * math.pi / 2
        R = Matrix.Translation((x, BY, 0)) @ Matrix.Rotation(a, 4, 'Z')
        o = prism_xz(f"Gablet_{sx}_{k}", [(-0.045, 1.735), (0.045, 1.735), (0.0, 1.83)], -0.05, -0.035)
        o.data.transform(R)
        finish(o, OAK2)
        o = tube(f"GabletTrim_{sx}_{k}", [tuple(R @ Vector(p)) for p in
                 [(-0.045, -0.052, 1.738), (0.0, -0.052, 1.83), (0.045, -0.052, 1.738)]], 0.005, GOLD)
    # crockets along spire edges (small gold knobs)
    for k in range(4):
        a = math.pi/4 + k*math.pi/2
        for t in (0.35, 0.65):
            z = 1.76 + t * (1.955 - 1.76)
            rr = 0.045*1.414*(1-t) + 0.006
            lathe(f"Crocket_{sx}_{k}_{t}", [(0, -0.009), (0.007, -0.005), (0.009, 0), (0.007, 0.005), (0, 0.009)], GOLD,
                  seg=8, mat_w=Matrix.Translation((x + rr*math.cos(a), BY + rr*math.sin(a), z)))
    # finial ball
    lathe(f"Finial_{sx}", [(0, 1.945), (0.012, 1.95), (0.02, 1.962), (0.023, 1.972), (0.02, 1.982),
                           (0.011, 1.99), (0.004, 1.995), (0, 2.0)], GOLD, seg=16,
          mat_w=Matrix.Translation((x, BY, 0)))

# stretchers between legs
for sx in (-1, 1):
    x = sx * PX
    box(f"SideStretcher_{sx}", x-0.025, x+0.025, FY, BY, 0.16, 0.21, OAK2)
box("FrontStretcher", -PX, PX, FY-0.025, FY+0.025, 0.16, 0.21, OAK2)
box("BackStretcher", -PX, PX, BY-0.025, BY+0.025, 0.16, 0.21, OAK2)

# seat frame & apron
box("SeatFrame", -0.445, 0.445, -0.375, BY, SEAT_Z0, SEAT_Z1, OAK, bev=0.01, seg=3)
box("Apron", -0.36, 0.36, -0.37, -0.33, 0.36, SEAT_Z0, OAK2, bev=0.006)
box("SeatTrim", -0.45, 0.45, -0.38, -0.37, 0.47, 0.49, GOLD, bev=0.004)
for sx in (-1, 1):
    box(f"SideApron_{sx}", sx*0.40-0.02, sx*0.40+0.02, FY, BY, 0.36, SEAT_Z0, OAK2, bev=0.006)
# apron carving: small pointed arches in relief
for i in range(5):
    cx = -0.28 + i * 0.14
    o = prism_xz(f"ApronArch_{i}", arch_pts(cx, 0.045, 0.375, 0.40, 0.012, n=6), -0.378, -0.369)
    finish(o, OAK)
    tube(f"ApronArchTrim_{i}", [(x, -0.379, z) for x, z in arch_pts(cx, 0.045, 0.375, 0.40, 0.012, n=6)[1:]
                                ] + [(cx-0.045, -0.379, 0.375)], 0.0035, GOLD)

# seat cushion
o = box("SeatCushion", -0.355, 0.355, -0.385, BY-0.05, SEAT_Z1, SEAT_Z1+0.09, VELVET, bev=0.035, seg=5)
o.data.set_sharp_from_angle(angle=math.radians(80))
# piping
tube("SeatPiping", [(x, y, SEAT_Z1+0.045) for x, y in
     [(-0.357, -0.35), (-0.357, BY-0.085), (-0.322, BY-0.052), (0.322, BY-0.052), (0.357, BY-0.085),
      (0.357, -0.35), (0.322, -0.387), (-0.322, -0.387)]], 0.006, GOLD, cyclic=True)

# ---------------- back panel with tracery ----------------
HW = 0.36
ZS = 1.30
D = 0.12
PY0, PY1 = BY - 0.03, BY + 0.025
outline = arch_pts(0, HW, SEAT_Z1, ZS, D, n=18)
panel = prism_xz("BackPanel", outline, PY0, PY1)
cutters = []
LZ0, LZS = 1.27, 1.42
lan = [(-0.13, 0.085), (0.13, 0.085)]
for cx, hw in lan:
    cutters.append(prism_xz("cut", arch_pts(cx, hw, LZ0, LZS, 0.02, n=10), PY0-0.05-0.003*len(cutters), PY1+0.05+0.003*len(cutters)))
OC = (0.0, 1.615)
QR = 0.036
def quatrefoil_pts(cx, cz, off, r, n=64):
    lobes = [Vector((off*math.cos(math.pi/4 + k*math.pi/2), off*math.sin(math.pi/4 + k*math.pi/2))) for k in range(4)]
    pts = []
    for i in range(n):
        ph = 2*math.pi*i/n
        u = Vector((math.cos(ph), math.sin(ph)))
        t = max(u.dot(c) + math.sqrt(max(0.0, u.dot(c)**2 - c.length_squared + r*r)) for c in lobes)
        pts.append((cx + u.x*t, cz + u.y*t))
    return pts
cutters.append(prism_xz("cut", quatrefoil_pts(OC[0], OC[1], 0.036, 0.029), PY0-0.06, PY1+0.06))
# small trefoil cut-outs in spandrels
for sx in (-1, 1):
    cutters.append(prism_xz("cut", arch_pts(sx*0.25, 0.035, 1.34, 1.40, 0.008, n=6), PY0-0.05-0.003*len(cutters), PY1+0.05+0.003*len(cutters)))
for c in cutters:
    md = panel.modifiers.new("bool", 'BOOLEAN'); md.object = c; md.operation = 'DIFFERENCE'; md.solver = 'EXACT'
apply_mods(panel)
for c in cutters: bpy.data.objects.remove(c)
finish(panel, OAK)
print("PANEL", len(panel.data.polygons), len(panel.modifiers), [m.name for m in panel.data.materials],
      set(p.material_index for p in panel.data.polygons))

# gold rim along arch (front and back)
arc = [p for p in outline[2:]]
for yy, nm in ((PY0 - 0.004, "ArchTrimF"), (PY1 + 0.004, "ArchTrimB")):
    tube(nm, [(x, yy, z) for x, z in arc], 0.011, GOLD)
# gold rims around openings (front only)
for cx, hw in lan:
    p = arch_pts(cx, hw, LZ0, LZS, 0.02, n=10)
    tube(f"LancetTrim_{cx}", [(x, PY0 - 0.003, z) for x, z in p], 0.006, GOLD, cyclic=True)
tube("OculusTrim", [(x, PY0 - 0.003, z) for x, z in circle_pts(OC[0], OC[1], 0.085, 32)], 0.007, GOLD, cyclic=True)
for sx in (-1, 1):
    p = arch_pts(sx*0.25, 0.035, 1.34, 1.40, 0.008, n=6)
    tube(f"SpandrelTrim_{sx}", [(x, PY0 - 0.003, z) for x, z in p], 0.004, GOLD, cyclic=True)
# carved moulding ring around oculus (oak)
tube("OculusRing", [(x, PY0 - 0.004, z) for x, z in circle_pts(OC[0], OC[1], 0.1, 32)], 0.008, OAK2, cyclic=True)
# apex finial
lathe("ApexFinial", [(0, 1.755), (0.025, 1.758), (0.03, 1.775), (0.016, 1.79), (0.02, 1.81), (0.028, 1.83),
                     (0.02, 1.85), (0.008, 1.87), (0, 1.885)], GOLD, seg=16,
      mat_w=Matrix.Translation((0, (PY0+PY1)/2, 0)))
# rail across top of back cushion
box("BackRail", -HW, HW, PY0-0.02, PY1, 1.22, 1.27, OAK2, bev=0.008)
box("BackRailTrim", -HW, HW, PY0-0.026, PY0-0.018, 1.238, 1.252, GOLD, bev=0.002)

# back cushion
o = box("BackCushion", -0.33, 0.33, PY0-0.075, PY0+0.005, SEAT_Z1+0.09, 1.215, VELVET, bev=0.03, seg=5)
o.data.set_sharp_from_angle(angle=math.radians(80))
for ix in (-1, 0, 1):
    for iz in range(3):
        z = 0.76 + iz * 0.17 + (0.085 if ix == 0 else 0)
        if ix == 0 and iz == 2: continue
        lathe(f"Button_{ix}_{iz}", [(0, -0.012), (0.009, -0.009), (0.012, 0), (0.009, 0.006), (0, 0.008)], GOLD,
              seg=10, mat_w=Matrix.Translation((ix*0.17, PY0-0.072, z)) @ Matrix.Rotation(math.pi/2, 4, 'X'))

# ---------------- armrests ----------------
AZ0, AZ1 = 0.72, 0.775
for sx in (-1, 1):
    x = sx * PX
    box(f"Armrest_{sx}", x-0.045, x+0.045, -0.36, BY-PS/2, AZ0, AZ1, OAK, bev=0.015, seg=3)
    # scroll end (horizontal cylinder along X)
    R = Matrix.Translation((x, -0.36, (AZ0+AZ1)/2 + 0.005)) @ Matrix.Rotation(math.pi/2, 4, 'Y')
    lathe(f"ArmScroll_{sx}", [(0, -0.05), (0.036, -0.05), (0.04, -0.045), (0.04, 0.045), (0.036, 0.05), (0, 0.05)],
          OAK, seg=24, mat_w=R)
    lathe(f"ArmScrollBoss_{sx}", [(0, 0.05), (0.024, 0.05), (0.022, 0.056), (0.012, 0.06), (0, 0.061)], GOLD,
          seg=16, mat_w=R)
    lathe(f"ArmScrollBoss2_{sx}", [(0, -0.061), (0.012, -0.06), (0.022, -0.056), (0.024, -0.05), (0, -0.05)], GOLD,
          seg=16, mat_w=R)
    # gold inlay strip on top
    box(f"ArmInlay_{sx}", x-0.012, x+0.012, -0.33, BY-PS/2-0.02, AZ1-0.002, AZ1+0.003, GOLD, bev=0.002)
    # turned supports
    for y in (FY + 0.0, ):
        lathe(f"ArmSupport_{sx}", [(0, SEAT_Z1), (0.034, SEAT_Z1), (0.034, 0.54), (0.026, 0.55), (0.03, 0.565),
                                   (0.02, 0.58), (0.018, 0.60), (0.036, 0.635), (0.02, 0.67), (0.018, 0.685),
                                   (0.028, 0.70), (0.034, 0.71), (0.034, AZ0+0.002), (0, AZ0+0.002)], OAK, seg=24,
              mat_w=Matrix.Translation((x, y, 0)))
        lathe(f"ArmSupportRing_{sx}", [(0, 0.628), (0.037, 0.628), (0.039, 0.635), (0.037, 0.642), (0, 0.642)],
              GOLD, seg=24, mat_w=Matrix.Translation((x, y, 0)))

# ---------------- export ----------------
tris = 0
dg = bpy.context.evaluated_depsgraph_get()
for o in parts:
    me = o.evaluated_get(dg).to_mesh()
    tris += sum(len(p.vertices) - 2 for p in me.polygons)
print("TRIANGLES", tris, "PARTS", len(parts))
mn = Vector((1e9,)*3); mx = Vector((-1e9,)*3)
for o in parts:
    for v in o.data.vertices:
        w = o.matrix_world @ v.co
        mn = Vector(map(min, mn, w)); mx = Vector(map(max, mx, w))
print("BBOX", mn, mx)

for o in bpy.context.selected_objects: o.select_set(False)
for o in parts: o.select_set(True)
bpy.ops.export_scene.gltf(filepath="model.glb", export_format='GLB', use_selection=True, export_apply=True)

# ---------------- preview renders ----------------
if "--render" in sys.argv:
    try:
        scn.render.engine = 'BLENDER_EEVEE'
    except Exception:
        scn.render.engine = 'BLENDER_EEVEE_NEXT'
    scn.render.resolution_x = 900; scn.render.resolution_y = 1100
    world = bpy.data.worlds.new("w"); scn.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs[0].default_value = (0.35, 0.37, 0.4, 1)
    world.node_tree.nodes["Background"].inputs[1].default_value = 0.6
    def light(t, loc, e, size=2):
        ld = bpy.data.lights.new("l", t); ld.energy = e
        if t == 'AREA': ld.size = size
        lo = bpy.data.objects.new("l", ld); scn.collection.objects.link(lo); lo.location = loc
        d = Vector((0, 0, 1.0)) - Vector(loc)
        lo.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
    light('AREA', (-2.5, -3, 3), 600, 3)
    light('AREA', (3, -2, 2), 250, 3)
    light('AREA', (0, 3, 3), 300, 3)
    bpy.ops.mesh.primitive_plane_add(size=10)
    fl = bpy.context.active_object; fl.data.materials.append(mat("floor", (0.3, 0.3, 0.3), 0, 0.8))
    cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam")); scn.collection.objects.link(cam)
    scn.camera = cam; cam.data.lens = 50
    views = {"front": (0, -5.2, 1.0), "three": (-3.2, -4.0, 1.6), "side": (5.0, 0.3, 1.1), "back": (2.4, 4.4, 1.5),
             "close": (-0.9, -1.6, 1.6)}
    for nm, loc in views.items():
        cam.location = loc
        tgt = Vector((0, 0, 1.45 if nm == "close" else 1.0))
        cam.rotation_euler = (tgt - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
        scn.render.filepath = __import__("os").path.join(__import__("os").getcwd(), f"render_{nm}.png")
        bpy.ops.render.render(write_still=True)
