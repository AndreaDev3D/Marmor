# Surface trim fixtures

The four scripts are two matched synthetic pairs. Each pair uses the same native Rust host primitive, guide, closed cross-section, camera and export checks. The upstream control uses a sweep with two uniform subdivisions in drape mode. The candidate uses `surface_trim` with adaptive refinement.

| Fixture | Geometry | Triangle cap for trim | Candidate probe tolerance |
|---|---|---:|---:|
| Bezel segment | 90 mm guide across a cylinder of radius 120 mm, with a bevel-shaped 4 mm profile | 300 | 0.15 mm |
| Bent stepped trim | Three-point guide across a sphere of radius 140 mm, with a stepped 6 mm profile | 800 | 0.20 mm |

Run from the repository root with Python 3 and two release binaries:

```sh
python3 bench/surface_trim.py /path/to/upstream/marmor /path/to/candidate/marmor /path/to/output
```

The runner builds and exports each fixture five times, inspects GLB and OBJ reimports, and renders the pair with one camera. It counts only trim triangles for the cap. It raycasts into the exported OBJ host to measure profile height and compare the actual projection depth with linear interpolation at trim edge midpoints and triangle centroids. Use the output images to look for profile continuity and attachment at the ends and bends. The measurements cover two synthetic controls. A matched Blender-agent run and blind detail review are separate benchmark stages.

## Visible section variation

`ornament-constant.marmor` and `ornament-profiled.marmor` share the same curved host, five guides and seven-point cross-section. The profiled specimen varies widths and heights with section stations to form a taller central crest, lower adjoining leaves and narrow tips. The [Met's public-domain corner ornaments](https://www.metmuseum.org/art/collection/search/190420) inform the layering and taper. The five paths and heights are an original study. Compare these files in neutral clay at identical cameras. This comparison isolates section variation in Marmor.
