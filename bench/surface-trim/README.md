# Surface trim, scalar PBR presets, and fresh benchmark fixtures

The four synthetic scripts are two matched pairs (`bezel.marmor`, `bezel-upstream.marmor`, `bent.marmor`, `bent-upstream.marmor`). Each pair uses the same native Rust host primitive, guide, closed cross-section, camera and export checks. The upstream control uses a sweep with two uniform subdivisions in drape mode. The candidate uses `surface_trim` with adaptive refinement.

| Fixture | Geometry | Triangle cap for trim | Candidate probe tolerance |
|---|---|---:|---:|
| Bezel segment | 90 mm guide across a cylinder of radius 120 mm, with a bevel-shaped 4 mm profile | 300 | 0.15 mm |
| Bent stepped trim | Three-point guide across a sphere of radius 140 mm, with a stepped 6 mm profile | 800 | 0.20 mm |

Run from the repository root with Python 3 and two release binaries:

```sh
python3 bench/surface_trim.py /path/to/upstream/marmor /path/to/candidate/marmor /path/to/output
```

## Visible section variation

`ornament-constant.marmor` and `ornament-profiled.marmor` share the same curved host, five guides and seven-point cross-section. The profiled specimen varies widths and heights with `sections=[(fraction, width, height), ...]` to form a taller central crest, lower adjoining leaves and narrow tips. The [Met's public-domain corner ornaments](https://www.metmuseum.org/art/collection/search/190420) inform the layering and taper.

## Fresh head-to-head fixtures (`bpy` vs. Marmor 0.8 vs. Upgraded `dev`)

Two fresh, isolated runs on the verbatim `bench/eval_agent_sessions.py` prompts (`goblet` and `furnace` with `furnace-ref.webp`) compare fresh Blender 5.3.1 (`bpy`), fresh Marmor 0.8, and this upgraded `dev` branch (with `surface_trim`, scalar `mat(..., preset=...)`, and surfaced `clearcoat`/`sheen`/`ior`/`--view iso+photo` in top-level `spec`). The two `fair-*` scripts do not call `surface_trim`: what they show is the effect of the presets and of the clearer `spec`. The relief itself is shown by the `ornament-*`, `bezel` and `bent` scripts. All three runs used identical prompts, `<= 60,000` triangles, zero hindsight, and shared world-space Cycles cameras.

| Fixture | Prompt | Upgraded Marmor Tris | Open Edges | `bpy` Tris | `bpy` Open Edges |
|---|---|---:|---:|---:|---:|
| `fair-goblet.marmor` | Verbatim medieval goblet | 53,272 | 0 | 49,408 | 0 |
| `fair-furnace.marmor` | Verbatim `furnace-ref.webp` | 12,872 | 0 | 20,884 | 0 |

Verify both fixtures (strict watertightness, GLB/OBJ export, and 60,000-triangle budget):

```sh
python3 bench/verify_detail_fixtures.py /path/to/marmor
cargo test --release -p marmor-lang --test all surface_trim::
```

### Side-by-side renders (Left: Fresh Blender `bpy` · Middle: Before Marmor 0.8 · Right: Upgraded Marmor `dev`)

![Goblet before/after comparison](images/goblet-before-after.jpg)
![Furnace before/after comparison](images/furnace-before-after.jpg)
