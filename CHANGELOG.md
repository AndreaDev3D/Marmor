# Changelog

## Unreleased

- **A loaded model keeps its skeleton:** `load("animal.glb")` brings bones and weights, also those of other programs, so
  `pose()` works on it, and the export writes them again. `load(..., clips=true)` brings its movements too. Opening a
  finished model (`render`, the viewer) does both by itself. A bone of a `.glb` from Marmor also says where it ends.
- **`surface_trim(host, path, profile, dir=, limit=, tolerance=, step=, sections=)`** lays a profiled relief on a curved
  host: leaves on a goblet, a beading round a dome. It refines itself until it follows the host within the tolerance, and
  `sections=` varies width and height along the guide independently. (Contributed in pull request #14.)
- **`mat("ring", preset="gold")`** fills in the plain values of any catalogue material, or of a gem (`ruby`, `emerald`,
  `sapphire`, `amethyst`, `diamond`), without a bake. Single values can be changed and the rest stays. (Pull request #14.)

## 0.9.0 (January 2027)

Organic modelling: animals, feathers, trees, plants and rock, each sculpted as one body and baked into light game
models. Most of it was made for Hexonauta, the survival game whose models are built with Marmor.

### Animals, feathers and sculpted bodies

- **`near(LIST)`, `along(LIST)` and `side_u/side_v` read the rows of `sdf_cones`** when these have their ninth number, the
  blend. So the list that built a body paints it too, without a second list in another order.
- **`join()` accepts parts that were already flawed**, such as strongly reduced levels loaded from a file. It still refuses
  when the join itself would break a sound part, and the check of the scene reports the flawed part as before.
- **`join(..., overlap=true)`** keeps parts that reach into each other on purpose, such as the pieces of a large trunk that
  slip into each other, or the levels of a finished model loaded from a file.
- **A mesh that adapts to the shape:** `to_mesh(voxel=0.05, detail=0.01)` keeps large faces where a body is calm and takes
  small ones by itself at thin walls, edges, holes and little details, like dynamic topology in a sculpting program. One
  closed mesh, no boxes to place, no ragged edges where a wall is thinner than the voxel. Loose crumbs and bubbles of
  a few cubes, left over by relief, are dropped. Where two sheets come so close that the
  surface would cross itself, that spot is eased by itself instead of failing.
- **Very dense sculpts pass the strict check:** the self-intersection check may now work longer on a mesh with more faces, so
  a body of a million faces is checked instead of refused.
- `to_mesh(crumbs=0.03)` drops loose pieces smaller than that size, which strong relief leaves beside a body, with
  `detail` and on an even grid.
  It also fills sealed cavities with less volume than a cube of that side: the slits left between blocks of `sdf_hulls`.
- **Large cones and plates fields are several times faster:** `sdf_cones`, `sdf_plates`, `near` and `along` look up only
  the rows close to a point. A body of 3,000 cones or 13,000 plates is practical.
- **Feathers:** `feather` models one feather barb by barb, `trim_sheet(cutout=true)` now takes single pieces shorter than
  the sheet, and `feather_row` lays rows of feather cards along a wing, with an underside of their own, front vanes to the
  tip of the wing and stiff weights on the bones of the wing. New skill `marmor-feathers`.
- **Fine faces on wide animals:** `to_mesh(voxel=3, fine=(x0,y0,z0, x1,y1,z1, 1))` gives a box around the face a voxel of
  its own, in the same closed mesh. Before, wide wings used up the grid and the lips came out coarse.
- **Mouths of animals that stand:** `sdf_mouth(neck=(a, b))` ends the jaw below the head. Before, a neck or legs under the
  head turned with it. `side=(a, b)` does the same for wings beside the head.
- **Wing skin and webbed feet:** `armature(weights="capsules", web=)` shares skin that is stretched between bones by its
  distance to each of them, so that it folds evenly.
- **Whole animals:** `sdf_cones` (a body of round cones in one field), `sdf_plates` (fins, webs, back plates), `sdf_mouth`
  (a mouth that is handed over shut and opens with the bone `jaw`), `eyelids` and `eyelid_bones` (lids that grow out of
  the head and shut without touching the eyeball), and `armature(weights="capsules")` for bodies much thicker than their
  legs. New skill `marmor-animals`.
- **Hidden seams:** `hide_seams(toward=(x,y,z))` on teeth, horns, claws and hoses. `bake` and `game_ready` then open each
  piece with one cut on the side that looks to that point, on every level of detail, instead of laying it out in flat
  patches with seams all around. `hide_seams(expr=)` says by a formula where nobody looks.
- **Bigger models:** a part may have 1,000,000 faces (200,000 before; unchanged in the browser).
- **Small files for faces:** a shape key that moves a few points is written to the `.glb` with those points only (sparse
  accessors, as Blender's own exporter does). The keys of a head with 35 of them on 4 levels take 2.3 MB instead of
  37 MB. Nothing is rounded; Blender, three.js and Unity's glTFast read them.
- **A skill for hair, and what a hero character taught:** `marmor skills hair` covers hair cards, brows and lashes. The
  skills for characters, faces, hard surfaces, texturing, engines, props and vehicles have the lessons of a rigged
  astronaut with a face, a two-handed tool, a cargo drone and a hover quad, all tried in Unity: cloth folds and tailored
  UVs, pouches and hoses on bones of their own, a Humanoid avatar straight from the file, and textures as files.

### Plants, trees and rock

- **Broken rock, rubble and masonry as relief:** `facets(u, v, LIST)` in formulas shows a list of bodies with flat faces from
  the front, each the lowest of its own planes; `facet_id` gives every body a number for its own tint. With periods the
  whole list repeats, for `tile_sheet`. A grid keeps hundreds of bodies quick.
- **Patterns that follow a limb:** `side_u(LIST)` and `side_v(LIST)` in formulas tell where a point lies around the nearest
  limb. Together with `along(LIST)` bark, fur and fibres run lengthwise on roots and branches that go any way.
- **Detail maps for very large models:** `uv_along(LIMBS, size=2, map="detail")` lays a second UV map round and along trunks,
  branches and tails, closed round every limb. `detail_layer(color=, normal=, surface=, over="green")` shows small repeating
  pictures over the baked textures in photos, as an engine's detail maps do. With `patch="#RRGGBB"` a layer lies on top, like
  moss or snow: sharp ragged edge, raised rim, thin shadow beside it.
- **Patterns that are not cells:** the formula functions `ridges(u, v, ...)` (ridges that fork, join and run out, for bark,
  wrinkles and ripples) and `tiled(u, v, ...)` (noise). Both repeat without a seam after a given length, so that they can be
  bent, multiplied and added in a `tile_sheet`.
- **Bodies with flat faces:** `sdf_hulls([[corners], ...], round=)` is a field of convex blocks with round edges: broken
  stone, ice, crystals, cut blocks. They melt into each other and into `sdf_cones`, and adapt like those.
- **Large cut-out sheets count as cards:** wide leaves, sails and fans may have up to 256 triangles each in `game_ready`.
- **A way that runs on along a limb:** rows of ten numbers in `near` and `along`, `(x0,y0,z0, x1,y1,z1, r0,r1, way0,way1)`,
  give each piece its start and end on the whole limb. Rings and stripes no longer begin again at every joint.
- **Plants, far away:** `billboard(sides=3)` takes upright pictures of a tree, a bush or a tuft of grass and crosses them:
  6 triangles that hold the shade of the plant and keep its wind weights. `trim_sheet(cutout=true)` counts both sides of a
  leaf now, crossing cards are no mistake any more, and `join([...])` puts many open sheets together. New skill
  `marmor-plants`.
- **Longer scripts:** up to 65,536 calls of own functions (`def`) in one script, for generated plants and rocks.

### Models for games

- **Light far levels for bundles of thin stems:** a mushroom group or a reed clump of many closed little bodies now reaches
  its budget. Stems keep their volume while they lose triangles, and where hundreds are too many, the smallest go first.
- **`near_only` and `near_levels` in `game_ready`:** thorns, screws and berries stay out of the far levels. Hundreds of them
  could not be simplified and kept every level heavy.
- **`focus=` takes patterns** in `bake()` and `game_ready()`: `focus=["gauge_*"]` means every part whose name begins so.
- **A calm shape for the simple mesh:** `game_ready(stand_in=[("slab", "slab_plain")])` makes the levels from a part without
  cracks and pores, and bakes the detailed part onto them. A cracked slab keeps a clean outline with 200 triangles.
- **Light far levels for lattices:** the levels after the first close the smallest openings of a part, and cut its thinnest
  bars, when its many holes keep it far above its share of the triangles. Before, a thorn bush with 120 openings stopped
  at 4,700 triangles in every level. The part stays closed and in one piece. Frames and walls with fewer than
  eight openings are left alone.
- **Soft shading for soft bodies:** `game_ready` shades the levels of a body without sharp edges softly. Before, rows of
  hard edges showed on the coarse levels of limbs and stones.
- **More triangles where they count, inside one part:** `attr("detail", expr="2.5 if y < -4 else 1")` tells `game_ready` how
  many times smaller the triangles stay there: the beak or the face of an animal that is one body.
- **`focus_tris` in `game_ready`:** the parts in `focus` get more triangles, not only more pixels: round eyes on a big
  animal.
- **`join_fixed=true` in `game_ready`:** what hangs on a moving part by a `"fixed"` joint (the handle on a door, the pads on
  a lift) becomes one mesh with it, on every level, instead of a draw call of its own.
- **Characters in pieces:** `game_ready(groups=[("head", ["head_*"], 2048), ("helmet", ["helmet_*"], 512, 0.1)])` gives
  each group its own mesh, levels, textures and shape keys on one shared skeleton, so that an engine can hide the helmet
  or swap the gear. What comes off leaves no shade on the rest. See
  [Baking and game-ready assets](docs/reference/language-and-formats.md#baking-and-game-ready-assets).
- **Hair as cards in `game_ready(groups=...)`:** see-through sheets of one group that wear the same material become one
  mesh for each level, also where they cross, instead of a draw call for each part. Lower levels leave out whole cards,
  first where many lie on each other, and widen the ones beside a bare place. A visor or a cornea keeps a mesh of its own, and without `groups`
  nothing changes.
- **Unity gets no sheen:** `game_ready(engine="unity")` leaves out `KHR_materials_sheen` and its images, which glTFast
  loads but does not show, and `unity.textures` has no sheen file any more. Other engines get it as before.

### Textures, UVs and baking

- **Fewer, larger pieces in a baked texture:** `bake` and `game_ready` join smooth neighbouring UV pieces that open flat, when a
  part has 48 or more. Borders between narrow strips no longer eat a third of the picture of a tree or an animal. A limb
  opens whole, with one long cut, and the borders between pieces are straightened.
- **Fuller packing:** `bake` and `game_ready` turn pieces by all four quarter turns and try several orders before they
  settle for one. A plant with five legs went from 43 % to 56 % of the picture in use, with 154 pieces instead of 980.
- **Bent limbs use the whole texture:** `bake` and `game_ready` lay long bent pieces of the surface straight before they
  pack them. The arms of a tree or a tentacle no longer lie as arcs with empty space around them.
- **Seams, zips and welds that bend:** `uv_trim("sheet", "strip", along="grid")` runs a strip along a ribbon of quads,
  whichever way it goes, at its real size. A small sharp piece that repeats replaces a huge texture. See the environments
  skill, section 3.
- **Triangles without width no longer blur a texture:** one of them could be laid out kilometres long, and the rest of the
  model shared a few pixels. The size of a texture island is now limited by the length of its edges.
- **Fuller textures (your baked images change):** the islands of a new atlas are laid out by their outline instead of
  the box around them, so bent hoses nest and small pieces fill the gaps. Real models use 54 to 62 % of the image
  instead of 20 to 37 %, which gives them about 1.3 times as many texels per metre; a motorcycle of 5,800 thin pieces
  uses 34 % instead of 21 %. The paint takes a second pair of samples only where the first two differ, so most bakes
  take about as long as before (up to 15 % more). A model of many thin strips fills far more of its image than before
  (39 % instead of 16 %) and takes longer for it (46 % more); a wider `padding=` covers less and goes back
  to the old time. `padding=` is now the gap between two islands, as the manual says; it
  was twice that. The default gap is 1/256 of the side: 8 px at 2048, where it was 17. That keeps neighbours apart in
  the smaller images down to 40 % of the size, about as far as each level of detail is used. More islands than an
  image can hold are refused at once.
- **Your own UVs stay:** a part whose UVs come from a UV op or a loaded file keeps that layout in a bake of the whole
  scene and in `game_ready()`, where every part used to be unwrapped again. Alone in its group it keeps every texel of
  the texture it already has, and its lower levels wear the same images: the simplifier holds the UV seams. A level too
  light to hold them gets a texture of its own. Beside other parts the layout is packed as one block. The log says
  `own UVs kept` or why not; `uv="unwrap"` is the old way.
- **`uv_rectify(faces=, region=)` for tailored parts:** a sleeve, a trouser leg or a strap that is one grid of quads
  between its seams becomes a straight rectangle that fills the region you give it. No quad's skew spreads, as it does
  from the active quad of `follow_active_quads`.
- **Loose parts leave no black patch:** `ao_alone=["armour_pad_*", "belt_pouch_*"]` in `bake()` and `game_ready()`
  names parts that move against the rest, such as shoulder pads on a sleeve. They shade only themselves.
- **Shade in several poses:** `ao_pose=["rest", "bend:1"]` in `bake()` and `game_ready()` measures each pose and
  keeps the lightest value, so shade stays only where it is dark in all of them: no black patch under a strap that
  slides, none in the hollow of the knee. `"rest"` is the model as it stands; one pose works as before.
- **Patterns along a tube:** `paint(pattern="weave", mapping="along", scale=0.002)` has one real size round and along,
  and closes round the tube. `scale=(u, v)` sets both by hand with `mapping="uv"`.
- **Paint on glass:** dust on a visor, mud on a windscreen or a sticker on a pane was lost in `bake()` and
  `game_ready()` without a word. Painted see-through faces get a texture set of their own now, with the opacity in the
  alpha channel: paint hides what lies behind it as far as it covers it. `smart_mat("glass", dirt=0.4)` works too.
  See-through parts without paint come out as before.
- **A stroke that misses is a warning:** `paint(stroke=...)` that runs under or over the surface, as after sculpting,
  only looked weak. One warning for each part names the layers where less than half of the paint shows on more than half
  of the points, and how far away they are; `snap=true` helps. Strokes laid at several depths, one of which hits, are fine.

### Pictures and files

- **Pictures of baked models without false edges:** `render` reads a relief image (normal map) in the blended directions it
  was baked in, as game engines do. Before, the borders of the texture layout showed as edges on smooth skin.
- **`load("model.gltf")`** and `render model.gltf` read a `.gltf` with its files beside it, as they read a `.glb`. Files
  outside its own folder are refused.
- **Several cameras in one call:** `render --eye … --look … --eye … --look …` gives one sheet of pictures.
- **`"continuous"` joints** are understood as joints that turn without an end.
- **Photos outdoors keep their sky:** `photo` treated a camera among trees as one in a room and hid the light of the sky.
  A room now needs a ceiling above the camera.
- **A mirrored part keeps its shading:** `scale(-1, 1, 1)`, and `transform()` with a negative scale, left the normals
  that `bevel`, `smooth(weighted=true)` and others store as they were, so half of the triangles were lit from behind
  and baked black. They are mirrored now, and seams and sharp marks stay too.
- **`.gltf` with separate files:** `--out model.gltf` writes `model.gltf`, `model.bin` and `Textures/<image name>.png`,
  the same model as the `.glb`. Unity's glTFast keeps images inside a `.glb` uncompressed; as files they go through
  Unity's own importer, with BC7 and *Max Size*. Native program and `marmor-mcp` only.
- **A loaded `.glb` looks as it does in its file:** `load()` ignored the normals in it and shaded with 30 degrees, so a
  soft part came back with hard dark triangles. It keeps them now, as Blender does. It also takes files of up to 256 MB
  (32 MB before), and files (`.stl` too) whose shells lie in each other or side by side when Marmor wrote them. Bones do not count
  against the limit of parts any more, so eight rigged heads in one file open.
- **Look at a finished model:** `marmor render crate.glb --out look.png` works without a script, and so do `eval`,
  `draw` and `lint`, which know the parts of the file by their names. `load()` reads only the full level of a game
  asset, where all levels used to lie in each other, and `parts=["head_*"]` chooses by name. A model with several
  4096 px textures is no longer white in parts: eight images of that size are read, it was two, the colours first.
- **No light slivers in previews:** a quad that is not flat is drawn as two triangles. Where a surface turns away from
  the camera one of them can still face it, but it was left out with the quad's normal, and the background showed
  through a closed mesh. Each triangle now speaks for itself.
- **Files name the version that wrote them:** `.glb`, `.obj`, `.mtl`, `.stl` and `.step` said "marmor-core 0.4" in
  every release since. They say "Marmor" and the real version now.

### Scripts, formulas and reports

- `hypot(a, b[, c])` also works in `vcolor`, `set_position` and plain expressions, as it does in paint formulas.
- **Cutting planes between separate bodies:** `knife` no longer fails when its plane passes between two bodies of one part;
  it leaves them uncut.
- **Formulas:** `paint(expr="...")` paints by a formula of the place, and `sdf_displace(expr=)` understands the same
  language: named steps, lists of the script (`sum(... for a, b in LIST)`, `table`, `near`, `strokes`), fields
  (`at(head)`), scales (`cells`) and noise. What several layers ask for at one point is worked out once.
- **`smoothstep(from, to, v)` in shape formulas too** (`set_position`, `attr`, radii), with the order of a paint formula.
- **Correction in the reference:** `noise(x, y, z)` in formulas goes from 0 to 1 with a mean of 0.5.
- **`clearance(a, b)` knows contact from overlap:** parts that lie flush say `CONTACT` with a distance of 0 and the
  place. `INTERSECTING` now means that they share room, by more than 1/10,000 of their size.
- **Lists of parts:** `add([a, b, c])` and `a | cut([b, c])` take a list, also from a comprehension. A part that only
  fits once its neighbours are there waits for them, and an error names the item of the list.
- **Plates that lie on a face join, also with a rounding error between them:** a gap of 0.0000001 to 0.00002 of the
  size made `add` refuse one such plate in four, or left it as a loose piece. It is closed now. Real gaps stay.
- **Many clearances at once:** `clearance("wing_*", "hull")` takes names with `*`, or lists of them, and answers with a
  table. Overlaps show their depth, there and in the lint, which lists the deepest first. `touching("mount_*", "hull")`
  tells the lint that parts sink into each other on purpose. `clearance_sweep("door", "hull_*")` turns or slides a
  jointed part through its limits, with what hangs on it, and says how near it comes and where, or where it touches.
- **Small things:** `join([a, b, c])` takes a list, and `add([a, b], c)` a list and one more part. `revolve` says when an
  open ring profile became a solid disc. `set_normals_from_faces` and its sisters count the normals that changed, and say
  why when none did. `game_ready(collision_tris=300)` limits the collision shape.
  `load()` takes back a file of Marmor's own that holds an open skin, such as a grip pad. A full coat with
  `blend="multiply"` straight on a `mat()` counted twice. `add` says when the added part loses its paint. `intersect` and `cut` no longer claim an overlap that is not there when
  one part stands in the opening of a U-shaped one. `fill_slits` in a reference fit closes narrow slits and leaves real
  openings. A key that passes the limit of a joint by up to 1 % (or 0.1 degrees) is set to the limit, with a warning.
  `--eye` says when the camera seems to count in another unit than the model.
  The "bevel clamped" warning names the part and the line. A script may call its macros 16,384 times
  (2,048 before). Glowing parts show their colour in previews instead of white. "The result passes through itself" says
  where, also for `set_position`, `pose` and `shape_mix`. Formulas have `round(x)` (half away from zero) and `sign(x)`,
  and an unknown function in a formula lists the functions that work there instead of 200 modelling ops.
- **What new agents stumble over** (found in 18 whole sessions, see the
  [benchmark report](docs/EXTENDED_BENCHMARK_REPORT.md#6-whole-agent-sessions-bpy-and-marmor-080-28-december-2026)):
  `//` starts a comment, also between two lines of a pipe. Lists have Python's slices (`points[1:-1]`, `points[::-1]`).
  A look after the copies works: `inst(...) | mat(...) | smooth()`. A chain link whose straight sides are all but gone
  builds. `--help` after a command prints the help, and `marmor spec --topic revolve` explains one operation.
- **`tris=` in the first line of every report:** the triangles an engine draws, copies included, without lower levels
  and collision shapes.
- **A material is defined once:** `mat("steel")` uses the `mat("steel", color=...)` from earlier in the script, or the
  material of that name in the scene. It made a second, pale grey material of the same name before, without a word.
  `steel = mat("steel", color=...)` defines one on a line of its own, for `part | steel`.
- **Lists of parts in a pipe:** `feet = [box(...) for x in xs] | bevel(0.01) | steel` makes one part of the list. A list of
  parts with a name that the script does not use again becomes a part too; it was left out of the scene without a word.
- **Brackets that hold nothing can go:** `part | smooth`, and `part | cream` for your own `def cream(p) = ...`.
- **Shorter reports:** from 13 parts on, the line of face tags and the list of new parts are left out, and `marmor render`
  and `draw` say only what is wrong. That is about 60 % less to read for a model of 46 parts.
- **`FLOATING_PART`:** a build of a whole scene says when a piece touches nothing, what is nearest, and the move that
  seats it. Pins with clearance, chain links, jointed parts and objects of their own are left out.
- **The critique that comes with a build is short:** four findings of each kind and a count of the rest. A throne of
  overlapping parts printed 60 lines at every step. `marmor lint` and `inspect({lint: true})` still list them all.

## 0.8.0 (December 2026)

Models move, talk and are photographed: animation clips, faces, 146 materials, path-traced pictures and
films, USD files, builds about three times as fast, and twenty topic skills.

- **USD export:** `.usdz` and `.usda` work wherever `.glb` does: parts with their pivots and joints, the real
  polygons, all UV maps, materials with their images, levels of detail as a variant set, the
  collision shape and bones with weights. See [USD](docs/reference/language-and-formats.md#usd).
- **Old scripts keep working:** a macro of yours (`def soot(...)`) wins over an operation of the same name that
  Marmor learned later, with a note in the log.
- **Animation clips:** `animate("open", "door", [(0, 0), (1.2, 80)])` moves a part on its joint, and
  `turn=`, `move=` and `scale=` move a bone. Several clips fit in one `.glb` or USD file, `loop=true` closes
  a clip cleanly, and `game_ready()` keeps them. The view `iso@open:0.8` shows a pose and `iso@open` four
  moments of the clip. See [Animation clips](docs/reference/language-and-formats.md#animation-clips).
- **Faces that move:** `animate("talk", "jawOpen", shape=[(0, 0), (0.2, 0.6), (0.5, 0)])` blends a shape key over
  time, on every part that has it. `.glb` files now hold the normals of each key too, so light follows the new
  shape; USD files hold the keys as blend shapes; and `game_ready()`, which used to drop them without a word,
  keeps them on every level.
- **Fewer triangles that still move well:** `game_ready()` simplifies a part with every shape key at full, its
  joints bent and its clips in view, so edges stay where it bends and no lip or eyelid tears. A plain arm of 90
  triangles, bent by 100 degrees, keeps 86 % of its volume instead of 52 %. A part that has to keep more
  triangles than asked now stays closer to the target, too.
- **Shade with the mouth or the door open:** `bake(ao_pose="open:0.5")`, also in `game_ready()`, measures
  occlusion at a moment of a clip or with a shape key, so what opens is not black inside.
  `pose(..., contact=true)` allows skin to press on skin.
- **Clips through your camera:** `--eye`, `--look` and `--scale` pictures show the moment that `--view iso@walk:0.4`
  names, and a `.gif` films the clip from there in any format, such as 1280x720.
- **Sockets:** `socket("muzzle", at=..., facing=..., part=...)` names a point where a game hangs a flash, a light
  or a hand. It is an empty node in `.glb` and USD, follows a part or a bone, and `game_ready()` keeps it.
  `| attach("rail")` mounts a part on one. See [Sockets](docs/reference/language-and-formats.md#sockets).
- **See the rig:** the view `iso+rig` draws bones, joint axes with their travel, and sockets over the picture,
  also in the pose of a clip (`right+rig@open:0.4`).
- **Films:** write a picture to a `.gif` file and it moves: `--view right@walk` plays the clip, plain `iso` turns
  the model once. It works with `+photo`, `+wire` and `+clay`, over MCP and in JavaScript, and needs no other
  program. See [Films](docs/reference/language-and-formats.md#films).
- **Three times as fast:** four textured game assets that took 86 to 132 s to build now take 27 to 42 s on a
  six-core PC, with the same geometry. Rays go through a wider tree, noise is remembered from one texel to the
  next, edge wear and dirt look up only the edges near them, booleans and checks skip what a step
  did not change, and more of the work runs on every core.
- **Faster lint:** checking a car of 197 parts for contacts, gaps and overlaps took 3.9 s and takes 0.12 s, with the same
  findings.
- **No bake twice:** finished bakes are kept on disk, so the same script for another view, another file or with a
  change elsewhere takes them from there. `marmor cache` shows the size, `--no-cache` or `MARMOR_CACHE=off`
  goes without. See [Kept bakes](docs/reference/cli.md#kept-bakes).
- **Where the time goes:** `marmor eval --timings` lists the slowest lines and operations of a script.
- **146 smart materials instead of 24:** metals from gunmetal to damascus steel, stone, ground, walls and
  floors, wood, cloth, plastics, paper, glass and liquids, skin and scales, science fiction, lamps and
  screens. All of them photographed on the Marmor cube, our logo as a model:
  [`docs/reference/materials.md`](docs/reference/materials.md); as text:
  `marmor spec --topic materials_list`.
- **New settings for all of them:** `age=0..1` moves all weathering at once, `color2=` changes the second
  colour, `scale="real"` keeps bricks, grain and weave at the size they have in life, `grain="x"` turns
  wood and brushing, `detail=` and `variation=` set the strength of relief and blotches, `wet=` soaks it.
- **Twelve effects for any material:** `wet`, `snow`, `frost`, `moss`, `mud`, `stains`, `oil`, `soot`, `peel`,
  `sun_fade`, `smudges` and `cracks`.
- **Photographs:** `--view iso+photo` takes a path-traced picture without a graphics card: real
  reflections, glass that bends and tints, soft shadows, lamps that light the scene. Six lights
  (`+light=studio|soft|dark|sun|sunset|overcast`), `+exposure=`, `+photo=256` for finer ones, `--fstop` for
  a shallow focus, transparent backgrounds, and `+wire` or `+clay` on top. The same script gives the same
  picture on every computer.
- **Light effects of materials:** `mat()` takes `sheen`, `anisotropy`, `iridescence`, `thickness` with
  `attenuation_color`, `specular` and `dispersion`. They go into the `.glb` as Khronos extensions, survive a
  bake, and are read back.
- **More to paint with:** layers can `blend=` (multiply, screen, overlay, add), `flatten=` the relief below and
  carry a `clearcoat=`. New masks `stones`, `pebbles`, `rings` and `bands`, fourteen new patterns (herringbone,
  scales, shingles, twill, knit, knurl, rubble, leaves and more), and `pick=` for single tiles.
- **Twelve new skills:** hard surface, vehicles, weapons and props, characters, faces, materials, rendering, animation,
  modular kits, film assets, engines and performance, with sizes and budgets from published sources and tested
  recipes.
- **Lists and conditions as in Python:** `for x, y in points`, `enumerate`, `zip`, `reversed`, several `for`
  and `if` in one list, `points[i]`, `a if x > 0 else b`, `%`, `//` and `**`; and `+` joins lists, so
  `[(0,0), (1,0)] + [(cos(pi*i/8), sin(pi*i/8)) for i in range(9)]` makes one outline.
- **`game_ready(engine="unreal")`**, `"godot"`, `"unity"`, `"three"` or `"roblox"`: collision shapes get the names
  that engine reads on import (`UCX_..._01`, `..._convcolonly`), one mesh per hull where it wants that.
- **`--draft`** (`draft: true` over MCP and in JavaScript) bakes every texture at 512 px or less with quick shadows,
  so a trial run of a finished script takes seconds. The script stays as it is.
- **Displacement maps:** `bake(from=high, maps=["height"])` writes 16 bits and holds what the high model adds, not
  only painted relief. Middle grey is the surface; the log gives the distance from black to white for the
  renderer's scale. It was 8 bits, stretched to its own range.
- **Hand-laid cages:** `polyhedron(points, faces, tags=, weights=)` builds a mesh from its points and
  faces, with named faces and bone weights, for characters whose edge loops are planned.
- **Rigged game assets:** `game_ready()` keeps the bones and weights of a character on every level of
  detail, and the `.glb` holds one skeleton that all levels and all parts share. Before, the levels
  came out without bones.
- **Soft colour changes:** `paint(..., mask="noise", softness=0.5)` fades the noise gradually, for skin,
  shell and rock. The fixed narrow edge looked like camouflage at full texture size.
- **Paint strokes that lie on the surface:** `paint(..., stroke=, snap=true)` lays the points of a stroke, and
  the stretches between them, on the part. A crack or a stripe no longer breaks up where the surface is
  rounder than the list of points.
- **Faster bakes with many strokes:** strokes far from a texel are ruled out at once. A creature's skin with
  18 stroke layers took 67 s where it took 111 s, with the same bytes.

### Changed

- The pattern `tread` has shorter bars that no longer touch, as on real tread plate.
- Cuts with many tools in one list: 256 holes in a plate take 0.6 s, a sixth of the time; 64 round holes a third.

### Fixed

- **Every piece keeps its shading in a boolean:** `flat()` and `smooth()` count for a whole part, and in `add`,
  `cut` and `intersect` the first piece decided for all, so a faceted guard welded to a round tube turned
  smooth. Edges that only one of the pieces shows as creases are now marked sharp in the result.
- **`imprint` on lofts and hulls** could stop with "could not cut the part cleanly" where two faces shared a
  straight run of three points, such as a second outline across an earlier one. It cuts them now.
- **Joining along nearly straight edges** could leave a sliver that touched the part in one point only, so two good
  solids gave `WT=BAD`: a chain's link plates on their band, for example. They join cleanly now.
- **Flat tops after rounding the upright edges:** `bevel(vertical, ...)` on a plate leaned the normals at the corners of its
  top by up to 63 degrees, in every export: gradients in engines, dark patches in photographs. The top is flat now, and a
  bevel no longer leans towards the face where it ends, as in Blender.
- **Bevels on plates and prisms keep names and materials:** `bevel(vertical)`, `bevel(top_rim)` and `bevel(bottom_rim)` gave every
  face the first material and the name `bevel`. Old faces keep theirs, and the new ones take the material beside them.
- **Bones of a part with a pivot:** the `.glb` placed the skeleton off by the pivot, so the part bent about
  the wrong points.
- **Two holes above each other:** `extrude2d(holes=)` could join a hole to the wrong side of an earlier
  bridge and leave crossed triangles. It now takes 512 holes instead of 32.
- **`game_ready` on parts with holes and bevels:** neighbouring faces could cut the same diagonal, which
  doubled an edge. Lower levels that would pass through themselves get a few more triangles.
- **Previews of several parts** gave every part the smoothing of the first and lost edited normals and vertex
  colours; each part now looks as it does alone and in the `.glb`.
- **`bevel(top_rim)` on leaning walls** (a tapered loft, a rim already bevelled) did nothing, silently.
- **Grooves that leave the part over a small rounded rim** run straight out. They followed the rounding, which
  folded the cutter or left a skin over the groove.
- **`join` beside a closed cavity** was refused as an overlap.
- **`.glb`: equal parts share a mesh only when they are equal.** Two parts of the same shape with different
  normals or sharp edges got the shading of the first. Copies of another size now keep their own mesh, so
  every node has scale 1, as engines want it for physics.
- **The npm program on Windows** could end with a crash message and code 127 after a script error; it ends with 1,
  or 3 for a part that is not closed under `--strict`.
- **`axis=`** says so when it is not `"x"`, `"y"` or `"z"`; it took anything for `"z"`.
- **Edge wear on small parts:** a face counted as a narrow, fully worn chamfer when it was narrower than
  the widest paint effect anywhere in the model (often `dirt`), so bolts, rails and grips came out
  covered in pale chips. Each layer now measures faces against its own width.
- **Parts that hang over others in a bake:** `bake(from=)` and `game_ready()` painted a cuff, a strap or a hem
  onto the surface under it when the gap was small. Each point of the detailed model now goes to the
  surface it is nearest to.
- **Open shells in game assets:** the lower levels of a model with open surfaces (armour plates, leaves)
  were reported as broken solids. They stay surfaces now.
- **A bevel on a part a million times longer than its width** could overflow a counter and run for ever; it
  now takes the general way.

## 0.7.0 (December 2026)

Large buildings stay sharp up close, organic models are sculpted and baked, and agents get a
catalogue of nine skills.

- **Skills for AI agents:** the single `SKILL.md` is now a core skill plus eight topics in
  [`skills/`](skills): modeling, organic shapes, working from a reference picture, topology, UVs and custom
  textures, texturing, environments and game assets. `marmor skills` lists them, prints one or
  copies all to where agents look (`--install`), in the native program and in npm. The repository
  is also a Claude Code plugin marketplace. Every recipe in the skills is tested.
- **Large surfaces that stay sharp up close:** `tile_sheet()` and `trim_sheet()` bake a material
  or a set of strips once and `uv_tile()` / `uv_trim()` repeat them at their real size, so a wall
  of 20 m is as sharp as a crate. `game_ready()` keeps those parts out of the atlas and stores
  each sheet once. See
  [Tiles, trim sheets and texel density](docs/reference/language-and-formats.md#tiles-trim-sheets-and-texel-density).
- **Shadows for large models:** `game_ready()` bakes the ambient occlusion of a model with
  repeating textures into one small map on a second UV set (`occlusionTexture.texCoord = 1`), so
  its corners and contacts are dark while its walls stay sharp. The set has no overlaps, so an
  engine can bake its light on it too. `ao_map=false` leaves it out.
- **Texel density:** `texel_density()` reports pixels per metre for every part and the distance
  from which it looks sharp; `texel_density(512)` in a pipe sets it.
- **Your own textures:** `uv_fit()` puts a picture, or a rectangle of it in pixels, on chosen faces
  the right way up and undistorted; `mat(..., shared=true)` keeps it out of the bake.
- **Overlay pictures:** add `+wire` to any view (`iso+wire`) for the mesh over the finished
  render, `+tris` for the triangles an engine draws, `+clay`, or `+density` for a colour map of
  texture sharpness. `marmor render --eye X,Y,Z --look X,Y,Z` takes a first-person picture, and
  `--mode blur` colours what would look blurred from there.
- **Organic shapes:** a distance field turns into a smooth mesh without grid marks, and faster.
  Sculpt strokes only touch what lies under the brush, and `stroke=[[...], [...]]` takes many
  strokes in one call. The paint masks `crevices` and `ridges` find the grooves and raised lines
  of a sculpt (`width=`), and `stretch=(x, y, z)` draws noise out along a limb.
- `sheet(..., uv=true)` gives a leaf or petal its own UVs, and `mapping="uv"` paints on them.
- **Flat plates stay flat in game assets:** `game_ready()` weights its shading by face area at
  every level. Before, it replaced the shading of the model, and a plate with a small bevel looked
  slightly puffy or creased.
- `game_ready()`: automatic lower levels keep parts that would lose their shape, such as plain
  walls; flat parts no longer stop `collision="convex_parts"`; textures are compressed on all
  cores.
- A bake makes new UVs when a remesh has left the old ones in scraps, and a remesh warns when it
  breaks up an image texture.
- `load()` keeps the UVs of a `.glb` without images and of an `.obj`, so a texture that comes as a
  separate file goes where it was painted.
- Joining or cutting a part no longer stretches the texture on the flat faces next to the join.
  This also corrects the default UV map, so untextured models can export slightly different UVs
  there; their shape is unchanged.
- Two unnamed `inst` copies of the same part no longer replace each other.

## 0.6.0 (December 2026)

Marmor can now paint a model, bake its textures and turn it into a game asset, in one script and
without Blender or a GPU.

- `mat()` takes image textures: colour, opacity, normal, roughness, metallic, AO / ORM, emissive
  and clearcoat maps, with alpha modes and UV placement. `.glb` and `.blend` embed them, `load()`
  reads them back from a `.glb`, and the preview shows them. See
  [Image textures](docs/reference/language-and-formats.md#image-textures).
- **Painting:** 24 ready materials with `smart_mat()`, weathering (`edge_wear`, `dirt`, `dust`,
  `rust`, `scratches`), your own layers with `paint()`, and signs and lettering with `decal()`,
  `text_decal()` and `serial()`. Paint needs no UVs and follows later edits. See
  [Painting](docs/reference/language-and-formats.md#painting).
- **Baking:** `bake()` turns paint and shape into one texture set for a part or the whole scene,
  and `bake(from=high)` carries detail onto a simpler model. `mesh_maps()` shows curvature,
  occlusion and other maps.
- **Game-ready assets:** `game_ready()` makes LODs with their own textures and a collision shape
  within a triangle budget. See
  [Baking and game-ready assets](docs/reference/language-and-formats.md#baking-and-game-ready-assets).
- `game_ready()` keeps moving parts on their pivots under one node named after the asset, and its
  collision shape covers only what stands still.
- Moving parts have LODs too, which follow their part and share each level's textures. In the
  `.glb` a moving part is an empty node on its pivot that holds `wheel_LOD0`, `wheel_LOD1`, ....
- Joints that slide now say that their limits are metres in a `.glb`. Models built in metres
  said degrees.
- Texture files for Unity, Unreal, Godot and three.js: export to a folder such as
  `out/unity.textures` (native programs only).
- The preview gives textured parts highlights and reflections from their metal and gloss.
- `.glb` files write tangents for parts with a normal map.
- Colours can be written `"#RRGGBB"`.
- A macro whose first parameter is a part can follow a pipe: `part | worn(0.4)`.
- `bake(focus=["screen"], focus_scale=4)` gives small screens and labels more texels.
- `text_decal()` warns when the lettering runs off its face.
- The preview sorts see-through surfaces at every pixel, so a liquid in its flask has no streaks.
- Loading a `.glb` whose materials have textures now also brings in those textures and their UVs.
- A PNG that expands to more data than its size needs is refused.

## 0.5.0 (December 2026)

The first release under the name Marmor. Marmor is a modified version of
[Forma](https://github.com/wrong-nebula/sculta) 0.4.5 by wrong-nebula (the
original project is now called Sculta). See [NOTICE](NOTICE).

### The same model on every computer

The same script now gives the same `.obj` and `.glb` geometry, byte for byte,
on Windows, Linux, macOS and in WebAssembly. Before, each system's own maths
library rounded the last digit differently, and that digit could decide a
hole's edge or a whole quad layout.

### Modelling, measured against Blender 5.1

204 of the 206 features in the [comparison with Blender](docs/reference/blender-parity.md)
are complete. New since Forma 0.4.5:

- Open surfaces: `plane`, `circle`, `grid`, fill, bridge, extrude edges, `thicken`.
- A selection language, and moving, rotating or scaling a selection with falloff.
- Bevel and fillet on any edge: miters, custom profiles, weights per edge.
- Modifiers and deformers, curves, text from font files, UV unwrapping and packing.
- Quad remesh, and 32 sculpt brushes with pen pressure.
- `imprint`, `knife` and `connect` for panel lines, with `snap=` for corners that
  come close to an edge.
- `marmor fit`: compare a model with a reference drawing.

Partly done: masks and face sets, and quad remesh. Quad remesh can leave one or
two thin faces beside a hole, and on a flat plate the face count can miss the
number you asked for by up to 17%.

### Clearer failures

- A cut line is never dropped without a word: `imprint`, `connect` and `knife`
  check their result and name the line that could not be cut.
- `thicken`, `shell` and boolean errors name the place, the cause and a call that works.

### Before you upgrade from Forma 0.4.5

- The commands are now `marmor` and `marmor-mcp`, the npm package is `marmor-3d`,
  and scripts end in `.marmor`.
- Many defaults now match Blender, so an old script can produce a different shape.
  Every change, and how to get the old result where there is one, is listed under
  [Behaviour changes](docs/reference/blender-parity.md#behaviour-changes).

### Downloads

Ready-made programs for Windows, macOS (Apple silicon and Intel) and Linux are
attached to the release. Each archive holds `marmor` and `marmor-mcp`. They are
not code-signed, so Windows and macOS may ask you to confirm the first start.
