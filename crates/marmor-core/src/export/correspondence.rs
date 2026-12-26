//! Point and corner indices always refer to the mesh supplied for this export.

use super::{encode_glb, encode_scene_glb, pack_glb_primitives, PackedGlbPrim};
use crate::instancing::{GlbSceneOptions, SceneExportNode};
use crate::{PolyMesh, Unit};
use serde::Serialize;
use std::collections::HashMap;

/// One triangle in source face order. Both arrays follow the face winding.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct IndexedTriangle {
    pub face: usize,
    /// Indices into the face's vertex list.
    pub corners: [usize; 3],
    /// Indices into the mesh's vertex list.
    pub points: [usize; 3],
}

fn check_faces(mesh: &PolyMesh) -> Result<(), String> {
    let mut seen = vec![usize::MAX; mesh.verts.len()];
    for (fi, face) in mesh.faces.iter().enumerate() {
        if face.verts.len() < 3 {
            return Err(format!("face {fi} has fewer than three corners"));
        }
        for &point in &face.verts {
            let Some(last) = seen.get_mut(point) else {
                return Err(format!("face {fi} refers to missing point {point}"));
            };
            if *last == fi {
                return Err(format!("face {fi} repeats point {point}"));
            }
            *last = fi;
            if !mesh.verts[point].is_finite() {
                return Err(format!("face {fi} has a non-finite point {point}"));
            }
        }
    }
    Ok(())
}

/// The export triangulation before material grouping, axis conversion or vertex packing.
/// Positions stay in `mesh.verts`, including unused points. No welding or reindexing.
pub fn indexed_triangles(mesh: &PolyMesh) -> Result<Vec<IndexedTriangle>, String> {
    check_faces(mesh)?;
    let faces = mesh.export_triangles()?;
    let mut out = Vec::with_capacity(faces.iter().map(|t| t.len()).sum());
    for (face, tris) in faces.into_iter().enumerate() {
        for corners in tris {
            let points = corners.map(|i| mesh.faces[face].verts[i]);
            out.push(IndexedTriangle { face, corners, points });
        }
    }
    Ok(out)
}

/// Source triangle index and face-local corner indices in the requested draw order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct TriangleMatch {
    pub source: usize,
    pub corners: [usize; 3],
    pub reversed: bool,
}

/// Match a permutation of all source triangles by point ID. Cyclic rotations keep
/// winding. Reject any `reversed` result if your consumer requires the same winding.
/// No mesh is modified. Duplicate triangles (even reversed) are ambiguous.
pub fn match_triangles(source: &[IndexedTriangle], draw: &[[usize; 3]]) -> Result<Vec<TriangleMatch>, String> {
    if source.len() != draw.len() {
        return Err(format!("expected {} triangles, got {}", source.len(), draw.len()));
    }
    let mut lookup = HashMap::with_capacity(source.len());
    for (i, tri) in source.iter().enumerate() {
        let mut key = tri.points;
        key.sort_unstable();
        if key[0] == key[1] || key[1] == key[2] {
            return Err(format!("source triangle {i} repeats a point"));
        }
        if let Some(other) = lookup.insert(key, i) {
            return Err(format!("ambiguous source triangles {other} and {i}"));
        }
    }
    let mut out = Vec::with_capacity(draw.len());
    for (i, points) in draw.iter().enumerate() {
        let mut key = *points;
        key.sort_unstable();
        let Some(source_idx) = lookup.remove(&key) else {
            return Err(format!("unknown or repeated draw triangle {i}: {points:?}"));
        };
        let mut tri = source[source_idx];
        let offset = tri
            .points
            .iter()
            .position(|&id| id == points[0])
            .expect("matched points");
        tri.points.rotate_left(offset);
        tri.corners.rotate_left(offset);
        let reversed = tri.points[1] != points[1];
        if reversed {
            tri.corners.swap(1, 2);
        }
        out.push(TriangleMatch {
            source: source_idx,
            corners: tri.corners,
            reversed,
        });
    }
    Ok(out)
}

/// A source polygon and its face-local corners in the requested ring order.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PolygonMatch {
    pub source: usize,
    pub corners: Vec<usize>,
    pub reversed: bool,
}

/// Match a permutation of all input faces by point IDs around each boundary.
/// The first corner may change and a reversal is reported. Any other change to
/// the edge sequence fails, even when the point sets agree.
pub fn match_polygons(mesh: &PolyMesh, draw: &[impl AsRef<[usize]>]) -> Result<Vec<PolygonMatch>, String> {
    check_faces(mesh)?;
    if draw.len() != mesh.faces.len() {
        return Err(format!("expected {} polygons, got {}", mesh.faces.len(), draw.len()));
    }
    // Each face has unique points. Start at the smallest and visit its smaller neighbour first.
    let key = |ring: &[usize]| {
        let mut ids = ring.to_vec();
        let start = ids.iter().enumerate().min_by_key(|(_, v)| *v).expect("nonempty ring").0;
        ids.rotate_left(start);
        if ids[1] > ids[ids.len() - 1] {
            ids[1..].reverse();
        }
        ids
    };
    let mut lookup = HashMap::with_capacity(draw.len());
    for (i, face) in mesh.faces.iter().enumerate() {
        if let Some(other) = lookup.insert(key(&face.verts), i) {
            return Err(format!("ambiguous source polygons {other} and {i}"));
        }
    }
    let mut out = Vec::with_capacity(draw.len());
    for (i, ring) in draw.iter().enumerate() {
        let ring = ring.as_ref();
        if ring.len() < 3 {
            return Err(format!("draw polygon {i} has fewer than three corners"));
        }
        let source = lookup
            .remove(&key(ring))
            .ok_or_else(|| format!("unknown or repeated draw polygon {i}"))?;
        let face = &mesh.faces[source].verts;
        let offset = face.iter().position(|&id| id == ring[0]).expect("matched points");
        let mut corners: Vec<_> = (0..face.len()).collect();
        corners.rotate_left(offset);
        let reversed = face[corners[1]] != ring[1];
        if reversed {
            corners[1..].reverse();
        }
        out.push(PolygonMatch {
            source,
            corners,
            reversed,
        });
    }
    Ok(out)
}

/// One flag per source face. Reverse flagged faces to agree across shared edges.
/// Uses point IDs across UV seams. The first face in each component keeps its
/// winding, so this does not choose an outside. Open boundaries are allowed.
pub fn relative_winding(mesh: &PolyMesh) -> Result<Vec<bool>, String> {
    check_faces(mesh)?;
    let inv = crate::MeshInvariants::compute(mesh);
    if inv.degenerate_faces > 0 {
        return Err("cannot orient degenerate faces".into());
    }
    if inv.non_manifold_edges > 0 || inv.non_manifold_verts > 0 {
        return Err("cannot orient a non-manifold mesh".into());
    }
    let mut flips = vec![false; mesh.faces.len()];
    if inv.consistent_winding {
        return Ok(flips);
    }
    let adj = mesh.build_adjacency();
    let mut seen = vec![false; mesh.faces.len()];
    let mut stack = Vec::new();
    for seed in 0..mesh.faces.len() {
        if seen[seed] {
            continue;
        }
        seen[seed] = true;
        stack.push(seed);
        while let Some(fi) = stack.pop() {
            let verts = &mesh.faces[fi].verts;
            for (i, &u) in verts.iter().enumerate() {
                let v = verts[(i + 1) % verts.len()];
                let faces = &adj.edge_faces[&crate::mesh::edge_key(u, v)];
                let Some(&next) = faces.iter().find(|&&f| f != fi) else {
                    continue;
                };
                let flip = flips[fi] ^ (adj.directed_counts[&(u, v)] == 2);
                if !seen[next] {
                    seen[next] = true;
                    flips[next] = flip;
                    stack.push(next);
                } else if flips[next] != flip {
                    return Err(format!("conflicting winding at edge {u}-{v}"));
                }
            }
        }
    }
    Ok(flips)
}

/// One entry per emitted GLB primitive, in primitive order.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct GlbPrimitiveMap {
    /// POSITION row → input point. Seams can repeat a point.
    pub points: Vec<usize>,
    /// Index stream offset → (input face, corner within that face).
    pub corners: Vec<(usize, usize)>,
}

fn check_glb_rows(mesh: &PolyMesh, scale: f64) -> Result<(), String> {
    let check_uvs = |fi: usize, row: &[[f32; 2]]| {
        if !row.is_empty() && row.len() != mesh.faces[fi].verts.len() {
            return Err(format!("GLB map: incomplete UV row on face {fi}"));
        }
        if row.iter().flatten().any(|x| !x.is_finite()) {
            return Err(format!("GLB map: non-finite UV on face {fi}"));
        }
        Ok(())
    };
    for (fi, face) in mesh.faces.iter().enumerate() {
        check_uvs(fi, &face.uvs)?;
        for &point in &face.verts {
            let p = mesh.verts[point] * scale;
            if p.to_array().iter().any(|v| v.abs() > f32::MAX as f64) {
                return Err(format!("GLB map: point {point} exceeds the f32 range in metres"));
            }
        }
    }
    if !mesh.marks.uv_maps.is_empty() && !crate::marks::marks_valid(mesh) {
        return Err("GLB map: UV layers belong to a different topology".into());
    }
    for map in &mesh.marks.uv_maps {
        if !map.uvs.is_empty() && map.uvs.len() != mesh.faces.len() {
            return Err(format!("GLB map: wrong face count in UV map '{}'", map.name));
        }
        for (fi, row) in map.uvs.iter().enumerate() {
            check_uvs(fi, row)?;
        }
    }
    Ok(())
}

/// Write a single mesh and return the source indices of the actual packed data.
/// Distinct points are never welded together, even with identical attributes.
/// Unused points and empty material groups have no entries. Keep the map with
/// these bytes and this exact input topology. The GLB contains no custom fields.
/// A UV row may be empty. Populated rows must have one finite pair per corner.
pub fn write_glb_bytes_with_map(
    mesh: &PolyMesh,
    yup: bool,
    unit: Unit,
) -> Result<(Vec<u8>, Vec<GlbPrimitiveMap>), String> {
    let (prims, maps) = pack_mapped(mesh, yup, unit)?;
    Ok((encode_glb(mesh, yup, unit, &prims)?, maps))
}

pub(super) fn pack_mapped(
    mesh: &PolyMesh,
    yup: bool,
    unit: Unit,
) -> Result<(Vec<PackedGlbPrim>, Vec<GlbPrimitiveMap>), String> {
    check_faces(mesh)?;
    check_glb_rows(mesh, unit.meters_per_unit())?;
    let bones = crate::attributes::bones(mesh);
    if !bones.is_empty() {
        crate::armature::check_bones(bones)?;
    }
    if !mesh.attrs.layers.is_empty() && !crate::attributes::valid(mesh) {
        return Err("GLB map: attribute layers belong to a different topology".into());
    }
    for layer in &mesh.attrs.layers {
        let n = crate::attributes::domain_len(mesh, layer.domain);
        if layer.data.len() != n * layer.comps() {
            return Err(format!("wrong length for attribute '{}'", layer.name));
        }
        if layer.data.iter().any(|v| !v.is_finite()) {
            return Err(format!("non-finite value in attribute '{}'", layer.name));
        }
    }
    let mut maps = vec![GlbPrimitiveMap::default(); mesh.materials.len().max(1)];
    let prims = pack_glb_primitives(mesh, yup, unit.meters_per_unit(), Some(&mut maps))?;
    maps.retain(|map| !map.corners.is_empty());
    if prims.is_empty() {
        return Err("cannot export empty mesh to GLB".into());
    }
    Ok((prims, maps))
}

/// One entry per emitted GLB mesh, in `meshes` order.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct GlbMeshMap {
    /// (Input node index, GLB node index) for each instance of this mesh.
    pub nodes: Vec<(usize, usize)>,
    pub primitives: Vec<GlbPrimitiveMap>,
}

/// Write one named GLB node per nonempty input, keeping groups and transforms.
/// Only instances sharing the same `Arc` share a mesh. Point and corner indices
/// refer to the untransformed input mesh. No geometric matching or GPU batching.
pub fn write_scene_glb_bytes_with_map(
    nodes: &[SceneExportNode<'_>],
    yup: bool,
    unit: Unit,
) -> Result<(Vec<u8>, Vec<GlbMeshMap>), String> {
    let opts = GlbSceneOptions {
        yup,
        deduplicate: false,
        gpu_instancing: false,
        preserve_node_names: true,
    };
    for (i, node) in nodes.iter().enumerate() {
        if node.mesh.faces.is_empty() {
            continue;
        }
        if node.mesh.verts.is_empty() {
            return Err(format!("node {i} has faces but no points"));
        }
        let trs = &node.trs;
        let norm: f64 = trs.rotation.iter().map(|q| q * q).sum();
        if !norm.is_finite()
            || (norm - 1.0).abs() > 1e-4
            || trs.scale.iter().any(|s| !(*s as f32).is_finite())
            || trs
                .translation
                .iter()
                .any(|t| !((*t * unit.meters_per_unit()) as f32).is_finite())
        {
            return Err(format!("invalid transform on node {i}"));
        }
    }
    let mut maps = Vec::new();
    let bytes = encode_scene_glb(nodes, unit, opts, &Default::default(), Some(&mut maps))?;
    Ok((bytes, maps))
}
