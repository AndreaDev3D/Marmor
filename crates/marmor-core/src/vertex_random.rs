//! Blender's Randomize Vertices (`transform.vertex_random`, `object_random.cc`): every selected
//! vertex, in index order, moves by `offset * t` along a random unit vector, where
//! `t = max(0, uniform + (1 - uniform) * rand)`; with `normal > 0` the vector is slerped that far
//! towards the vertex normal (flipped first when it points away). The random numbers are Blender's
//! own generator (`RandomNumberGenerator`, the drand48 recurrence seeded with `seed`), computed in
//! single precision as Blender does, so the same seed gives Blender's positions.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// Blender's `blender::RandomNumberGenerator` (drand48: `x = 0x5DEECE66D * x + 0xB mod 2^48`).
pub struct BlenderRng {
    x: u64,
}

impl BlenderRng {
    pub fn new(seed: u32) -> Self {
        Self { x: (u64::from(seed) << 16) | 0x330E }
    }

    fn step(&mut self) {
        self.x = (0x5_DEEC_E66D_u64.wrapping_mul(self.x).wrapping_add(0xB)) & 0x0000_FFFF_FFFF_FFFF;
    }

    /// `get_int32`: the top 31 bits of the state.
    pub fn get_int32(&mut self) -> i32 {
        self.step();
        i32::try_from(self.x >> 17).expect("31-bit value")
    }

    /// `get_float`: in `[0, 1)`, single precision.
    pub fn get_float(&mut self) -> f32 {
        #[expect(clippy::cast_precision_loss, reason = "Blender converts the int32 to float here")]
        let v = self.get_int32() as f32;
        v / 2_147_483_648.0
    }

    /// `get_unit_float3`: a uniformly random unit vector.
    pub fn get_unit_float3(&mut self) -> [f32; 3] {
        let z = 2.0 * self.get_float() - 1.0;
        let r = 1.0 - z * z;
        if r > 0.0 {
            let a = std::f32::consts::TAU * self.get_float();
            let r = r.sqrt();
            [r * a.fcos(), r * a.fsin(), z]
        } else {
            [0.0, 0.0, 1.0]
        }
    }
}

/// Angle-weighted vertex normals (Blender's edit-mesh vertex normals).
fn vertex_normals(mesh: &PolyMesh) -> Vec<Vec3> {
    let mut n = vec![Vec3::ZERO; mesh.verts.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        let fnorm = mesh.face_normal(fi);
        let k = f.verts.len();
        for i in 0..k {
            let p = mesh.verts[f.verts[i]];
            let a = mesh.verts[f.verts[(i + k - 1) % k]] - p;
            let b = mesh.verts[f.verts[(i + 1) % k]] - p;
            let (la, lb) = (a.len(), b.len());
            if la > 0.0 && lb > 0.0 {
                let c = (a.dot(b) / (la * lb)).clamp(-1.0, 1.0);
                n[f.verts[i]] += fnorm * c.facos();
            }
        }
    }
    n.into_iter().map(|v| if v.len() > 0.0 { v.normalized() } else { v }).collect()
}

/// Options of [`vertex_random`] (Blender's Randomize operator).
#[derive(Debug, Clone, Default)]
pub struct VertexRandomOpts {
    /// Amount: the largest distance a vertex moves.
    pub offset: f64,
    /// Uniform `0..1`: raise towards 1 for the same distance on every vertex.
    pub uniform: f64,
    /// Normal `0..1`: how far each direction turns towards the vertex normal.
    pub normal: f64,
    pub seed: u32,
}

/// Move the vertices `sel` (all when `None`) as Blender's Randomize does.
pub fn vertex_random(mesh: &PolyMesh, o: &VertexRandomOpts, sel: Option<&[bool]>) -> PolyMesh {
    let mut out = mesh.clone();
    let use_normal = o.normal != 0.0;
    let normals = if use_normal { vertex_normals(mesh) } else { Vec::new() };
    let mut rng = BlenderRng::new(o.seed);
    #[expect(clippy::cast_possible_truncation, reason = "Blender's factors are single precision")]
    let (uniform, normal) = (o.uniform as f32, o.normal as f32);
    for v in 0..mesh.verts.len() {
        if sel.is_some_and(|s| !s[v]) {
            continue;
        }
        let t = (uniform + (1.0 - uniform) * rng.get_float()).fmax(0.0);
        let r = rng.get_unit_float3();
        let mut dir = Vec3::new(f64::from(r[0]), f64::from(r[1]), f64::from(r[2]));
        if use_normal {
            let nv = normals[v];
            let no = if dir.dot(nv) < 0.0 { -nv } else { nv };
            dir = slerp_safe(dir, no, f64::from(normal));
        }
        out.verts[v] += dir * (o.offset * f64::from(t));
    }
    out
}

/// Blender's `interp_v3_v3v3_slerp_safe` for unit vectors at most 90 degrees apart.
fn slerp_safe(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    let cosom = a.dot(b);
    if cosom.abs() < 1.0 - 1e-4 {
        let omega = cosom.facos();
        let s = omega.fsin();
        a * (((1.0 - t) * omega).fsin() / s) + b * ((t * omega).fsin() / s)
    } else {
        a * (1.0 - t) + b * t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_vertex_matches_blender() {
        // Blender 5.1: transform.vertex_random(offset=0.3, seed=0) moves a vertex at the origin
        // (the first one) to (0.0364962, 0.0252654, 0.0256142); uniform=0.5, seed=7 to
        // (-0.0171934, 0.1760921, 0.0691612).
        let mut m = PolyMesh::new();
        m.add_vert(Vec3::ZERO);
        let a = vertex_random(&m, &VertexRandomOpts { offset: 0.3, ..Default::default() }, None).verts[0];
        assert!((a - Vec3::new(0.036_496_25, 0.025_265_36, 0.025_614_16)).len() < 1e-6, "{a:?}");
        let b = vertex_random(&m, &VertexRandomOpts { offset: 0.3, uniform: 0.5, seed: 7, ..Default::default() }, None).verts[0];
        assert!((b - Vec3::new(-0.017_193_42, 0.176_092_12, 0.069_161_24)).len() < 1e-6, "{b:?}");
    }
}
