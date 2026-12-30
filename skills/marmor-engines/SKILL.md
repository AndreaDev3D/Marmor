---
name: marmor-engines
description: Getting a Marmor model into Unity, Unreal, Godot, three.js, React Three Fiber, Blender and Roblox correctly - axes, front and units, normal maps that point the right way, colour space flags and packed textures per engine, tangents, names for collision shapes, levels of detail and sockets, pivots, skeleton scale, which glTF features each engine reads and what is lost, a test card to check any importer, scripts for a Unity prefab and an Unreal FBX, what goes wrong in the running game (size beside the player, stairs, hulls, draw calls), and a table of import faults with their looks and cures. Use when the user asks to import a .glb, or says that the model is rotated, mirrored, tiny, huge, black, too shiny, see-through, flickering, grey, has inverted bumps, no collision, no LODs, or stays unlit in the engine.
---

# From Marmor Into the Engine

Most import faults are not in the file: an engine turns axes, guesses colour spaces and ignores what it does not know. **Send the test card first, look, then send the asset.** Budgets, `game_ready` and joints are in `marmor-game-assets`; this is what comes after.

Blender 5.1 and Unity 6.3 (URP, glTFast 6.14) were tried with the files below. What stands here about Godot comes from its manual and its importer's code, about three.js, Unreal and Roblox from their documentation: **there the card decides, not this page.**

## 1. Axes and Units

The `.glb` is in metres, right-handed, Y up. Marmor's front (-Y) becomes +Z, as the glTF standard asks.

| | Up | The front looks to | The model's own left (+X) | 1 m is |
|---|---|---|---|---|
| Marmor, Blender | +Z | -Y | +X | 1 (Marmor: what `units()` says) |
| `.glb`, Godot, three.js | +Y | +Z | +X | 1 |
| Unity (glTFast) | +Y | +Z, its forward | **-X** | 1 |
| Unreal | +Z | +Y, as users report; its forward is **+X** | +X | 100 |
| Roblox | +Y | see the card | see the card | 3.57 studs (a stud is 0.28 m) |

- **Unreal:** turn the mesh component by yaw -90. A prop can be built for it: `| rot(0, 0, 90)` on every part, before `joint`, and it looks along +X.
- **Godot:** cameras and `look_at` use -Z as forward, models look to +Z. `look_at(target, Vector3.UP, true)`: the last value is *use model front*.
- **Roblox:** the importer's *Scale Unit* starts at studs, so a door of 2 m is 2 studs high. Put `| scale(1/0.28)` on every part, and compare with a character.
- **Never repair a scale on the node in the engine.** Physics, bones and children inherit it. Correct `units()` and export again.
- **Nodes have scale 1.** Only `inst(..., scale=)` writes a scale into its nodes. That is fine for stones and leaves, wrong for anything with physics or children.
- **Handing over places and directions to Unity:** a point `(x, y, z)` of the script is `(-x, z, -y)` there. Unity turns in the order Z, X, Y, so a capsule along the direction `d` needs `x = atan2(d.z, d.y)`, `z = asin(-d.x)`. Calculate one back before you trust a list.

## 2. The Test Card

```marmor
units("cm")
def matte(p, n, c) = p | mat(n, color=c, roughness=0.6)
def arrow() = cyl(3, 28, segs=24, z0=8) | add(cone(7, 0, 14, segs=24) | move(0, 0, 43)) | rot(90, 0, 0)     # tip 50 away
def at_hub(p) = p | move(-45, 0, 13)
base = box(200, 100, 5, z0=0) | bevel(sharp, 0.5, 1) | matte("base", "#3A3F45")
hub = box(16, 16, 16) | bevel(sharp, 1, 1) | at_hub() | matte("hub", "#C8CCD0")
front = arrow() | at_hub() | matte("blue", "#2D62C8")                                  # -Y, the front
left = arrow() | rot(0, 0, 90) | at_hub() | matte("red", "#C8372D")                     # +X, the model's own left
up = box(8, 8, 65, z0=8) | add(cone(9, 0, 14, segs=24) | move(0, 0, 80)) | at_hub() | matte("green", "#3FA34D")   # tip at 100
letter = extrude2d([(-7,0), (-2,0), (-2,12), (6,12), (6,17), (-2,17), (-2,25), (9,25), (9,30), (-7,30)], 0, 2) | rot(90, 0, 0) | move(-45, -4, 45) | matte("white", "#F2F2F2")

def plate() = box(40, 40, 4, z0=0) | mat("grey", color="#8C8C8C", roughness=0.45)
_dome = sphere(9, segs=64, rings=32)
_high = plate() | add(_dome | move(-10, 0, -2)) | cut(_dome | move(10, 0, 10)) | smooth(40)
dome_and_dent = plate() | bake(from=_high, resolution=512, cage=4) | rot(90, 0, 0) | move(40, 40, 25)

def ball(n, x) = sphere(9, segs=n, rings=floor(n/2)) | smooth() | move(x, -25, 14)
glass = ball(48, 15) | mat("glass", color="#DDEFF2", roughness=0.05, transmission=1, ior=1.5)
lamp = ball(48, 38) | mat("lamp", color="#202020", emissive=(1, 0.75, 0.4), emissive_strength=8)
rainbow = ball(48, 61) | mat("plain", color="#FFFFFF") | vcolor("Color", expr="(0.5 + x/18 - 61/18, 0.2, 0.5 + z/18 - 14/18, 1)")
level_LOD0 = ball(48, 84) | matte("near", "#3FA34D")
level_LOD1 = ball(16, 84) | matte("middle", "#E0B030")
level_LOD2 = ball(6, 84) | matte("far", "#C8372D")
```

| Look at | Right | Otherwise |
|---|---|---|
| Green tip | 1 m above the ground, pointing up | 0.01 or 100: units. Lying down: up axis turned twice |
| Blue arrow | Where section 1 says the front looks | Turn the asset, not the camera |
| Letter F, seen from the blue side | Reads as F | Mirrored: one axis flipped. Text and left-hand parts are wrong everywhere |
| Dome (left) and dent (right), lamp above | Dome bright on top, dent bright at the bottom | Both swapped: green channel. Flat: normal map not connected. Shifting blotches: read as colour |
| Glass ball | You see through it | Solid pale ball: transmission is not read (Unity's URP), section 5 |
| Lamp ball | Bright and warm; with bloom it has a halo | Black: emission not read |
| Rainbow ball | Blue to red | White: vertex colours not connected in the material |
| Last ball | Green near, yellow, then red far away | All three at once, flickering: levels are not read, section 4 |

## 3. Textures

In the `.glb` everything is marked. The files from `out/unity.textures` and so on are for hand-made materials, and there the flags are yours to set:

| | Base colour, emission | Normal map | Packed file | Red | Green | Blue | Alpha |
|---|---|---|---|---|---|---|---|
| Unity URP, Built-in | sRGB on | green up, type *Normal map* | `MetallicSmoothness`, sRGB off | metal | | | 1 - roughness |
| | | | `Occlusion`, sRGB off | | occlusion | | |
| Unity HDRP | sRGB on | the same | `MaskMap`, sRGB off | metal | occlusion | detail (0) | 1 - roughness |
| Unreal | sRGB on | **green down**, *Normalmap* | `ORM`, sRGB off, *Masks* | occlusion | roughness | metal | |
| Godot | by the slot | green up | `ORM` | occlusion | roughness | metal | |
| three.js | `SRGBColorSpace` | green up | `ORM`, `NoColorSpace` | `aoMap` | `roughnessMap` | `metalnessMap` | |
| Roblox | | green up | none: `separate.textures` | | | | |

- **Unity with large textures: export `.gltf`, not `.glb`.** glTFast leaves pictures inside a `.glb` uncompressed, 21 MB for each 2048 px one with its mipmaps, and offers no *Max Size*. As files they go through Unity's own importer. Measured on a figure with 102 pictures up to 4096 px: 1,928 MB from the `.glb`, 484 MB from the `.gltf` (BC7), and the same picture on screen. One folder for each model:

```bash
marmor eval --scene --out crate/crate.gltf crate.marmor      # crate.gltf, crate.bin and Textures/*.png; copy the whole folder into Assets
```

  Unity then takes every new picture for a colour. Save this as `Assets/Editor/MarmorTextures.cs` **before** the folder goes in; it asks the `.gltf` which pictures are numbers. Normals keep the type *Default* there: glTFast's shaders read the file as it is, and with the type *Normal map* half of our figure was lit from the wrong side.

```csharp
using System;
using System.IO;
using System.Linq;
using UnityEditor;
using UnityEngine;

public class MarmorTextures : AssetPostprocessor              // first import only: what you change by hand stays
{
    [Serializable] class Tex { public int index = -1; }
    [Serializable] class Pbr { public Tex metallicRoughnessTexture; }
    [Serializable] class Trans { public Tex transmissionTexture; }
    [Serializable] class Ext { public Trans KHR_materials_transmission; }
    [Serializable] class Mat { public Tex normalTexture, occlusionTexture; public Pbr pbrMetallicRoughness; public Ext extensions; }
    [Serializable] class Src { public int source = -1; }
    [Serializable] class Img { public string uri; }
    [Serializable] class Gltf { public Mat[] materials; public Src[] textures; public Img[] images; }

    void OnPreprocessTexture()
    {
        string folder = Path.GetDirectoryName(assetPath), file = Path.GetFileName(assetPath);
        if (Path.GetFileName(folder) != "Textures" || !assetImporter.importSettingsMissing) return;
        foreach (var path in Directory.GetFiles(Path.GetDirectoryName(folder), "*.gltf"))
        {
            var g = JsonUtility.FromJson<Gltf>(File.ReadAllText(path));
            int image = Array.FindIndex(g.images ?? new Img[0], i => Path.GetFileName(Uri.UnescapeDataString(i.uri ?? "")) == file);
            if (image < 0) continue;
            bool numbers = g.materials.SelectMany(m => new[] { m.normalTexture, m.occlusionTexture, m.pbrMetallicRoughness?.metallicRoughnessTexture, m.extensions?.KHR_materials_transmission?.transmissionTexture })
                .Any(t => t != null && t.index >= 0 && g.textures[t.index].source == image);
            var s = (TextureImporter)assetImporter;
            s.textureType = TextureImporterType.Default;
            s.sRGBTexture = !numbers; s.maxTextureSize = 4096; s.textureCompression = TextureImporterCompression.CompressedHQ;
            s.streamingMipmaps = true; s.anisoLevel = 4;
            return;
        }
    }
}
```

- **Only pictures of colour are sRGB.** Roughness read as sRGB comes out too low: 0.5 becomes 0.21, and everything looks wet.
- **OpenGL and DirectX normal maps** differ in the green channel only. Marmor writes green up into the `.glb` and flips it in `unreal.textures`. Flip once: the file **or** *Flip Green Channel*, never both.
- **Tangents** are in the file as soon as there is a normal map, made the MikkTSpace way, which glTF names as default. Keep them on import. Seams along UV borders mean the engine made its own.
- **three.js, React Three Fiber:** `useGLTF(url).nodes` and `.materials` give the parts by their Marmor names. A texture that you load yourself onto a `.glb` needs `flipY = false`, or it stands upside down. A metal without `scene.environment` is black: it has nothing to mirror.
- **Roblox:** one material, one UV set between 0 and 1, at most 20,000 triangles for each mesh. `bake()` gives that.
- **Occlusion on a second UV set** arrives in glTFast, Godot and three.js. Godot wants base colour, normal and roughness on one common set.

## 4. Levels, Collision, Names

**Plain glTF has no word for a level or a collision shape.** `game_ready` gives them names, but an engine that does not know the names draws all at once: the levels inside each other and a grey box over them.

```marmor
units("cm")
def olive(p) = p | smart_mat("painted_steel", color="#56613F", wear=0.35, dirt=0.3)
def knuckle(w) = cyl(0.7, w, segs=16) | rot(0, 90, 0) | move(0, 11.2, 20.4)
body = box(40, 20, 20, z0=0) | cut(box(38, 18, 20, z0=1)) | bevel(sharp, 0.25, 2) | add(box(12, 1.4, 3, z0=17) | move(0, 10.4, 0)) | add(knuckle(12)) | olive()
lid = box(41, 20.6, 3, z0=20.2) | bevel(sharp, 0.5, 2) | add(box(5, 0.9, 5, z0=17.4) | move(0, -10.65, 0)) | add(box(7.8, 1.2, 1, z0=20.6), at=[(-10.1, 10.7, 0), (10.1, 10.7, 0)])
  | add(knuckle(7.8), at=[(-10.1, 0, 0), (10.1, 0, 0)]) | olive() | joint("body", "revolute", axis="x", limits=(-110, 0), pivot=(0, 11.2, 20.4))
game_ready(target_tris=1200, texture_size=512, lods=[1.0, 0.4], collision="box", name="SM_AmmoBox")
```

In the file: `SM_AmmoBox_LOD0`, `_LOD1`, `_collision`, and the pivot node `lid` with `lid_LOD0` and `lid_LOD1`. The lid opens with a negative angle, because it lies on the -Y side of its axis.

| Engine | Levels | Collision |
|---|---|---|
| Unity, glTFast | Not read (the `_LODn` names work in `.fbx`; glTFast has no support for levels at all, `MSFT_lod` included, so nothing in the file would help). The script below makes a `LODGroup`, 8 levels at most | Not read. The script makes it a convex `MeshCollider`, 255 triangles at most |
| Unreal, `.glb` | None documented. Export one level and choose a *LOD Group* or *Build Nanite* on import | `UCX_` + mesh name + `_01` (convex, closed). Read in `.glb` since 5.4, with *Import Collision According to Mesh Name* |
| Unreal, `.fbx` | Script below | The same names |
| Godot | Makes its own on import. Own levels: *Visibility Range* on each | Name ends in `-convcolonly` (hull) or `-colonly` (exact, slow); `_` works as well as `-` |
| three.js | `new LOD()`, `addLevel(mesh, distance, 0.1)` | None. Hide the node, give it to the physics library |
| Roblox | Makes its own (*RenderFidelity*) | Makes its own (*CollisionFidelity*). Export without |

Say which engine it is for, and Marmor writes these names itself:

```text
game_ready(target_tris=1200, texture_size=512, engine="unreal", name="SM_AmmoBox")     # UCX_SM_AmmoBox_LOD0_01
game_ready(target_tris=1200, texture_size=512, engine="godot", name="SM_AmmoBox")      # SM_AmmoBox_convcolonly
```

With `collision="convex_parts"` each hull becomes a mesh of its own (`_01`, `_02`, ...), as both engines want it. For Unreal, Godot and Roblox `lods` is `[1.0]` unless you give it.

- **Godot reads the ends of all names, digits left out.** A part called `front_wheel` or `front_wheel_2` turns into a `VehicleWheel3D`, `_rigid` into a body, `_occ` into an occluder, `_col` gets a shape. Write `wheel_front`.
- **Convex means convex.** One hull over the ammo box is a solid block: nothing can lie inside. For openings use `collision="convex_parts"` (`marmor-game-assets`).

**Unity:** save as `Assets/Editor/MarmorPrefab.cs`, select the `.glb` or `.gltf`, *Tools > Marmor > Make Prefab*. Tried with all four files of this page.

```csharp
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using UnityEditor;
using UnityEngine;

public static class MarmorPrefab
{
    [MenuItem("Tools/Marmor/Make Prefab")]
    static void Selected() { foreach (var model in Selection.gameObjects) Make(model); }

    public static GameObject Make(GameObject model)
    {
        var go = (GameObject)PrefabUtility.InstantiatePrefab(model);
        foreach (var hull in go.GetComponentsInChildren<MeshFilter>().Where(f => f.name.Contains("_collision")))
        {
            var c = hull.gameObject.AddComponent<MeshCollider>();
            c.sharedMesh = hull.sharedMesh; c.convex = true;
            Object.DestroyImmediate(hull.GetComponent<MeshRenderer>());
        }
        var levels = go.GetComponentsInChildren<Renderer>().GroupBy(r => Regex.Match(r.name, @"_LOD\d$").Value)
            .Where(g => g.Key != "").OrderBy(g => g.Key).Select(g => g.ToArray()).ToArray();
        if (levels.Length > 1)
        {
            var group = go.AddComponent<LODGroup>();              // a level ends at 30 %, 10 %, 3 % ... of the picture height
            group.SetLODs(levels.Select((r, i) => new LOD(0.3f / Mathf.Pow(3, i), r)).ToArray());
            group.RecalculateBounds();
        }
        var prefab = PrefabUtility.SaveAsPrefabAsset(go, Path.ChangeExtension(AssetDatabase.GetAssetPath(model), ".prefab"));
        Object.DestroyImmediate(go);
        return prefab;
    }
}
```

**A character in groups** (`groups=[("helmet", ["helmet_*"])]`, see `marmor-characters`) arrives as several skinned meshes on one skeleton: `hero_LOD0`, `hero_helmet_LOD0`, ... The script puts all of them in one `LODGroup`, level by level. To take the helmet off, switch off every level of it:

```csharp
foreach (var r in hero.GetComponentsInChildren<Renderer>(true)) if (r.name.StartsWith("hero_helmet_LOD")) r.enabled = helmetOn;
```

Unity's manual names `_LODn` for one mesh per level in `.fbx`; it does not say what happens to several per level, so let the script make the group there too.

**Unreal:** one `.fbx` for each moving part, with levels, hull and the pivot at the origin, in centimetres: `blender --background --python to_unreal.py -- SM_AmmoBox.glb out`. It prints where each part belongs. The files were read back and are right; Unreal itself was not at hand.

```python
import bpy, os, sys
from mathutils import Matrix
src, out = sys.argv[sys.argv.index("--") + 1:]                         # SM_AmmoBox.glb  folder
os.makedirs(out, exist_ok=True)
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=os.path.abspath(src))
bpy.context.scene.unit_settings.scale_length = 0.01                    # the file counts in cm, no scale on any node
asset = os.path.splitext(os.path.basename(src))[0]
for group in [o for o in bpy.data.objects if any(c.name.endswith("_LOD0") for c in o.children)]:
    name = asset if group.name == asset else f"{asset}_{group.name}"
    x, y, z = group.matrix_world.translation * 100
    print(f"{name}: X={x:.1f} Y={-y:.1f} Z={z:.1f}")                   # where the part goes in Unreal, whose y runs the other way
    group.parent = None; group.matrix_world = Matrix(); group.name = name + "_Group"; group["fbx_type"] = "LodGroup"
    chosen = [group]
    for c in list(group.children):
        level = c.name.rsplit("_", 1)[-1]
        if level.startswith("LOD"): c.name = f"{name}_{level}"
        elif level == "collision": c.name = f"UCX_{name}_LOD0_01"; c.parent = None
        else: continue
        c.data.transform(Matrix.Scale(100, 4)); chosen.append(c)
    for o in bpy.data.objects: o.select_set(o in chosen)
    bpy.ops.export_scene.fbx(filepath=os.path.join(out, name + ".fbx"), use_selection=True, object_types={"EMPTY", "MESH"},
                             mesh_smooth_type="FACE", use_tspace=True)
```

## 5. Materials: What Arrives

| Marmor writes | three.js | Unity, glTFast | Godot | Unreal | Blender |
|---|---|---|---|---|---|
| Colour, roughness, metal, normal, occlusion | yes | yes | yes | yes | yes (occlusion is kept, not shown) |
| `alpha=` | yes | yes | yes | yes | yes |
| `transmission=`, `ior=` | yes | **no: solid** in URP | **no: solid** | known to its reader | yes |
| `emissive_strength=` | yes | no: strength 1, raise it in the material | yes | known to its reader | yes |
| `clearcoat=` | yes | URP partly, HDRP yes | no | known to its reader | yes |
| Vertex colours | yes | yes | yes | in the mesh; connect them in the material | yes |

`sheen=` (velvet, wool, `smart_mat("felt")`) shows in three.js. glTFast does not read it but loads its images, 22 of 122 in a character, so `game_ready(engine="unity")` leaves them out.

```marmor
units("cm")
def iron(p) = p | mat("iron", color="#3B4044", metallic=1, roughness=0.45)
_foot = revolve([(0,0), (7.6,0), (7.6,1), (6.8,2), (0,2)], segs=48)
_roof = revolve([(0,17), (6.6,17), (6.6,20), (2.2,22.6), (2.2,24), (2.8,24), (2.8,24.6), (0,24.6)], segs=48)
_posts = [(6*cos(pi/4 + i*pi/2), 6*sin(pi/4 + i*pi/2), 9.5) for i in range(4)]
_pin = cyl(0.35, 18, segs=16) | add(cyl(0.7, 0.5, segs=16), at=[(0,0,9), (0,0,-9)]) | rot(0, 90, 0) | move(0, 0, 18.5)
lantern = _foot | add(_roof) | add(cyl(0.35, 15.6, segs=12), at=_posts) | add(_pin) | smooth(30) | iron()
glass = pipe(5.2, 5, 15, segs=48) | move(0, 0, 9.5) | smooth(40) | mat("glass", color="#DDEFF2", roughness=0.05, alpha=0.25)
candle = cyl(2, 5, segs=32, z0=2) | bevel(top_rim, 0.4, 2) | add(cyl(0.12, 1.4, segs=8, z0=6.9)) | smooth(40) | mat("wax", color="#E9DDBD", roughness=0.6)
flame = revolve([(0,8.32), (0.5,8.8), (0.6,9.4), (0.35,10.6), (0,12)], segs=24) | smooth() | mat("flame", color="#FFB45A", emissive=(1, 0.62, 0.25), emissive_strength=12) | pivot("center")
_eye = pipe(0.95, 0.45, 0.6, segs=20) | rot(0, 90, 0)
_bow = [(8.2*cos(pi*(i + 0.5)/24), 0, 18.5 + 11*sin(pi*(i + 0.5)/24)) for i in range(24)]
handle = sweep([(0.3*cos(pi*i/5), 0.3*sin(pi*i/5)) for i in range(10)], _bow) | add(_eye, at=[(8.2, 0, 18.5), (-8.2, 0, 18.5)]) | smooth(40) | iron() | joint("lantern", "revolute", axis="x", limits=(-90, 90), pivot=(0, 0, 18.5))
```

- **Glass for every engine is `alpha=0.25` without transmission**, as here. For three.js and Blender alone use `transmission=1, ior=1.5` without alpha: that refracts.
- **Emission lights nothing around it** in most engines. Put a point light on the node `flame`: its pivot is the middle of the flame.
- `double_sided` is for leaves and cloth. On a closed body it costs time and hides turned-over faces instead of curing them.

## 6. Pivots, Sockets, Bones

- **A node is a socket.** Every part with a `pivot` or `joint` becomes a node with its origin there: `flame` for a light, `handle` for a hand. For a bare point write `socket("muzzle", at=(x, y, z), facing="front", part="gun")`: an empty node with a direction, no mesh, no draw call. It follows its part, or a bone with `bone="hand_R"`.

| Engine | What a socket becomes | Its front |
|---|---|---|
| Unity | An empty child object; parent the flash to it | `transform.forward` |
| Godot | A `Node3D`; under a skeleton, on a `BoneAttachment3D` | `+basis.z` (a light or camera shines along `-z`: turn it round) |
| three.js | An `Object3D`: `scene.getObjectByName("muzzle").add(flash)` | `getWorldDirection()` |
| Blender | An Empty, under its part or bone | -Y |
| Unreal | `game_ready(engine="unreal")` writes `SOCKET_muzzle`. Unreal documents that name for `.fbx` only: look in the Socket Manager after the import, else add the socket there by hand at the place Marmor's log names | |
| Roblox | Not documented for ordinary meshes: make an `Attachment` in a script at the place the log names | |

- **Turning:** Unity mirrors x, so rotations about the other two axes change their sign (`marmor-game-assets`, section 7).

```marmor
units("cm")
_neck = revolve(join_paths([(0,2), (1.4,2), (1.1,4)], [(1.1, 4 + 2*i) for i in range(1, 20)], [(0,42)]), segs=16)      # a ring every 2 cm: it can bend
_foot = revolve([(0,0), (9,0), (9,1.2), (8.4,2), (2,2.4), (0,2.4)], segs=48)
_shade = revolve([(0,42), (2.6,42), (3,43), (7.5,52), (7.2,52.1), (2.6,43.4), (0,43.2)], segs=48)
lamp = _foot | add(_neck) | add(_shade) | smooth(35) | mat("enamel", color="#2F6B62", roughness=0.35)
  | armature(bones=[("root",(0,0,0),(0,0,4)), ("neck_1",(0,0,4),(0,0,16),"root"), ("neck_2",(0,0,16),(0,0,28),"neck_1"), ("neck_3",(0,0,28),(0,0,40),"neck_2"), ("head",(0,0,40),(0,0,52),"neck_3")], weights="heat")
```

A test for skeletons: turn `neck_2` by 30 degrees. The neck bends there, the foot stays, nothing grows.

- **Bones carry scale 1** in the `.glb` and in Unity. Blender's `.fbx` export with its default settings writes 100 on mesh and armature, and a sword in the hand grows with it. Either *Apply Scalings: FBX Unit Scale* (Roblox asks for it), or a scene with `scale_length = 0.01`, everything scaled by 100 and the scale applied: both give 1.
- **Unity Humanoid** comes with an `.fbx` by itself, or with the `.glb` and a few lines of code (below). For the `.fbx`: load the `.glb` in Blender and export with the options below. Tried in Unity 6000.7 with a dressed astronaut of 63 bones in a T-pose, named as in `marmor-characters`, section 5: Unity mapped all 55 human bones by itself, height and scale were right, 35 shape keys on each of 4 levels arrived. The extra bones (helmet, pack, plates) stay as ordinary children.

```python
import bpy, sys
src, dst = sys.argv[-2:]                                  # blender -b --factory-startup -P to_fbx.py -- hero.glb hero.fbx
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=src)
bpy.ops.export_scene.fbx(filepath=dst, apply_scale_options="FBX_SCALE_UNITS", add_leaf_bones=False, bake_anim=False, axis_forward="-Z", axis_up="Y", path_mode="COPY")
```

  Then *Rig > Animation Type: Humanoid* and *Apply*; a tick beside *Configure* means the mapping is complete.
- **Humanoid straight from the `.glb`.** glTFast brings no avatar. When the bones carry Unity's names, an editor script builds one; tried on the same astronaut, valid and human, all 55 bones:

```csharp
// go: the instantiated .glb in its T-pose. Save the avatar with AssetDatabase.CreateAsset, give it to the Animator, save go as a prefab.
var bones = go.GetComponentsInChildren<Transform>(true).Where(t => t.GetComponent<Renderer>() == null).ToArray();
var names = new HashSet<string>(bones.Select(t => t.name));
var human = HumanTrait.BoneName.Where(n => n != "Jaw" && names.Contains(n.Replace(" ", "")))
    .Select(n => new HumanBone { humanName = n, boneName = n.Replace(" ", ""), limit = new HumanLimit { useDefaultValues = true } }).ToArray();
var skeleton = bones.Select(t => new SkeletonBone { name = t.name, position = t.localPosition, rotation = t.localRotation, scale = t.localScale }).ToArray();
Avatar avatar = AvatarBuilder.BuildHumanAvatar(go, new HumanDescription { human = human, skeleton = skeleton,
    upperArmTwist = 0.5f, lowerArmTwist = 0.5f, upperLegTwist = 0.5f, lowerLegTwist = 0.5f, armStretch = 0.05f, legStretch = 0.05f });
```

- **Leave the jaw out of the Humanoid mapping** when the mouth moves by shape keys: a clip without a jaw curve holds the jaw half way, 10 degrees open on our figure.
- **Gear needs joint limits.** Unity's lowest arm hangs 97 degrees below the T-pose, straight through hoses and pouches. Set `limit.min` of the upper arm's *Down-Up* from -60 to -25 (`useDefaultValues = false`, all three axes filled in) and it stops at 63.
- **Hands vanish at the edge of the screen.** The box of a skinned mesh is that of the T-pose; with the arms down the gloves lie 60 cm outside. Give every renderer one box that holds all poses: `s.localBounds = new Bounds(centreInRootBone, Vector3.one * 2.8f)`.
- **Try it with bought clips at once.** Five Humanoid clips of a pack (idle, walk, run, jump, crouch) played on the same figure without a change: soles flat, lowest point within 0.5 cm of the ground. For pictures of several poses inside one editor frame set `forceMatrixRecalculationPerRender = true` on every skinned renderer, or all of them show the first pose.
- **Throw the first picture of a batch run away.** The first `Camera.Render` after loading showed our figure with its textures mixed up (blue-black helmet, chrome trousers); the second and all later ones were right. Render once for nothing before you judge.
- **The skinned mesh ignores its own node.** Move or scale the armature, never the mesh.
- **Unreal 5.8:** an *Import Offset* is applied twice to a skinned `.glb` and once to its bones (reported). Turn the component instead.
- Four bones for each vertex, names for people: `marmor-characters`.

## 7. In a Running Game

What nineteen models showed in a playable Unity scene (6000.7, URP, glTFast 6.21) that no render had shown.

**Bringing in, swapping**

- **Order:** the script for the textures (section 3) compiles first, then `Textures/` and the `.bin`, refresh, then the `.gltf`. Three or four models at a time.
- **To replace a model, write over the files of the same names and keep the `.meta` files:** prefab, colliders and scripts survive. Compare node names, pivots and material names of both `.gltf` files first (20 lines of Python); a renamed node loses its script without a word.
- On a slow disk ask for uses of a file as text, by its GUID. `AssetDatabase.GetDependencies` over a folder froze the editor for 9 minutes.
- **Mesh and pictures go in together** when places in the picture have moved. The new mesh with the old picture put the inside of the eye holes on the feet of a skeleton. If the game still shows the old look, force the import of the picture.
- **A pattern that repeats by metres suits cliffs, not pebbles.** A stone of 0.5 m shows a tenth of it and looks blown up. Give small stones a material of their own: finer repeat, about 0.6 of the relief.
- **A lit window went dark** when its material became see-through in Unity: the pane lost its glow. Look at such things at night, and light the room behind the glass instead.

**Size and touch**

- **Stand the player's figure beside every model before the export.** A cargo crate was right by its drawing and twice too big beside the player; a copper bar of 20 cm, near its real size, looked like a toy to the camera 4 m behind the player and became 32 cm. What is opened by hand is at most 0.7 m high, small things to pick up are about 1.5 times their real size.
- **Stairs collide as one flat ramp.** One that was twisted by 23 cm across its width pushed the player into the rail: all normals of a ramp are the same.
- **What the camera must not pass needs a collider too:** a roof girder without one stood between the player and the third-person camera.
- **One hull over a hollow body swallows the hits on its parts,** and a lid that stands outside the box of the body has no collider at all. One hull per block.
- **A part that comes off or breaks asks for its place at the moment of the hit.** A rock that remembered its place from the start took 1 of 14 blows after it had been moved.

**Time per frame**

- Many small renderers cost more than triangles: a dispenser, a lab bench and a tent had 16 to 181 each. Merge the fixed ones per material (`marmor-performance`, section 6); what moves stays separate.
- Small kit pieces want a `LODGroup` only to vanish, at 120 to 180 m. One shadow of a flood light cost about 1 ms of the main thread.
- 4096 px on things seen from 3 m: six models at 2048 would save 432 of 1,204 MB. Decide by the distance of play, before the bake.
- Measure with the editor's own scene window closed.
- **A single measured time is worth nothing.** The same picture took 7.1 and later 3.7 ms, because the graphics card changes its clock. Measure with and without the part in turns and take the middle of the differences.

**Looking**

- Look at hands, feet and contact points from 50 cm in the engine. Open fingers were on five pictures of the whole figure, and nobody had seen them.
- Walk it with the real keys once. A script that sets positions never finds the rail that catches the shoulder.
- Drive every vehicle over the real ground once, both ways. A road that three vehicles drove without trouble had a lip on which the lowest car hung with its belly.
- **Many pictures from the Unity editor without Play: a few per step.** A loop of `RenderPipeline.SubmitRenderRequest` inside one step crashed the editor, because the memory of drawn pictures is only freed between two steps. Walk through `EditorApplication.update`, call `QueuePlayerLoopUpdate()` after each, and stop at a fixed limit of memory and pictures.

**Small traps**

- A number like `1e9` in the *Properties* block of a shader is a parse error; a compile check of the HLSL alone does not see it. Write 1000000.
- **A skinned file is shown in the pose in which the skin was bound** (Blender does so as well), which need not be the rest pose of its bones. For a jaw or a lid write down from which pose the angles count.
- **Bones with a rest rotation of their own** (eyelids): turn them in the script on top of the rest rotation, never set the angle alone.
- Unity turns in the order Z, X, Y. Calculate one placed capsule or lamp back before you write a list of forty.
- The sheen picture of cloth materials is not read by URP. Use plain `mat` with `paint` layers there.

## Faults and Cures

| You see | Cause | Cure |
|---|---|---|
| Everything pink in Unity | `.glb` was imported before URP or HDRP was switched on | *Reimport* the `.glb` |
| Grey block over the model, or a boiling surface | Collision shape or all levels drawn | Section 4 |
| Wet, plastic look | Roughness as sRGB, or smoothness taken for roughness | Flag off, right slot |
| Torn shell: hard steps between light and dark, holes that no mesh check finds | Normal picture imported as colour. Unity does it silently in every folder the import script does not know: 22 of 679 pictures in one project | Section 3: script before the folder; afterwards read the `sRGBTexture:` line in each normal and ORM picture's `.meta`, it must be 0 |
| Dull and washed out | Base colour not marked sRGB, or tone mapping twice | Flag on, one tone mapping |
| Metal is black | No environment to mirror | Sky, reflection probe, `scene.environment` |
| Lines at UV borders | Tangents made anew, or padding too small | Keep the file's tangents; `padding=` |
| A wall is gone from behind | Faces have one side | Give it thickness; leaves: `double_sided=true` |
| Steering turns the wrong way | Mirrored axis | Change the sign once, in the engine's script |
| Part turns, its other levels stay | Turned `lid_LOD0` | Turn `lid` |
| Part has become a wheel or a body | Name ending in Godot | Other name |

## Before You Hand Over

- [ ] Test card seen in the target engine, or the user told that it was not
- [ ] `size=` in the report times the unit is the real size, and the same in the engine
- [ ] Front, `units()` and pivots written into the note: part, axis, range, which node to turn
- [ ] Levels and collision: names fit the engine, only one level visible, hull not drawn
- [ ] Texture files from the folder of that engine, flags as in section 3
- [ ] No `transmission` where it is not read; for Godot no name that ends in `_wheel`, `_col`, `_rigid`, `_occ`

## Sources

[glTF 2.0](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html) · Unity: [glTFast](https://docs.unity3d.com/Packages/com.unity.cloud.gltfast@6.14/manual/features.html), [LOD names](https://docs.unity3d.com/Manual/importing-lod-meshes.html), [normal maps](https://docs.unity3d.com/Manual/StandardShaderMaterialParameterNormalMap.html), [URP](https://docs.unity3d.com/Manual/urp/shaders-in-universalrp-channel-packed-texture.html) and [HDRP packing](https://docs.unity3d.com/Packages/com.unity.render-pipelines.high-definition@17.0/manual/Mask-Map-and-Detail-Map.html), [Mesh Collider](https://docs.unity3d.com/Manual/class-MeshCollider.html) · Unreal: [axes](https://dev.epicgames.com/documentation/en-us/unreal-engine/coordinate-system-and-spaces-in-unreal-engine), [import options](https://dev.epicgames.com/documentation/en-us/unreal-engine/interchange-import-reference-in-unreal-engine), [collision and socket names](https://dev.epicgames.com/documentation/en-us/unreal-engine/fbx-static-mesh-pipeline-in-unreal-engine), [glTF extensions](https://dev.epicgames.com/documentation/unreal-engine/API/Plugins/GLTFCore/GLTF__EExtension), [texture settings](https://dev.epicgames.com/documentation/en-us/unreal-engine/texture-compression-settings?application_version=4.27), [`UCX_` in glTF](https://forums.unrealengine.com/t/problem-to-import-custom-collision-in-gltf-format/1235328), [import offset](https://forums.unrealengine.com/t/interchange-gltf-skinned-mesh-gets-import-offset-applied-twice-bones-only-once/2875623) · Godot: [name endings](https://docs.godotengine.org/en/stable/tutorials/assets_pipeline/importing_3d_scenes/node_type_customization.html), [materials](https://docs.godotengine.org/en/stable/tutorials/3d/standard_material_3d.html), [glTF reader](https://github.com/godotengine/godot/blob/master/modules/gltf/gltf_document.cpp) · three.js: [GLTFLoader](https://threejs.org/docs/pages/GLTFLoader.html), [material](https://threejs.org/docs/pages/MeshStandardMaterial.html) · Roblox: [importer](https://create.roblox.com/docs/studio/importer), [textures](https://create.roblox.com/docs/art/modeling/texture-specifications), [units](https://create.roblox.com/docs/physics/units)
