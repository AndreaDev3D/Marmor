//! `polyhedron`: a mesh laid by hand from points and faces (Blender's `from_pydata`), for cages
//! whose edge loops are planned, such as a character to be rigged. Faces can carry tags and
//! vertices bone weights.

use crate::math::Vec3;
use crate::mesh::PolyMesh;
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct Polyhedron {
    pub points: Vec<Vec3>,
    /// Corner indices of each face, counter-clockwise seen from outside.
    pub faces: Vec<Vec<usize>>,
    /// Tag name and the faces that get it.
    pub tags: Vec<(String, Vec<usize>)>,
    /// Vertex group (bone) name and its `(vertex, weight)` pairs.
    pub weights: Vec<(String, Vec<(usize, f64)>)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Edges with a face on one side only; none: the part is a solid.
    pub open_edges: usize,
    /// The faces ran clockwise and were all turned round.
    pub turned: bool,
    pub quads: usize,
}

/// Build the mesh. Faces must fit together: at most two at an edge, running opposite ways along it.
pub fn polyhedron(p: &Polyhedron, op_id: u32) -> Result<(PolyMesh, Report), String> {
    let n = p.points.len();
    if p.faces.is_empty() {
        return Err("no faces".into());
    }
    if let Some(i) = p.points.iter().position(|v| !v.is_finite()) {
        return Err(format!("point {i} is not a finite position"));
    }
    let mut used = vec![false; n];
    let mut runs: HashMap<(usize, usize), usize> = HashMap::new();
    for (fi, f) in p.faces.iter().enumerate() {
        if f.len() < 3 {
            return Err(format!("face {fi} has {} corner(s), a face needs at least 3", f.len()));
        }
        for (k, &a) in f.iter().enumerate() {
            if a >= n {
                return Err(format!("face {fi} uses point {a}, but there are {n} points (0 to {})", n.saturating_sub(1)));
            }
            if f[..k].contains(&a) {
                return Err(format!("face {fi} uses point {a} twice"));
            }
            used[a] = true;
            let b = f[(k + 1) % f.len()];
            if let Some(other) = runs.insert((a, b), fi) {
                return Err(format!("faces {other} and {fi} both run from point {a} to {b}: list one of them the other way round, or the edge has more than two faces"));
            }
        }
    }
    if let Some(i) = used.iter().position(|u| !u) {
        return Err(format!("point {i} is used by no face"));
    }
    let mut m = PolyMesh::new();
    m.verts = p.points.clone();
    for f in &p.faces {
        m.add_face(f.iter().copied().collect::<smallvec::SmallVec<[usize; 4]>>(), op_id, None);
    }
    for (tag, list) in &p.tags {
        for &f in list {
            let count = m.faces.len();
            m.faces.get_mut(f).ok_or_else(|| format!("tag '{tag}' names face {f}, but there are {count} faces"))?.add_tag(tag.clone());
        }
    }
    let mut r = Report { open_edges: runs.keys().filter(|(a, b)| !runs.contains_key(&(*b, *a))).count(), turned: false, quads: p.faces.iter().filter(|f| f.len() == 4).count() };
    m.surface = r.open_edges > 0;
    if !m.surface && m.signed_volume() < 0.0 {
        m.faces.iter_mut().for_each(|f| f.verts.reverse());
        r.turned = true;
    }
    for (group, list) in &p.weights {
        crate::attributes::check_name(group)?;
        if let Some(&(v, _)) = list.iter().find(|x| x.0 >= n) {
            return Err(format!("weights of '{group}' name point {v}, but there are {n} points"));
        }
        let mut g = crate::vgroups::Group::open(&mut m, group)?;
        list.iter().for_each(|&(v, w)| g.set(v, w));
        g.write(&mut m);
    }
    Ok((m, r))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> Polyhedron {
        let points = (0..8).map(|i| Vec3::new(f64::from(i & 1), f64::from(i >> 1 & 1), f64::from(i >> 2 & 1))).collect();
        let faces = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]].map(|f| f.to_vec()).to_vec();
        Polyhedron { points, faces, ..Default::default() }
    }

    #[test]
    fn a_closed_cage_is_a_solid_whichever_way_its_faces_run() {
        let (m, r) = polyhedron(&cube(), 1).unwrap();
        assert_eq!(r, Report { open_edges: 0, turned: false, quads: 6 });
        assert!(!m.surface && (m.signed_volume() - 1.0).abs() < 1e-12);
        let mut inside_out = cube();
        inside_out.faces.iter_mut().for_each(|f| f.reverse());
        let (m, r) = polyhedron(&inside_out, 1).unwrap();
        assert!(r.turned && (m.signed_volume() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn an_open_cage_keeps_its_direction_tags_and_weights() {
        let mut c = cube();
        c.faces.remove(1);
        c.tags = vec![("floor".into(), vec![0]), ("wall".into(), vec![1, 2, 3, 4])];
        c.weights = vec![("low".into(), vec![(0, 1.0), (4, 0.25)]), ("high".into(), vec![(4, 0.75)])];
        let (m, r) = polyhedron(&c, 1).unwrap();
        assert_eq!((r.open_edges, r.turned, m.surface), (4, false, true));
        assert_eq!(m.faces.iter().map(|f| f.has_tag("wall")).collect::<Vec<_>>(), [false, true, true, true, true]);
        let low = crate::attributes::point_weights(&m, "low").unwrap();
        let high = crate::attributes::point_weights(&m, "high").unwrap();
        assert_eq!((low[0], low[4], high[4], high[0]), (1.0, 0.25, 0.75, 0.0));
    }

    #[test]
    fn mistakes_name_the_face_or_point() {
        let fails = |edit: &dyn Fn(&mut Polyhedron)| {
            let mut c = cube();
            edit(&mut c);
            polyhedron(&c, 1).unwrap_err()
        };
        assert!(fails(&|c| c.faces.clear()).contains("no faces"));
        assert!(fails(&|c| c.faces[2] = vec![0, 1]).contains("face 2 has 2"));
        assert!(fails(&|c| c.faces[2][0] = 8).contains("uses point 8, but there are 8 points (0 to 7)"));
        assert!(fails(&|c| c.faces[2][1] = 0).contains("face 2 uses point 0 twice"));
        assert!(fails(&|c| c.faces[2].reverse()).contains("list one of them the other way round"));
        assert!(fails(&|c| c.points.push(Vec3::new(5.0, 0.0, 0.0))).contains("point 8 is used by no face"));
        assert!(fails(&|c| c.points[3].x = f64::NAN).contains("point 3 is not a finite"));
        assert!(fails(&|c| c.tags = vec![("t".into(), vec![6])]).contains("names face 6, but there are 6"));
        assert!(fails(&|c| c.weights = vec![("b".into(), vec![(9, 1.0)])]).contains("name point 9"));
    }
}
