import bpy, bmesh, math, sys, os
from mathutils import Vector
D = os.path.dirname(os.path.abspath(__file__))
bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene

def mat(name, col, met, rough, emit=None):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*col, 1)
    b.inputs["Metallic"].default_value = met
    b.inputs["Roughness"].default_value = rough
    if emit:
        b.inputs["Emission Color"].default_value = (*emit, 1)
        b.inputs["Emission Strength"].default_value = 3.0
    return m

M = {
 'shell': mat('Shell_Paint', (0.70, 0.65, 0.55), 0.1, 0.6),
 'steel': mat('Dark_Steel', (0.18, 0.18, 0.19), 0.8, 0.5),
 'grey': mat('Grey_Metal', (0.32, 0.32, 0.33), 0.75, 0.45),
 'rust': mat('Rusty_Iron', (0.16, 0.13, 0.11), 0.6, 0.75),
 'copper': mat('Copper_Band', (0.75, 0.33, 0.10), 1.0, 0.35),
 'glow': mat('Fire_Glow', (1.0, 0.35, 0.05), 0.0, 0.5, emit=(1.0, 0.3, 0.03)),
 'yellow': mat('Hazard_Orange', (0.85, 0.45, 0.05), 0.1, 0.6),
 'black': mat('Hazard_Black', (0.03, 0.03, 0.03), 0.1, 0.7),
 'screen': mat('LED_Blue', (0.1, 0.6, 0.9), 0.0, 0.3, emit=(0.1, 0.7, 1.0)),
 'hole': mat('Soot_Black', (0.02, 0.02, 0.02), 0.0, 0.9),
 'rubber': mat('Hose_Rubber', (0.25, 0.25, 0.26), 0.5, 0.6),
 'glass': mat('Gauge_Face', (0.85, 0.85, 0.8), 0.0, 0.2),
}

objs = []
def fin(o, m, bevel=0.0, segs=2, smooth=False):
    o.data.materials.append(M[m])
    o.data.name = o.name
    if bevel > 0:
        md = o.modifiers.new('b', 'BEVEL'); md.width = bevel; md.segments = segs
        md.limit_method = 'ANGLE'
        bpy.context.view_layer.objects.active = o
        bpy.ops.object.modifier_apply(modifier='b')
    if smooth:
        bpy.ops.object.select_all(action='DESELECT'); o.select_set(True)
        bpy.context.view_layer.objects.active = o
        bpy.ops.object.shade_smooth_by_angle(angle=math.radians(35))
    objs.append(o)
    return o

def box(name, loc, size, m, bevel=0.0, segs=2, rot=(0, 0, 0)):
    bpy.ops.mesh.primitive_cube_add(location=loc, rotation=rot)
    o = bpy.context.object; o.name = name
    o.scale = (size[0]/2, size[1]/2, size[2]/2)
    bpy.ops.object.transform_apply(scale=True)
    return fin(o, m, bevel, segs, smooth=bevel > 0 and segs > 1)

def cyl(name, loc, r, depth, m, verts=24, rot=(0, 0, 0), bevel=0.0):
    bpy.ops.mesh.primitive_cylinder_add(vertices=verts, radius=r, depth=depth, location=loc, rotation=rot)
    o = bpy.context.object; o.name = name
    return fin(o, m, bevel, 1, smooth=True)

def tube(name, loc, r_out, r_in, depth, m, verts=24, rot=(0, 0, 0)):
    bm = bmesh.new()
    for z in (-depth/2, depth/2):
        pass
    outer_b = [bm.verts.new((r_out*math.cos(2*math.pi*i/verts), r_out*math.sin(2*math.pi*i/verts), -depth/2)) for i in range(verts)]
    outer_t = [bm.verts.new((v.co.x, v.co.y, depth/2)) for v in outer_b]
    inner_b = [bm.verts.new((r_in*math.cos(2*math.pi*i/verts), r_in*math.sin(2*math.pi*i/verts), -depth/2)) for i in range(verts)]
    inner_t = [bm.verts.new((v.co.x, v.co.y, depth/2)) for v in inner_b]
    for i in range(verts):
        j = (i+1) % verts
        bm.faces.new((outer_b[i], outer_b[j], outer_t[j], outer_t[i]))
        bm.faces.new((inner_b[j], inner_b[i], inner_t[i], inner_t[j]))
        bm.faces.new((outer_t[i], outer_t[j], inner_t[j], inner_t[i]))
        bm.faces.new((outer_b[j], outer_b[i], inner_b[i], inner_b[j]))
    me = bpy.data.meshes.new(name); bm.to_mesh(me); bm.free()
    o = bpy.data.objects.new(name, me); sc.collection.objects.link(o)
    o.location = loc; o.rotation_euler = rot
    bpy.context.view_layer.objects.active = o
    return fin(o, m, smooth=True)

def rivet(loc, axis, r=0.014):
    rot = {'x': (0, math.pi/2, 0), 'y': (math.pi/2, 0, 0), 'z': (0, 0, 0)}[axis]
    bpy.ops.mesh.primitive_uv_sphere_add(segments=8, ring_count=4, radius=r, location=loc, rotation=rot)
    o = bpy.context.object; o.name = 'Rivet'
    o.scale = (1, 1, 0.5); bpy.ops.object.transform_apply(scale=True, rotation=True)
    fin(o, 'grey', smooth=True)

def pipe(name, pts, r, m, segs=12):
    cu = bpy.data.curves.new(name, 'CURVE'); cu.dimensions = '3D'
    sp = cu.splines.new('POLY'); sp.points.add(len(pts)-1)
    for p, c in zip(sp.points, pts): p.co = (*c, 1)
    cu.bevel_depth = r; cu.bevel_resolution = 3; cu.use_fill_caps = True
    o = bpy.data.objects.new(name, cu); sc.collection.objects.link(o)
    bpy.ops.object.select_all(action='DESELECT'); o.select_set(True)
    bpy.context.view_layer.objects.active = o
    bpy.ops.object.convert(target='MESH')
    o = bpy.context.object
    return fin(o, m, smooth=True)

def rounded_path(pts, rad=0.07, n=4):
    # fillet corners of a polyline
    out = [pts[0]]
    for i in range(1, len(pts)-1):
        a, b, c = Vector(pts[i-1]), Vector(pts[i]), Vector(pts[i+1])
        d1 = (a-b).normalized(); d2 = (c-b).normalized()
        p1 = b + d1*rad; p2 = b + d2*rad
        for k in range(n+1):
            t = k/n
            q = (1-t)**2*p1 + 2*(1-t)*t*b + t*t*p2
            out.append(tuple(q))
    out.append(pts[-1])
    return out

# ---------------- dimensions ----------------
W, DP = 1.12, 1.30          # body width (x), depth (y)
Z0, Z1 = 0.20, 1.41         # body bottom/top
FY = -DP/2                  # front face y

# feet
for sx in (-1, 1):
    for sy in (-1, 1):
        box('Foot', (sx*0.47, sy*0.56, 0.035), (0.2, 0.2, 0.07), 'steel', 0.015, 2)
# base plate
box('Base_Plate', (0, 0, 0.135), (1.25, 1.44, 0.13), 'rust', 0.02, 2)
# hazard stripes on front of base
box('Hazard_Back', (0, -0.722, 0.135), (0.62, 0.01, 0.07), 'black')
for i in range(8):
    x = -0.27 + i*0.077
    box('Hazard_Stripe', (x, -0.726, 0.135), (0.03, 0.006, 0.075), 'yellow', rot=(0, math.radians(40), 0))
# clip stripes to plate via simple placement (thin) - ok visually

# main body
box('Body_Shell', (0, 0, (Z0+Z1)/2), (W, DP, Z1-Z0), 'shell', 0.03, 3)
# seam band on top (mid line)
box('Top_Seam', (0, 0.05, Z1+0.002), (W-0.04, 0.012, 0.006), 'grey')
# lower grey band
box('Lower_Band', (0, 0, 0.33), (W+0.03, DP+0.03, 0.24), 'grey', 0.02, 2)

# corner brackets (8)
for sx in (-1, 1):
    for sy in (-1, 1):
        for z, h in ((Z1-0.13, 0.28), (0.33, 0.26)):
            box('Corner_Bracket', (sx*(W/2-0.06), sy*(DP/2-0.06), z), (0.2, 0.2, h), 'steel', 0.045, 1)
# top corner caps (chamfered pyramids feel)
for sx in (-1, 1):
    for sy in (-1, 1):
        box('Corner_Cap', (sx*(W/2-0.06), sy*(DP/2-0.06), Z1+0.01), (0.16, 0.16, 0.04), 'grey', 0.03, 1)

# vertical side frame posts (front corners show grey frame)
for sx in (-1, 1):
    for sy in (-1, 1):
        box('Frame_Post', (sx*(W/2-0.005), sy*(DP/2-0.005), (Z0+Z1)/2), (0.05, 0.05, Z1-Z0-0.2), 'grey', 0.01, 1)

# ---------------- front ----------------
# door frame + door
box('Door_Frame', (-0.01, FY-0.012, 0.86), (0.74, 0.03, 0.66), 'steel', 0.05, 1)
box('Door', (-0.01, FY-0.035, 0.86), (0.64, 0.03, 0.56), 'grey', 0.035, 1)
box('Door_Window_Frame', (0.0, FY-0.055, 0.93), (0.28, 0.02, 0.16), 'steel', 0.015, 1)
box('Fire_Window', (0.0, FY-0.062, 0.93), (0.22, 0.01, 0.11), 'glow')
for i in range(5):
    box('Window_Bar', (-0.09+i*0.045, FY-0.07, 0.93), (0.012, 0.01, 0.11), 'steel')
# hinges (left)
for z in (0.97, 0.72):
    box('Hinge', (-0.37, FY-0.05, z), (0.09, 0.03, 0.08), 'steel', 0.01, 1)
    cyl('Hinge_Pin', (-0.37, FY-0.07, z), 0.018, 0.12, 'grey', 12)
# latch lever (right)
box('Latch_Plate', (0.3, FY-0.055, 0.86), (0.08, 0.03, 0.14), 'steel', 0.01, 1)
cyl('Latch_Pivot', (0.25, FY-0.07, 0.88), 0.03, 0.04, 'grey', 16, rot=(math.pi/2, 0, 0))
box('Latch_Lever', (0.2, FY-0.09, 0.81), (0.035, 0.025, 0.2), 'grey', 0.01, 2, rot=(0, math.radians(-40), 0))
# door rivets
for x in (-0.28, 0.26):
    for z in (0.62, 1.1):
        rivet((x, FY-0.052, z), 'y')

# ash drawer
box('Drawer_Frame', (0, FY-0.012, 0.335), (0.68, 0.03, 0.2), 'steel', 0.015, 1)
box('Drawer', (0, FY-0.03, 0.335), (0.62, 0.03, 0.15), 'grey', 0.012, 1)
pipe('Drawer_Handle', rounded_path([(-0.16, FY-0.045, 0.335), (-0.16, FY-0.09, 0.335), (0.16, FY-0.09, 0.335), (0.16, FY-0.045, 0.335)], 0.03), 0.014, 'grey')
for x in (-0.28, 0.28):
    rivet((x, FY-0.047, 0.335), 'y')

# front shell rivets
for x in (-0.48, 0.48):
    for z in (0.55, 0.85, 1.15):
        rivet((x, FY-0.004, z), 'y')
for x in (-0.3, 0.0, 0.3):
    rivet((x, FY-0.004, 1.3), 'y')

# ---------------- chimney ----------------
CY = 0.27
cyl('Chimney_Flange', (0, CY, Z1+0.025), 0.2, 0.05, 'steel', 8, bevel=0.01)
copper_ring = tube('Chimney_Collar', (0, CY, Z1+0.055), 0.2, 0.14, 0.012, 'copper', 8)
tube('Chimney_Lower', (0, CY, Z1+0.1), 0.145, 0.125, 0.2, 'steel', 32)
tube('Chimney_Sleeve', (0, CY, 1.73), 0.165, 0.13, 0.3, 'grey', 32)
tube('Chimney_Ring_Low', (0, CY, 1.585), 0.172, 0.14, 0.03, 'copper', 32)
tube('Chimney_Ring_High', (0, CY, 1.875), 0.172, 0.14, 0.03, 'copper', 32)
tube('Chimney_Top', (0, CY, 1.97), 0.145, 0.12, 0.17, 'steel', 32)
cyl('Chimney_Soot', (0, CY, 1.6), 0.126, 0.02, 'hole', 16)
# perforations
for row in range(5):
    z = 1.63 + row*0.05
    for k in range(16):
        a = 2*math.pi*(k + 0.5*(row % 2))/16
        bpy.ops.mesh.primitive_cylinder_add(vertices=6, radius=0.013, depth=0.01,
            location=(0.166*math.cos(a), CY+0.166*math.sin(a), z), rotation=(0, math.pi/2, a))
        o = bpy.context.object; o.name = 'Perforation'
        fin(o, 'hole')

# ---------------- hopper (front-top) ----------------
HX, HY = -0.05, -0.33
box('Hopper_Base', (HX, HY, Z1+0.02), (0.4, 0.46, 0.04), 'steel', 0.01, 1)
# open box walls
hw, hd, hh = 0.36, 0.4, 0.1
box('Hopper_Wall_F', (HX, HY-hd/2+0.015, Z1+0.04+hh/2), (hw, 0.03, hh), 'grey', 0.006, 1)
box('Hopper_Wall_B', (HX, HY+hd/2-0.015, Z1+0.04+hh/2), (hw, 0.03, hh), 'grey', 0.006, 1)
box('Hopper_Wall_L', (HX-hw/2+0.015, HY, Z1+0.04+hh/2), (0.03, hd, hh), 'grey', 0.006, 1)
box('Hopper_Wall_R', (HX+hw/2-0.015, HY, Z1+0.04+hh/2), (0.03, hd, hh), 'grey', 0.006, 1)
box('Hopper_Mouth', (HX, HY, Z1+0.05), (hw-0.06, hd-0.06, 0.02), 'hole')
# lid, hinged at back, propped open
la = math.radians(-58)
hy, hz = HY+hd/2+0.01, Z1+0.14
box('Hopper_Lid', (HX, hy+0.1*math.sin(-la), hz+0.1*math.cos(la)), (hw+0.02, 0.025, 0.2), 'grey', 0.01, 1, rot=(la, 0, 0))
box('Lid_Grip', (HX, hy+0.17*math.sin(-la)-0.015*math.cos(la), hz+0.17*math.cos(la)+0.015*math.sin(-la)), (0.14, 0.02, 0.025), 'steel', 0.006, 1, rot=(la, 0, 0))
for x in (HX-0.12, HX+0.12):
    cyl('Lid_Hinge', (x, HY+hd/2+0.02, Z1+0.14), 0.02, 0.07, 'steel', 12, rot=(0, math.pi/2, 0))

# top rivets
for x in (-0.42, 0.42):
    for y in (-0.3, 0.05, 0.4):
        rivet((x, y, Z1+0.002), 'z')

# ---------------- right side (+X): control box, vent unit, hoses ----------------
SX = W/2
box('Control_Box', (SX+0.04, -0.27, 0.78), (0.08, 0.36, 0.28), 'steel', 0.02, 2)
box('Control_Panel', (SX+0.082, -0.27, 0.78), (0.01, 0.31, 0.23), 'grey', 0.005, 1)
for i in range(3):
    box('LED', (SX+0.088, -0.36+i*0.035, 0.85), (0.006, 0.025, 0.02), 'screen')
cyl('Indicator', (SX+0.088, -0.15, 0.85), 0.015, 0.01, 'yellow', 12, rot=(0, math.pi/2, 0))
cyl('Switch_Base', (SX+0.092, -0.22, 0.72), 0.035, 0.02, 'steel', 16, rot=(0, math.pi/2, 0))
box('Switch_Toggle', (SX+0.12, -0.22, 0.735), (0.05, 0.015, 0.015), 'grey')
for i in range(3):
    box('Label_Line', (SX+0.088, -0.37, 0.77-i*0.025), (0.004, 0.08, 0.008), 'black')

box('Vent_Housing', (SX+0.05, 0.24, 0.74), (0.1, 0.46, 0.48), 'grey', 0.04, 3)
box('Vent_Face', (SX+0.1, 0.24, 0.74), (0.01, 0.38, 0.38), 'steel', 0.01, 1)
for i in range(8):
    box('Vent_Slat', (SX+0.11, 0.24, 0.62+i*0.034), (0.02, 0.32, 0.012), 'grey', rot=(0, 0, 0))
# hoses
pipe('Hose_Upper', rounded_path([(SX+0.04, -0.33, 0.92), (SX+0.04, -0.33, 1.18), (SX+0.04, 0.36, 1.18), (SX+0.0, 0.36, 1.18)], 0.08), 0.028, 'rubber')
cyl('Hose_Cap', (SX+0.02, 0.38, 1.18), 0.045, 0.05, 'grey', 16, rot=(0, math.pi/2, 0))
pipe('Hose_Lower', rounded_path([(SX+0.04, -0.33, 0.64), (SX+0.04, -0.33, 0.43), (SX+0.04, 0.2, 0.43), (SX+0.04, 0.2, 0.5)], 0.08), 0.028, 'rubber')
for (y, z) in ((-0.33, 0.6), (-0.33, 0.95), (0.2, 0.5)):
    cyl('Hose_Collar', (SX+0.04, y, z), 0.035, 0.04, 'steel', 16)
for (y, z, r) in ((0.0, 1.18, (math.pi/2, 0, 0)), (-0.15, 0.43, (math.pi/2, 0, 0))):
    tube('Hose_Clamp', (SX+0.04, y, z), 0.036, 0.026, 0.03, 'copper', 16, rot=r)
for y in (-0.48, 0.0, 0.48):
    for z in (0.55, 1.3):
        rivet((SX+0.004, y, z), 'x')

# ---------------- left side (-X): vent box + hoses ----------------
box('Left_Vent_Box', (-SX-0.05, -0.05, 0.8), (0.1, 0.34, 0.42), 'grey', 0.03, 2)
for i in range(7):
    box('Left_Vent_Slat', (-SX-0.105, -0.05, 0.67+i*0.04), (0.015, 0.24, 0.015), 'steel')
pipe('Left_Hose', rounded_path([(-SX, -0.45, 1.1), (-SX-0.09, -0.45, 1.1), (-SX-0.09, -0.45, 0.48), (-SX, -0.45, 0.48)], 0.07), 0.025, 'rubber')
tube('Left_Clamp', (-SX-0.09, -0.45, 0.6), 0.034, 0.024, 0.03, 'copper', 16)
# right front hose and gauge (seen in front view)
pipe('Right_Hose', rounded_path([(SX, -0.55, 1.12), (SX+0.07, -0.55, 1.12), (SX+0.07, -0.55, 0.5), (SX, -0.55, 0.5)], 0.07), 0.025, 'rubber')
box('Gauge_Box', (SX+0.035, -0.6, 0.85), (0.07, 0.1, 0.3), 'steel', 0.015, 1)
cyl('Gauge', (SX+0.04, -0.655, 0.75), 0.035, 0.015, 'glass', 16, rot=(math.pi/2, 0, 0))
tube('Gauge_Rim', (SX+0.04, -0.655, 0.75), 0.04, 0.032, 0.02, 'grey', 16, rot=(math.pi/2, 0, 0))
for i in range(3):
    box('Gauge_LED', (SX+0.04, -0.652, 0.95-i*0.03), (0.02, 0.006, 0.015), 'screen')

# back: small rear box
box('Rear_Box', (0.3, DP/2+0.04, 0.8), (0.28, 0.08, 0.3), 'grey', 0.02, 2)

# ---------------- finalize ----------------
bpy.ops.object.select_all(action='DESELECT')
for o in objs:
    o.select_set(True)
bpy.context.view_layer.objects.active = objs[0]
tri = 0
for o in objs:
    o.data.calc_loop_triangles(); tri += len(o.data.loop_triangles)
print('TRIS', tri)
# centre xy
bpy.ops.export_scene.gltf(filepath=os.path.join(D, 'model.glb'), export_format='GLB', use_selection=True, export_yup=True)
bpy.ops.wm.save_as_mainfile(filepath=os.path.join(D, 'model.blend'))
