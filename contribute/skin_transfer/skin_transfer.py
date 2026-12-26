"""Attach a rest skeleton and source-point weights to a mapped Marmor GLB."""

import argparse
import hashlib
import json
import math
import struct
from pathlib import Path


def require(ok, message):
    if not ok:
        raise ValueError(message)


def read_mesh(glb):
    require(struct.unpack_from("<4sII", glb) == (b"glTF", 2, len(glb)), "Invalid GLB header")
    size, tag = struct.unpack_from("<I4s", glb, 12)
    require(tag == b"JSON" and size % 4 == 0, "Invalid JSON chunk")
    doc = json.loads(glb[20:20 + size])
    length, tag = struct.unpack_from("<I4s", glb, 20 + size)
    data = bytearray(glb[28 + size:])
    require(tag == b"BIN\0" and length == len(data) and length % 4 == 0, "Expected one BIN chunk")
    buf, = doc["buffers"]
    require("uri" not in buf and 0 <= length - buf["byteLength"] <= 3, "Expected embedded data")
    # Appending skin data must never make an out-of-range view readable.
    for view in doc["bufferViews"]:
        start, size = view.get("byteOffset", 0), view["byteLength"]
        require(view["buffer"] == 0 and type(start) is int and start >= 0
                and type(size) is int and size > 0 and start + size <= buf["byteLength"],
                "Buffer view outside the original mesh")
    require(doc["asset"]["version"] == "2.0", "Expected glTF 2.0")
    require(doc["asset"]["extras"]["marmor_yup"] is True, "Export Y-up in metres")
    require(not {"skins", "animations", "extensionsRequired"}.intersection(doc),
            "Expected an unrigged mesh with no required extensions")
    node, = doc["nodes"]
    scene, = doc["scenes"]
    mesh, = doc["meshes"]
    require(doc.get("scene", 0) == 0 and scene["nodes"] == [0] and node["mesh"] == 0
            and set(node) <= {"mesh", "name", "extras", "weights"} and mesh["primitives"],
            "Expected one mesh at the scene origin")
    return doc, data


def write_mesh(doc, data):
    doc["buffers"][0]["byteLength"] = len(data)
    text = json.dumps(doc, allow_nan=False, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    header = struct.pack("<4sIII4s", b"glTF", 2, 28 + len(text) + len(data), len(text), b"JSON")
    return header + text + struct.pack("<I4s", len(data), b"BIN\0") + data


def append_rows(doc, data, kind, rows):
    fmt, component, shape = {
        "bind": ("<16f", 5126, "MAT4"),
        "joints": ("<4H", 5123, "VEC4"),
        "weights": ("<4f", 5126, "VEC4"),
    }[kind]
    offset = len(data)
    pack = struct.Struct(fmt).pack
    count = 0
    for row in rows:
        data.extend(pack(*row))
        count += 1
    view = {"buffer": 0, "byteOffset": offset, "byteLength": len(data) - offset}
    if kind != "bind":
        view["target"] = 34962
    doc["bufferViews"].append(view)
    doc["accessors"].append({
        "bufferView": len(doc["bufferViews"]) - 1, "type": shape,
        "componentType": component, "count": count,
    })
    return len(doc["accessors"]) - 1


def number(x):
    return type(x) in (float, int) and math.isfinite(x)


def rest_matrix(t, q):
    require(len(t) == 3 and len(q) == 4 and all(map(number, t + q)), "Invalid joint transform")
    norm = math.hypot(*q)
    require(abs(norm - 1) < 1e-5, "Expected a unit quaternion")
    unit = [v / norm for v in q]
    x, y, z, w = unit
    return unit, [
        [1 - 2*(y*y + z*z), 2*(x*y - z*w), 2*(x*z + y*w), t[0]],
        [2*(x*y + z*w), 1 - 2*(x*x + z*z), 2*(y*z - x*w), t[1]],
        [2*(x*z - y*w), 2*(y*z + x*w), 1 - 2*(x*x + y*y), t[2]],
        [0, 0, 0, 1],
    ]


def bind_matrix(values):
    require(len(values) == 16 and all(map(number, values)) and values[3::4] == [0, 0, 0, 1],
            "Expected a column-major affine matrix")
    a, b, c, _, d, e, f, _, g, h, i, *_ = values
    determinant = a * (e*i - f*h) - d * (b*i - c*h) + g * (b*f - c*e)
    require(number(determinant) and determinant != 0, "Singular bind matrix")
    return [values[i::4] for i in range(4)]


def local_inverse(m, scale):
    # For T * R * S, apply inverse translation, transpose rotation, then divide by scale.
    require(len(scale) == 3 and all(number(v) and v != 0 for v in scale), "Invalid joint scale")
    result = []
    for k in range(3):
        row = [m[i][k] / scale[k] for i in range(3)]
        result.append(row + [-sum(row[i] * m[i][3] for i in range(3))])
    return result + [[0, 0, 0, 1]]


def product(a, b):
    return [[sum(x*y for x, y in zip(row, col)) for col in zip(*b)] for row in a]


def check_rest(world, packed, mesh_bind, joint):
    # Check what the consumer gets. A small inverse error can grow under scale.
    for row, expected in zip(world, mesh_bind):
        for col, target in zip(zip(*packed), expected):
            terms = [x*y for x, y in zip(row, col)]
            # Float32 rounding happens before terms of opposite signs cancel.
            rounding = 2**-24 * sum(abs(x) for x in terms)
            actual = sum(terms)
            require(math.isfinite(actual) and math.isfinite(rounding)
                    and math.isclose(actual, target, rel_tol=1e-5, abs_tol=1e-6 + rounding),
                    f"Packed inverse bind for joint {joint} changes the rest pose")


def add_skeleton(doc, data, joints, binding):
    identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]
    mesh_bind = bind_matrix(binding.get("mesh_bind", identity))
    supplied = binding.get("inverse_binds")
    if supplied is not None:
        require(len(supplied) == len(joints), "Expected one inverse bind per joint")
    require(1 <= len(joints) <= 65536, "Expected 1 to 65536 joints")
    binds, worlds = [], []
    names = set()
    for i, joint in enumerate(joints):
        require(set(joint) <= {"name", "parent", "translation", "rotation", "scale"},
                "Unknown joint field")
        name, parent = joint["name"], joint.get("parent")
        require(isinstance(name, str) and name.strip() and name not in names, "Invalid or duplicate joint name")
        names.add(name)
        t = joint.get("translation", [0, 0, 0])
        q = joint.get("rotation", [0, 0, 0, 1])
        q, matrix = rest_matrix(t, q)
        scale = joint.get("scale", [1, 1, 1])
        inverse = local_inverse(matrix, scale)
        node = {"name": name, "translation": t, "rotation": q, "scale": scale}
        if i == 0:
            require(parent is None, "The first joint must be the root")
            doc["scenes"][0]["nodes"].append(1)
        else:
            require(type(parent) is int and 0 <= parent < i, "List each parent before its children")
            doc["nodes"][parent + 1].setdefault("children", []).append(i + 1)
        # Inverse of parent * local is local^-1 * parent^-1.
        bind = product(inverse, mesh_bind if i == 0 else binds[parent])
        binds.append(bind)
        local = [[row[k] * scale[k] for k in range(3)] + [row[3]] for row in matrix]
        worlds.append(local if i == 0 else product(worlds[parent], local))
        doc["nodes"].append(node)

    def columns():
        for i, bind in enumerate(binds):
            if supplied is not None:
                source = bind_matrix(supplied[i])
                require(all(math.isclose(a, b, rel_tol=1e-5, abs_tol=1e-6)
                            for r, s in zip(source, bind) for a, b in zip(r, s)),
                        f"Inverse bind for joint {i} does not match the rest pose")
                bind = source
            values = [v for col in zip(*bind) for v in col]
            # Reject a transform that becomes singular when packed as floats.
            packed = bind_matrix(list(struct.unpack("<16f", struct.pack("<16f", *values))))
            check_rest(worlds[i], packed, mesh_bind, i)
            yield values

    bind = append_rows(doc, data, "bind", columns())
    doc["skins"] = [{"joints": list(range(1, len(joints) + 1)), "skeleton": 1,
                     "inverseBindMatrices": bind}]
    doc["nodes"][0]["skin"] = 0


def normalized(row, count, point):
    seen = set()
    for joint, weight in row:
        require(type(joint) is int and 0 <= joint < count and joint not in seen,
                f"Invalid or duplicate joint on point {point}")
        require(number(weight) and weight > 0, f"Invalid weight on point {point}")
        seen.add(joint)
    require(seen, f"Missing weights on point {point}")
    total = math.fsum(w for _, w in row)
    result = []
    for joint, weight in sorted(row, key=lambda pair: -pair[1]):
        value = weight / total
        require(struct.unpack("<f", struct.pack("<f", value))[0] > 0,
                f"Weight on point {point} is too small for float32")
        result.append((joint, value))
    return result


def export_id(glb, maps):
    """Record this at export time, before editing the binding."""
    digest = hashlib.sha256(glb)
    digest.update(json.dumps([m["points"] for m in maps], separators=(",", ":")).encode())
    return digest.hexdigest()


def item(items, index):
    require(type(index) is int and 0 <= index < len(items), "Invalid mesh reference")
    return items[index]


def dense_data(doc, data, acc, width):
    view = item(doc["bufferViews"], acc["bufferView"])
    start = view.get("byteOffset", 0)
    offset = acc.get("byteOffset", 0)
    length = view["byteLength"]
    count = acc["count"]
    require(all(type(v) is int and v >= 0 for v in (start, offset, length, count)),
            "Invalid accessor range")
    require(view["buffer"] == 0 and view.get("byteStride", width) == width
            and "sparse" not in acc and not acc.get("normalized") and count > 0,
            "Expected tightly packed data")
    require(start + length <= doc["buffers"][0]["byteLength"] and offset + width * count <= length,
            "Accessor outside its buffer")
    require((start + offset) % min(4, width) == 0, "Misaligned mesh data")
    return memoryview(data)[start + offset:start + offset + count * width]


def check_primitive(doc, data, prim, points, weights):
    attrs = prim["attributes"]
    require(not any(k.startswith(("JOINTS_", "WEIGHTS_")) for k in attrs), "Mesh already has weights")
    pos = item(doc["accessors"], attrs["POSITION"])
    idx = item(doc["accessors"], prim["indices"])
    require(pos["type"] == "VEC3" and pos["componentType"] == 5126 and len(points) == pos["count"],
            "Map must cover every POSITION row")
    dense_data(doc, data, pos, 12)
    require(all(type(i) is int and 0 <= i < len(weights) for i in points), "Invalid source point")
    fmt = {5121: "<B", 5123: "<H", 5125: "<I"}.get(idx["componentType"])
    require(fmt and prim.get("mode", 4) == 4 and idx["type"] == "SCALAR" and idx["count"] % 3 == 0,
            "Expected indexed triangles")
    indices = dense_data(doc, data, idx, struct.calcsize(fmt))
    require(all(i < len(points) for i, in struct.iter_unpack(fmt, indices)), "Invalid triangle index")
    for group in [attrs, *prim.get("targets", [])]:
        for index in group.values():
            acc = item(doc["accessors"], index)
            item(doc["bufferViews"], acc["bufferView"])
            require(acc["count"] == len(points), "Mismatched vertex counts")


def weight_rows(points, weights, start, column):
    for point in points:
        values = [pair[column] for pair in weights[point][start:start+4]]
        yield values + [0] * (4 - len(values))


def add_weights(doc, data, prim, points, weights):
    attrs = prim["attributes"]
    width = max(len(weights[i]) for i in points)
    # Each four-wide set uses the same normalization over the full row.
    sets = (width + 3) // 4
    require(len(data) + sets * 24 * len(points) < 2**32, "Skin would exceed the GLB size limit")
    for n in range(sets):
        for key, column in (("JOINTS", 0), ("WEIGHTS", 1)):
            rows = weight_rows(points, weights, 4 * n, column)
            attrs[f"{key}_{n}"] = append_rows(doc, data, key.lower(), rows)


def attach_skin(glb, binding):
    """Use a map from the same export. Leave all original vertex and morph data in place."""
    try:
        require(set(binding) <= {"export_id", "maps", "weights", "joints", "max_influences",
                                 "mesh_bind", "inverse_binds"}, "Unknown binding field")
        maps = binding["maps"]
        require(export_id(glb, maps) == binding["export_id"], "The GLB or point map has changed")
        doc, data = read_mesh(glb)
        joints = binding["joints"]
        weights = [normalized(row, len(joints), i) for i, row in enumerate(binding["weights"])]
        limit = binding.get("max_influences", len(joints))
        require(type(limit) is int and limit > 0, "Invalid destination influence limit")
        for point, row in enumerate(weights):
            require(len(row) <= limit, f"Point {point} exceeds the destination limit of {limit} influences")
        primitives = doc["meshes"][0]["primitives"]
        require(len(primitives) == len(maps), "Expected one map per primitive")
        # Resolve all references before extending either table.
        for prim, mapping in zip(primitives, maps):
            check_primitive(doc, data, prim, mapping["points"], weights)
        add_skeleton(doc, data, joints, binding)
        for prim, mapping in zip(primitives, maps):
            add_weights(doc, data, prim, mapping["points"], weights)
        return write_mesh(doc, data)
    except (AttributeError, IndexError, KeyError, OverflowError, TypeError, struct.error) as error:
        raise ValueError(f"Invalid mesh or binding: {error}") from error


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mesh", type=Path)
    parser.add_argument("binding", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--max-influences", type=int, help="Reject points above this reader limit")
    args = parser.parse_args(argv)
    try:
        binding = json.loads(args.binding.read_text(encoding="utf-8"))
        require(isinstance(binding, dict), "Expected a binding object")
        if args.max_influences is not None:
            current = binding.get("max_influences", args.max_influences)
            require(type(current) is int, "Invalid destination influence limit")
            # A command-line limit may tighten the binding, never relax it.
            binding["max_influences"] = min(current, args.max_influences)
        glb = attach_skin(args.mesh.read_bytes(), binding)
        with args.output.open("xb") as out:
            out.write(glb)
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
