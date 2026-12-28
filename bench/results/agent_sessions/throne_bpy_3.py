import bpy, bmesh, math, sys
from mathutils import Vector

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
col = scene.collection

def mat(name, color, metal, rough, sheen=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*color, 1)
    b.inputs["Metallic"].default_value = metal
    b.inputs["Roughness"].default_value = rough
    if sheen:
        b.inputs["Sheen Weight"].default_value = sheen
        b.inputs["Sheen Tint"].default_value = (1.0, 0.25, 0.25, 1)
    m.diffuse_color = (*color, 1)
    return m

OAK = mat("DarkOak", (0.040, 0.018, 0.008), 0.0, 0.5)
GOLD = mat("Gold", (1.0, 0.62, 0.20), 1.0, 0.3)
VELVET = mat("RedVelvet", (0.22, 0.004, 0.01), 0.0, 0.9, sheen=0.25)

def obj_from_bm(name, bm, material, smooth=False, sharp_angle=None):
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-6)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    if smooth:
        me.shade_smooth()
        if sharp_angle:
            me.set_sharp_from_angle(angle=math.radians(sharp_angle))
    else:
        me.shade_flat()
    me.materials.append(material)
    o = bpy.data.objects.new(name, me)
    col.objects.link(o)
    return o

def box(name, x0, x1, y0, y1, z0, z1, material, bevel=0.0, seg=1, smooth=False):
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.0)
    for v in bm.verts:
        v.co.x = x0 if v.co.x < 0 else x1
        v.co.y = y0 if v.co.y < 0 else y1
        v.co.z = z0 if v.co.z < 0 else z1
    if bevel > 0:
        bmesh.ops.bevel(bm, geom=list(bm.edges) + list(bm.verts), offset=bevel,
                        segments=seg, profile=0.5, affect='EDGES')
    return obj_from_bm(name, bm, material, smooth=smooth, sharp_angle=50 if smooth else None)

def ring_xz(name, outer, inner, y0, y1, material, smooth=False):
    """Closed solid between two closed XZ outlines (same count), extruded along Y."""
    bm = bmesh.new()
    n = len(outer)
    of = [bm.verts.new((x, y0, z)) for x, z in outer]
    ob = [bm.verts.new((x, y1, z)) for x, z in outer]
    inf = [bm.verts.new((x, y0, z)) for x, z in inner]
    inb = [bm.verts.new((x, y1, z)) for x, z in inner]
    for i in range(n):
        j = (i + 1) % n
        bm.faces.new((of[i], of[j], inf[j], inf[i]))
        bm.faces.new((ob[j], ob[i], inb[i], inb[j]))
        bm.faces.new((of[j], of[i], ob[i], ob[j]))
        bm.faces.new((inf[i], inf[j], inb[j], inb[i]))
    return obj_from_bm(name, bm, material, smooth=smooth, sharp_angle=40 if smooth else None)

def prism_xz(name, outline, y0, y1, material):
    bm = bmesh.new()
    f = [bm.verts.new((x, y0, z)) for x, z in outline]
    b = [bm.verts.new((x, y1, z)) for x, z in outline]
    n = len(outline)
    bm.faces.new(f)
    bm.faces.new(list(reversed(b)))
    for i in range(n):
        j = (i + 1) % n
        bm.faces.new((f[j], f[i], b[i], b[j]))
    return obj_from_bm(name, bm, material)

def circle(cx, cz, r, n=32):
    return [(cx + r * math.cos(2 * math.pi * i / n), cz + r * math.sin(2 * math.pi * i / n)) for i in range(n)]

def arch(hw, r, zs, zb, n=14, cx=0.0):
    """Pointed arch outline with vertical sides from zb to zs."""
    c = -hw + r                     # centre x of left arc (on the right side)
    a = math.acos(-c / r)           # apex angle
    pts = [(cx - hw, zb)]
    for i in range(n + 1):
        t = math.pi + (a - math.pi) * i / n
        pts.append((cx + c + r * math.cos(t), zs + r * math.sin(t)))
    for i in range(1, n + 1):
        t = (math.pi - a) - (math.pi - a) * i / n
        pts.append((cx - c + r * math.cos(t), zs + r * math.sin(t)))
    pts.append((cx + hw, zb))
    return pts

def arch_apex(hw, r, zs):
    c = -hw + r
    return zs + math.sqrt(r * r - c * c)

def lathe(name, prof, cx, cy, z0, material, n=24, axis='Z'):
    bm = bmesh.new()
    rings = []
    for r, z in prof:
        ring = []
        for i in range(n):
            a = 2 * math.pi * i / n
            ring.append(bm.verts.new((r * math.cos(a), r * math.sin(a), z)))
        rings.append(ring)
    for k in range(len(rings) - 1):
        for i in range(n):
            j = (i + 1) % n
            bm.faces.new((rings[k][i], rings[k][j], rings[k + 1][j], rings[k + 1][i]))
    bm.faces.new(list(reversed(rings[0])))
    bm.faces.new(rings[-1])
    if axis == 'Y':
        bmesh.ops.rotate(bm, verts=bm.verts, cent=(0, 0, 0),
                         matrix=__import__('mathutils').Matrix.Rotation(math.radians(-90), 3, 'X'))
    bmesh.ops.translate(bm, verts=bm.verts, vec=(cx, cy, z0))
    return obj_from_bm(name, bm, material, smooth=True, sharp_angle=50)

def sphere(name, x, y, z, r, material, seg=16, rings=8):
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=seg, v_segments=rings, radius=r)
    bmesh.ops.translate(bm, verts=bm.verts, vec=(x, y, z))
    return obj_from_bm(name, bm, material, smooth=True)

def pyramid(name, x, y, z0, z1, half, material):
    bm = bmesh.new()
    b = [bm.verts.new((x + sx * half, y + sy * half, z0)) for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
    t = bm.verts.new((x, y, z1))
    bm.faces.new(list(reversed(b)))
    for i in range(4):
        bm.faces.new((b[i], b[(i + 1) % 4], t))
    return obj_from_bm(name, bm, material)

# ---------------------------------------------------------------- dimensions
LX = 0.39          # leg centre x
FY = -0.28         # front leg centre y
BY = 0.25          # back post centre y
LW = 0.045         # half leg width
SEAT0, SEAT1 = 0.45, 0.53

# plinth (two tiers + gold band)
box("Plinth_Base", -0.45, 0.45, -0.39, 0.34, 0.0, 0.05, OAK, bevel=0.006)
box("Plinth_Gold", -0.44, 0.44, -0.38, 0.33, 0.05, 0.062, GOLD, bevel=0.003)
box("Plinth_Top", -0.43, 0.43, -0.37, 0.32, 0.062, 0.09, OAK, bevel=0.005)

# legs (front) and back posts
for s in (-1, 1):
    box("Leg_Front", s * LX - LW, s * LX + LW, FY - LW, FY + LW, 0.09, SEAT0, OAK, bevel=0.006)
    box("Back_Post", s * LX - LW, s * LX + LW, BY - LW, BY + LW, 0.09, 1.62, OAK, bevel=0.006)
    # carved foot blocks with gold band
    for y in (FY, BY):
        box("Foot", s * LX - 0.055, s * LX + 0.055, y - 0.055, y + 0.055, 0.09, 0.15, OAK, bevel=0.008)
        box("Foot_Gold", s * LX - 0.05, s * LX + 0.05, y - 0.05, y + 0.05, 0.15, 0.16, GOLD, bevel=0.002)
    # side stretcher
    box("Stretcher", s * LX - 0.025, s * LX + 0.025, FY, BY, 0.20, 0.25, OAK, bevel=0.004)
    # pinnacle
    box("Pinnacle_Cap", s * LX - 0.058, s * LX + 0.058, BY - 0.058, BY + 0.058, 1.62, 1.645, GOLD, bevel=0.003)
    box("Pinnacle_Base", s * LX - 0.05, s * LX + 0.05, BY - 0.05, BY + 0.05, 1.645, 1.70, OAK, bevel=0.004)
    box("Pinnacle_Band", s * LX - 0.054, s * LX + 0.054, BY - 0.054, BY + 0.054, 1.70, 1.712, GOLD, bevel=0.002)
    pyramid("Pinnacle_Spire", s * LX, BY, 1.712, 1.955, 0.047, OAK)
    # crockets on spire edges
    for k, z in enumerate((1.76, 1.82, 1.88)):
        h = 0.047 * (1.955 - z) / (1.955 - 1.712)
        for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
            sphere("Crocket", s * LX + sx * h, BY + sy * h, z, 0.011, GOLD, seg=8, rings=5)
    lathe("Pinnacle_Finial", [(0.004, 0.0), (0.012, 0.004), (0.02, 0.016), (0.022, 0.026), (0.016, 0.036),
                              (0.006, 0.042), (0.0035, 0.046)], s * LX, BY, 1.95, GOLD, n=16)

# front stretcher between front legs
box("Stretcher_Front", -LX, LX, FY - 0.02, FY + 0.02, 0.20, 0.25, OAK, bevel=0.004)
box("Stretcher_Back", -LX, LX, BY - 0.02, BY + 0.02, 0.20, 0.25, OAK, bevel=0.004)

# seat frame
box("Seat_Frame", -0.435, 0.435, -0.33, BY + LW, SEAT0, SEAT1, OAK, bevel=0.007)
box("Seat_Gold_Front", -0.40, 0.40, -0.336, -0.329, 0.462, 0.474, GOLD)
box("Seat_Gold_Front2", -0.40, 0.40, -0.336, -0.329, 0.506, 0.518, GOLD)
for x in (-0.25, 0.0, 0.25):
    ring_xz("Apron_Roundel", circle(x, 0.49, 0.03, 24), circle(x, 0.49, 0.021, 24), -0.338, -0.33, GOLD)
    for dx, dz in ((0.012, 0), (-0.012, 0), (0, 0.012), (0, -0.012)):
        ring_xz("Apron_Quatrefoil", circle(x + dx, 0.49 + dz, 0.011, 16), circle(x + dx, 0.49 + dz, 0.007, 16),
                -0.336, -0.331, GOLD)
for s in (-1, 1):
    box("Seat_Gold_Side", s * 0.435 - 0.0035, s * 0.435 + 0.0035, -0.30, 0.25, 0.484, 0.496, GOLD)

# seat cushion
box("Seat_Cushion", -0.335, 0.335, -0.325, 0.20, SEAT1 - 0.01, 0.62, VELVET, bevel=0.035, seg=4, smooth=True)
# piping
for y in (-0.325,):
    pass

# ---------------------------------------------------------------- back
HW, R, ZS, ZB, T = 0.35, 0.52, 1.38, SEAT1, 0.05
FY0, FY1 = 0.215, 0.285
outer = arch(HW, R, ZS, ZB, 16)
inner = arch(HW - T, R - T, ZS, ZB + 0.03, 16)
ring_xz("Back_Arch_Frame", outer, inner, FY0, FY1, OAK)
# gold bead on front of the frame
g_out = arch(HW - 0.008, R - 0.008, ZS, ZB + 0.008, 16)
g_in = arch(HW - 0.020, R - 0.020, ZS, ZB + 0.020, 16)
ring_xz("Back_Arch_Gold", g_out, g_in, FY0 - 0.006, FY0 + 0.001, GOLD)
g_out2 = arch(HW - T + 0.010, R - T + 0.010, ZS, ZB + 0.04, 16)
g_in2 = arch(HW - T + 0.002, R - T + 0.002, ZS, ZB + 0.032, 16)
ring_xz("Back_Arch_Gold_Inner", g_out2, g_in2, FY0 - 0.004, FY0 + 0.001, GOLD)

# solid back board behind cushion
box("Back_Board", -0.31, 0.31, 0.235, 0.265, ZB + 0.02, 1.37, OAK)
# transom rail
box("Back_Transom", -0.31, 0.31, 0.225, 0.275, 1.34, 1.385, OAK, bevel=0.004)
box("Back_Transom_Gold", -0.30, 0.30, 0.219, 0.226, 1.355, 1.37, GOLD)

# tracery: two lancets, roundel with quatrefoil
TY0, TY1 = 0.228, 0.272
for s in (-1, 1):
    lo = arch(0.15, 0.215, 1.40, 1.375, 12, cx=s * 0.15)
    li = arch(0.15 - 0.022, 0.215 - 0.022, 1.40, 1.375 + 0.02, 12, cx=s * 0.15)
    ring_xz("Tracery_Lancet", lo, li, TY0, TY1, OAK)
    # trefoil in lancet head
    c = (s * 0.15, 1.53)
    ring_xz("Tracery_Lancet_Ring", circle(c[0], c[1], 0.045, 24), circle(c[0], c[1], 0.033, 24), TY0 + 0.004, TY1 - 0.004, OAK)
    for a in (90, 210, 330):
        px = c[0] + 0.017 * math.cos(math.radians(a))
        pz = c[1] + 0.017 * math.sin(math.radians(a))
        ring_xz("Tracery_Trefoil", circle(px, pz, 0.018, 16), circle(px, pz, 0.011, 16), TY0 + 0.008, TY1 - 0.008, GOLD)
    # cusped lancet: stem below ring
    box("Tracery_Lancet_Mullion", c[0] - 0.008, c[0] + 0.008, TY0 + 0.004, TY1 - 0.004, 1.39, 1.487, OAK)

RC = (0.0, 1.648)
ring_xz("Tracery_Roundel", circle(*RC, 0.112, 40), circle(*RC, 0.088, 40), TY0, TY1, OAK)
ring_xz("Tracery_Roundel_Gold", circle(*RC, 0.106, 40), circle(*RC, 0.094, 40), TY0 - 0.005, TY0 + 0.001, GOLD)
for a in (0, 90, 180, 270):
    px = RC[0] + 0.042 * math.cos(math.radians(a + 45))
    pz = RC[1] + 0.042 * math.sin(math.radians(a + 45))
    ring_xz("Tracery_Quatrefoil", circle(px, pz, 0.042, 24), circle(px, pz, 0.031, 24), TY0 + 0.006, TY1 - 0.006, OAK)
sphere("Tracery_Boss", RC[0], TY0 + 0.002, RC[1], 0.016, GOLD, seg=12, rings=6)
# struts linking roundel to the arch frame
for s in (-1, 1):
    ang = math.radians(90 + s * 50)
    x0 = RC[0] + 0.105 * math.cos(ang)
    z0 = RC[1] + 0.105 * math.sin(ang)
    x1 = RC[0] + 0.205 * math.cos(ang)
    z1 = RC[1] + 0.205 * math.sin(ang)
    nx, nz = -math.sin(ang) * 0.009, math.cos(ang) * 0.009
    prism_xz("Tracery_Strut", [(x0 - nx, z0 - nz), (x1 - nx, z1 - nz), (x1 + nx, z1 + nz), (x0 + nx, z0 + nz)],
             TY0 + 0.004, TY1 - 0.004, OAK)

# apex finial and crockets along the arch
apex = arch_apex(HW, R, ZS)
lathe("Apex_Finial", [(0.004, -0.03), (0.03, -0.02), (0.032, -0.005), (0.016, 0.005), (0.026, 0.03), (0.03, 0.05),
                      (0.02, 0.07), (0.008, 0.085), (0.003, 0.092)], 0.0, 0.25, apex, GOLD, n=20)
c = -HW + R
a_ap = math.acos(-c / R)
for s in (-1, 1):
    for k in range(1, 6):
        t = math.pi + (a_ap - math.pi) * (k / 6.0)
        x = c + R * math.cos(t)
        z = ZS + R * math.sin(t)
        if z < 1.64:
            continue
        sphere("Arch_Crocket", s * x, 0.25, z + 0.008, 0.016, GOLD, seg=10, rings=6)

# back cushion with gold buttons
box("Back_Cushion", -0.275, 0.275, 0.17, 0.236, 0.64, 1.31, VELVET, bevel=0.03, seg=4, smooth=True)
for x in (-0.14, 0.0, 0.14):
    for z in (0.82, 1.12):
        sphere("Button", x, 0.168, z, 0.012, GOLD, seg=12, rings=6)
for x in (-0.07, 0.07):
    sphere("Button", x, 0.168, 0.97, 0.012, GOLD, seg=12, rings=6)

# ---------------------------------------------------------------- arms
for s in (-1, 1):
    x = s * LX
    # turned support
    lathe("Arm_Support", [(0.034, 0.0), (0.034, 0.02), (0.022, 0.03), (0.031, 0.055), (0.031, 0.065), (0.017, 0.09),
                          (0.015, 0.12), (0.027, 0.145), (0.027, 0.152), (0.015, 0.175), (0.02, 0.2), (0.032, 0.215),
                          (0.032, 0.232)], x, FY, SEAT1, OAK, n=20)
    lathe("Arm_Support_Ring", [(0.033, 0.0), (0.033, 0.006)], x, FY, SEAT1 + 0.145, GOLD, n=20)
    # armrest
    box("Armrest", x - 0.042, x + 0.042, -0.33, BY - LW + 0.005, 0.762, 0.80, OAK, bevel=0.01, seg=2)
    box("Armrest_Gold", x - 0.044, x + 0.044, -0.32, BY - LW, 0.772, 0.779, GOLD)
    # carved scroll end
    lathe("Armrest_Scroll", [(0.003, 0.0), (0.03, 0.002), (0.036, 0.012), (0.036, 0.034), (0.03, 0.044), (0.003, 0.046)],
          x, -0.37, 0.781, OAK, n=20, axis='Y')
    # move scroll so it lies horizontally at front of armrest
    lathe("Armrest_Scroll_Boss", [(0.002, 0.0), (0.022, 0.001), (0.024, 0.006), (0.016, 0.012), (0.002, 0.014)],
          x, -0.378, 0.781, GOLD, n=16, axis='Y')
    # side arcade panel under the arm (gothic arch openings)
    for i, yc in enumerate((-0.15, 0.06)):
        ao = arch(0.085, 0.12, 0.68, 0.535, 10)
        ai = arch(0.065, 0.10, 0.68, 0.555, 10)
        o = ring_xz("Arm_Arcade", ao, ai, -0.012, 0.012, OAK)
        o.rotation_euler = (0, 0, math.radians(90))
        o.location = (x, yc, 0)
    box("Arm_Rail", x - 0.015, x + 0.015, FY + 0.03, BY - LW, 0.535, 0.555, OAK)

# armrest scroll objects: fix orientation (lathe axis Y points +Y from origin)
for o in col.objects:
    if o.name.startswith("Armrest_Scroll") and not o.name.startswith("Armrest_Scroll_Boss"):
        pass

# ---------------------------------------------------------------- finalize
bpy.context.view_layer.update()
for o in col.objects:
    if o.type == 'MESH' and (o.rotation_euler.z != 0):
        o.data.transform(o.matrix_basis)
        o.matrix_basis.identity()
bpy.context.view_layer.update()
mn = Vector((1e9, 1e9, 1e9)); mx = Vector((-1e9, -1e9, -1e9))
for o in col.objects:
    for v in o.data.vertices:
        w = v.co
        mn = Vector(map(min, mn, w)); mx = Vector(map(max, mx, w))
off = Vector((-(mn.x + mx.x) / 2, -(mn.y + mx.y) / 2, -mn.z))
tris = 0
for o in col.objects:
    o.data.transform(__import__('mathutils').Matrix.Translation(off))
    o.data.calc_loop_triangles()
    tris += len(o.data.loop_triangles)
print("BBOX", mx - mn, "TRIS", tris, "OBJS", len(col.objects))

bpy.ops.export_scene.gltf(filepath="model.glb", export_format='GLB', export_apply=True)

# ---------------------------------------------------------------- preview renders
if "--render" in sys.argv:
    scene.render.engine = 'BLENDER_EEVEE'
    scene.render.resolution_x = 900
    scene.render.resolution_y = 1100
    world = bpy.data.worlds.new("W"); scene.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs[0].default_value = (0.5, 0.52, 0.55, 1)
    world.node_tree.nodes["Background"].inputs[1].default_value = 0.6
    sun = bpy.data.objects.new("Sun", bpy.data.lights.new("Sun", 'SUN'))
    sun.data.energy = 3.5
    sun.rotation_euler = (math.radians(50), 0, math.radians(-35))
    col.objects.link(sun)
    fill = bpy.data.objects.new("Fill", bpy.data.lights.new("Fill", 'AREA'))
    fill.data.energy = 300; fill.data.size = 2
    fill.location = (2, -2, 1.5); fill.rotation_euler = (math.radians(60), 0, math.radians(45))
    col.objects.link(fill)
    bpy.ops.mesh.primitive_plane_add(size=8)
    cam = bpy.data.objects.new("Cam", bpy.data.cameras.new("Cam"))
    col.objects.link(cam); scene.camera = cam
    cam.data.lens = 50
    views = {"front": (0, -4.2, 1.0), "three": (2.6, -3.2, 1.4), "back": (-2.4, 3.4, 1.3), "close": (0.7, -1.4, 1.65)}
    for name, loc in views.items():
        cam.location = loc
        target = Vector((0, 0, 1.0 if name != "close" else 1.6))
        d = target - Vector(loc)
        cam.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
        scene.render.filepath = "//render_%s.png" % name
        scene.render.filepath = __import__('os').path.join(__import__('os').getcwd(), "render_%s.png" % name)
        bpy.ops.render.render(write_still=True)
