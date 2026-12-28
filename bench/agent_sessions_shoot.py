"""Neutral pictures of a .glb for the blind check: blender -b --factory-startup -P this.py -- model.glb out_prefix

The same light, camera rule and renderer for every model; the height is brought to 1 first, so a wrong size does
not show here (the size is measured separately). Views: front three-quarter, front, back three-quarter from above, detail.
"""
import math, sys
import bpy
from mathutils import Matrix, Vector

model, prefix = sys.argv[sys.argv.index("--") + 1:][:2]
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=model)
scene = bpy.context.scene
for o in list(scene.objects):
    if o.type in ("LIGHT", "CAMERA"):
        bpy.data.objects.remove(o)
bpy.context.view_layer.update()


def corners():
    graph = bpy.context.evaluated_depsgraph_get()
    pts = [i.matrix_world @ Vector(c) for i in graph.object_instances if i.object.type == "MESH" for c in i.object.bound_box]
    return Vector(map(min, *pts)), Vector(map(max, *pts))


low, high = corners()
fit = 1 / max(high - low)
frame = Matrix.Scale(fit, 4) @ Matrix.Translation(-Vector(((low.x + high.x) / 2, (low.y + high.y) / 2, low.z)))
for o in scene.objects:
    if o.parent is None:
        o.matrix_world = frame @ o.matrix_world
bpy.context.view_layer.update()
low, high = corners()
middle, size = (low + high) / 2, high - low

bpy.ops.mesh.primitive_plane_add(size=40)
floor = bpy.context.object
grey = bpy.data.materials.new("floor")
grey.use_nodes = True
grey.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.32, 0.32, 0.33, 1)
grey.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 0.7
floor.data.materials.append(grey)
world = bpy.data.worlds.new("w")
world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (0.5, 0.55, 0.62, 1)
world.node_tree.nodes["Background"].inputs[1].default_value = 0.35
scene.world = world
for place, power, wide, tint in [((-2.2, -2.4, 2.8), 130, 1.6, (1, 0.95, 0.88)), ((2.8, -1.6, 1.6), 55, 2.2, (0.85, 0.92, 1)), ((0.6, 2.8, 2.6), 110, 1.2, (1, 1, 1))]:
    lamp = bpy.data.lights.new("l", "AREA")
    lamp.energy, lamp.size, lamp.color = power, wide, tint
    o = bpy.data.objects.new("l", lamp)
    scene.collection.objects.link(o)
    o.location = place
    o.rotation_euler = (middle - Vector(place)).to_track_quat("-Z", "Y").to_euler()

scene.render.engine = "CYCLES"
scene.cycles.samples = 96
scene.cycles.use_denoising = True
prefs = bpy.context.preferences.addons["cycles"].preferences
for kind in ("OPTIX", "CUDA"):
    try:
        prefs.compute_device_type = kind
        prefs.get_devices()
        for d in prefs.devices:
            d.use = d.type == kind
        scene.cycles.device = "GPU"
        break
    except TypeError:
        continue
scene.view_settings.view_transform = "AgX"
scene.render.resolution_x = scene.render.resolution_y = 900
cam = bpy.data.objects.new("c", bpy.data.cameras.new("c"))
cam.data.lens, cam.data.clip_start = 70, 0.01
scene.collection.objects.link(cam)
scene.camera = cam
reach = max(size.z, math.hypot(size.x, size.y)) * 2.35
for name, turn, tilt, near, at in [("a", -35, 14, 1, 0.5), ("b", 0, 4, 1, 0.5), ("c", 145, 28, 1, 0.5), ("d", -25, 18, 0.42, 0.72)]:
    t, p = math.radians(turn), math.radians(tilt)
    aim = Vector((middle.x, middle.y, low.z + size.z * at))
    cam.location = aim + Vector((math.sin(t) * math.cos(p), -math.cos(t) * math.cos(p), math.sin(p))) * reach * near
    cam.rotation_euler = (aim - cam.location).to_track_quat("-Z", "Y").to_euler()
    scene.render.filepath = f"{prefix}_{name}.png"
    bpy.ops.render.render(write_still=True)
