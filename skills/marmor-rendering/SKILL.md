---
name: marmor-rendering
description: Pictures that sell a model - path-traced photographs in Marmor without a graphics card, choosing light, camera, lens and distance, building a studio with your own lamps, shallow focus, transparent backgrounds, clay and wireframe shots, turntables, a full presentation set, and finding faults with a render. Use when the user asks for a render, a beauty shot, a product photo, a turntable, a portfolio or store picture, better lighting, depth of field, a cut-out, or says the preview looks flat, dark, grainy or fake.
---

# Rendering: Show What You Built

Two kinds of picture, for two questions:

| Picture | Time | Answers |
|---|---|---|
| Quick preview, `--view iso` | milliseconds | Is the shape right? Did the edit work? Use it after every step |
| Photograph, `--view iso+photo` | seconds | Does it look real? Materials, glass, metal, light. Use it when the texture is baked |

Options: `marmor spec --topic tiling` (views), the [photographs](https://github.com/AndreaDev3D/Marmor/blob/main/docs/reference/language-and-formats.md#photographs) page. In MCP the same words go into `view`, for example `view: "iso+photo+light=sun"`.

## 1. The Quick Way

```bash
marmor render model.marmor --scene --out hero.png --view iso+photo --size 1200
```

That is a clean studio picture of everything in the script. Before you change light or camera, get these right, because no light repairs them:

1. **Bevels.** Every hard edge needs one of 0.5 to 3 mm on hand-sized things. The thin bright line on an edge is what the eye reads as real.
2. **A bake with enough pixels.** The picture needs about one texel per pixel: a model that fills 1200 pixels wants `bake(resolution=2048)`.
3. **It stands on the ground.** Nothing hovers, nothing sinks in. The contact shadow shows either at once.

## 2. Light

| `+light=` | Looks like | Take it for |
|---|---|---|
| `studio` | Two soft boxes, light backdrop | The default. Most things |
| `soft` | Even light from everywhere | Catalogue pictures, white things, glass, cloth |
| `dark` | Black room, bright strips | Chrome, black objects, screens, glowing things |
| `sun` | Clear day, hard shadows | Vehicles, buildings, relief and bump: hard light from the side shows every dent |
| `sunset` | Low warm sun, blue shadows | Mood, silhouettes, vehicles |
| `overcast` | Grey sky | Honest check of colours; ruins, rocks, plants |

- **Metal and glass show their surroundings, not themselves.** If chrome looks dull, change the light, not the chrome. `studio` and `dark` have hard bright shapes to mirror; `overcast` has none.
- **Glass:** bright background, dark edges (`soft`), or dark background, bright edges (`dark`). In between it disappears.
- **Black things** are lit by their reflections alone. Use `dark` or large lamps of your own; more exposure only turns them grey.
- **White things** need shadow, not light: `studio` with `+exposure=-0.3`.
- **Relief** shows in light that grazes it. `sun` for bark, stone and mail; `soft` hides wrinkles.
- `+exposure=1` doubles the light, `-1` halves it. The curve keeps colours true up to about 231 of 255 on screen; brighter ones fade to white, as on film.

## 3. Camera

`--view iso` is a drawing: no perspective, everything the same size near and far. People believe a lens. Use the eye camera for the hero picture:

```bash
marmor render model.marmor --scene --out hero.png --mode photo --eye 1.6,-2.4,1.1 --look 0,0,0.45 --fov 16 --size 1600x1200
```

`--fov` is the angle from top to bottom of the picture. As lenses on a full-frame camera:

| Lens | `--fov` | Use |
|---|---|---|
| 24 mm | 53 | Rooms, streets, drama. Bends what is near |
| 35 mm | 38 | Rooms, a vehicle in its place |
| 50 mm | 27 | People full length, furniture |
| 85 mm | 16 | Products, heads, weapons: shapes as they are |
| 105 mm | 13 | Small things, jewellery |

- **The lens does not bend things, the distance does.** Close with a wide lens: big nose, tiny ears. For portraits and products step back and use 85 mm or longer.
- **Distance that fills the frame** = height of the object / (2 x tan(fov / 2)), then a third more for air. At `--fov 16`: 3.6 times the height, with air 4.7 times.
- **Height of the eye decides the size.** Look at a car from 1.2 m, at a table lamp from slightly above, at a giant robot from 1.6 m upwards. A toy photographed from 1.6 m looks like a toy; from its own floor it looks huge.
- **Turn it.** Three-quarter view shows three sides; straight from the front only for logos and symmetry. Put the more interesting long side towards the light.
- **Upright lines stay upright** when `--eye` and `--look` have the same height. For buildings do that and crop.
- Leave more room in front of a vehicle or a face than behind it.

**Shallow focus:** `--fstop 2.8` blurs what lies nearer or farther than the point in `--look`. It works at real sizes, so `units()` must be right: a 30 cm model shot from 1 m at 2.8 blurs strongly, a car hardly at all. Blur on something large makes it look like a miniature. For a product keep the whole object sharp (8 to 16); for a close-up of a detail 2.8.

## 4. Your Own Studio

Emissive parts are lamps. Three of them make every classic set-up, and they belong in a script of their own that loads the model, never in the asset.

| Lamp | Where | Strength |
|---|---|---|
| Key | 30 to 45 degrees to one side, above | 1 |
| Fill | 30 to 45 degrees to the other side, larger | 1/2 (friendly) to 1/8 (drama) |
| Rim | Behind, high, narrow | 1 to 2, only a line of light on the outline |

A difference of one stop is 2:1, two stops 4:1, three stops 8:1. A fill as strong as the key makes a flat picture.

```marmor
units("m")
# The thing to show: a small brass-capped flask.
body = revolve([(0,0),(0.036,0),(0.04,0.004),(0.04,0.15),(0.036,0.162),(0.024,0.17),(0.024,0.182),(0,0.182)], 96) | smooth(35) | smart_mat("leather", color="#5A2F1C", scale="real")
cap = cyl(0.026, 0.03, 96, z0=0.182) | bevel("sharp", 0.003, 3) | smooth(35) | smart_mat("worn_brass", scale="real")
# The studio: a table that runs up into a wall, and three lamps outside the picture.
_sweep = [(-0.9, 0), (0.45, 0)] + [(0.45 + 0.25*sin(pi*i/20), 0.25 - 0.25*cos(pi*i/20)) for i in range(1, 11)] + [(0.7, 1.2), (0.72, 1.2), (0.72, -0.02), (-0.9, -0.02)]
stage = extrude2d(_sweep, -0.9, 0.9) | rot(90, 0, 90) | smooth(35) | mat("paper", color="#8C8781", roughness=0.95)
key = box(0.4, 0.02, 0.5) | rot(-35, 0, -40) | move(-0.62, -0.55, 0.75) | mat("key", color="#000000", emissive="#FFF1E0", emissive_strength=14)
fill = box(0.6, 0.02, 0.7) | rot(-15, 0, 50) | move(0.8, -0.6, 0.45) | mat("fill", color="#000000", emissive="#DDE8FF", emissive_strength=2)
rim = box(0.5, 0.02, 0.06) | rot(35, 0, 10) | move(0.12, 0.4, 0.62) | mat("rim", color="#000000", emissive="#FFFFFF", emissive_strength=20)
bake(resolution=512, parts=["body", "cap"])
```

```bash
marmor render flask_studio.marmor --scene --out flask.png --mode photo+light=dark --eye 0.25,-1.05,0.32 --look 0,0,0.1 --fov 16 --size 1000x1000
```

- **Large lamp, soft shadow. Small lamp, hard shadow.** Size counts as seen from the object: move a lamp closer and its shadow softens.
- **Colour:** key slightly warm, fill slightly cool, or the other way round. Never both strongly; it looks like a stage.
- **Lamps must stay outside the picture,** so frame with `--eye`: `--view iso` fits everything in, lamps too.
- **The sweep** (table that curves into the wall) removes the horizon line. Radius about a third of its depth.
- Inside a closed room only the lamps of the script count, and the exposure adapts to them. Leave no window without glass, or the studio light comes in.

## 5. Grain and Time

- Default: 48 light paths per pixel, then a noise filter. Good for 9 pictures of 10.
- Half the grain takes four times the paths: `+photo=192` is twice as clean as 48, 768 four times.
- Raise it for glass in glass, many small lamps, shallow focus, and smeared detail in dark corners: the filter guesses where there are too few paths.
- **Compose small.** Find light and camera at `--size 400` and `+photo=16`. The large picture runs once.
- **Keep the small ones to yourself.** A client who sees a test at 300 pixels thinks that is the quality. Show the large picture, or say what the small one is for.

## 6. The Set a Client Expects

| Picture | Command |
|---|---|
| Hero, three-quarter | `--mode photo --eye ... --fov 16 --size 1600x1200` |
| Back, same light | The eye on the other side |
| Close-up of the best detail | `--fov 13`, close, `--fstop 4` |
| Clay | `--view iso+photo+clay` |
| Clay with wires | `--view iso+photo+clay+wire` |
| Four sides for the engineer | `--view quad --size 2048` |
| Triangles for the game team | `--view iso+tris` plus the counts from the report |
| Joints, bones and sockets for the animator | `--view right+rig`, or `right+rig@open:0.4` in a pose |
| Several places in one picture | `--eye A --look B --fov 30 --eye C --look D`: one sheet; what is not said again stays |
| Cut-out for a page | `--mode photo --eye ... --bg transparent`: the shadow stays, half see-through |
| Size | A picture with something everybody knows next to it: a hand, a coin, a person of 1.8 m |

- **Same camera for the pair.** Finished and clay from the same spot, so the eye can compare.
- **Wires from the model, not from the game file.** `game_ready()` cuts everything into triangles and long slivers. For a wire picture that shows how clean the shape is, photograph a copy of the script that ends in `bake()`.
- **One light for the whole set.** Changes of light between pictures look like different models.
- Show the back. If you do not, the client asks.
- **Turntable, quick:** `--view iso+photo=16 --out turn.gif` turns the model once in 5 seconds; without `+photo` it takes a second. The model turns and the light stays.
- **Turntable, best quality:** 36 pictures, the eye moving round a circle (10 degrees each), then any video program. Let the model stand still: reflections then slide as they do for a person walking round it.
- **A model that moves** shows it: a clip into a `.gif`, `--view iso@open`. Timing and more: the `marmor-animation` skill.

```bash
for i in $(seq 0 35); do
  eye=$(awk -v i=$i 'BEGIN{a=i*3.14159265/18; printf "%.4f,%.4f,1.1", 3*sin(a), -3*cos(a)}')
  marmor render model.marmor --scene --mode photo --eye $eye --look 0,0,0.45 --fov 16 --size 800x800 --out turn_$(printf %02d $i).png
done
```

Export the baked model once as `.glb` and photograph a script that only loads it: `model = load("model.glb")`. Then no picture waits for the bake.

**Two finished models in one picture share one budget:** 128 million pixels of textures for the scene. Over it, images are left out with a warning, and the model that came last turns dark and flat. A 4096 px image counts 16.8 million, so give a figure and its bike copies with smaller normal and ORM images, and read the messages of the run.

**A film that shows progress, before and after:**

- **One camera for both, picture by picture.** Bring the old model to the size and place of the new one (longest side, middle of the footprint), then a wipe between two runs of the same camera path fits exactly.
- **3 to 6 seconds per scene**, the old one alone for 1.5 s, a wipe of about 1 s, then the new one for at least 1.5 s. Under a minute in total.
- **The first picture is the thumbnail:** the best model and the headline are both there at 0 s. Most people watch without sound, so every scene carries its own line of text, at least 60 px high at 1080p, clear of the model.
- **Keep the labels true.** Write "Before", not a version number, when the old model is older than that version, and say in the text when a better drawing helped as well.
- Something should move in every scene: camera, joint or clip. A still gets a slow zoom or a change of light.
- Encode for sharing as H.264, `yuv420p`, BT.709 tags, about 45 MB for a minute of Full HD, and compare one picture of the film with its source: a wrong colour matrix darkens or tints everything a little.

**A short film of several models, photographed:**

- Six samples (`photo=6`) are clean enough for a moving picture at 1920x1080. Spend the time on more shots, not on more samples.
- First four small pictures of every shot, spread over its length. Look at them, correct the camera, and only then render all frames.
- One idea for each shot: the model moves and the camera creeps, or the model stands and the camera travels. Three to four seconds are enough.
- Big things need a start at their foot: a camera that rises from the roots to the crown shows the size, a turntable makes a tree look like a toy.
- Write numbered pictures (`0000.png`) and skip those that exist. A stopped render then goes on where it was.
- A picture looks better alive than in its rest pose: bend neck and limbs, open the mouth a little, close the eyes once.
- Show how it was made in one place: the same camera for net, clay and paint, wiped over each other.

## 7. A Render as a Fault Finder

| You see | It is | Fix |
|---|---|---|
| Edges look cut out of paper | No bevels | `bevel(..., 2)` |
| Dark smudges on flat faces | Bent shading | `smooth(35)`, `weighted_normal()`: `marmor-topology` skill |
| Facets on a round thing | Too few segments, or no `smooth` | 64 to 96 segments for the hero shot |
| A light gap under the model | It hovers | `z0=0` or `on(...)` |
| Two surfaces shimmer through each other | Same plane | Move one by 0.1 mm or join them |
| Glass is black | It has one wall, or the inside of the wall faces out | Real thickness: `marmor-materials` skill |
| Lamp is a flat pale patch | `emissive_strength` for lighting, not for looking at | 1 to 3 where the camera sees it, more on a hidden lamp |
| Blurred print | Too few texels | `focus=`, or a larger bake |
| Everything grey and tired | Fill as strong as key, or dirt on everything | Section 4; less `dirt` |

**Is it the new picture?** Remove the old file before you render, or compare its time with the model. A picture from before the bake has fooled us more than once.

Look at the picture at full size, then at 100 pixels wide. Small, the silhouette and the light must still read; large, the materials must.

## 8. What It Cannot Do

- No light scattered under skin, wax or milk, no smoke or fog, no hair strands, no displacement: relief is shading, except where the mesh has it.
- No picture of the surroundings as a light source, only the six lights and your own lamps.
- Bright spots that glass throws on the table are missing; its shadow is tinted instead.
- No glow around lamps. Add it in an image editor, a little.
- For any of these, export `.glb` or `.blend` and render in Blender's Cycles: the materials, coats and glass come along.

## 9. Before You Hand Over

- Opened at full size, front and back, and looked at every corner.
- Every edge catches light, nothing floats, no lamp in the picture.
- The object fills 60 to 80 % of the frame and does not touch its border.
- Colours match the reference next to it, in `studio` and `overcast`.
- No grain in the darkest corner; print is readable where it should be.
- File names say what they show: `hero.png`, `back.png`, `clay_wire.png`, not `render3.png`. Folder: `output/<asset>/renders/`.

## Sources

- [Angle of view](https://en.wikipedia.org/wiki/Angle_of_view_(photography)) and [perspective distortion](https://en.wikipedia.org/wiki/Perspective_distortion): lenses, vertical angles, 85 to 135 mm for portraits.
- [Three-point lighting](https://en.wikipedia.org/wiki/Three-point_lighting) and [lighting ratio](https://en.wikipedia.org/wiki/Lighting_ratio): key, fill, stops.
- [Khronos PBR Neutral](https://modelviewer.dev/examples/tone-mapping): which colours the curve keeps.
- [Physically Based Rendering, Monte Carlo](https://pbr-book.org/4ed/Monte_Carlo_Integration/Monte_Carlo_Basics.html): noise falls with the square root of the number of paths.
- Strengths of lamps, bevel widths and frame shares are working values tried with Marmor.
