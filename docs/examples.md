# Examples

Six small parts, each a few lines of Marmor-Pipe. Every script on this page was run with the current engine, and each picture is the four-view preview that run wrote.

Run any of them from a file with:

```bash
marmor eval --strict --render preview.png --out part.glb part.marmor
```

## Steel flange

Booleans: one centre bore and four bolt holes cut in a single batched call.

```
flange = box(4, 2, 0.4)
  | mat("brushed_steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1, segs=32))
  | cut(cyl(0.25, 1, segs=24), at=[(-1.4,-0.5,0),(-1.4,0.5,0),(1.4,-0.5,0),(1.4,0.5,0)])
```

<p align="center"><img src="../assets/launch/01_steel_flange.png" alt="Steel flange: four-view preview" width="70%" /></p>

## Threaded bolt

A hex head with a bevelled rim and a helical thread joined on.

```
bolt = cyl(0.75, 0.35, segs=6, z0=0)
  | bevel(top_rim, 0.06)
  | add(thread(0.38, 0.48, 0.22, 6, segs=28) | move(0, 0, 0.30))
  | mat("titanium", color=(0.68, 0.72, 0.78), metallic=0.88, roughness=0.24)
```

<p align="center"><img src="../assets/launch/02_titanium_bolt.png" alt="Threaded bolt: four-view preview" width="70%" /></p>

## Lofted duct

A loft from a square to an octagon, then hollowed to a wall thickness.

```
duct = loft([
    (0.0, [(-1,-1),(1,-1),(1,1),(-1,1)]),
    (1.8, [(0.6,0),(0.424,0.424),(0,0.6),(-0.424,0.424),(-0.6,0),(-0.424,-0.424),(0,-0.6),(0.424,-0.424)])
  ], segs=32)
  | shell(0.12)
  | mat("copper", color=(0.82, 0.52, 0.36), metallic=0.82, roughness=0.28)
```

<p align="center"><img src="../assets/launch/03_copper_loft_duct.png" alt="Lofted duct: four-view preview" width="70%" /></p>

## Mug

A cylinder with a swept handle, hollowed by a cut.

```
mug = cyl(0.6, 1.4, z0=0)
  | add(arc_tube(center=(0.55,0,0.70), rx=0.42, rz=0.35, start=-90, end=90, r=0.08))
  | cut(cyl(0.48, 1.4, z0=0.14))
  | mat("terracotta", color=(0.82, 0.44, 0.32), metallic=0.05, roughness=0.45)
```

<p align="center"><img src="../assets/launch/04_terracotta_mug.png" alt="Mug: four-view preview" width="70%" /></p>

## Text plaque

Extruded text joined to a bevelled plate; `material_mode="transfer"` keeps both materials.

```
plaque = box(3.6, 1.2, 0.25, z0=0)
  | bevel(vertical, 0.14, segs=3)
  | mat("slate", color=(0.24, 0.30, 0.40), metallic=0.4, roughness=0.45)
  | add(text3d("MARMOR", size=0.58, depth=0.12) | move(0, 0, 0.23) | mat("gold", color=(0.95, 0.76, 0.32), metallic=0.92, roughness=0.2), material_mode="transfer")
```

<p align="center"><img src="../assets/launch/05_marmor_plaque.png" alt="Text plaque: four-view preview" width="70%" /></p>

## Enclosure

A box with rounded vertical edges, shelled with an open top.

```
enc = box(2.4, 1.6, 1.0, z0=0)
  | bevel(vertical, 0.15, segs=3)
  | shell(0.15, open_top=true)
  | mat("anodized_teal", color=(0.26, 0.66, 0.68), metallic=0.65, roughness=0.32)
```

<p align="center"><img src="../assets/launch/06_beveled_enclosure.png" alt="Enclosure: four-view preview" width="70%" /></p>
