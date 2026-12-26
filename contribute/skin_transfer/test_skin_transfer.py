"""Exercise the skin transfer on two triangles with a split UV corner."""

import copy
from contextlib import redirect_stderr
import io
from pathlib import Path
from tempfile import TemporaryDirectory
import json
import math
import struct
import unittest

from skin_transfer import attach_skin, export_id, main


def pack(doc, data):
    text = json.dumps(doc).encode()
    text += b" " * (-len(text) % 4)
    header = struct.pack("<4sIIII", b"glTF", 2, 28 + len(text) + len(data), len(text), 0x4E4F534A)
    return header + text + struct.pack("<I4s", len(data), b"BIN\0") + data


def unpack(glb):
    length = struct.unpack_from("<I", glb, 12)[0]
    return json.loads(glb[20:20 + length]), glb[28 + length:]


def fixture():
    positions = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 0, 0), (0, 1, 0)]
    uvs = [(0, 0), (1, 0), (1, 1), (0.25, 0), (0, 1)]
    deltas = [(0, 0, 0.125 * y) for _, y, _ in positions]
    data = bytearray()
    views, accessors = [], []

    def add(rows, fmt, kind, **bounds):
        blob = b"".join(struct.pack("<" + fmt, *row) for row in rows)
        views.append(dict(buffer=0, byteOffset=len(data), byteLength=len(blob)))
        data.extend(blob)
        accessors.append(dict(bufferView=len(views) - 1, componentType=5123 if fmt == "H" else 5126,
                              count=len(rows), type=kind, **bounds))
        return len(accessors) - 1

    attributes = {
        "POSITION": add(positions, "3f", "VEC3", min=[0, 0, 0], max=[1, 1, 0]),
        "NORMAL": add([(0, 0, 1)] * 5, "3f", "VEC3"),
        "TEXCOORD_0": add(uvs, "2f", "VEC2"),
    }
    indices = add([(i,) for i in [0, 1, 2, 3, 2, 4]], "H", "SCALAR")
    target = add(deltas, "3f", "VEC3", min=[0, 0, 0], max=[0, 0, 0.125])
    prim = dict(attributes=attributes, indices=indices, mode=4, targets=[{"POSITION": target}])
    doc = {
        "asset": {"version": "2.0", "generator": "marmor-core 0.7.0", "extras": {"marmor_yup": True}},
        "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
        "meshes": [dict(primitives=[prim], weights=[0.25], extras={"targetNames": ["Lift"]})],
        "buffers": [{"byteLength": len(data)}], "bufferViews": views, "accessors": accessors,
    }
    glb = pack(doc, data)
    maps = [{"points": [0, 1, 2, 0, 3]}]
    return glb, {
        "export_id": export_id(glb, maps),
        "maps": maps,
        "joints": [{"name": "root"}],
        "weights": [[[0, 1.0]] for _ in range(4)],
    }


def rows(doc, data, index, fmt):
    acc = doc["accessors"][index]
    view = doc["bufferViews"][acc["bufferView"]]
    start = view.get("byteOffset", 0) + acc.get("byteOffset", 0)
    elem = struct.Struct("<" + fmt)
    stride = view.get("byteStride", elem.size)
    return [elem.unpack_from(data, start + i * stride) for i in range(acc["count"])]


class SkinTransferTest(unittest.TestCase):
    def test_wide_skin_and_split_corner(self):
        glb, binding = fixture()
        binding["joints"] += [{"name": f"joint{i}", "parent": 0} for i in range(1, 258)]
        influences = [[257, 5], [1, 4], [2, 3], [3, 2], [4, 1]]
        binding["weights"][0] = influences
        doc, data = unpack(attach_skin(glb, binding))
        skin = doc["skins"][doc["nodes"][0]["skin"]]
        self.assertEqual(len(skin["joints"]), 258)
        self.assertEqual(doc["nodes"][skin["joints"][257]]["name"], "joint257")
        attrs = doc["meshes"][0]["primitives"][0]["attributes"]
        weights = [{} for _ in range(5)]
        for n in range(2):
            j, w = attrs[f"JOINTS_{n}"], attrs[f"WEIGHTS_{n}"]
            for index, component in [(j, 5123), (w, 5126)]:
                acc = doc["accessors"][index]
                self.assertEqual((acc["componentType"], acc["type"], acc["count"]), (component, "VEC4", 5))
            for result, ids, values in zip(weights, rows(doc, data, j, "4H"), rows(doc, data, w, "4f")):
                result.update((i, v) for i, v in zip(ids, values) if v)
        for row, point in enumerate(binding["maps"][0]["points"]):
            expected = dict(binding["weights"][point])
            self.assertEqual(weights[row].keys(), expected.keys())
            for joint, weight in expected.items():
                self.assertAlmostEqual(weights[row][joint], weight / sum(expected.values()))

    def test_inverse_bind_uses_parent_transforms(self):
        glb, binding = fixture()
        s = math.sqrt(0.5)
        binding["joints"] = [
            dict(name="root", translation=[2, 3, 0], rotation=[0, 0, s, s]),
            dict(name="tip", parent=0, translation=[1, 0, 4], rotation=[s, 0, 0, s]),
        ]
        binding["weights"][1] = [[1, 1]]
        doc, data = unpack(attach_skin(glb, binding))
        skin = doc["skins"][0]
        self.assertEqual(skin["joints"], [1, 2])
        self.assertIn(2, doc["nodes"][1]["children"])
        root, tip = rows(doc, data, skin["inverseBindMatrices"], "16f")
        # Column-major inverses. The child origin is (2, 4, 4) in world space.
        for matrix, expected in [
            (root, [0, -1, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, -3, 2, 0, 1]),
            (tip, [0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 0, 0, -4, -4, -2, 1]),
        ]:
            for actual, value in zip(matrix, expected):
                self.assertAlmostEqual(actual, value, places=6)

    def test_preserves_mesh_and_morph(self):
        glb, binding = fixture()
        old, old_data = unpack(glb)
        doc, data = unpack(attach_skin(glb, binding))
        self.assertTrue(data.startswith(old_data))
        for key in ["bufferViews", "accessors"]:
            self.assertEqual(doc[key][:len(old[key])], old[key])
        a, b = old["meshes"][0], doc["meshes"][0]
        for key in ["weights", "extras"]:
            self.assertEqual(a[key], b[key])
        p, q = a["primitives"][0], b["primitives"][0]
        for key in ["indices", "targets"]:
            self.assertEqual(p[key], q[key])
        for name, acc in p["attributes"].items():
            self.assertEqual(q["attributes"][name], acc)

    def test_refuses_stale_binding_or_missing_rows(self):
        for key, bad in [
            ("export_id", "0" * 64), ("maps", []), ("maps", [{"points": [0, 1]}]),
            ("maps", [{"points": [0, 1, 2, 0, 4]}]), ("maps", [{"points": [0, 1, 2, 0, -1]}]),
            ("joints", [dict(name="root", parent=0)]), ("joints", [dict(name="root", rotation=[0, 0, 0, 0])]),
        ]:
            with self.subTest(key=key, bad=bad), self.assertRaises(ValueError):
                glb, binding = fixture()
                binding[key] = bad
                if key == "maps":
                    binding["export_id"] = export_id(glb, bad)
                attach_skin(glb, binding)

    def test_refuses_invalid_or_missing_weights(self):
        for bad in [[], [[0, 0]], [[0, -1]], [[0, math.nan]], [[0, math.inf]], [[0, 1], [0, 2]], [[1, 1]], [[-1, 1]]]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                glb, binding = fixture()
                binding["weights"][1] = bad
                attach_skin(glb, binding)

    def test_refuses_existing_skin_and_wrong_axis(self):
        glb, binding = fixture()
        skinned = attach_skin(glb, binding)
        binding["export_id"] = export_id(skinned, binding["maps"])
        with self.assertRaises(ValueError):
            attach_skin(skinned, binding)
        doc, data = unpack(glb)
        doc["asset"]["extras"]["marmor_yup"] = False
        z_up = pack(doc, data)
        binding["export_id"] = export_id(z_up, binding["maps"])
        with self.assertRaises(ValueError):
            attach_skin(z_up, binding)

    def test_refuses_sparse_positions(self):
        glb, binding = fixture()
        doc, data = unpack(glb)
        doc["accessors"][0]["sparse"] = {"count": 1}
        glb = pack(doc, data)
        binding["export_id"] = export_id(glb, binding["maps"])
        with self.assertRaises(ValueError):
            attach_skin(glb, binding)

    def test_refuses_views_into_appended_skin_data(self):
        glb, binding = fixture()
        for view in (1, 2, 4):  # normal, UV and morph
            doc, data = unpack(glb)
            doc["bufferViews"][view]["byteOffset"] = len(data)
            bad = pack(doc, data)
            binding["export_id"] = export_id(bad, binding["maps"])
            with self.subTest(view=view), self.assertRaisesRegex(ValueError, "original mesh"):
                attach_skin(bad, binding)

    def test_refuses_misspelled_optional_fields(self):
        glb, binding = fixture()
        for key in ("max_influence", "inverse_bind", "mesh_binds"):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "Unknown binding field"):
                attach_skin(glb, {**binding, key: 1})

    def test_refuses_stale_point_order(self):
        glb, binding = fixture()
        binding["maps"][0]["points"][:2] = [1, 0]
        with self.assertRaises(ValueError):
            attach_skin(glb, binding)

    def test_refuses_invalid_mesh_references_before_appending_views(self):
        glb, binding = fixture()
        for case in ["view", "bounds", "index", "type", "target", "version"]:
            doc, data = unpack(glb)
            if case == "view":
                doc["accessors"][0]["bufferView"] = len(doc["bufferViews"])
            elif case == "bounds":
                doc["bufferViews"][0]["byteLength"] -= 1
            elif case == "index":
                data = bytearray(data)
                struct.pack_into("<H", data, doc["bufferViews"][3]["byteOffset"], 7)
            elif case == "type":
                doc["accessors"][3]["componentType"] = 5126
            elif case == "target":
                doc["meshes"][0]["primitives"][0]["targets"][0]["POSITION"] = len(doc["accessors"])
            else:
                doc["asset"]["version"] = "1.0"
            bad = pack(doc, data)
            binding["export_id"] = export_id(bad, binding["maps"])
            with self.subTest(case=case), self.assertRaises(ValueError):
                attach_skin(bad, binding)

    def test_normalizes_joint_rotation(self):
        glb, binding = fixture()
        binding["joints"][0]["rotation"] = [0, 0, 0, 1.000009]
        doc, _ = unpack(attach_skin(glb, binding))
        self.assertEqual(doc["nodes"][1]["rotation"], [0, 0, 0, 1])

    def test_primitive_maps_are_independent(self):
        glb, binding = fixture()
        doc, data = unpack(glb)
        prims = doc["meshes"][0]["primitives"]
        prims.append(copy.deepcopy(prims[0]))
        glb = pack(doc, data)
        binding["joints"].append({"name": "child", "parent": 0})
        binding["weights"][1] = [[1, 1]]
        binding["maps"].append({"points": [1, 0, 2, 1, 3]})
        binding["export_id"] = export_id(glb, binding["maps"])
        doc, data = unpack(attach_skin(glb, binding))
        for index, prim in enumerate(doc["meshes"][0]["primitives"]):
            joint_ids = rows(doc, data, prim["attributes"]["JOINTS_0"], "4H")
            self.assertEqual(joint_ids[0][0], index)

    def test_parent_turn_and_child_roll(self):
        glb, binding = fixture()
        s = math.sqrt(0.5)
        binding["joints"] = [
            dict(name="root", translation=[2, 3, 0], rotation=[0, 0, s, s]),
            dict(name="tip", parent=0, translation=[1, 0, 0], rotation=[s, 0, 0, s]),
        ]
        binding["weights"][0] = [[1, 1]]
        binding["weights"][2] = [[0, 1], [1, 3]]
        doc, data = unpack(attach_skin(glb, binding))
        attrs = doc["meshes"][0]["primitives"][0]["attributes"]
        binds = rows(doc, data, doc["skins"][0]["inverseBindMatrices"], "16f")
        positions = rows(doc, data, attrs["POSITION"], "3f")
        joints = rows(doc, data, attrs["JOINTS_0"], "4H")
        weights = rows(doc, data, attrs["WEIGHTS_0"], "4f")

        def posed(point, joint, turn):
            # Apply the exported inverse bind, then the two local transforms.
            m = binds[joint]
            x, y, z = (sum(m[k * 4 + i] * v for k, v in enumerate((*point, 1))) for i in range(3))
            if joint == 1:
                x, y, z = (1 + x, -z, y) if turn else (1 + x, -y, -z)
            return (2 - x, 3 - y, z) if turn else (2 - y, 3 + x, z)

        # A quarter turn about world Z at (2,3,0) or a tip roll about world Y at (2,4,0).
        for i, (x, y, z) in enumerate(positions):
            t = [1, 0, 0.75, 1, 0][i]
            rolled = (x + t * (2 + z - x), y, z + t * (2 - x - z))
            for turn, expected in [(True, (5 - y, 1 + x, z)), (False, rolled)]:
                with self.subTest(row=i, turn=turn):
                    points = [posed(positions[i], joint, turn) for joint in joints[i]]
                    for coords, value in zip(zip(*points), expected):
                        self.assertAlmostEqual(sum(c * w for c, w in zip(coords, weights[i])), value, places=6)

    def test_influence_set_boundaries_and_limit(self):
        glb, binding = fixture()
        binding["joints"] += [dict(name=f"joint{i}", parent=0) for i in range(1, 12)]
        for count in (1, 4, 5, 8, 9, 12):
            with self.subTest(count=count):
                binding["weights"][2] = [[i, i + 1] for i in range(count)]
                doc, data = unpack(attach_skin(glb, binding))
                attrs = doc["meshes"][0]["primitives"][0]["attributes"]
                sets = (count + 3) // 4
                for name in ("JOINTS", "WEIGHTS"):
                    self.assertEqual({k for k in attrs if k.startswith(name)}, {f"{name}_{n}" for n in range(sets)})
                found = {}
                for n in range(sets):
                    ids = rows(doc, data, attrs[f"JOINTS_{n}"], "4H")[2]
                    values = rows(doc, data, attrs[f"WEIGHTS_{n}"], "4f")[2]
                    found.update((i, v) for i, v in zip(ids, values) if v)
                self.assertEqual(set(found), set(range(count)))
                for i, v in found.items():
                    self.assertAlmostEqual(v, (i + 1) / sum(range(1, count + 1)))
                limited = dict(binding, max_influences=4)
                if count <= 4:
                    attach_skin(glb, limited)
                else:
                    with self.assertRaises(ValueError):
                        attach_skin(glb, limited)

    def test_preserves_two_morphs_and_tiny_delta(self):
        glb, binding = fixture()
        doc, data = unpack(glb)
        mesh = doc["meshes"][0]
        prim = mesh["primitives"][0]
        tiny = 2 ** -30
        delta = struct.pack("<3f", tiny, 0, 0) * 5
        doc["bufferViews"].append(dict(buffer=0, byteOffset=len(data), byteLength=len(delta)))
        doc["buffers"][0]["byteLength"] += len(delta)
        original = doc["accessors"][prim["targets"][0]["POSITION"]]
        doc["accessors"].append(dict(original, bufferView=len(doc["bufferViews"]) - 1,
                                     min=[tiny, 0, 0], max=[tiny, 0, 0]))
        prim["targets"].append({"POSITION": len(doc["accessors"]) - 1})
        mesh["extras"]["targetNames"].append("Nudge")
        mesh["weights"].append(0.5)
        glb = pack(doc, data + delta)
        binding["export_id"] = export_id(glb, binding["maps"])
        result, packed = unpack(attach_skin(glb, binding))
        out = result["meshes"][0]
        self.assertEqual(out["weights"], mesh["weights"])
        self.assertEqual(out["extras"], mesh["extras"])
        targets = out["primitives"][0]["targets"]
        self.assertEqual(targets, prim["targets"])
        for target in targets:
            index = target["POSITION"]
            self.assertEqual(rows(result, packed, index, "3f"), rows(doc, data + delta, index, "3f"))

    def test_scaled_parent_and_supplied_binds(self):
        glb, binding = fixture()
        binding["joints"] = [
            dict(name="root", scale=[2, 4, 1], translation=[1, 0, 0]),
            dict(name="tip", parent=0, translation=[1, 0, 0]),
        ]
        # The mesh starts at x=5. The root is at x=1 and its child at x=3.
        binding["mesh_bind"] = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 5, 0, 0, 1]
        expected = [[0.5, 0, 0, 0, 0, 0.25, 0, 0, 0, 0, 1, 0, x, 0, 0, 1] for x in (2, 1)]
        glb_auto = attach_skin(glb, binding)
        doc, data = unpack(glb_auto)
        binds = rows(doc, data, doc["skins"][0]["inverseBindMatrices"], "16f")
        self.assertEqual(list(map(list, binds)), expected)
        binding["inverse_binds"] = expected
        self.assertEqual(attach_skin(glb, binding), glb_auto)
        binding["inverse_binds"][1][12] = 0
        with self.assertRaisesRegex(ValueError, "joint 1"):
            attach_skin(glb, binding)

    def test_refuses_singular_transforms(self):
        glb, binding = fixture()
        with self.assertRaises(ValueError):
            attach_skin(glb, dict(binding, mesh_bind=[0] * 15 + [1]))
        for scale in ([1, 0, 1], [1, math.inf, 1], [1, 1, 1e50]):
            binding["joints"][0]["scale"] = scale
            with self.assertRaises(ValueError):
                attach_skin(glb, binding)

    def test_checks_packed_bind_in_world_space(self):
        glb, binding = fixture()
        binding["joints"][0]["scale"] = [1e6, 1, 1]
        binding["joints"].append(dict(name="child", parent=0))
        inverse = [1e-6, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]
        binding["inverse_binds"] = [inverse, inverse.copy()]
        attach_skin(glb, binding)
        # A tiny absolute difference halves the child's X coordinate at rest.
        binding["inverse_binds"][1][0] = 5e-7
        with self.assertRaisesRegex(ValueError, "joint 1 changes the rest pose"):
            attach_skin(glb, binding)

    def test_allows_float32_cancellation_in_rest_translation(self):
        glb, binding = fixture()
        binding["joints"][0]["translation"] = [1000.1, 0, 0]
        attach_skin(glb, binding)

    def test_command_line_limit_cannot_relax_binding(self):
        glb, binding = fixture()
        binding["joints"].append({"name": "child", "parent": 0})
        binding["weights"][0] = [[0, 0.6], [1, 0.4]]
        with TemporaryDirectory() as folder:
            mesh, config, output = (Path(folder) / f for f in ("a.glb", "b.json", "c.glb"))
            mesh.write_bytes(glb)
            args = [str(mesh), str(config), str(output), "--max-influences"]
            for stored, requested in [(2, 1), (1, 2)]:
                binding["max_influences"] = stored
                config.write_text(json.dumps(binding), encoding="utf-8")
                with redirect_stderr(io.StringIO()) as errors, self.assertRaises(SystemExit):
                    main(args + [str(requested)])
                self.assertIn("destination limit", errors.getvalue())
                self.assertFalse(output.exists())
            binding["max_influences"] = 2
            config.write_text(json.dumps(binding), encoding="utf-8")
            main(args + ["2"])
            self.assertEqual(output.read_bytes(), attach_skin(glb, binding))
