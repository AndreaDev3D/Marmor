import bpy, bmesh, math, os, sys
from mathutils import Vector, Matrix

OUT = os.getcwd()
bpy.ops.wm.read_factory_settings(use_empty=True)
scn = bpy.context.scene
col = scn.collection

def mat(name, c, metal, rough, sheen=0.0):
    m = bpy.data.materials.new(name)
    try: m.use_nodes = True
    except Exception: pass
    b = m.node_tree.nodes.get("Principled BSDF")
    b.inputs["Base Color"].default_value = (*c, 1)
    b.inputs["Metallic"].default_value = metal
    b.inputs["Roughness"].default_value = rough
    if sheen:
        try:
            b.inputs["Sheen Weight"].default_value = sheen
            b.inputs["Sheen Roughness"].default_value = 0.4
            b.inputs["Sheen Tint"].default_value = (1.0, 0.2, 0.2, 1)
        except Exception as e: print(e)
    return m

OAK = mat("DarkOak", (0.055, 0.028, 0.014), 0.0, 0.45)
GOLD = mat("Gold", (1.0, 0.72, 0.30), 1.0, 0.28)
VEL = mat("RedVelvet", (0.32, 0.008, 0.015), 0.0, 0.85, sheen=0.5)

def finish(name, me, m, angle=30, smooth=True):
    o = bpy.data.objects.new(name, me)
    col.objects.link(o)
    me.materials.clear(); me.materials.append(m)
    if smooth:
        for p in me.polygons: p.use_smooth = True
        if angle is not None:
            me.set_sharp_from_angle(angle=math.radians(angle))
    return o

def from_bm(name, bm, m, angle=30, smooth=True):
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-6)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new(name); bm.to_mesh(me); bm.free()
    return finish(name, me, m, angle, smooth)

def box(name, x0, x1, y0, y1, z0, z1, m, bev=0.003):
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1)
    bmesh.ops.scale(bm, vec=(x1-x0, y1-y0, z1-z0), verts=bm.verts)
    bmesh.ops.translate(bm, vec=((x0+x1)/2, (y0+y1)/2, (z0+z1)/2), verts=bm.verts)
    if bev > 0:
        bmesh.ops.bevel(bm, geom=list(bm.edges), offset=bev, segments=1, affect='EDGES', profile=0.5)
    return from_bm(name, bm, m, 30)

def sphere(name, c, r, m, sz=1.0, u=12, v=8):
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=u, v_segments=v, radius=r)
    bmesh.ops.scale(bm, vec=(1, 1, sz), verts=bm.verts)
    bmesh.ops.translate(bm, vec=c, verts=bm.verts)
    return from_bm(name, bm, m, None)

def pyramid(name, cx, cy, z0, z1, half, m):
    bm = bmesh.new()
    b = [bm.verts.new((cx+sx*half, cy+sy*half, z0)) for sx, sy in ((-1,-1),(1,-1),(1,1),(-1,1))]
    t = bm.verts.new((cx, cy, z1))
    bm.faces.new(list(reversed(b)))
    for i in range(4): bm.faces.new((b[i], b[(i+1)%4], t))
    return from_bm(name, bm, m, 30)

def lathe(name, prof, m, segs=24, mtx=None, angle=50):
    bm = bmesh.new(); rings = []
    for r, z in prof:
        rings.append([bm.verts.new((r*math.cos(2*math.pi*i/segs), r*math.sin(2*math.pi*i/segs), z)) for i in range(segs)])
    for a, b in zip(rings, rings[1:]):
        for i in range(segs):
            j = (i+1) % segs
            bm.faces.new((a[i], a[j], b[j], b[i]))
    bm.faces.new(list(reversed(rings[0]))); bm.faces.new(rings[-1])
    if mtx is not None: bmesh.ops.transform(bm, matrix=mtx, verts=bm.verts)
    return from_bm(name, bm, m, angle)

def prof_obj(name, loops, m, depth, x=0.0, y=0.0, rz=0.0, angle=35):
    cu = bpy.data.curves.new(name, 'CURVE')
    cu.dimensions = '2D'; cu.fill_mode = 'BOTH'; cu.extrude = depth/2
    for lp in loops:
        sp = cu.splines.new('POLY'); sp.points.add(len(lp)-1)
        for p, (px, pz) in zip(sp.points, lp): p.co = (px, pz, 0, 1)
        sp.use_cyclic_u = True
    o = bpy.data.objects.new(name+"_c", cu); col.objects.link(o)
    o.rotation_euler = (math.pi/2, 0, rz); o.location = (x, y, 0)
    bpy.context.view_layer.update()
    dg = bpy.context.evaluated_depsgraph_get()
    me = bpy.data.meshes.new_from_object(o.evaluated_get(dg))
    me.transform(o.matrix_world)
    bpy.data.objects.remove(o); bpy.data.curves.remove(cu)
    bm = bmesh.new(); bm.from_mesh(me); bpy.data.meshes.remove(me)
    return from_bm(name, bm, m, angle)

def arch(cx, w, R, zs, zb, n=20):
    pts = [(cx-w, zb), (cx+w, zb)]
    c = cx + w - R
    at = math.acos((cx - c) / R)
    for i in range(n+1):
        a = at*i/n; pts.append((c + R*math.cos(a), zs + R*math.sin(a)))
    c2 = cx - w + R
    for i in range(1, n+1):
        a = (math.pi - at) + at*i/n; pts.append((c2 + R*math.cos(a), zs + R*math.sin(a)))
    return pts

def circle(cx, cz, r, n=28):
    return [(cx + r*math.cos(2*math.pi*i/n), cz + r*math.sin(2*math.pi*i/n)) for i in range(n)]

def cushion(name, x0, x1, y0, y1, z0, z1, axis, puff, m, bev=0.025):
    bpy.ops.mesh.primitive_cube_add(size=1)
    o = bpy.context.active_object; o.name = name
    o.scale = (x1-x0, y1-y0, z1-z0); o.location = ((x0+x1)/2, (y0+y1)/2, (z0+z1)/2)
    bpy.ops.object.transform_apply(location=True, scale=True, rotation=True)
    bv = o.modifiers.new("b", 'BEVEL'); bv.width = bev; bv.segments = 3
    ss = o.modifiers.new("s", 'SUBSURF'); ss.levels = 2; ss.render_levels = 2
    dg = bpy.context.evaluated_depsgraph_get()
    me = bpy.data.meshes.new_from_object(o.evaluated_get(dg))
    bpy.data.objects.remove(o)
    c = Vector(((x0+x1)/2, (y0+y1)/2, (z0+z1)/2))
    hs = Vector(((x1-x0)/2, (y1-y0)/2, (z1-z0)/2))
    ax, sgn = axis
    for v in me.vertices:
        d = v.co - c
        f = 1.0
        for k in range(3):
            if k != ax: f *= max(0.0, 1 - (d[k]/hs[k])**2)
        if d[ax]*sgn > 0:
            v.co[ax] += sgn*puff*f*(abs(d[ax])/hs[ax])
    return finish(name, me, m, None)

# ---------------- dimensions ----------------
PX = 0.39          # post / leg centre x
FY, BY = -0.30, 0.30
# plinth
box("Plinth", -0.45, 0.45, -0.42, 0.40, 0.0, 0.075, OAK, 0.006)
box("PlinthBandGold", -0.453, 0.453, -0.423, 0.403, 0.055, 0.068, GOLD, 0.002)
box("PlinthTop", -0.43, 0.43, -0.40, 0.38, 0.075, 0.09, OAK, 0.004)

for s in (-1, 1):
    x = s*PX
    # front legs
    box(f"FootF{s}", x-0.05, x+0.05, FY-0.05, FY+0.05, 0.09, 0.12, OAK, 0.006)
    box(f"LegF{s}", x-0.04, x+0.04, FY-0.04, FY+0.04, 0.12, 0.50, OAK, 0.006)
    box(f"LegBandGold{s}", x-0.043, x+0.043, FY-0.043, FY+0.043, 0.125, 0.14, GOLD, 0.002)
    # back posts
    box(f"FootB{s}", x-0.055, x+0.055, BY-0.055, BY+0.055, 0.09, 0.12, OAK, 0.006)
    box(f"PostB{s}", x-0.045, x+0.045, BY-0.045, BY+0.045, 0.12, 1.66, OAK, 0.006)
    box(f"PostBandGold{s}", x-0.048, x+0.048, BY-0.048, BY+0.048, 0.125, 0.14, GOLD, 0.002)
    box(f"PostCapGold{s}", x-0.055, x+0.055, BY-0.055, BY+0.055, 1.645, 1.675, GOLD, 0.004)
    # pinnacle tabernacle
    box(f"Tabernacle{s}", x-0.0425, x+0.0425, BY-0.0425, BY+0.0425, 1.675, 1.78, OAK, 0.004)
    for k, (dx, dy, rz) in enumerate(((0, -1, 0), (0, 1, 0), (-1, 0, math.pi/2), (1, 0, math.pi/2))):
        ring = [arch(0, 0.026, 0.036, 1.715, 1.69), arch(0, 0.017, 0.027, 1.715, 1.699)]
        prof_obj(f"TabArchGold{s}_{k}", ring, GOLD, 0.008, x + dx*0.0425, BY + dy*0.0425, rz)
    box(f"CorniceGold{s}", x-0.05, x+0.05, BY-0.05, BY+0.05, 1.78, 1.795, GOLD, 0.003)
    pyramid(f"Spire{s}", x, BY, 1.795, 1.965, 0.04, OAK)
    for t in (0.2, 0.45, 0.7):
        h = 0.04*(1-t); z = 1.795 + 0.17*t
        for sx, sy in ((-1,-1),(1,-1),(1,1),(-1,1)):
            sphere(f"Crocket{s}", (x+sx*(h+0.006), BY+sy*(h+0.006), z), 0.009, GOLD, 1.3, 8, 6)
    sphere(f"FinialGold{s}", (x, BY, 1.972), 0.014, GOLD)
    pyramid(f"FinialTip{s}", x, BY, 1.982, 2.0, 0.006, GOLD)
    # stretchers
    box(f"StretchSide{s}", x-0.02, x+0.02, FY, BY, 0.15, 0.19, OAK, 0.004)
    # armrest
    box(f"Armrest{s}", x-0.035, x+0.035, -0.36, BY-0.04, 0.76, 0.80, OAK, 0.008)
    box(f"ArmTrimGold{s}", x-0.038, x+0.038, -0.36, BY-0.04, 0.755, 0.765, GOLD, 0.002)
    rot = Matrix.Translation((x, -0.365, 0.775)) @ Matrix.Rotation(math.pi/2, 4, 'Y')
    lathe(f"ArmScroll{s}", [(0.0, -0.045), (0.032, -0.045), (0.042, -0.035), (0.045, -0.02),
                             (0.045, 0.02), (0.042, 0.035), (0.032, 0.045), (0.0, 0.045)], OAK, 28, rot)
    lathe(f"ArmRosetteGold{s}", [(0.0, -0.05), (0.022, -0.05), (0.028, -0.046), (0.028, 0.046),
                                  (0.022, 0.05), (0.0, 0.05)], GOLD, 20, rot)
    for k in range(6):
        a = 2*math.pi*k/6
        sphere(f"RosettePetal{s}", (x + s*0.05, -0.365 + 0.026*math.cos(a), 0.775 + 0.026*math.sin(a)), 0.008, GOLD, 1.0, 8, 6)
    # turned supports
    prof = [(0.036,0.0),(0.036,0.025),(0.026,0.025),(0.03,0.035),(0.02,0.045),(0.018,0.06),(0.03,0.09),
            (0.034,0.105),(0.03,0.12),(0.018,0.15),(0.015,0.163),(0.022,0.168),(0.022,0.182),(0.015,0.187),
            (0.018,0.195),(0.034,0.195),(0.034,0.215)]
    z0 = 0.545
    lathe(f"TurnedSupport{s}", [(r, z0+z) for r, z in prof], OAK, 24, Matrix.Translation((x, FY, 0)))
    lathe(f"SupportRingGold{s}", [(0.0, z0+0.165), (0.025, z0+0.165), (0.025, z0+0.185), (0.0, z0+0.185)],
          GOLD, 24, Matrix.Translation((x, FY, 0)))
    for k, yy in enumerate((-0.15, 0.0, 0.15)):
        sp = [(r*0.5, z0+z) for r, z in prof]
        lathe(f"Spindle{s}_{k}", sp, OAK, 16, Matrix.Translation((x, yy, 0)))
    # side apron arcade
    for k, yy in enumerate((-0.15, 0.0, 0.15)):
        ring = [arch(0, 0.06, 0.07, 0.405, 0.40), arch(0, 0.048, 0.058, 0.405, 0.412)]
        prof_obj(f"SideArcadeGold{s}_{k}", ring, GOLD, 0.01, x + s*0.0, yy, math.pi/2 if s > 0 else -math.pi/2)

# fix side arcade to sit on outer face of apron (move along x)
for o in list(bpy.data.objects):
    if o.name.startswith("SideArcadeGold"):
        sgn = 1 if "Gold1_" in o.name else -1
        for v in o.data.vertices: v.co.x += sgn*0.004

box("StretchFront", -PX, PX, FY-0.02, FY+0.02, 0.15, 0.19, OAK, 0.004)
box("StretchBack", -PX, PX, BY-0.02, BY+0.02, 0.15, 0.19, OAK, 0.004)

# seat
box("Apron", -PX, PX, FY-0.035, BY, 0.39, 0.50, OAK, 0.004)
box("ApronBandGold", -PX+0.04, PX-0.04, FY-0.039, BY-0.05, 0.392, 0.402, GOLD, 0.002)
for k, cx in enumerate((-0.24, -0.08, 0.08, 0.24)):
    ring = [arch(cx, 0.07, 0.08, 0.41, 0.405), arch(cx, 0.058, 0.068, 0.41, 0.417)]
    prof_obj(f"FrontArcadeGold{k}", ring, GOLD, 0.01, 0, FY-0.037)
box("SeatBoard", -0.425, 0.425, -0.35, BY, 0.50, 0.545, OAK, 0.006)
box("SeatBandGold", -0.429, 0.429, -0.354, BY-0.05, 0.512, 0.528, GOLD, 0.002)
cushion("SeatCushion", -0.355, 0.355, -0.34, 0.22, 0.545, 0.615, (2, 1), 0.025, VEL, 0.03)

# back
box("BackBoard", -0.36, 0.36, 0.27, 0.33, 0.545, 1.31, OAK, 0.004)
cushion("BackCushion", -0.30, 0.30, 0.205, 0.27, 0.60, 1.26, (1, -1), 0.03, VEL, 0.025)
for i in (-1, 1):
    for zz in (0.75, 0.93, 1.11):
        sphere("ButtonGold", (i*0.13, 0.205-0.026, zz), 0.012, GOLD, 1.0, 10, 6)
        pass
for zz in (0.84, 1.02):
    sphere("ButtonGold", (0.0, 0.205-0.03, zz), 0.012, GOLD, 1.0, 10, 6)

# arch frame
W, R, ZS = 0.35, 0.50, 1.38
prof_obj("ArchFrame", [arch(0, W, R, ZS, 1.28, 32), arch(0, 0.30, 0.45, ZS, 1.33, 32)], OAK, 0.06, 0, 0.30)
prof_obj("ArchInlayGold", [arch(0, 0.312, 0.462, ZS, 1.318, 32), arch(0, 0.30, 0.45, ZS, 1.33, 32)], GOLD, 0.07, 0, 0.30)
prof_obj("ArchEdgeGold", [arch(0, W+0.008, R+0.008, ZS, 1.29, 32), arch(0, W-0.004, R-0.004, ZS, 1.295, 32)], GOLD, 0.045, 0, 0.30)
# tracery
TD = 0.035
prof_obj("Mullion", [[(-0.015, 1.32), (0.015, 1.32), (0.015, 1.61), (-0.015, 1.61)]], OAK, TD, 0, 0.30)
for k, cx in enumerate((-0.15, 0.15)):
    prof_obj(f"Lancet{k}", [arch(cx, 0.15, 0.22, 1.42, 1.32), arch(cx, 0.128, 0.198, 1.42, 1.345)], OAK, TD, 0, 0.30)
    for j in range(3):
        a = math.pi/2 + 2*math.pi*j/3
        px, pz = cx + 0.045*math.cos(a), 1.53 + 0.045*math.sin(a)
        prof_obj(f"Trefoil{k}_{j}", [circle(px, pz, 0.042, 24), circle(px, pz, 0.03, 24)], OAK, TD*0.8, 0, 0.30)
    # cusped sub-arches in lancet foot
    for j, sx in enumerate((-1, 1)):
        ccx = cx + sx*0.064
        prof_obj(f"SubArch{k}_{j}", [arch(ccx, 0.064, 0.09, 1.40, 1.33), arch(ccx, 0.05, 0.076, 1.40, 1.34)], OAK, TD*0.8, 0, 0.30)
prof_obj("Oculus", [circle(0, 1.69, 0.105, 40), circle(0, 1.69, 0.085, 40)], OAK, TD, 0, 0.30)
for j in range(4):
    a = math.pi/4 + j*math.pi/2
    px, pz = 0.04*math.cos(a), 1.69 + 0.04*math.sin(a)
    prof_obj(f"QuatrefoilGold{j}", [circle(px, pz, 0.044, 28), circle(px, pz, 0.033, 28)], GOLD, TD*0.9, 0, 0.30)
# arch crockets and apex finial
c = W - R; at = math.acos(-c / R)
for sgn in (-1, 1):
    for t in (0.18, 0.36, 0.54, 0.72, 0.88):
        a = at*t
        px, pz = c + (R+0.01)*math.cos(a), ZS + (R+0.01)*math.sin(a)
        sphere("ArchCrocketGold", (sgn*px, 0.30, pz), 0.014, GOLD, 1.0, 10, 6)
apex = ZS + math.sqrt(R*R - c*c)
pyramid("ApexSpireGold", 0, 0.30, apex-0.02, apex+0.09, 0.022, GOLD)
sphere("ApexBallGold", (0, 0.30, apex+0.005), 0.024, GOLD, 1.0, 14, 8)
sphere("ApexTopGold", (0, 0.30, apex+0.095), 0.012, GOLD)
# side spandrel pieces (blind trefoil between arch and posts)
for sgn in (-1, 1):
    pass  # prof_obj(f"SpandrelRing{sgn}", [circle(sgn*0.345, 1.62, 0.035, 24), circle(sgn*0.345, 1.62, 0.022, 24)], GOLD, 0.03, 0, 0.30)

# ---------------- centre, count, export ----------------
meshes = [o for o in scn.objects if o.type == 'MESH']
mn = Vector((1e9,)*3); mx = Vector((-1e9,)*3)
for o in meshes:
    for v in o.data.vertices:
        w = o.matrix_world @ v.co
        mn = Vector(map(min, mn, w)); mx = Vector(map(max, mx, w))
off = Vector((-(mn.x+mx.x)/2, -(mn.y+mx.y)/2, -mn.z))
for o in meshes:
    o.data.transform(Matrix.Translation(off))
tris = 0
for o in meshes:
    o.data.calc_loop_triangles(); tris += len(o.data.loop_triangles)
print("BBOX", mn+off, mx+off, "TRIS", tris, "OBJS", len(meshes))

bpy.ops.object.select_all(action='DESELECT')
bpy.ops.export_scene.gltf(filepath=os.path.join(OUT, "model.glb"), export_format='GLB')

# ---------------- renders ----------------
if "--render" in sys.argv:
    try: scn.render.engine = 'BLENDER_EEVEE'
    except Exception: scn.render.engine = 'BLENDER_EEVEE_NEXT'
    scn.render.resolution_x = 700; scn.render.resolution_y = 900
    w = bpy.data.worlds.new("W"); scn.world = w
    try: w.use_nodes = True
    except Exception: pass
    w.node_tree.nodes["Background"].inputs[0].default_value = (0.35, 0.37, 0.4, 1)
    w.node_tree.nodes["Background"].inputs[1].default_value = 0.3
    def light(name, typ, loc, energy, size=2):
        ld = bpy.data.lights.new(name, typ); ld.energy = energy
        if typ == 'AREA': ld.size = size
        o = bpy.data.objects.new(name, ld); col.objects.link(o); o.location = loc
        d = Vector((0, 0, 1.0)) - Vector(loc)
        o.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
    light("Key", 'AREA', (-2.5, -3, 3), 350, 3)
    light("Fill", 'AREA', (3, -2, 1.5), 100, 3)
    light("Rim", 'AREA', (1, 3, 3), 250, 2)
    bpy.ops.mesh.primitive_plane_add(size=10)
    fl = bpy.context.active_object; fl.data.materials.append(mat("Floor", (0.5, 0.5, 0.5), 0, 0.8))
    cd = bpy.data.cameras.new("C"); cam = bpy.data.objects.new("C", cd); col.objects.link(cam)
    scn.camera = cam
    views = {"front34": ((-2.2, -3.6, 1.6), (0, 0, 1.0), 40),
             "side": ((3.8, -0.6, 1.2), (0, 0, 1.0), 40),
             "back": ((1.8, 3.4, 1.8), (0, 0, 1.0), 40),
             "detail": ((-0.6, -1.3, 1.75), (0, 0.25, 1.55), 50)}
    for n, (loc, tgt, lens) in views.items():
        cam.location = loc; cd.lens = lens
        cam.rotation_euler = (Vector(tgt) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
        scn.render.filepath = os.path.join(OUT, f"view_{n}.png")
        bpy.ops.render.render(write_still=True)
