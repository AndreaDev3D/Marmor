---
name: marmor-film-assets
description: Models for film, TV, advertising and product shots, built with Marmor - how they differ from game assets, subdivision cages with held edges and creases, real scale, bevels that catch light, texture size worked out from the picture size, UDIM tiles, texture colour spaces and ACES, glass with liquid, look development stage with grey ball, chrome ball and chart, set dressing with instances, displacement, USD structure and names, a tested script from Marmor to USD, delivery to Blender, Houdini, Maya and Unreal, checks before publishing. Use when the user asks for a film, VFX, cinematic, commercial or product-render model, a hero prop, subdivision or SubD modelling, UDIMs, USD, a turntable, look dev, or a high-poly model for offline rendering.
---

# Film Assets in Marmor

A game asset has a budget of triangles; a film asset has a distance to the camera. Ask first: **how wide is the final picture in pixels, and how wide is the piece of world it shows when the asset is closest?** Every size below follows from that one number:

`pixels per metre = picture width in pixels / width of the frame at the asset in metres`

A 4096 px picture that shows 0.5 m needs 8,192 px per m. The same picture showing 5 m needs 819.

| | Game (`marmor-game-assets`) | Film |
|---|---|---|
| Surface | Triangles, fixed levels | Quad cage, smoothed by the renderer |
| Detail | Normal map | Real geometry or displacement |
| Textures | One atlas, sRGB PNG | One tile per region (UDIM), often ACEScg EXR |
| Scale | Whatever the engine wants | Real size, always: lens blur, haze and light falloff depend on it |
| Repeats | Merged for draw calls | Instances, never merged |

## 1. From Picture Size to Model

With `ppm` = pixels per metre from above:

| Question | Rule | At 8,192 px per m |
|---|---|---|
| Smallest detail that must be real | 2 px: `2 / ppm` | 0.24 mm |
| Bevel that shows a highlight | at least 2 px wide | 0.25 mm; softer edges 0.5 to 1 mm |
| Segments of a round outline | `3.14 * sqrt(radius in pixels)` keeps the corners below half a pixel | 67 for a radius of 5.6 cm |
| Texels | 1 per pixel, 2 if the shot may be cropped or pushed in | 8,192 to 16,384 px per m |
| Texture area | `surface in m² * ppm² / 0.7` (0.7 = used part of the tile) | 0.07 m² gives 6.7 million: one 4K tile holds 16.8 |

- No edge in the real world is perfectly sharp. A razor edge has no highlight, and that is what makes a model look like computer graphics.
- Measured: a tin 14.5 cm high reaches 1,959 px per m with one 512 px texture for its body, 15,700 with 4096. Poly Haven asks for 2,048 px per m or more; NVIDIA's simulation assets for 512.
- **Three versions, as in Animal Logic's open ALab scene:** a proxy with one 512 px texture for layout, a preview with one 1K texture, and the full asset with many tiles in half-float EXR. Build the full one, then make the others from it (`decimate`, a smaller `bake`).

## 2. Subdivision: Hold the Edges

The renderer smooths the cage. What you do not hold melts:

```marmor
units("cm")
def clay(p) = p | smooth() | mat("clay", color="#8E8A84", roughness=0.45)
_cage = box(8, 8, 10, z0=0) | inset(top, 1.2) | extrude("inner", -8)      # a square mug in 14 faces
bare = _cage | subsurf(3) | move(-12, 0, 0) | clay()
_held = _cage | bevel("convex", 0.35, 2)                                    # two extra rows on every outer edge
held = _held | subsurf(3) | clay()
creased = _cage | crease("convex", 0.6) | subsurf(3) | move(12, 0, 0) | clay()
features(_held)
```

One cage of 14 faces, three results: without support an egg cup, with two rows beside each edge a machined block, with a crease of 0.6 a soft one.

- **Rows close to the edge = tight, far = soft.** The row at 0.35 cm gives a radius of about that size. `bevel(sel, w, 2)` adds them to a finished shape in one step.
- **Creases stay in Marmor.** `subsurf` obeys them (0 to 1, where Pixar's OpenSubdiv counts 0 to 10 and advises to stay below 5), but `.obj` and `.glb` lose them. For a cage that leaves the house, hold edges with rows.
- **Quads, few poles.** OpenSubdiv: 6 spans make an accurate circle, 4 are enough in the background; a point with many edges makes waves, so close a round cap with a grid and not with a fan. Five-sided faces and points are fine where limbs branch, on flat or calm surface.
- **A boolean ends the cage.** Cut first and rebuild quads (`marmor-topology`), or cut after `subsurf` and deliver the dense mesh.
- `features(_cage)` prints the share of quads and the poles; long thin rows beside an edge count as slivers there and are intended.

## 3. Glass and Liquid

```marmor
units("cm")
def solid(x, y, h, z, r) = box(x, y, h, z0=z) | bevel(all, r, 2) | subsurf(3) | smooth()      # cage with held edges, then the limit surface
_hollow = solid(4.4, 1.6, 5.4, 0.9, 0.45)
glass = solid(6, 3, 7, 0, 0.35) | cut(_hollow) | mat("glass", color="#F4F8F6", roughness=0.02, transmission=1, ior=1.52)
liquid = _hollow | inflate(0.01) | cut(box(9, 9, 9, z0=5.1)) | mat("perfume", color="#E8A44C", roughness=0.02, transmission=1, ior=1.36)
collar = revolve([(0, 6.98), (1.05, 6.98), (1.05, 7.06), (1, 7.1), (1, 7.5), (0.94, 7.56), (0, 7.56)], segs=48) | smooth(35) | mat("gold", color="#D9B26A", metallic=1, roughness=0.22)
cap = solid(3.2, 2.2, 2.6, 7.54, 0.3) | mat("lacquer", color="#17181A", roughness=0.12)
plate = box(2.4, 0.08, 1.1) | bevel(sharp, 0.02, 2) | move(0, -1.51, 3.2) | mat("gold", color="#D9B26A", metallic=1, roughness=0.22)
```

- **Glass has an inside.** A solid block of glass bends light like a paperweight. The wall is two surfaces, 7 to 8 mm apart here.
- **The liquid reaches 0.1 mm into the glass.** With a gap, the renderer sees glass, air, liquid and draws a silvery skin round the drink. With both surfaces in exactly one place it flickers with noise. `marmor lint` reports the overlap as `PART_INTERSECTION`; here it is meant.
- Refraction: glass about 1.52, water and thin perfume 1.33 to 1.36. Labels and plates touch the glass from outside.
- Marmor's preview draws glass as a plain tint without refraction. Judge it in the renderer.

## 4. Textures: Tiles and Colour

**UDIM** is one picture per square of UV space, named by number: `1001 + column + 10 * row`, ten columns at most. Marmor bakes one square at a time, so give each region its own part, bake it, then shift its UVs by whole squares:

```marmor
units("cm")
def enamel(p, c) = p | smooth(40) | smart_mat("painted_steel", color=c, wear=0.3, dirt=0.25, rust=0)
_body = revolve([(0,0), (5.2,0), (5.6,0.4), (5.6,9.4), (5.2,9.8), (5.2,10.6), (0,10.6)], segs=72) | enamel("#3E5C76")
_lid = revolve([(0,10.6), (5.7,9.9), (5.8,10), (5.8,12), (5.4,12.4), (1.2,12.8), (1.2,13.2), (1.6,13.6), (1.6,14.2), (0,14.5)], segs=72) | enamel("#C9B27C")
body = _body | unwrap(margin=0.01) | bake(resolution=512)                            # tile 1001
lid = _lid | unwrap(margin=0.01) | bake(resolution=512) | uv_warp(offset=(1, 0))     # tile 1002
texel_density()
```

Exported with `--out tin.obj --out separate.textures` this gives `baked_BaseColor.png` for the first part and `baked_2_BaseColor.png` for the second; the script in section 7 renames them to `Tin_BaseColor.1001.png` and `.1002.png`. For real work `resolution=4096` (8192 is the limit; two 4K bakes took under a minute).

- No island may cross the border of a square, and faces that the camera likes get a square of their own.
- **Colour spaces.** Only pictures of colour are colour. Base colour and emission: sRGB texture, converted to the linear working space, ACEScg in many studios. Roughness, metallic, normal, height, masks: raw data, never converted. A normal map read as sRGB lights everything from a wrong side; roughness read as sRGB looks too shiny.
- Never bake light, shadow or a film look into base colour. The usual OpenColorIO names are `sRGB - Texture` for colour, `Raw` for data, `ACEScg` for finished EXR files. Use the texture transform, not the inverse of the display: that one turns white into about 16.
- Marmor writes 8-bit sRGB PNG with normals in the OpenGL way (green up). ACEScg EXR files are made from them in the studio's own tool.

**Displacement.** `cage | bake(from=sculpt, maps=["height"])` writes a 16-bit map of what the sculpt adds to the cage along its normal. Middle grey is the cage, and the log says how far it is from black to white, `black to white 8 mm`: set the renderer's midpoint to 0.5 and its scale to that distance.

- `cage=` must reach over the deepest dent, or texels find nothing and the log says so.
- The renderer subdivides the cage first and then moves it. Bake onto the subdivided form with the cage's own UVs, `cage | subsurf(2) | bake(from=sculpt, maps=["height"], uv="keep")`, or its smoothing is counted twice.
- It needs bounds padding as large as the greatest height, or the surface is cut off.
- Some studios want 32-bit float, where zero is 0. Then deliver both meshes, `_cage` and the dense one (up to 200,000 faces a part), and they bake the pair themselves.
- Overhangs (a curled leaf, an ear) are no heights. Keep them in the mesh.

## 5. Look Development

The asset turns once in neutral light, then the light turns once round the asset, next to references that everybody can read:

```marmor
units("cm")
def matte(p, n, c) = p | mat(n, color=c, roughness=0.8)
_sweep = join_paths([(-50,-0.5), (-50,0)], [(20 + 24*sin(pi*i/24), 24 - 24*cos(pi*i/24)) for i in range(13)], [(44,60), (44.5,60), (44.5,-0.5)])
stage = extrude2d(_sweep, 0, 160) | rot(90, 0, 90) | move(-80, 0, 0) | smooth(40) | matte("backdrop", "#8A8A8A")
turntable = cyl(9, 1, segs=96, z0=0) | bevel(top_rim, 0.1, 2) | matte("table", "#767676")
asset = box(6, 6, 8, z0=0.99) | inset(top, 0.9) | extrude("inner", -6.5) | bevel("convex", 0.25, 2) | subsurf(3) | smooth() | mat("clay", color="#A9A29A", roughness=0.5)
def ball(x) = sphere(4, segs=64, rings=32) | smooth() | move(x, 0, 8)
def stand(x) = cyl(0.4, 3.9, segs=24, z0=0.2) | add(cyl(3, 0.4, segs=48, z0=0)) | move(x, 0, 0) | matte("stand", "#2A2A2A")
grey_ball = ball(-25) | mat("grey18", color="#767676", roughness=0.5)
chrome_ball = ball(-15) | mat("chrome", color="#F2F2F2", metallic=1, roughness=0.02)
stand_grey = stand(-25)
stand_chrome = stand(-15)
def patch(i, c) = box(3, 0.1, 3) | move(14.5 + 3.4*(i - 3*floor(i/3)), -0.3, 8 - 3.4*floor(i/3)) | mat(c, color=c, roughness=0.9)
board = box(10.8, 0.5, 11, z0=0) | move(17.9, 0, 0) | matte("board", "#1C1C1C")
n95 = patch(0, "#F3F3F3")
n8 = patch(1, "#C8C8C8")
n65 = patch(2, "#A0A0A0")
n5 = patch(3, "#7A7A7A")
n35 = patch(4, "#555555")
n2 = patch(5, "#343434")
```

- **Grey ball:** 18 % reflectance, linear 0.18, which is `#767676` in sRGB, roughness 0.4 to 0.6. It shows how strong the light is and where it comes from.
- **Chrome ball:** shows what stands around: the light's shape and direction. Marmor's preview has no reflections, so it looks white there.
- **Chart:** the six neutral patches of a ColorChecker. If they are not neutral in the render, a colour transform is wrong, not the asset.
- Same height, same distance and same light as the asset. Judge at the picture size of the real shot, not at the size of your window.
- Hand-over views: front, side, back, three-quarter, one close-up at the distance of the shot, one in clay without textures.

## 6. Set Dressing

```marmor
units("cm")
def look(p, n, c) = p | smooth(40) | mat(n, color=c, roughness=0.25)
_jar = revolve([(0,0), (3.6,0), (4,0.4), (4,8.6), (3.3,9.6), (3.3,10.6), (0,10.6)], segs=24) | look("glass", "#7FA39A")
  | add(revolve([(0,10.4), (3.6,10.4), (3.6,11.8), (3.4,12), (0,12)], segs=24) | look("brass", "#B08B4F"), material_mode="transfer")
_tin = revolve([(0,0), (4.4,0), (4.4,14), (4.5,14), (4.5,16), (4.3,16.2), (0,16.2)], segs=24) | look("tin", "#8C3B2E")
shelf = box(120, 24, 2, z0=-2) | array(3, (0, 0, 26)) | add(box(2.5, 24, 54, z0=-2), at=[(-60, 0, 0), (60, 0, 0)]) | bevel(sharp, 0.15, 1) | mat("wood", color="#6E5237", roughness=0.7)
def turn(i) = (0, 0, rand(0, 360, i))
inst(_jar, name="jar", at=[(-52 + 8.7*i + rand(-0.2, 0.2, i), rand(-3, 3, i + 50), 0) for i in range(13)], rot=[turn(i) for i in range(13)])
inst(_tin, name="tin", at=[(-50 + 10*i + rand(-0.3, 0.3, i), rand(-3, 3, i + 90), 26) for i in range(11)], rot=[turn(i + 20) for i in range(11)])
```

24 objects, 2 meshes. Small random turns and shifts, `rand(lo, hi, seed)`, make it look placed by hand; the seed keeps every render the same. Never let dressing overlap: spacing minus jitter stays above the diameter. Build three or four versions of what fills the frame, not of everything.

## 7. USD: Structure and Script

| Rule | Value |
|---|---|
| Units | `metersPerUnit`, written always. Missing means 0.01, centimetres. USD does **not** convert when files are combined: a 6 m tree becomes 6 cm |
| Up | `upAxis = "Y"` is usual; Marmor models in Z |
| Root | One Xform named like the asset, set as `defaultPrim`, kind `component`. A set made of components is an `assembly`, folders between them are `group` |
| Below it | `geo` and `mtl`; proxy and render versions under `geo` |
| Files | `Tin/Tin.usd`, textures beside it, relative paths only |
| Names | Letters, digits, underscore; no digit first, no spaces or hyphens: `Tin`, `LidKnob_01` |
| Smoothing | `subdivisionScheme` is `catmullClark` unless written otherwise: a plain polygon model needs `none`, or its corners melt. Cages carry no normals |
| Repeats | the same reference with `instanceable = true` |

The VFX Reference Platform fixes versions of libraries (for 2026: OpenEXR 3.4, OpenColorIO 2.5, ACES 2.0, Python 3.13), not units. Ask the studio for its unit; centimetres with Y up is the most common answer.

**Straight from Marmor:** `marmor eval tin.marmor --scene --out Tin.usdz` (one file) or `--out Tin.usda` (text, images in a folder beside it). It holds the real polygons with `subdivisionScheme = "none"`, normals, UVs, `UsdPreviewSurface` materials, parts with their pivots under `/Root` (kind `component`), copies as instances, bones and clips. Up is Z and the unit is the script's, both written into the file. That is right for layout, for finished polygon models and for a look on a phone.

**Through Blender,** when the studio wants more: subdivision cages (`catmullClark`), UDIM tiles, Y up in centimetres, the asset's name as root. `.obj` keeps quads and UVs (`.glb` is always triangles), and Blender turns it into USD without a window: `blender --background --python to_usd.py -- tin.obj separate.textures Tin publish 0`. The last number is 1 for a subdivision cage. Tested with Blender 5.1. The script puts the parts straight under the root and the materials in `_materials`; a studio with `geo` and `mtl` scopes moves them.

```python
import bpy, os, shutil, sys
from pxr import Usd, Kind
obj, maps, name, out, subdiv = sys.argv[sys.argv.index("--") + 1:]    # tin.obj separate.textures Tin publish 0
os.makedirs(f"{out}/textures", exist_ok=True)
for f in sorted(os.listdir(maps)):                          # baked_Normal.png -> Tin_Normal.1001.png, baked_2_... -> .1002
    p = f[:-4].split("_"); n = int(p[1]) if p[1].isdigit() else 1
    shutil.copy(f"{maps}/{f}", f"{out}/textures/{name}_{p[-1]}.{1000 + n}.png")
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.wm.obj_import(filepath=os.path.abspath(obj), forward_axis="Y", up_axis="Z", global_scale=0.01)   # script in cm
bpy.ops.object.transform_apply(scale=True)
mat = bpy.data.materials.new(name)
nt = mat.node_tree; bsdf = nt.nodes["Principled BSDF"]; bump = nt.nodes.new("ShaderNodeNormalMap")
for kind, space, to in (("BaseColor", "sRGB", bsdf.inputs["Base Color"]), ("Roughness", "Non-Color", bsdf.inputs["Roughness"]),
                        ("Metallic", "Non-Color", bsdf.inputs["Metallic"]), ("Normal", "Non-Color", bump.inputs["Color"])):
    path = os.path.abspath(f"{out}/textures/{name}_{kind}")
    t = nt.nodes.new("ShaderNodeTexImage"); t.image = bpy.data.images.load(path + ".1001.png")
    t.image.source = "TILED"; t.image.filepath = path + ".<UDIM>.png"; t.image.colorspace_settings.name = space
    nt.links.new(t.outputs["Color"], to)
nt.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])
for o in bpy.context.selected_objects:
    o.data.materials.clear(); o.data.materials.append(mat)
    if subdiv == "1": o.modifiers.new("Subdivision", "SUBSURF")
usd = os.path.abspath(f"{out}/{name}.usda")
bpy.ops.wm.usd_export(filepath=usd, export_subdivision="BEST_MATCH", convert_orientation=True, convert_scene_units="CENTIMETERS",
                      root_prim_path=f"/{name}")
stage = Usd.Stage.Open(usd); Usd.ModelAPI(stage.GetDefaultPrim()).SetKind(Kind.Tokens.component); stage.Save()
```

## 8. Delivery

| Program | Unit, up | Give |
|---|---|---|
| Blender | m, Z | `.obj` with Forward Y, Up Z, scale 0.01 for a script in cm; or `.glb` for a quick look |
| Houdini | m by preference, Y | USD; scale at the root where cm meets m |
| Maya | cm, Y | USD, or `.obj` from `asset \| rot(-90, 0, 0)`, since `.obj` files carry no axis |
| Unreal | cm, Z | `.glb` or USD: `marmor-engines` |
| Any of them, moving | | Clips in `.usdz` as variant set `Clip`, 24 time codes per second: `marmor-animation` |

`.obj` stores no unit, no normals, no creases and no textures: send a note with the unit, or the script above.

## Before You Publish

- [ ] Size in the report equals the real thing; feet or base at z = 0, pivot where a hand would put it down
- [ ] `WT=ok NM=0`; `features(_cage)`: quads 100 %, poles explained
- [ ] A render at the real distance (`marmor render --eye --look --fov`) and one at half of it: no straight segments on round outlines, every edge has a highlight
- [ ] `texel_density()` at least the pixels per metre of the closest shot; no island over a tile border
- [ ] One look in clay: if the shape does not read without texture, texture will not save it
- [ ] USD opened again from its final folder: size, up axis, no missing texture, corners not melted
- [ ] Names, unit, up axis, texture colour spaces and shot distance written into the hand-over note

| You see | Cause | Fix |
|---|---|---|
| Corners melted, box looks like soap | Polygons read as subdivision | `subdivisionScheme = "none"`, or hold the edges |
| 100 times too large or small | cm and m mixed | `metersPerUnit`, scale at the root |
| Dark pinched star on a smooth cap | Fan of triangles into one point | Grid of quads |
| Silver skin round a drink | Air gap to the glass | Liquid 0.1 mm into the wall |
| Colours pale or burnt | Wrong input space | Colour sRGB, data raw |
| Highlight breaks along a line | Row too close on one side only | Even rows on both sides of the edge |

## Sources

[OpenSubdiv modelling tips](https://github.com/PixarAnimationStudios/OpenSubdiv/blob/release/documentation/mod_notes.rst) and [creases](https://github.com/PixarAnimationStudios/OpenSubdiv/blob/release/documentation/subdivision_surfaces.rst) · OpenUSD [units](https://openusd.org/release/api/group___usd_geom_linear_units__group.html), [meshes](https://openusd.org/release/api/class_usd_geom_mesh.html), [preview surface, UDIM](https://openusd.org/release/spec_usdpreviewsurface.html) · [USD asset structure guidelines](https://github.com/usd-wg/assets/blob/main/docs/asset-structure-guidelines.md) · [Units when composing, NVIDIA](https://docs.omniverse.nvidia.com/usd/latest/learn-openusd/independent/units.html) · [ALab documentation](https://digitalproductionexamplelibrary.github.io/ALab/documentation) · [UDIM numbers, Blender manual](https://docs.blender.org/manual/en/dev/modeling/meshes/uv/workflows/udims.html) · [ACEScg](https://docs.acescentral.com/encodings/acescg/), [texture transform, ACEScentral](https://community.acescentral.com/t/aces-1-3-how-to-use-1-2-outsrgb-equivalent-as-idt-odt/4945) · [VFX Reference Platform](https://vfxplatform.com/) · [Grey and chrome balls](https://caveacademy.com/using-the-macbeth-chart-grey-and-chrome-balls-for-look-dev-and-lighting/) and [model scale, CAVE Academy](https://caveacademy.com/wiki/pipeline/vfx-pipeline/modelling-pipeline/cave-model-scale-and-world-coordinates/) · [ColorChecker values](https://en.wikipedia.org/wiki/ColorChecker) · [Displacement in Arnold](https://help.autodesk.com/cloudhelp/ENU/AR-Houdini/files/shaders/arnold_for_houdini_shaders_ah_Displacement_html.html) · [Poly Haven](https://docs.polyhaven.com/technical-standards/models) and [NVIDIA texture densities](https://docs.omniverse.nvidia.com/simready/latest/simready-asset-creation/uv-best-practices.html). Bake sizes, melted corners and the USD script: tested here.
