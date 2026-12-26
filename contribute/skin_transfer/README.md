# Attach a skin to a mapped GLB

This Python example runs outside Marmor. It needs Python 3.10 or later and
uses only the standard library. Run the tests here with `python -m unittest`.

## Export once

Use the [mapped writer](https://github.com/AndreaDev3D/Marmor/pull/6)
on a mesh without an armature. It can already have shape keys. Save the
GLB and the map returned by the **same call**.

```rust
let (glb, maps) = marmor_core::export::write_glb_bytes_with_map(
    &mesh, true, marmor_core::Unit::Meter,
)?;
std::fs::write("mesh.glb", glb)?;
std::fs::write("maps.json", serde_json::to_vec(&maps)?)?;
```

Choose the unit that matches the source points. The resulting GLB uses
Y-up metres. Each map lists the source point for each exported vertex.
A seam can repeat a point. Matching by position would lose that distinction.

## Build the binding

Keep the map, the source weights and the joint list together. Record the
export ID when you produce the files. It checks the GLB and the ordered
point IDs. It cannot tell whether you supplied the right artist weights.

```python
import json
from pathlib import Path
from skin_transfer import export_id

glb = Path("mesh.glb").read_bytes()
maps = json.loads(Path("maps.json").read_bytes())
binding = {
    "export_id": export_id(glb, maps),
    "maps": maps,
    "joints": [
        {"name": "root"},
        {"name": "tip", "parent": 0, "translation": [0, 0.2, 0]},
    ],
    "weights": json.loads(Path("weights.json").read_bytes()),
}
Path("binding.json").write_text(json.dumps(binding), encoding="utf-8")
```

- List one root first, then each child after its parent. Joint names must
  be unique. Local rest transforms use Y-up metres and unit quaternions
  in `[x, y, z, w]` order. Use `scale` for three nonzero axis factors.
  Omitted transforms are identity.
- Optional `mesh_bind` maps mesh coordinates to world space at rest.
  Supply `inverse_binds` in joint order to check and preserve authored
  matrices. Use 16 numbers per matrix in column-major order. A mismatch
  with the rest pose stops the transfer.
- Give each source point a nonempty list of `[joint index, weight]` pairs.
  Both indices start at zero. For example, `[[[0, 1]], [[0, 1], [1, 3]], [[1, 1]]]`
  describes three points. Use positive weights and list each joint once.
- Set `max_influences` to the limit of your destination. For a reader that
  only uses the first four weights, set it to 4. A point above this limit
  stops the transfer. Without a limit the example writes all influences.
- Run `python skin_transfer.py mesh.glb binding.json skinned.glb`.
  The output path must be new. For a reader that only uses `JOINTS_0`
  and `WEIGHTS_0`, add `--max-influences 4`. If you also set a limit
  in the binding, the lower limit wins.

## Limits

Use one untransformed mesh with tightly packed positions and triangle
indices. This example keeps the original buffers and morph targets,
adds joint transforms and inverse bind matrices, and normalizes
all influences together. It writes another joint and weight set for
every four influences. [Some readers only use the first set](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#skinned-mesh-attributes).
Check a known pose in the destination tool.

There is no animation import, retargeting or weight generation.
Use trusted exports and validate the result before delivery.
