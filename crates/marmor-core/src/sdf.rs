//! Signed distance fields as values (parity backlog N3: Blender's Mesh to Volume / Mesh to SDF
//! Grid, Volume to Mesh / Grid to Mesh, SDF Grid Boolean, Offset, Fillet / Mean filters), and the
//! everyday shortcut `offset(part, d)`.
//!
//! An [`Sdf`] is a small expression tree whose leaves are closed parts. Nothing is sampled until
//! [`to_mesh`]: then the whole tree is evaluated on one voxel grid (the part leaves in a narrow
//! band of exact distances wide enough for every offset, blend and displacement above them, signs
//! from exact crossing parity) and the zero level is meshed with surface nets (the scheme of
//! `skin` and `remesh`): ambiguous cells are filled so the result is always a closed 2-manifold,
//! vertices are pulled onto the interpolated zero level inside their cell, and the result is
//! checked for self-intersection before it is returned.
//!
//! Sign convention: negative inside.

use crate::fmath::Fmath;
use crate::formula::{Formula, Point};
use crate::invariants::MeshInvariants;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use crate::noise::Texture;
use crate::sampling::MeshSampler;
use crate::sdf_body::{Cones, Mouth, Plates};
use crate::sdf_hulls::Hulls;
use smallvec::smallvec;
use std::sync::Arc;

/// Cells per axis at most.
pub const MAX_CELLS_PER_AXIS: usize = 320;
/// Grid nodes at most.
pub const MAX_NODES: usize = 12_000_000;
/// The same for fields worked out point by point, which hold one number a node.
const MAX_CELLS_BODY: usize = 640;
const MAX_NODES_BODY: usize = if cfg!(target_arch = "wasm32") { MAX_NODES } else { 48_000_000 };

/// A signed distance field expression.
#[derive(Clone)]
pub enum Sdf {
    /// The exact signed distance of a closed part.
    Part(Arc<PolyMesh>),
    /// Union of balls of one radius around points (Blender's Points to SDF Grid).
    Points(Arc<Vec<Vec3>>, f64),
    /// Union; `blend > 0` is a smooth (polynomial smooth-min) union over about `blend`.
    Union(Arc<Sdf>, Arc<Sdf>, f64),
    /// `a` minus `b`, smooth with `blend > 0`.
    Cut(Arc<Sdf>, Arc<Sdf>, f64),
    /// Intersection, smooth with `blend > 0`.
    Intersect(Arc<Sdf>, Arc<Sdf>, f64),
    /// Grow (`d > 0`) or shrink the solid by a distance.
    Offset(Arc<Sdf>, f64),
    /// Hollow: keep a wall of thickness `t` inside the surface.
    Shell(Arc<Sdf>, f64),
    /// Mean filter over a radius (rounds edges and small features, like a fillet).
    Smooth(Arc<Sdf>, f64),
    /// Grow by `strength * (texture(p * scale) - midlevel)`.
    Displace(Arc<Sdf>, SdfTexture),
    /// Grow by a script expression of `x, y, z` (evaluated by the caller); `bound` is the largest
    /// growth the caller promises (used for the bounds).
    Expr(Arc<Sdf>, String, f64),
    /// The same with a compiled formula.
    Formula(Arc<Sdf>, Arc<Formula>, f64),
    /// Round cones melted into one body.
    Cones(Arc<Cones>),
    /// Thin flat plates: fins, webs, ears.
    Plates(Arc<Plates>),
    Hulls(Arc<Hulls>),
    /// A head with a mouth: meshed open, handed over shut.
    Mouth(Arc<Mouth>),
}

/// A procedural texture displacement.
#[derive(Clone, Debug)]
pub struct SdfTexture {
    pub texture: Texture,
    pub strength: f64,
    pub scale: f64,
    pub midlevel: f64,
    pub seed: u64,
}

fn grow(b: Aabb, d: f64) -> Aabb {
    Aabb { min: b.min - Vec3::splat(d), max: b.max + Vec3::splat(d) }
}

fn join(a: Aabb, b: Aabb) -> Aabb {
    Aabb { min: a.min.min(b.min), max: a.max.max(b.max) }
}

fn common(a: Aabb, b: Aabb) -> Option<Aabb> {
    let r = Aabb { min: a.min.max(b.min), max: a.max.min(b.max) };
    r.is_valid().then_some(r)
}

/// How far from the zero level a field must be exact.
///
/// Every blend above a shape asks for its own size more. Down a long chain of blends that adds
/// up to the size of the model, although a value four blends away reaches the surface through
/// four interpolations, each of which has already dropped to nothing: the blends' share stops at
/// four times the largest.
#[derive(Debug, Clone, Copy)]
struct Band {
    base: f64,
    blends: f64,
    most: f64,
}

impl Band {
    fn width(self) -> f64 {
        self.base + self.blends.fmin(self.most)
    }
    fn blend(self, k: f64) -> Self {
        Self { blends: self.blends + k, ..self }
    }
    fn wider(self, d: f64) -> Self {
        Self { base: self.base + d, ..self }
    }
}

/// Fields of the parts, worked out ahead a few at a time on as many threads.
struct Leaves<'a> {
    todo: std::vec::IntoIter<(&'a Arc<PolyMesh>, f64)>,
    ready: std::collections::VecDeque<PartField>,
}

/// One part's field on its own box of the grid, and the value everywhere else.
struct PartField {
    from: [usize; 3],
    n: [usize; 3],
    val: Vec<f64>,
    need: f64,
}

/// Parts measured at once: each holds five numbers per node of its box while it is worked on.
const PARTS_AT_ONCE: usize = 8;

impl Leaves<'_> {
    fn next(&mut self, g: &Grid) -> PartField {
        if self.ready.is_empty() {
            let batch: Vec<_> = self.todo.by_ref().take(PARTS_AT_ONCE).collect();
            self.ready.extend(crate::bake::parallel(batch.len(), |i| part_field(batch[i].0, g, batch[i].1)));
        }
        self.ready.pop_front().expect("eval meets the parts in the order leaves() lists them")
    }
}

impl Sdf {
    /// Leaf of a closed part; open surfaces and empty parts are refused.
    pub fn part(mesh: &PolyMesh) -> Result<Self, String> {
        if mesh.surface {
            return Err("sdf needs a closed solid (this part is an open surface); thicken() it first".into());
        }
        if mesh.faces.is_empty() {
            return Err("sdf needs a part with faces".into());
        }
        Ok(Self::Part(Arc::new(mesh.clone())))
    }

    /// Is it worked out point by point (built from cones and plates, no part in it)?
    fn is_body(&self) -> bool {
        self.at_ok().is_ok()
    }

    /// Can the field be asked at any point, without a grid?
    pub fn at_ok(&self) -> Result<(), String> {
        match self {
            Sdf::Cones(_) | Sdf::Plates(_) | Sdf::Hulls(_) | Sdf::Mouth(_) => Ok(()),
            Sdf::Union(a, b, _) | Sdf::Cut(a, b, _) | Sdf::Intersect(a, b, _) => a.at_ok().and(b.at_ok()),
            Sdf::Offset(a, _) | Sdf::Shell(a, _) | Sdf::Displace(a, _) | Sdf::Formula(a, _, _) => a.at_ok(),
            Sdf::Part(_) | Sdf::Points(..) => Err("the field holds a part; only fields of sdf_cones, sdf_plates and sdf_hulls can be asked at a point".into()),
            Sdf::Smooth(..) => Err("the field is smoothed over a grid (sdf_smooth); use blend= instead".into()),
            Sdf::Expr(..) => Err("the expression of sdf_displace uses more than a formula can".into()),
        }
    }

    /// The field at a point; only where [`Self::at_ok`] holds (else far outside).
    pub fn at(&self, p: Vec3) -> f64 {
        match self {
            Sdf::Cones(c) => c.at(p),
            Sdf::Plates(c) => c.at(p),
            Sdf::Hulls(c) => c.at(p),
            Sdf::Mouth(m) => m.at(p),
            Sdf::Union(a, b, k) => smin(a.at(p), b.at(p), *k),
            Sdf::Cut(a, b, k) => -smin(-a.at(p), b.at(p), *k),
            Sdf::Intersect(a, b, k) => -smin(-a.at(p), -b.at(p), *k),
            Sdf::Offset(a, d) => a.at(p) - d,
            Sdf::Shell(a, t) => {
                let v = a.at(p);
                v.fmax(-(v + t))
            }
            Sdf::Displace(a, t) => a.at(p) - t.strength * (t.texture.sample(p * t.scale, t.seed) - t.midlevel),
            Sdf::Formula(a, f, bound) => grown(a.at(p), f, *bound, p),
            Sdf::Part(_) | Sdf::Points(..) | Sdf::Smooth(..) | Sdf::Expr(..) => f64::MAX,
        }
    }

    /// The most that growth and hollows can add to the field between two points close together.
    pub(crate) fn jump(&self) -> f64 {
        match self {
            Sdf::Union(a, b, _) | Sdf::Cut(a, b, _) | Sdf::Intersect(a, b, _) => a.jump().fmax(b.jump()),
            Sdf::Offset(a, _) | Sdf::Shell(a, _) | Sdf::Smooth(a, _) => a.jump(),
            Sdf::Displace(a, t) => a.jump() + t.strength.abs(),
            Sdf::Expr(a, _, b) | Sdf::Formula(a, _, b) => a.jump() + 2.0 * b.abs(),
            Sdf::Mouth(m) => m.head.jump(),
            Sdf::Part(_) | Sdf::Points(..) | Sdf::Cones(_) | Sdf::Plates(_) | Sdf::Hulls(_) => 0.0,
        }
    }

    /// The mouth that [`to_mesh`] has to shut, if the field is one.
    fn mouth(&self) -> Option<&Mouth> {
        match self {
            Sdf::Mouth(m) => Some(m),
            Sdf::Offset(a, _) => a.mouth(),
            _ => None,
        }
    }

    /// A mouth with something built on top of it.
    fn buried_mouth(&self) -> bool {
        match self {
            Sdf::Offset(a, _) => a.buried_mouth(),
            Sdf::Mouth(m) => m.head.has_mouth(),
            o => o.has_mouth(),
        }
    }

    pub(crate) fn has_mouth(&self) -> bool {
        match self {
            Sdf::Mouth(_) => true,
            Sdf::Union(a, b, _) | Sdf::Cut(a, b, _) | Sdf::Intersect(a, b, _) => a.has_mouth() || b.has_mouth(),
            Sdf::Offset(a, _) | Sdf::Shell(a, _) | Sdf::Smooth(a, _) | Sdf::Displace(a, _) | Sdf::Expr(a, _, _) | Sdf::Formula(a, _, _) => a.has_mouth(),
            Sdf::Part(_) | Sdf::Points(..) | Sdf::Cones(_) | Sdf::Plates(_) | Sdf::Hulls(_) => false,
        }
    }

    /// Box the result could fill (`None` = empty).
    pub(crate) fn bounds(&self) -> Option<Aabb> {
        self.reach().map(|(b, slack)| grow(b, slack))
    }

    /// A box and a slack such that every point where the field is `<= d` (any `d >= 0`) lies in
    /// the box grown by `d + slack`.
    ///
    /// A blend of size `k` lowers the field by at most `k/4`, and only where both shapes are near:
    /// within `k/4` of one and `1.25 k` of the other. So a union swells where its shapes meet and
    /// nowhere else, however many limbs are chained; growing the whole box by `k` each time made
    /// a tree of thirty twigs stand in a grid several times its size.
    fn reach(&self) -> Option<(Aabb, f64)> {
        let plain = |b: Aabb| Some((b, 0.0));
        match self {
            Sdf::Part(m) => plain(m.aabb()),
            Sdf::Points(p, r) => {
                let first = *p.first()?;
                let (lo, hi) = p.iter().fold((first, first), |(lo, hi), q| (lo.min(*q), hi.max(*q)));
                plain(grow(Aabb { min: lo, max: hi }, *r))
            }
            Sdf::Union(a, b, k) => match (a.bounds(), b.bounds()) {
                (Some(x), Some(y)) => {
                    let mut all = join(x, y);
                    let mut slack = 0.0;
                    if *k > 0.0 {
                        for (p, q) in [(x, y), (y, x)] {
                            match common(grow(p, 0.25 * k), grow(q, 1.25 * k)) {
                                Some(c) => all = join(all, c),
                                None => slack = 0.25 * k,
                            }
                        }
                    }
                    Some((all, slack))
                }
                (x, y) => x.or(y).and_then(plain),
            },
            // Cutting and intersecting only take away, blended or not.
            Sdf::Cut(a, _, _) => a.reach(),
            Sdf::Intersect(a, b, _) => common(a.bounds()?, b.bounds()?).and_then(plain),
            Sdf::Offset(a, d) => a.bounds().and_then(|b| plain(grow(b, d.fmax(0.0)))),
            Sdf::Shell(a, _) => a.reach(),
            Sdf::Smooth(a, r) => a.bounds().and_then(|b| plain(grow(b, *r))),
            Sdf::Displace(a, t) => a.bounds().and_then(|b| plain(grow(b, t.strength.abs()))),
            Sdf::Expr(a, _, bound) | Sdf::Formula(a, _, bound) => a.bounds().and_then(|b| plain(grow(b, bound.abs()))),
            Sdf::Cones(c) => plain(c.bounds()),
            Sdf::Plates(c) => plain(c.bounds()),
            Sdf::Hulls(c) => plain(c.bounds()),
            Sdf::Mouth(m) => m.bounds().and_then(plain),
        }
    }

    /// The largest blend size in the tree.
    fn max_blend(&self) -> f64 {
        match self {
            Sdf::Part(_) | Sdf::Points(..) | Sdf::Plates(_) | Sdf::Hulls(_) => 0.0,
            Sdf::Cones(c) => c.blend(),
            Sdf::Mouth(m) => m.head.max_blend(),
            Sdf::Union(a, b, k) | Sdf::Cut(a, b, k) | Sdf::Intersect(a, b, k) => a.max_blend().fmax(b.max_blend()).fmax(*k),
            Sdf::Offset(a, _) | Sdf::Shell(a, _) | Sdf::Smooth(a, _) | Sdf::Displace(a, _) | Sdf::Expr(a, _, _) | Sdf::Formula(a, _, _) => a.max_blend(),
        }
    }

    /// The parts of the tree in the order [`eval`] meets them, each with the band it must be
    /// exact in.
    fn leaves<'a>(&'a self, need: Band, out: &mut Vec<(&'a Arc<PolyMesh>, f64)>) {
        match self {
            Sdf::Part(m) => out.push((m, need.width())),
            Sdf::Points(..) | Sdf::Cones(_) | Sdf::Plates(_) | Sdf::Hulls(_) | Sdf::Mouth(_) => {}
            Sdf::Union(a, b, k) | Sdf::Cut(a, b, k) | Sdf::Intersect(a, b, k) => {
                a.leaves(need.blend(*k), out);
                b.leaves(need.blend(*k), out);
            }
            Sdf::Offset(a, d) => a.leaves(need.wider(d.abs()), out),
            Sdf::Shell(a, t) => a.leaves(need.wider(*t), out),
            Sdf::Smooth(a, r) => a.leaves(need.wider(2.0 * r), out),
            Sdf::Displace(a, t) => a.leaves(need.wider(t.strength.abs()), out),
            Sdf::Expr(a, _, bound) | Sdf::Formula(a, _, bound) => a.leaves(need.wider(bound.abs()), out),
        }
    }

    /// The voxel picked from the shape (Marmor's automatic size): about 96 cells across the
    /// largest side, at least 6 across the smallest part and 3 across the thinnest shell wall,
    /// within the cell limit. `None` for an empty field.
    pub fn auto_voxel(&self) -> Option<f64> {
        let size = self.bounds()?.size();
        let max_axis = size.x.fmax(size.y).fmax(size.z);
        Some((max_axis / 96.0).fmin(self.min_part_size() / 6.0).fmin(self.min_wall() / 3.0).fmax(max_axis / if self.is_body() { MAX_CELLS_BODY } else { MAX_CELLS_PER_AXIS } as f64))
    }

    /// The smallest part's smallest box side (for the voxel count across it).
    pub fn smallest_part(&self) -> f64 {
        self.min_part_size()
    }

    /// The field survives sampling at voxel `h`: every part at least two voxels across and every
    /// shell wall at least one (else the mesh would lose pieces or come out empty).
    pub fn keeps_at(&self, h: f64) -> bool {
        self.min_part_size() >= 2.0 * h && self.min_wall() >= h
    }

    /// Smallest feature size hint for the default voxel (the smallest part box side).
    fn min_part_size(&self) -> f64 {
        match self {
            Sdf::Part(m) => {
                let s = m.aabb().size();
                s.x.fmin(s.y).fmin(s.z)
            }
            Sdf::Points(_, r) => 2.0 * r,
            Sdf::Cones(c) => c.thinnest(),
            Sdf::Plates(c) => c.thinnest(),
            Sdf::Hulls(c) => c.thinnest(),
            Sdf::Mouth(m) => m.head.min_part_size(),
            Sdf::Union(a, b, _) | Sdf::Cut(a, b, _) | Sdf::Intersect(a, b, _) => a.min_part_size().fmin(b.min_part_size()),
            Sdf::Offset(a, _) | Sdf::Shell(a, _) | Sdf::Smooth(a, _) | Sdf::Displace(a, _) | Sdf::Expr(a, _, _) | Sdf::Formula(a, _, _) => a.min_part_size(),
        }
    }

    fn min_wall(&self) -> f64 {
        match self {
            Sdf::Part(_) | Sdf::Points(..) | Sdf::Cones(_) | Sdf::Plates(_) | Sdf::Hulls(_) => f64::INFINITY,
            Sdf::Mouth(m) => m.thinnest(),
            Sdf::Union(a, b, _) | Sdf::Cut(a, b, _) | Sdf::Intersect(a, b, _) => a.min_wall().fmin(b.min_wall()),
            Sdf::Shell(a, t) => a.min_wall().fmin(*t),
            Sdf::Offset(a, _) | Sdf::Smooth(a, _) | Sdf::Displace(a, _) | Sdf::Expr(a, _, _) | Sdf::Formula(a, _, _) => a.min_wall(),
        }
    }

    /// A one-line description (for notes and errors).
    pub fn describe(&self) -> String {
        match self {
            Sdf::Part(m) => format!("part({} faces)", m.faces.len()),
            Sdf::Points(p, r) => format!("points({}, radius={r})", p.len()),
            Sdf::Union(a, b, k) => format!("union({}, {}{})", a.describe(), b.describe(), blend_txt(*k)),
            Sdf::Cut(a, b, k) => format!("cut({}, {}{})", a.describe(), b.describe(), blend_txt(*k)),
            Sdf::Intersect(a, b, k) => format!("intersect({}, {}{})", a.describe(), b.describe(), blend_txt(*k)),
            Sdf::Offset(a, d) => format!("offset({}, {d})", a.describe()),
            Sdf::Shell(a, t) => format!("shell({}, {t})", a.describe()),
            Sdf::Smooth(a, r) => format!("smooth({}, {r})", a.describe()),
            Sdf::Displace(a, t) => format!("displace({}, {})", a.describe(), t.strength),
            Sdf::Formula(a, f, _) => format!("displace({}, {f:?})", a.describe()),
            Sdf::Cones(c) => format!("cones({}{}, #{:x})", c.list.len(), if c.mirror { ", mirrored" } else { "" }, print_of(&format!("{c:?}"))),
            Sdf::Plates(c) => format!("plates(#{:x})", print_of(&format!("{c:?}"))),
            Sdf::Hulls(c) => format!("hulls(#{:x})", print_of(&format!("{c:?}"))),
            Sdf::Mouth(m) => format!("mouth({}, #{:x})", m.head.describe(), print_of(&format!("{:?}", m.shape))),
            Sdf::Expr(a, e, _) => format!("displace({}, \"{e}\")", a.describe()),
        }
    }
}

impl std::fmt::Debug for Sdf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "sdf {}", self.describe())
    }
}

/// A short fingerprint, so that two fields that differ read differently.
fn print_of(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)) & 0xffff_ffff
}

/// A field grown by a formula. Further than the growth can reach the field keeps its value.
fn grown(v: f64, f: &Formula, bound: f64, p: Vec3) -> f64 {
    if v.abs() > 3.0 * bound {
        return v;
    }
    let d = f.eval(&Point { p, d: v, ..Default::default() });
    if d.is_finite() { v - d.clamp(-bound, bound) } else { v }
}

fn blend_txt(k: f64) -> String {
    if k > 0.0 {
        format!(", blend={k}")
    } else {
        String::new()
    }
}

/// Options for [`to_mesh`].
/// Blender's default Voxel Size of Mesh to SDF Grid and Points to SDF Grid.
pub const BLENDER_VOXEL: f64 = 0.3;

#[derive(Debug, Clone, Default)]
pub struct ToMeshOpts {
    /// Voxel size; `None` picks one from the size of the shape.
    pub voxel: Option<f64>,
    /// 0..1: merge faces in flat regions (Blender's adaptivity); 0 keeps the uniform voxel mesh.
    pub adaptivity: f64,
    /// Boxes with a finer voxel (a face on a wide body). Outside of them the voxel grows back
    /// slowly. Only for fields that are worked out point by point.
    pub fine: Vec<Fine>,
    /// The mesh adapts: cubes of `voxel` where the body is calm, down to this size at thin walls,
    /// edges and small details. Only for fields that are worked out point by point.
    pub detail: Option<f64>,
    /// Loose pieces smaller than this are dropped (with `detail` never less than five of the
    /// smallest cubes).
    pub crumbs: Option<f64>,
}

/// A box of a body that gets a voxel of its own.
#[derive(Debug, Clone, Copy)]
pub struct Fine {
    pub min: Vec3,
    pub max: Vec3,
    pub voxel: f64,
}

/// The sampled grid.
struct Grid {
    origin: Vec3,
    h: f64,
    n: [usize; 3],
    /// The planes of an uneven grid; empty when every step is `h`.
    at: [Vec<f64>; 3],
}

/// Planes of an uneven grid from `from` to at least `to`: `voxel` wide, finer inside the spans,
/// a tenth of a step more for each step away from them.
fn planes(from: f64, to: f64, voxel: f64, spans: &[(f64, f64, f64)], most: usize) -> Vec<f64> {
    let step = |p: f64| {
        spans.iter().fold(voxel, |s, &(a, b, v)| s.fmin(v + 0.1 * (a - p).fmax(p - b).fmax(0.0)))
    };
    let mut out = vec![from];
    let mut p = from;
    while p < to && out.len() <= most {
        // Also ask one step ahead, so that the grid is fine before the box begins.
        let s = step(p);
        p += s.fmin(step(p + s));
        out.push(p);
    }
    out
}

impl Grid {
    fn len(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }
    fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }
    fn pos(&self, x: usize, y: usize, z: usize) -> Vec3 {
        if self.at[0].is_empty() {
            return self.origin + Vec3::new(x as f64, y as f64, z as f64) * self.h;
        }
        Vec3::new(self.at[0][x], self.at[1][y], self.at[2][z])
    }
}

/// Per-node evaluator for `Sdf::Expr` leaves: `(expression, point) -> growth`.
pub type ExprEval<'a> = dyn FnMut(&str, Vec3) -> Result<f64, String> + 'a;

/// Mesh the zero level of `sdf`. Faces are tagged `sdf`.
pub fn to_mesh(sdf: &Sdf, o: &ToMeshOpts, expr: &mut ExprEval, op_id: u32) -> Result<PolyMesh, String> {
    let bb = sdf.bounds().ok_or("the field is empty (the intersection of the shapes is empty)")?;
    let size = bb.size();
    let max_axis = size.x.fmax(size.y).fmax(size.z);
    if !(max_axis.is_finite() && max_axis > 0.0) {
        return Err("the field has no extent".into());
    }
    let h = match o.voxel {
        Some(v) if v.is_finite() && v > 0.0 => v,
        Some(v) => return Err(format!("voxel must be > 0 (got {v})")),
        None => sdf.auto_voxel().ok_or("the field is empty")?,
    };
    if sdf.buried_mouth() {
        return Err("sdf_mouth must be the last step before to_mesh: add plates, growth and cuts to the head first".into());
    }
    let mut mesh = match o.detail {
        Some(d) => {
            sdf.at_ok().map_err(|e| format!("detail= needs a field that can be asked at any point: {e}"))?;
            crate::sdf_adapt::mesh(sdf, bb, h, d, o.crumbs.unwrap_or(0.0), &o.fine, op_id)?
        }
        None => {
            let m = even(sdf, o, bb, h, expr, op_id)?;
            match o.crumbs {
                Some(c) if c > 0.0 => crate::sdf_adapt::without_specks(&m, c, op_id),
                _ => m,
            }
        }
    };
    if o.adaptivity > 0.0 {
        let a = o.adaptivity.clamp(0.0, 1.0);
        let target = ((mesh.faces.len() as f64) * (1.0 - 0.9 * a)).round() as usize;
        if let Ok(d) = crate::ops::decimate_mesh(&mesh, 1.0 - 0.9 * a, Some(target.max(8)), op_id) {
            let inv = MeshInvariants::compute(&d);
            if inv.is_valid_solid() && no_self_intersection(&d) {
                mesh = d;
                mesh.tag_all_faces("sdf");
            }
        }
    }
    if let Some(m) = sdf.mouth() {
        shut_mouth(&mut mesh, m)?;
    }
    Ok(mesh)
}

/// Mesh on one grid: the same voxel everywhere, or planes that lie closer in the `fine` boxes.
fn even(sdf: &Sdf, o: &ToMeshOpts, bb: Aabb, h: f64, expr: &mut ExprEval, op_id: u32) -> Result<PolyMesh, String> {
    let size = bb.size();
    let max_axis = size.x.fmax(size.y).fmax(size.z);
    let margin = 2.0 * h;
    let origin = bb.min - Vec3::splat(margin);
    let span = size + Vec3::splat(2.0 * margin);
    let mut n = [(span.x / h).ceil() as usize + 1, (span.y / h).ceil() as usize + 1, (span.z / h).ceil() as usize + 1];
    let body = sdf.is_body();
    let (cells, nodes) = if body { (MAX_CELLS_BODY, MAX_NODES_BODY) } else { (MAX_CELLS_PER_AXIS, MAX_NODES) };
    let mut at: [Vec<f64>; 3] = Default::default();
    if !o.fine.is_empty() {
        if !body {
            return Err("fine= is for bodies (sdf_cones, sdf_plates, sdf_hulls and what grows on them); a field made from parts has one voxel everywhere".into());
        }
        if let Some(f) = o.fine.iter().find(|f| !(f.voxel.is_finite() && f.voxel > 0.0 && f.voxel <= h)) {
            return Err(format!("the voxel of fine= must be above 0 and at most voxel={h:.4} (got {})", f.voxel));
        }
        let end = origin + span;
        let along = |pick: fn(Vec3) -> f64| -> Vec<f64> {
            let spans: Vec<(f64, f64, f64)> = o.fine.iter().map(|f| (pick(f.min), pick(f.max), f.voxel)).collect();
            planes(pick(origin), pick(end), h, &spans, cells + 6)
        };
        at = [along(|p| p.x), along(|p| p.y), along(|p| p.z)];
        n = [at[0].len(), at[1].len(), at[2].len()];
    }
    if n.iter().any(|&k| k > cells + 5) || n[0] * n[1] * n[2] > nodes {
        if !at[0].is_empty() {
            return Err(format!("voxel {h:.4} with fine= needs more than {cells} cells on an axis or {nodes} in all ({}x{}x{}); use a smaller box or larger voxels", n[0], n[1], n[2]));
        }
        let floor = (max_axis / cells as f64).fmax(h * (n[0] as f64 * n[1] as f64 * n[2] as f64 / nodes as f64).fcbrt());
        return Err(format!("voxel {h:.4} needs a {}x{}x{} grid (at most {cells} cells per axis and {nodes} in all); use voxel >= {floor:.4}", n[0], n[1], n[2]));
    }
    let g = Grid { origin, h, n, at };
    let mut val = if body {
        body_grid(sdf, &g)
    } else {
        let band = Band { base: 3.0 * h, blends: 0.0, most: 4.0 * sdf.max_blend() };
        let mut todo = Vec::new();
        sdf.leaves(band, &mut todo);
        let mut parts = Leaves { todo: todo.into_iter(), ready: Default::default() };
        eval(sdf, &g, band, &mut parts, expr)?
    };
    // Keep the surface off grid nodes so every crossing is strict; the outer layer is outside.
    let eps = 1e-7 * h;
    for v in val.iter_mut() {
        if !v.is_finite() {
            *v = f64::MAX;
        } else if v.abs() < eps {
            *v = eps;
        }
    }
    for z in 0..n[2] {
        for y in 0..n[1] {
            for x in 0..n[0] {
                if x == 0 || y == 0 || z == 0 || x == n[0] - 1 || y == n[1] - 1 || z == n[2] - 1 {
                    let i = g.idx(x, y, z);
                    val[i] = val[i].fmax(eps);
                }
            }
        }
    }
    polygonize(&g, &mut val, op_id)
}

/// Move the open mouth's vertices to where they lie when it is shut, and store the share of the
/// jaw bone as the vertex group `jaw`: turning the bone by the opening angle opens it again.
fn shut_mouth(mesh: &mut PolyMesh, m: &Mouth) -> Result<(), String> {
    use crate::attributes::{ensure_layer, write, AttrType, Domain, Role};
    let share: Vec<f64> = mesh.verts.iter().map(|v| m.jaw(*v)).collect();
    for v in mesh.verts.iter_mut() {
        *v = m.shut(*v);
    }
    let li = ensure_layer(mesh, "jaw", Domain::Point, AttrType::Float, Role::VertexGroup)?;
    let all: Vec<usize> = (0..share.len()).collect();
    write(mesh, li, &all, |i| [share[i] as f32, 0.0, 0.0, 0.0]);
    // Shut lips lie on each other.
    mesh.attrs.touching = true;
    Ok(())
}

/// A body's field on the grid. Each block of nodes is asked in its middle first; far from the
/// surface that one value stands for the block.
fn body_grid(sdf: &Sdf, g: &Grid) -> Vec<f64> {
    const B: usize = 4;
    // Growth and a mouth change faster than one unit per unit; blocks that near are worked out.
    let layers = crate::bake::parallel(g.n[2].div_ceil(B), |lz| {
        let (z0, z1) = (lz * B, ((lz + 1) * B).min(g.n[2]));
        let row = g.n[0] * g.n[1];
        let mut out = vec![0.0f64; row * (z1 - z0)];
        for y0 in (0..g.n[1]).step_by(B) {
            for x0 in (0..g.n[0]).step_by(B) {
                let (x1, y1) = ((x0 + B).min(g.n[0]), (y0 + B).min(g.n[1]));
                let (lo, hi) = (g.pos(x0, y0, z0), g.pos(x1 - 1, y1 - 1, z1 - 1));
                let v = sdf.at((lo + hi) * 0.5);
                let far = 4.0 * (0.5 * (hi - lo).len() + 0.5 * g.h * 3f64.sqrt());
                let whole = v.abs() > far + sdf.jump();
                for z in z0..z1 {
                    for y in y0..y1 {
                        for x in x0..x1 {
                            out[(z - z0) * row + y * g.n[0] + x] = if whole { v } else { sdf.at(g.pos(x, y, z)) };
                        }
                    }
                }
            }
        }
        out
    });
    layers.concat()
}

/// Evaluate the tree on every grid node. `need` = how far from the zero level the values must be
/// exact (everything further only needs the right sign).
fn eval(sdf: &Sdf, g: &Grid, need: Band, parts: &mut Leaves, expr: &mut ExprEval) -> Result<Vec<f64>, String> {
    Ok(match sdf {
        Sdf::Part(_) => parts.next(g).spread(g),
        Sdf::Points(p, r) => points_grid(p, *r, g, need.width()),
        Sdf::Union(a, b, k) | Sdf::Cut(a, b, k) | Sdf::Intersect(a, b, k) => {
            let va = eval(a, g, need.blend(*k), parts, expr)?;
            let vb = eval(b, g, need.blend(*k), parts, expr)?;
            let k = *k;
            va.iter()
                .zip(&vb)
                .map(|(&x, &y)| match sdf {
                    Sdf::Union(..) => smin(x, y, k),
                    Sdf::Intersect(..) => -smin(-x, -y, k),
                    _ => -smin(-x, y, k),
                })
                .collect()
        }
        Sdf::Offset(a, d) => eval(a, g, need.wider(d.abs()), parts, expr)?.into_iter().map(|v| v - d).collect(),
        Sdf::Shell(a, t) => eval(a, g, need.wider(*t), parts, expr)?.into_iter().map(|v| v.fmax(-(v + t))).collect(),
        Sdf::Smooth(a, r) => {
            let v = eval(a, g, need.wider(2.0 * r), parts, expr)?;
            mean_filter(g, v, *r)
        }
        Sdf::Displace(a, t) => {
            let mut v = eval(a, g, need.wider(t.strength.abs()), parts, expr)?;
            for z in 0..g.n[2] {
                for y in 0..g.n[1] {
                    for x in 0..g.n[0] {
                        let i = g.idx(x, y, z);
                        let p = g.pos(x, y, z);
                        v[i] -= t.strength * (t.texture.sample(p * t.scale, t.seed) - t.midlevel);
                    }
                }
            }
            v
        }
        Sdf::Cones(_) | Sdf::Plates(_) | Sdf::Hulls(_) | Sdf::Mouth(_) => {
            let row = g.n[0] * g.n[1];
            crate::bake::parallel(g.n[2], |z| (0..row).map(|i| sdf.at(g.pos(i % g.n[0], i / g.n[0], z))).collect::<Vec<f64>>()).concat()
        }
        Sdf::Formula(a, f, bound) => {
            let v = eval(a, g, need.wider(bound.abs()), parts, expr)?;
            let row = g.n[0] * g.n[1];
            crate::bake::parallel(g.n[2], |z| (0..row).map(|i| grown(v[z * row + i], f, *bound, g.pos(i % g.n[0], i / g.n[0], z))).collect::<Vec<f64>>()).concat()
        }
        Sdf::Expr(a, src, bound) => {
            let mut v = eval(a, g, need.wider(bound.abs()), parts, expr)?;
            // Only nodes near the zero level can change sign; far nodes keep the child's value
            // (the expression is promised to stay within `bound`).
            let near = need.width() + bound.abs();
            for z in 0..g.n[2] {
                for y in 0..g.n[1] {
                    for x in 0..g.n[0] {
                        let i = g.idx(x, y, z);
                        if v[i].abs() > near {
                            continue;
                        }
                        let d = expr(src, g.pos(x, y, z))?;
                        if !d.is_finite() {
                            return Err(format!("expression \"{src}\" gave {d}"));
                        }
                        v[i] -= d;
                    }
                }
            }
            v
        }
    })
}

/// Distance to the union of balls of radius `r` around `pts`: exact within `need` of the
/// surface (every node within `r + need` of a centre is visited), `need` beyond.
fn points_grid(pts: &[Vec3], r: f64, g: &Grid, need: f64) -> Vec<f64> {
    let mut val = vec![need; g.len()];
    let reach = r + need;
    let cell = |v: f64, o: f64, k: usize| -> (usize, usize) {
        let lo = ((v - reach - o) / g.h).floor().fmax(0.0) as usize;
        let hi = (((v + reach - o) / g.h).ceil().fmax(0.0) as usize).min(k - 1);
        (lo.min(k - 1), hi)
    };
    for &c in pts {
        let (x0, x1) = cell(c.x, g.origin.x, g.n[0]);
        let (y0, y1) = cell(c.y, g.origin.y, g.n[1]);
        let (z0, z1) = cell(c.z, g.origin.z, g.n[2]);
        for z in z0..=z1 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let i = g.idx(x, y, z);
                    let d = (g.pos(x, y, z) - c).len() - r;
                    if d < val[i] {
                        val[i] = d;
                    }
                }
            }
        }
    }
    val
}

/// Polynomial smooth minimum over `k` (`k = 0`: plain min).
fn smin(a: f64, b: f64, k: f64) -> f64 {
    if k <= 0.0 {
        return a.fmin(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h - k * h * (1.0 - h)
}

/// Signed distance of a closed part on the grid: exact within `need` of its surface, `+-need`
/// beyond (the sign is always exact: crossing parity along each grid line in x).
///
/// Only the nodes within `need` (and two cells) of the part's box can hold anything but `need`, so
/// the work is done on that box of the grid alone: a scene of many small shapes costs what the
/// shapes cost, not shapes x grid.
fn part_field(m: &Arc<PolyMesh>, g: &Grid, need: f64) -> PartField {
    let bb = m.aabb();
    let reach = need + 3.0 * g.h;
    let first = |v: f64, o: f64, k: usize| (((v - reach - o) / g.h).floor().fmax(0.0) as usize).min(k - 1);
    let last = |v: f64, o: f64, k: usize| (((v + reach - o) / g.h).ceil().fmax(0.0) as usize).min(k - 1);
    let from = [first(bb.min.x, g.origin.x, g.n[0]), first(bb.min.y, g.origin.y, g.n[1]), first(bb.min.z, g.origin.z, g.n[2])];
    let to = [last(bb.max.x, g.origin.x, g.n[0]), last(bb.max.y, g.origin.y, g.n[1]), last(bb.max.z, g.origin.z, g.n[2])];
    let part = SubGrid { g, from, n: std::array::from_fn(|k| to[k] - from[k] + 1) };
    PartField { from, n: part.n, val: part_subgrid(m, &part, need), need }
}

impl PartField {
    /// The field on the whole grid.
    fn spread(self, g: &Grid) -> Vec<f64> {
        let mut out = vec![self.need; g.len()];
        for z in 0..self.n[2] {
            for y in 0..self.n[1] {
                let a = (z * self.n[1] + y) * self.n[0];
                let b = g.idx(self.from[0], self.from[1] + y, self.from[2] + z);
                out[b..b + self.n[0]].copy_from_slice(&self.val[a..a + self.n[0]]);
            }
        }
        out
    }
}

/// A box of nodes of a [`Grid`]; positions are the grid's own, so the values are too.
struct SubGrid<'a> {
    g: &'a Grid,
    from: [usize; 3],
    n: [usize; 3],
}

impl SubGrid<'_> {
    fn len(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }
    fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }
    fn pos(&self, x: usize, y: usize, z: usize) -> Vec3 {
        self.g.pos(self.from[0] + x, self.from[1] + y, self.from[2] + z)
    }
}

fn part_subgrid(m: &Arc<PolyMesh>, g: &SubGrid, need: f64) -> Vec<f64> {
    let sampler = MeshSampler::from_arc(Arc::clone(m), None);
    let n = g.n;
    let h = g.g.h;
    let origin = g.g.origin;
    let mut val = vec![need; g.len()];
    // Signs.
    for z in 0..n[2] {
        for y in 0..n[1] {
            let p0 = g.pos(0, y, z);
            let xs = sampler.crossings_x(p0.y, p0.z);
            if xs.is_empty() {
                continue;
            }
            let mut k = 0usize;
            for x in 0..n[0] {
                let px = origin.x + (g.from[0] + x) as f64 * h;
                while k < xs.len() && xs[k] <= px {
                    k += 1;
                }
                if k % 2 == 1 {
                    val[g.idx(x, y, z)] = -need;
                }
            }
        }
    }
    // Magnitudes: exact closest points within two cells of every triangle, then propagated
    // outward (a closest-point transform: each node tries its neighbours' closest surface points,
    // forward and backward over the grid) until the band `need` is covered.
    const NONE: Vec3 = Vec3 { x: f64::NAN, y: f64::NAN, z: f64::NAN };
    let mut cp = vec![NONE; g.len()];
    let mut best = vec![f64::INFINITY; g.len()];
    let r = 2usize;
    let cell = |v: f64, axis: usize, up: bool| -> usize {
        let t = (v - [origin.x, origin.y, origin.z][axis]) / h;
        let i = if up { t.ceil() + r as f64 } else { t.floor() - r as f64 };
        (i.fmax(0.0) as usize).saturating_sub(g.from[axis]).min(n[axis] - 1)
    };
    for t in &sampler.tris {
        let (a, b, c) = (m.verts[t.v[0]], m.verts[t.v[1]], m.verts[t.v[2]]);
        let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
        for z in cell(lo.z, 2, false)..=cell(hi.z, 2, true) {
            for y in cell(lo.y, 1, false)..=cell(hi.y, 1, true) {
                for x in cell(lo.x, 0, false)..=cell(hi.x, 0, true) {
                    let i = g.idx(x, y, z);
                    let p = g.pos(x, y, z);
                    let q = crate::bvh::closest_pt_on_tri(p, a, b, c);
                    let d2 = (q - p).len_sq();
                    if d2 < best[i] {
                        best[i] = d2;
                        cp[i] = q;
                    }
                }
            }
        }
    }
    if need > (r as f64 - 0.5) * h {
        let limit2 = (need + 2.0 * h) * (need + 2.0 * h);
        let (sx, sy) = (1isize, n[0] as isize);
        let sz = (n[0] * n[1]) as isize;
        // The 13 neighbours before a node in x-fastest order, and their mirror images.
        let mut back: Vec<(isize, isize, isize)> = Vec::new();
        for dz in -1isize..=1 {
            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    let off = dz * sz + dy * sy + dx * sx;
                    if off < 0 {
                        back.push((dx, dy, dz));
                    }
                }
            }
        }
        let rounds = 2 + (need / h / 8.0).ceil() as usize;
        for _ in 0..rounds.min(8) {
            let mut changed = false;
            for dir in [1isize, -1] {
                let zs: Vec<usize> = if dir > 0 { (0..n[2]).collect() } else { (0..n[2]).rev().collect() };
                let ys: Vec<usize> = if dir > 0 { (0..n[1]).collect() } else { (0..n[1]).rev().collect() };
                let xs: Vec<usize> = if dir > 0 { (0..n[0]).collect() } else { (0..n[0]).rev().collect() };
                for &z in &zs {
                    for &y in &ys {
                        for &x in &xs {
                            let i = g.idx(x, y, z);
                            let p = g.pos(x, y, z);
                            for &(dx, dy, dz) in &back {
                                let (qx, qy, qz) = (x as isize + dx * dir, y as isize + dy * dir, z as isize + dz * dir);
                                if qx < 0 || qy < 0 || qz < 0 || qx >= n[0] as isize || qy >= n[1] as isize || qz >= n[2] as isize {
                                    continue;
                                }
                                let c = cp[g.idx(qx as usize, qy as usize, qz as usize)];
                                if c.x.is_nan() {
                                    continue;
                                }
                                let d2 = (c - p).len_sq();
                                if d2 < best[i] && d2 < limit2 {
                                    best[i] = d2;
                                    cp[i] = c;
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }
    for (v, b) in val.iter_mut().zip(&best) {
        let d = b.sqrt();
        if d < need {
            *v = if *v < 0.0 { -d } else { d };
        }
    }
    val
}

/// Separable box mean over radius `r`, twice (close to a Gaussian).
fn mean_filter(g: &Grid, mut v: Vec<f64>, r: f64) -> Vec<f64> {
    let w = ((r / g.h) / 2.0).round().fmax(1.0) as usize;
    for _pass in 0..2 {
        for axis in 0..3 {
            let mut out = v.clone();
            let n = g.n;
            let (na, nb) = match axis {
                0 => (n[1], n[2]),
                1 => (n[0], n[2]),
                _ => (n[0], n[1]),
            };
            for a in 0..na {
                for b in 0..nb {
                    let at = |k: usize| match axis {
                        0 => g.idx(k, a, b),
                        1 => g.idx(a, k, b),
                        _ => g.idx(a, b, k),
                    };
                    let len = n[axis];
                    let line: Vec<f64> = (0..len).map(|k| v[at(k)]).collect();
                    for k in 0..len {
                        let lo = k.saturating_sub(w);
                        let hi = (k + w).min(len - 1);
                        let s: f64 = line[lo..=hi].iter().sum();
                        out[at(k)] = s / (hi - lo + 1) as f64;
                    }
                }
            }
            v = out;
        }
    }
    v
}

const CUBE_EDGES: [(usize, usize); 12] = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];

/// Surface nets with ambiguity filling (always a closed 2-manifold) and vertex projection.
fn polygonize(g: &Grid, val: &mut [f64], op_id: u32) -> Result<PolyMesh, String> {
    let [nx, ny, nz] = g.n;
    let h = g.h;
    let eps = 1e-7 * h;
    let corner = |x: usize, y: usize, z: usize, c: usize| g.idx(x + (c & 1), y + ((c >> 1) & 1), z + ((c >> 2) & 1));
    let mut inside: Vec<bool> = val.iter().map(|&v| v < 0.0).collect();
    let connected = |mask: u8, want: bool| -> bool {
        let members: Vec<usize> = (0..8).filter(|&c| ((mask >> c) & 1 == 1) == want).collect();
        if members.len() <= 1 {
            return true;
        }
        let mut seen = 1u8 << members[0];
        loop {
            let mut grew = false;
            for &(a, b) in &CUBE_EDGES {
                let (ia, ib) = (((mask >> a) & 1 == 1) == want, ((mask >> b) & 1 == 1) == want);
                if !(ia && ib) {
                    continue;
                }
                let (sa, sb) = ((seen >> a) & 1 == 1, (seen >> b) & 1 == 1);
                if sa != sb {
                    seen |= (1 << a) | (1 << b);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        members.iter().all(|&c| (seen >> c) & 1 == 1)
    };
    let mask_at = |inside: &[bool], x: usize, y: usize, z: usize| -> u8 {
        let mut m = 0u8;
        for c in 0..8 {
            if inside[corner(x, y, z, c)] {
                m |= 1 << c;
            }
        }
        m
    };
    for _pass in 0..64 {
        let mut changed = false;
        for z in 1..nz - 2 {
            for y in 1..ny - 2 {
                for x in 1..nx - 2 {
                    let mask = mask_at(&inside, x, y, z);
                    if mask == 0 || mask == 255 {
                        continue;
                    }
                    // One corner at a time, the one the surface passes closest to: filling the whole
                    // cell would leave a cube standing on every sharp ridge and thin twig.
                    let mut mask = mask;
                    while mask != 255 && (!connected(mask, true) || !connected(mask, false)) {
                        let near = (0..8usize)
                            .filter(|&c| (mask >> c) & 1 == 0)
                            .min_by(|&a, &b| val[corner(x, y, z, a)].total_cmp(&val[corner(x, y, z, b)]))
                            .unwrap_or(0);
                        let i = corner(x, y, z, near);
                        inside[i] = true;
                        val[i] = -eps;
                        mask |= 1 << near;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut out = PolyMesh::new();
    let mut cell_vert = vec![u32::MAX; g.len()];
    for z in 0..nz - 1 {
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let mask = mask_at(&inside, x, y, z);
                if mask == 0 || mask == 255 {
                    continue;
                }
                let mut sum = Vec3::ZERO;
                let mut cnt = 0usize;
                for &(a, b) in &CUBE_EDGES {
                    if ((mask >> a) & 1) == ((mask >> b) & 1) {
                        continue;
                    }
                    let (ia, ib) = (corner(x, y, z, a), corner(x, y, z, b));
                    let pa = g.pos(x + (a & 1), y + ((a >> 1) & 1), z + ((a >> 2) & 1));
                    let pb = g.pos(x + (b & 1), y + ((b >> 1) & 1), z + ((b >> 2) & 1));
                    let (va, vb) = (val[ia], val[ib]);
                    let t = if (va - vb).abs() > 1e-300 { (va / (va - vb)).clamp(0.0, 1.0) } else { 0.5 };
                    sum += pa + (pb - pa) * t;
                    cnt += 1;
                }
                let mut p = sum / cnt as f64;
                // Pull onto the trilinear zero level, staying inside the cell.
                let cmin = g.pos(x, y, z);
                let cmax = g.pos(x + 1, y + 1, z + 1);
                let cell = cmax - cmin;
                let cv: [f64; 8] = std::array::from_fn(|c| val[corner(x, y, z, c)]);
                for _ in 0..4 {
                    let l = Vec3::new((p.x - cmin.x) / cell.x, (p.y - cmin.y) / cell.y, (p.z - cmin.z) / cell.z);
                    let (f, grad) = trilinear(&cv, l.x, l.y, l.z);
                    let grad = Vec3::new(grad.x / cell.x, grad.y / cell.y, grad.z / cell.z);
                    let g2 = grad.len_sq();
                    if f.abs() < 1e-9 * h || g2 < 1e-18 {
                        break;
                    }
                    p = (p - grad * (f / g2)).max(cmin).min(cmax);
                }
                cell_vert[g.idx(x, y, z)] = out.add_vert(p) as u32;
            }
        }
    }
    let quad = |out: &mut PolyMesh, v: [u32; 4], flip: bool| {
        let q = if flip { [v[0], v[3], v[2], v[1]] } else { v };
        out.add_face(smallvec![q[0] as usize, q[1] as usize, q[2] as usize, q[3] as usize], op_id, Some("sdf"));
    };
    for z in 1..nz - 1 {
        for y in 1..ny - 1 {
            for x in 1..nx - 1 {
                let s0 = inside[g.idx(x, y, z)];
                if s0 != inside[g.idx(x + 1, y, z)] {
                    let v = [cell_vert[g.idx(x, y - 1, z - 1)], cell_vert[g.idx(x, y, z - 1)], cell_vert[g.idx(x, y, z)], cell_vert[g.idx(x, y - 1, z)]];
                    if v.iter().all(|&i| i != u32::MAX) {
                        quad(&mut out, v, !s0);
                    }
                }
                if s0 != inside[g.idx(x, y + 1, z)] {
                    let v = [cell_vert[g.idx(x - 1, y, z - 1)], cell_vert[g.idx(x - 1, y, z)], cell_vert[g.idx(x, y, z)], cell_vert[g.idx(x, y, z - 1)]];
                    if v.iter().all(|&i| i != u32::MAX) {
                        quad(&mut out, v, !s0);
                    }
                }
                if s0 != inside[g.idx(x, y, z + 1)] {
                    let v = [cell_vert[g.idx(x - 1, y - 1, z)], cell_vert[g.idx(x, y - 1, z)], cell_vert[g.idx(x, y, z)], cell_vert[g.idx(x - 1, y, z)]];
                    if v.iter().all(|&i| i != u32::MAX) {
                        quad(&mut out, v, !s0);
                    }
                }
            }
        }
    }
    if out.faces.is_empty() {
        return Err(format!("the result is empty or thinner than one voxel ({h:.4}); use a smaller voxel"));
    }
    out.ensure_outward_winding();
    sound(&out, h).map(|()| out)
}

/// Closed, manifold and not through itself?
pub(crate) fn sound(m: &PolyMesh, h: f64) -> Result<(), String> {
    let inv = MeshInvariants::compute(m);
    if !inv.is_valid_solid() {
        return Err(format!("the voxel grid ({h:.4}) could not mesh this field cleanly (NM={}, B={}); use a smaller voxel", inv.non_manifold_edges, inv.boundary_edges));
    }
    if let (crate::boolean::OverlapCheck::Overlap, at) = crate::boolean::check_self_intersections_with_witness(m, crate::boolean::self_intersection_budget(m)) {
        let at = crate::validity::near(at);
        return Err(format!("the meshed surface passes through itself{at}; use a smaller voxel than {h:.4}"));
    }
    Ok(())
}

fn no_self_intersection(m: &PolyMesh) -> bool {
    use crate::boolean::{check_self_intersections, self_intersection_budget, OverlapCheck};
    !matches!(check_self_intersections(m, self_intersection_budget(m)), OverlapCheck::Overlap)
}

/// Trilinear value and gradient (per unit cell) at local coordinates in `[0, 1]^3`; corner `c`
/// sits at `(c & 1, c >> 1 & 1, c >> 2 & 1)`.
fn trilinear(c: &[f64; 8], x: f64, y: f64, z: f64) -> (f64, Vec3) {
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let (c00, c10, c01, c11) = (lerp(c[0], c[1], x), lerp(c[2], c[3], x), lerp(c[4], c[5], x), lerp(c[6], c[7], x));
    let (c0, c1) = (lerp(c00, c10, y), lerp(c01, c11, y));
    let f = lerp(c0, c1, z);
    let dz = c1 - c0;
    let dy = lerp(c10 - c00, c11 - c01, z);
    let dx0 = lerp(c[1] - c[0], c[3] - c[2], y);
    let dx1 = lerp(c[5] - c[4], c[7] - c[6], y);
    let dx = lerp(dx0, dx1, z);
    (f, Vec3::new(dx, dy, dz))
}

/// Options for [`offset_with`].
#[derive(Debug, Clone, Copy, Default)]
pub struct OffsetOpts {
    /// Voxel size of the distance-field route; giving one forces that route.
    pub voxel: Option<f64>,
    /// How grown edges and corners are joined; `None` = round. Miter and chamfer need a convex
    /// part.
    pub join: Option<crate::offset_exact::Join>,
    /// Round joins on convex parts: facets per 90 degrees of arc (default 8).
    pub segments: Option<usize>,
    /// Distance-field route: 0..1 face reduction in flat regions (default 0.8; 0 keeps the
    /// uniform voxel mesh).
    pub adaptivity: Option<f64>,
}

/// Default facets per 90 degrees of a round offset of a convex part.
pub const OFFSET_SEGMENTS: usize = 8;
/// Default adaptivity of the distance-field offset.
pub const OFFSET_ADAPTIVITY: f64 = 0.8;

/// `offset(part, d)`: grow (`d > 0`) or shrink a closed part by a distance. Outward offsets round
/// convex edges with radius `d`; inward offsets round concave ones. Same as [`offset_with`] with
/// only a voxel size.
pub fn offset(mesh: &PolyMesh, d: f64, voxel: Option<f64>, op_id: u32) -> Result<PolyMesh, String> {
    offset_with(mesh, d, &OffsetOpts { voxel, ..OffsetOpts::default() }, op_id)
}

/// `offset(part, d, join=, segments=, voxel=, adaptivity=)`. A convex part (and no `voxel`) takes
/// the exact route of [`crate::offset_exact`]: flat faces stay single faces, round joins are
/// facets on the true rounded surface. Anything else goes through the distance field, meshed at a
/// voxel size that resolves `d`, then simplified in flat regions by `adaptivity`.
pub fn offset_with(mesh: &PolyMesh, d: f64, o: &OffsetOpts, op_id: u32) -> Result<PolyMesh, String> {
    use crate::offset_exact::{offset_convex, Join};
    if !d.is_finite() {
        return Err(format!("offset distance must be finite (got {d})"));
    }
    let segments = o.segments.unwrap_or(OFFSET_SEGMENTS);
    if !(1..=64).contains(&segments) {
        return Err(format!("segments must be 1..64 (got {segments})"));
    }
    let adaptivity = o.adaptivity.unwrap_or(OFFSET_ADAPTIVITY);
    if !(0.0..=1.0).contains(&adaptivity) {
        return Err(format!("adaptivity must be 0..1 (got {adaptivity})"));
    }
    let closed = !mesh.surface && MeshInvariants::compute(mesh).is_valid_solid();
    if closed && o.voxel.is_none() {
        if d == 0.0 {
            return Ok(mesh.clone());
        }
        if let Some(m) = offset_convex(mesh, d, o.join.unwrap_or(Join::Round), segments, op_id)? {
            return Ok(m);
        }
    }
    if let Some(j @ (Join::Miter | Join::Chamfer)) = o.join {
        let name = if j == Join::Miter { "miter" } else { "chamfer" };
        return Err(if o.voxel.is_some() {
            format!("join=\"{name}\" is exact geometry; it does not take voxel=")
        } else {
            format!("join=\"{name}\" needs a convex part (this one is not); a round offset works on any closed part")
        });
    }
    let s = Sdf::Offset(Arc::new(Sdf::part(mesh)?), d);
    let size = mesh.aabb().size();
    let min_side = size.x.fmin(size.y).fmin(size.z);
    if d < 0.0 && -d * 2.0 >= min_side {
        // Not a proof of emptiness, but a part thinner than 2|d| everywhere vanishes.
        let inner = to_mesh(&s, &ToMeshOpts { voxel: o.voxel, adaptivity, ..Default::default() }, &mut |_, _| Ok(0.0), op_id);
        return inner.map_err(|_| format!("offset {d} removes the whole part (its thinnest side is {min_side:.4})"));
    }
    // Resolve the offset itself: at least 3 voxels across |d| when that stays affordable.
    let auto = o.voxel.or_else(|| {
        let max_axis = (size + Vec3::splat(2.0 * d.fmax(0.0))).x.fmax(size.y + 2.0 * d.fmax(0.0)).fmax(size.z + 2.0 * d.fmax(0.0));
        let fine = (d.abs() / 3.0).fmax(max_axis / 160.0);
        let default = (max_axis / 96.0).fmin(min_side / 6.0);
        Some(fine.fmin(default).fmax(max_axis / MAX_CELLS_PER_AXIS as f64))
    });
    to_mesh(&s, &ToMeshOpts { voxel: auto, adaptivity, ..Default::default() }, &mut |_, _| Ok(0.0), op_id)
}
