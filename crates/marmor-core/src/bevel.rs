//! Topological multi-segment bevel on any manifold edge selection of a closed solid
//! (Blender-style "Bevel" tool / modifier semantics).
//!
//! Algorithm, per bevelled vertex `v`:
//! 1. Walk the fan of faces around `v` (outward winding gives a consistent cyclic order).
//! 2. Split the fan into *gaps*: the faces between two consecutive bevelled edges. Each gap is
//!    unfolded into a 2D chart around `v` (corner angles laid side by side), where the offset lines
//!    of its two bevelled edges are straight. They meet at the gap's boundary point `P`; every
//!    unbevelled edge inside the gap is cut where its ray crosses the offset polyline (`Q`). This
//!    keeps the bevel width constant along curved edge chains, whatever the tessellation.
//!    A gap that starts and ends on the same edge (the bevel stops at `v`) ends where the offset
//!    lines meet the two edges beside the bevelled one (Blender's terminal edge, so the end of a
//!    band on a slanted end face lies in that face), or square to the edge where a face corner
//!    near 180 degrees would put that meeting far away; `v` itself stays.
//! 3. Each bevelled edge end gets a profile from the boundary point on one side to the one on the
//!    other: a superellipse (Blender `profile`, 0.5 = circular) in the frame spanned by the two
//!    boundary points and a corner point `M` (the vertex itself, or, where three or more bevelled
//!    edges meet, the point of the edge's line nearest the line between the boundary points), as
//!    Blender: the unit quarter superellipse mapped onto that frame, so on faces meeting at other
//!    than 90 degrees a round profile is an elliptic arc. `fillet` (radius mode) keeps true
//!    circular arcs of the edge's cross-section, so its straight edges become exact cylinders.
//! 4. Strips of `segs` faces join the two end profiles of every bevelled edge; vertices where
//!    three or more bevelled edges meet get a patch (concentric quad rings, relaxed, snapped onto
//!    the corner sphere when the profiles lie on one, e.g. box corners; where three edges of one
//!    width meet at near right angles, Blender's tri-corner: the cube corner's patch mapped onto
//!    the three boundary points and the vertex); bevel ends get a planar cap (merged into the end
//!    face when the cap lies in it).
//! 5. The original faces keep their lineage, tags and material; only their corners at bevelled
//!    vertices are replaced by the offset points.
//!
//! The result is validated (watertight, manifold, outward, rebuilt faces simple and unflipped,
//! no self-intersection). When the width does not fit, the call either fails or (with `clamp`)
//! searches for the largest fitting width.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::selector::EdgeSelector;
use smallvec::SmallVec;
use std::cmp::Ordering;
use crate::hash::{HashMap, HashSet};
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, TAU};

const ANG_EPS: f64 = 1e-9;
/// Largest segment count `bevel` accepts.
pub const MAX_BEVEL_SEGMENTS: usize = 64;

/// How the bevel amount is measured (Blender's "Width Type").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthMode {
    /// Distance from the edge to each new edge, along the faces (default).
    Offset,
    /// Distance between the two new edges (chord width).
    Width,
    /// Perpendicular distance from the original edge to the chord.
    Depth,
    /// Percentage of the length of the neighbouring edges.
    Percent,
    /// Radius of the circular arc (rolling-ball fillet radius, used by `fillet`).
    Radius,
    /// Distance along the edges beside the bevelled one (Blender's Absolute): each new edge runs
    /// through the points that far along the face's edges at both ends.
    Absolute,
}

impl WidthMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "offset" => Ok(Self::Offset),
            "width" => Ok(Self::Width),
            "depth" => Ok(Self::Depth),
            "percent" | "%" => Ok(Self::Percent),
            "radius" => Ok(Self::Radius),
            "absolute" => Ok(Self::Absolute),
            o => Err(format!("unknown bevel mode '{o}' (use offset, width, depth, percent, absolute or radius)")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Offset => "offset",
            Self::Width => "width",
            Self::Depth => "depth",
            Self::Percent => "percent",
            Self::Radius => "radius",
            Self::Absolute => "absolute",
        }
    }
}

/// Bevel parameters.
#[derive(Clone, Debug)]
pub struct BevelOptions {
    /// Amount, measured as `mode` says.
    pub width: f64,
    /// Segments across each bevel (1 = flat chamfer).
    pub segments: usize,
    /// Profile shape 0..1: 0.5 circular, 0.25 straight, towards 1 square, towards 0 concave.
    pub profile: f64,
    pub mode: WidthMode,
    /// Selected edges whose faces meet at less than this angle (degrees between normals) stay sharp.
    pub angle_deg: f64,
    /// Shrink the width to the largest that fits instead of failing.
    pub clamp: bool,
    /// Bevel the vertices of the selected edges instead of the edges.
    pub vertices: bool,
    /// Custom normals so the bevel shades into the faces beside it (Blender's Harden Normals).
    pub harden_normals: bool,
    /// Mark the edges where the bevel meets the other faces sharp.
    pub mark_sharp: bool,
    /// Per-edge width factors (Blender's edge bevel weights), keyed by [`crate::mesh::edge_key`]
    /// of the input mesh. When set, an edge is bevelled only with a factor above 0, at
    /// `width` × factor; the clamp shrinks all of them by one factor.
    pub edge_scale: Option<HashMap<(usize, usize), f64>>,
    /// Per-vertex width factors for vertex bevels (Blender's vertex bevel weights), by vertex
    /// index. When set, a vertex is bevelled only with a factor above 0, at `width` × factor.
    pub vertex_scale: Option<Vec<f64>>,
    /// Close the gaps of open selected chains along the seam they lie on, past the angle limit
    /// (where two round parts of equal radius meet, the seam flattens out towards its saddle
    /// points): see `complete_seams`.
    pub complete_seams: bool,
    /// Material slot of the new faces (Blender's Material Index); `None` = the material of the
    /// faces beside them (Blender's -1).
    pub material: Option<u16>,
    /// Face strengths for `weighted_normal(face_influence=true)` (Blender's Face Strength).
    pub face_strength: FaceStrengthMode,
    /// A seam on a bevelled edge moves to the two borders of its band (Blender's Mark Seams);
    /// otherwise it goes with the edge.
    pub mark_seam: bool,
    /// Blender's Loop Slide (on by default): where one unbevelled edge runs between two bevelled
    /// ones, the band's corner slides along it, and the offsets along each loop of such corners
    /// are evened out (`adjust_offsets`); off, the corner is where the two offset lines meet,
    /// dropped onto a face.
    pub loop_slide: bool,
    /// Blender's Vertex Mesh "Cutoff": where three or more bevelled edges meet (over more than
    /// one segment), each profile ends in a flat face cut straight down below it and one face
    /// closes the corner, instead of the grid fill (Blender's default "Grid Fill").
    pub vmesh_cutoff: bool,
    /// Blender's Outer Miter: the pattern where two bevelled edges meet at a reflex angle (more
    /// than 180 degrees in the face between them), at a vertex with three or more bevelled edges.
    pub miter_outer: Miter,
    /// Blender's Inner Miter (`Sharp` or `Arc`): the pattern where two bevelled edges meet at less
    /// than 180 degrees.
    pub miter_inner: Miter,
    /// Blender's Spread: how far an inner arc miter's ends move out along the two edges.
    pub spread: f64,
    /// Blender's Profile Type "Custom": the profile drawn by a curve from (1, 0) to (0, 1) (or
    /// one of Blender's presets) instead of the superellipse of `profile`. `profile` still shapes
    /// the arcs of miters, as in Blender.
    pub custom_profile: Option<crate::curve_profile::CustomProfile>,
    /// Which three-edge corners take the cube-corner patch (see [`CornerRule`]).
    pub corner_rule: CornerRule,
    /// With `clamp`: always narrow to Blender's limit (`bevel_limit_offset`, the Bevel modifier's
    /// Clamp Overlap: one width for the whole selection, from each edge's neighbours in its
    /// faces). Off (the default), the full width is kept when it fits and Blender's limit is
    /// used only when it does not: Blender's limit also reacts to flat edges inside a face's
    /// plane (a boolean's split of a coplanar face), narrowing bevels that fit.
    pub clamp_blender: bool,
}

/// Which three-edge corners take the cube-corner patch (Blender's `tri_corner_adj_vmesh`); the
/// others take the general grid patch (`adj_vmesh`).
///
/// `Blender` (the default) is Blender's `tri_corner_test`: the three bevelled edges' offsets on
/// one side (`offset_l`, after the loop-slide evening) agree. Where the evening has skewed the
/// other side only, the mapped corner can bulge out of the part, and a part and its mirror image
/// bevel differently, as in Blender (a block 40 x 30 x 20 with a slot 4 wide along y, bevel 3:
/// a corner point 0.02 outside the block). `Inside` requires both sides' offsets to agree, so
/// such corners take the grid patch: it stays inside the part and mirrors with the input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CornerRule {
    #[default]
    Blender,
    Inside,
}

impl CornerRule {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "blender" => Ok(Self::Blender),
            "inside" => Ok(Self::Inside),
            o => Err(format!("unknown corner_rule '{o}' (use \"blender\" or \"inside\")")),
        }
    }
}

/// Blender's miter patterns (Bevel modifier, Outer / Inner Miter): `Sharp` meets the offset
/// lines in one corner; `Patch` squares the corner off with two corners on the planes square to
/// the edges through the neighbouring corners, keeping the meeting point between them; `Arc`
/// joins those two (or, inside, two corners spread along the edges) by a circular arc about the
/// meeting point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Miter {
    #[default]
    Sharp,
    Patch,
    Arc,
}

impl Miter {
    /// `inner`: Blender's Inner Miter has no Patch.
    pub fn parse(s: &str, inner: bool) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sharp" => Ok(Self::Sharp),
            "patch" if !inner => Ok(Self::Patch),
            "arc" => Ok(Self::Arc),
            o if inner => Err(format!("unknown miter_inner '{o}' (use \"sharp\" or \"arc\")")),
            o => Err(format!("unknown miter_outer '{o}' (use \"sharp\", \"patch\" or \"arc\")")),
        }
    }
}

/// Which faces a bevel gives a face strength (Blender's Face Strength Mode): `New` makes the
/// corner patches weak and the bands medium, `Affected` also makes the rebuilt faces beside them
/// strong, `All` every other face too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FaceStrengthMode {
    #[default]
    None,
    New,
    Affected,
    All,
}

impl FaceStrengthMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "new" => Ok(Self::New),
            "affected" => Ok(Self::Affected),
            "all" => Ok(Self::All),
            o => Err(format!("unknown face_strength '{o}' (use \"none\", \"new\", \"affected\" or \"all\")")),
        }
    }
}

impl Default for BevelOptions {
    fn default() -> Self {
        Self {
            width: 0.1,
            segments: 1,
            profile: 0.5,
            mode: WidthMode::Offset,
            angle_deg: 30.0,
            clamp: true,
            vertices: false,
            harden_normals: false,
            mark_sharp: false,
            edge_scale: None,
            vertex_scale: None,
            complete_seams: false,
            material: None,
            face_strength: FaceStrengthMode::None,
            mark_seam: false,
            loop_slide: true,
            vmesh_cutoff: false,
            miter_outer: Miter::Sharp,
            miter_inner: Miter::Sharp,
            spread: 0.1,
            custom_profile: None,
            corner_rule: CornerRule::default(),
            clamp_blender: false,
        }
    }
}

/// Result of a bevel: the new solid, warnings, how many edges (or vertices) were bevelled and the
/// amount actually used (smaller than requested when clamped).
#[derive(Debug)]
pub struct BevelOutcome {
    pub mesh: PolyMesh,
    pub warnings: Vec<String>,
    pub count: usize,
    pub width_used: f64,
}

#[derive(Debug)]
enum Fail {
    /// The amount does not fit the geometry here (a smaller one may).
    Fit(String),
    /// Unusable input (open or non-manifold mesh, degenerate faces).
    Hard(String),
}

fn fit<T>(msg: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Fit(msg.into()))
}

// ---------------------------------------------------------------------------------------------
// Fans
// ---------------------------------------------------------------------------------------------

/// One face corner around a vertex. Corner `j` of a fan lies between edge `E_j = (v, next)` and
/// edge `E_{j+1} = (v, prev)`; angles grow counter-clockwise seen from outside.
#[derive(Clone, Debug)]
struct Corner {
    face: usize,
    idx: usize,
    next: usize,
    prev: usize,
    ang: f64,
    n: Vec3,
}

struct Topo {
    /// (v, next) -> (face, index of v in face) for every face corner.
    dir: HashMap<(usize, usize), (usize, usize)>,
    vcorners: Vec<Vec<(usize, usize)>>,
    normals: Vec<Vec3>,
}

impl Topo {
    fn new(mesh: &PolyMesh) -> Self {
        let mut dir = crate::hash::map_for(mesh.faces.len() * 4);
        let mut vcorners = vec![Vec::new(); mesh.verts.len()];
        for (fi, f) in mesh.faces.iter().enumerate() {
            let n = f.verts.len();
            for i in 0..n {
                dir.insert((f.verts[i], f.verts[(i + 1) % n]), (fi, i));
                vcorners[f.verts[i]].push((fi, i));
            }
        }
        let normals = (0..mesh.faces.len()).map(|fi| mesh.face_normal(fi)).collect();
        Self { dir, vcorners, normals }
    }

    fn fan(&self, mesh: &PolyMesh, v: usize) -> Result<Vec<Corner>, Fail> {
        let vc = &self.vcorners[v];
        // Two faces is fine (a vertex in the middle of a straight-ish edge between two faces,
        // e.g. after coplanar side faces were merged).
        if vc.len() < 2 {
            return Err(Fail::Hard(format!("vertex {v} has fewer than 3 faces (not a closed solid)")));
        }
        let p = mesh.verts[v];
        let mk = |(fi, i): (usize, usize)| -> Result<Corner, Fail> {
            let fv = &mesh.faces[fi].verts;
            let n = fv.len();
            let next = fv[(i + 1) % n];
            let prev = fv[(i + n - 1) % n];
            let nrm = self.normals[fi];
            let d1 = (mesh.verts[next] - p).normalized();
            let d2 = (mesh.verts[prev] - p).normalized();
            if nrm.len_sq() < 0.5 || d1.len_sq() < 0.5 || d2.len_sq() < 0.5 {
                return Err(Fail::Hard(format!("face {fi} is degenerate at vertex {v}")));
            }
            let mut ang = d1.cross(d2).dot(nrm).fatan2(d1.dot(d2));
            if ang <= 1e-12 {
                ang += TAU;
            }
            if !(1e-9..TAU - 1e-9).contains(&ang) {
                return Err(Fail::Hard(format!("face {fi} folds back on itself at vertex {v}")));
            }
            Ok(Corner { face: fi, idx: i, next, prev, ang, n: nrm })
        };
        let mut out = Vec::with_capacity(vc.len());
        let start = vc[0];
        let mut cur = start;
        for _ in 0..vc.len() {
            let c = mk(cur)?;
            let prev = c.prev;
            out.push(c);
            match self.dir.get(&(v, prev)) {
                Some(&nx) => {
                    if nx == start {
                        break;
                    }
                    cur = nx;
                }
                None => return Err(Fail::Hard(format!("open edge at vertex {v} (bevel needs a closed solid)"))),
            }
        }
        if out.len() != vc.len() {
            return Err(Fail::Hard(format!("vertex {v} is non-manifold (its faces form more than one fan)")));
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------
// Gaps (offset polylines around one vertex)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Entry {
    lo: f64,
    hi: f64,
    vid: usize,
}

#[derive(Clone, Debug)]
struct Gap {
    /// Fan corner indices covered, in order.
    cs: Vec<usize>,
    /// Relative start angle of each corner, plus the total at the end.
    rel: Vec<f64>,
    entries: Vec<Entry>,
    pa: usize,
    pb: usize,
    /// A miter's sides of the corner patch, from the bevelled edge before the gap towards the one
    /// after (an arc, or the two straight halves of a patch); empty without a miter.
    miter: Vec<MiterSide>,
}

/// One side of the corner patch that a miter adds: `segs + 1` vertex ids, round `mid` with
/// superellipse exponent `r` (2 = Blender's arc, 1 = a patch's straight half).
#[derive(Clone, Debug)]
struct MiterSide {
    ids: Vec<usize>,
    mid: Vec3,
    r: f64,
}

/// Unbevelled edge cut at distance `t` from `v` (checked against the edge length later).
struct Cut {
    v: usize,
    other: usize,
    t: f64,
}

struct VertexPlan {
    fan: Vec<Corner>,
    gaps: Vec<Gap>,
    /// fan edge index -> index of the gap starting / ending there (bevelled edges only).
    gap_after: HashMap<usize, usize>,
    gap_before: HashMap<usize, usize>,
    bev: Vec<bool>,
}

fn chart_point(mesh: &PolyMesh, v: usize, fan: &[Corner], gap: &Gap, phi: f64, r: f64) -> Vec3 {
    let p = mesh.verts[v];
    let m = gap.cs.len();
    let mut i = 0;
    while i + 1 < m && phi > gap.rel[i + 1] {
        i += 1;
    }
    let c = &fan[gap.cs[i]];
    let local = phi - gap.rel[i];
    let d = (mesh.verts[c.next] - p).normalized();
    let mut perp = c.n.cross(d);
    perp = (perp - d * perp.dot(d)).normalized();
    p + (d * local.fcos() + perp * local.fsin()) * r
}

/// The new edges of `mode="percent"` / `"absolute"`, which need not run parallel to the bevelled
/// edge: (edge key, face on that side) -> two points of the new edge's line in that face, on the
/// face's edges beside the bevelled one at the key's first and at its second vertex (`leg_lines`).
type SideLines = HashMap<((usize, usize), usize), [Vec3; 2]>;

fn plan_vertex(
    mesh: &PolyMesh,
    topo: &Topo,
    v: usize,
    bev_edges: &HashSet<(usize, usize)>,
    offs: &HashMap<(usize, usize), f64>,
    verts: &mut Vec<Vec3>,
    cuts: &mut Vec<Cut>,
) -> Result<VertexPlan, Fail> {
    plan_vertex_sided(mesh, topo, v, bev_edges, offs, None, &mut LoopSlide::default(), verts, cuts)
}

/// Blender's Loop Slide state of one edge bevel (`build_boundary`, `offset_on_edge_between`,
/// `adjust_offsets` in bmesh_bevel.cc).
#[derive(Default)]
struct LoopSlide {
    /// Gaps with one unbevelled edge between two bevelled ones follow Blender's rules (slide along
    /// it, or meet the offset lines in 3D and drop the point onto a face); off for `fillet`'s
    /// rolling ball and the helpers that only read a plan.
    blender: bool,
    /// Loop Slide itself (Blender's default).
    on: bool,
    /// Offsets of one side of a bevelled edge at one end after the adjustment: (vertex, other end
    /// of the edge, face on that side) -> offset.
    ovr: HashMap<(usize, usize, usize), f64>,
    /// Every gap of the vertices planned, for the adjustment (first pass only).
    recs: Vec<GapRec>,
    record: bool,
    /// The miters of this bevel (none under Cutoff, as Blender).
    miter: MiterPlan,
}

/// Blender's miter options as the vertex planner applies them.
#[derive(Clone, Copy, Debug, Default)]
struct MiterPlan {
    outer: Miter,
    inner: Miter,
    spread: f64,
    segs: usize,
    /// The bevel's profile value: Blender samples an arc miter with the bevel's own spacing
    /// (`pro_spacing`), not a circle's.
    profile: f64,
}

impl MiterPlan {
    fn active(self) -> bool {
        self.outer != Miter::Sharp || self.inner != Miter::Sharp
    }
}

impl LoopSlide {
    fn new(opts: &BevelOptions) -> Self {
        let blender = !opts.vertices && opts.mode != WidthMode::Radius;
        let miter = if blender && !opts.vmesh_cutoff {
            MiterPlan { outer: opts.miter_outer, inner: opts.miter_inner, spread: opts.spread, segs: opts.segments.max(1), profile: opts.profile }
        } else {
            MiterPlan::default()
        };
        Self { blender, on: blender && opts.loop_slide, record: blender && opts.loop_slide, miter, ..Default::default() }
    }
}

/// One boundary corner (Blender's BoundVert) of a vertex with bevelled edges: the gap after its
/// first bevelled edge `e1` and before `e2`, each given as (other end, face on the gap's side).
/// `eon`: slid along an unbevelled edge, with `e2`'s offset = `sr` x `e1`'s there.
struct GapRec {
    v: usize,
    e1: (usize, usize),
    e2: (usize, usize),
    eon: bool,
    sr: f64,
}

/// Blender's `adjust_offsets`: chains and cycles of slid corners, linked across the bevelled
/// edges, get offsets that keep each band side as wide at both ends as their sine ratios allow,
/// in least squares with the specified offsets (weight 0.2, `adjust_the_cycle_or_chain`).
/// `closed_chains`: a chain whose two unslid ends are the same corner (a loop of slid corners
/// with one corner that does not slide) keeps that corner at both ends, one side each. Blender
/// stops the chain one corner short there and treats the last slid corner as the end, so the
/// result depends on which way the loop was walked (a part and its mirror image differ);
/// `corner_rule="inside"` closes the chain and is mirror-symmetric.
fn adjust_offsets(recs: &[GapRec], offs: &HashMap<(usize, usize), f64>, closed_chains: bool) -> HashMap<(usize, usize, usize), f64> {
    let n = recs.len();
    let mut at: HashMap<(usize, usize, usize), (usize, bool)> = crate::hash::map_for(2 * n);
    for (i, r) in recs.iter().enumerate() {
        at.insert((r.v, r.e1.0, r.e1.1), (i, true));
        at.insert((r.v, r.e2.0, r.e2.1), (i, false));
    }
    // Across e1 to the corner at its other end on the same face (that corner's e2), and back.
    let right = |i: usize| at.get(&(recs[i].e1.0, recs[i].v, recs[i].e1.1)).filter(|x| !x.1).map(|x| x.0);
    let left = |i: usize| at.get(&(recs[i].e2.0, recs[i].v, recs[i].e2.1)).filter(|x| x.1).map(|x| x.0);
    let spec = |v: usize, side: (usize, usize)| offs.get(&edge_key(v, side.0)).copied().unwrap_or(0.0);
    let mut visited = vec![false; n];
    let mut adj: Vec<Option<usize>> = vec![None; n];
    let mut out = HashMap::default();
    for anchor in 0..n {
        if visited[anchor] || !recs[anchor].eon {
            continue;
        }
        let mut v = anchor;
        let mut start = anchor;
        let mut end = anchor;
        let mut cycle = false;
        let mut len = 1usize;
        while recs[v].eon && !visited[v] && !cycle {
            visited[v] = true;
            let Some(nx) = right(v) else { break };
            adj[v] = Some(nx);
            end = nx;
            len += 1;
            if visited[nx] {
                if nx != start {
                    break;
                }
                cycle = true;
            }
            v = nx;
        }
        if !cycle {
            adj[v] = None;
            v = start;
            loop {
                visited[v] = true;
                let Some(nx) = left(v) else { break };
                adj[nx] = Some(v);
                len += 1;
                start = nx;
                v = nx;
                if visited[v] || !recs[v].eon {
                    break;
                }
            }
            if !(len >= 3 && !recs[start].eon && !recs[end].eon) {
                continue;
            }
        }
        // The corners in order, and the solve.
        let mut seq = vec![start];
        while let Some(nx) = adj[*seq.last().expect("seq starts with one corner")] {
            if nx == start || seq.len() > n {
                if closed_chains && !cycle && nx == start && start == end && seq.len() > 1 {
                    seq.push(start);
                }
                break;
            }
            seq.push(nx);
        }
        let np = seq.len();
        if np < 2 {
            continue;
        }
        let sr = |i: usize| if recs[seq[i]].eon { recs[seq[i]].sr } else { 1.0 };
        // Rows of (column, coefficient) pairs and their right-hand sides.
        const W: f64 = 0.2;
        let mut rows: Vec<(Vec<(usize, f64)>, f64)> = Vec::with_capacity(3 * np);
        let lim = if cycle { np } else { np - 1 };
        for i in 0..lim {
            let nx = (i + 1) % np;
            let c_next = if !cycle && nx == np - 1 { 1.0 } else { sr(nx) };
            rows.push((vec![(i, 1.0), (nx, -c_next)], 0.0));
            let r = &recs[seq[i]];
            rows.push((vec![(i, W)], W * spec(r.v, r.e1)));
            let rn = &recs[seq[nx]];
            rows.push((vec![(nx, W * sr(nx))], W * spec(rn.v, rn.e2)));
        }
        let p = least_squares(np, &rows);
        for (i, &ri) in seq.iter().enumerate() {
            let r = &recs[ri];
            if cycle || i < np - 1 {
                out.insert((r.v, r.e1.0, r.e1.1), p[i]);
                if cycle || i > 0 {
                    out.insert((r.v, r.e2.0, r.e2.1), r.sr * p[i]);
                }
            } else {
                out.insert((r.v, r.e2.0, r.e2.1), p[i]);
            }
        }
    }
    out
}

/// Least squares solution of sparse rows (conjugate gradients on the normal equations, which are
/// banded here and positive definite thanks to the specification rows).
fn least_squares(n: usize, rows: &[(Vec<(usize, f64)>, f64)]) -> Vec<f64> {
    let apply = |x: &[f64]| -> Vec<f64> {
        let mut y = vec![0.0; n];
        for (r, _) in rows {
            let s: f64 = r.iter().map(|&(c, a)| a * x[c]).sum();
            for &(c, a) in r {
                y[c] += a * s;
            }
        }
        y
    };
    let mut b = vec![0.0; n];
    for (r, rhs) in rows {
        for &(c, a) in r {
            b[c] += a * rhs;
        }
    }
    let mut x = vec![0.0; n];
    let mut r = b.clone();
    let mut d = r.clone();
    let mut rr: f64 = r.iter().map(|v| v * v).sum();
    let stop = rr * 1e-30;
    for _ in 0..(4 * n + 50) {
        if rr <= stop || rr == 0.0 {
            break;
        }
        let ad = apply(&d);
        let dad: f64 = d.iter().zip(&ad).map(|(a, b)| a * b).sum();
        if dad <= 0.0 {
            break;
        }
        let alpha = rr / dad;
        for i in 0..n {
            x[i] += alpha * d[i];
            r[i] -= alpha * ad[i];
        }
        let rr2: f64 = r.iter().map(|v| v * v).sum();
        let beta = rr2 / rr;
        rr = rr2;
        for i in 0..n {
            d[i] = r[i] + beta * d[i];
        }
    }
    x
}

/// Blender's `offset_meet_edge`: the angle at `v` from direction `a` to direction `b` when an
/// offset line from one can meet the other (neither within 0.1 rad of straight nor reflex seen
/// from the vertex normal `vno`).
fn meet_angle(a: Vec3, b: Vec3, vno: Vec3) -> Option<f64> {
    let ang = a.dot(b).clamp(-1.0, 1.0).facos();
    if ang < 0.1 || a.cross(b).dot(vno) < 0.0 || (ang - PI).abs() < 0.1 {
        return None;
    }
    Some(ang)
}

/// Blender's `isect_line_line_v3` followed by the midpoint of the two nearest points when the
/// lines do not meet; `None` when they are parallel.
fn meet_lines(a0: Vec3, da: Vec3, b0: Vec3, db: Vec3) -> Option<Vec3> {
    let ab = da.cross(db);
    let div = ab.len_sq();
    if div <= 1e-300 {
        return None;
    }
    let c = b0 - a0;
    let s = c.cross(db).dot(ab) / div;
    let t = c.cross(da).dot(ab) / div;
    let (p, q) = (a0 + da * s, b0 + db * t);
    Some(if c.dot(ab).abs() <= f32::EPSILON as f64 { p } else { (p + q) * 0.5 })
}

/// Blender's `point_between_edges`: is `co` (on the plane of the face with normal `n`) inside the
/// angle swept from direction `d1` to `d2`, within 2 degrees.
fn point_between(co: Vec3, p0: Vec3, d1: Vec3, d2: Vec3, n: Vec3) -> bool {
    let dc = (co - p0).normalized();
    let ang = |a: Vec3, b: Vec3| {
        let x = a.dot(b).clamp(-1.0, 1.0).facos();
        if a.cross(b).dot(n) < 0.0 { TAU - x } else { x }
    };
    ang(d1, d2) - ang(d1, dc) > -2f64.to_radians()
}

/// An offset line in the frame of its bevelled edge at the vertex (x along the edge, y into the
/// face on that side): y = c + m x.
#[derive(Clone, Copy)]
struct OffLine {
    c: f64,
    m: f64,
}

impl OffLine {
    /// Distance from the vertex, along a ray at angle `a` from the edge (into the face side), to
    /// where it crosses the line; `None` when the ray runs along it or away from it.
    fn along(self, a: f64) -> Option<f64> {
        let d = a.fsin() - self.m * a.fcos();
        (d > 1e-9).then_some(self.c / d).filter(|t| *t > 0.0)
    }
}

#[expect(clippy::too_many_arguments, reason = "internal step of one bevel; an options struct would only rename the shared state it threads through")]
fn plan_vertex_sided(
    mesh: &PolyMesh,
    topo: &Topo,
    v: usize,
    bev_edges: &HashSet<(usize, usize)>,
    offs: &HashMap<(usize, usize), f64>,
    side: Option<&SideLines>,
    slide: &mut LoopSlide,
    verts: &mut Vec<Vec3>,
    cuts: &mut Vec<Cut>,
) -> Result<VertexPlan, Fail> {
    let fan = topo.fan(mesh, v)?;
    let p0 = mesh.verts[v];
    let ovr = &slide.ovr;
    // The in-face frame of bevelled fan edge `j` in face corner `c`: its direction and the
    // perpendicular into the face.
    let frame = |j: usize, c: usize, back: bool| -> (Vec3, Vec3) {
        let u = (mesh.verts[fan[j].next] - p0).normalized();
        let n_in = if back { u.cross(fan[c].n) } else { fan[c].n.cross(u) };
        (u, (n_in - u * n_in.dot(u)).normalized())
    };
    // The offset line of bevelled fan edge `j` in face corner `c` (the face on that side: `j`
    // itself, or the corner before `j` when `back`): parallel to the edge at its offset (as
    // Loop Slide adjusted it, per end and side), or through the two points of `side`.
    let line_on = |j: usize, c: usize, back: bool| -> OffLine {
        let e = edge_key(v, fan[j].next);
        let o = ovr.get(&(v, fan[j].next, fan[c].face)).copied().unwrap_or(offs[&e]);
        let flat = OffLine { c: o, m: 0.0 };
        let Some(pts) = side.and_then(|m| m.get(&(e, fan[c].face))) else { return flat };
        let (u, perp) = frame(j, c, back);
        let (q0, q1) = (pts[0] - p0, pts[1] - p0);
        let (x0, y0, x1, y1) = (q0.dot(u), q0.dot(perp), q1.dot(u), q1.dot(perp));
        if !(fan[c].ang > 1e-6 && fan[c].ang < PI - 1e-6) || (x1 - x0).abs() < 1e-12 {
            return flat;
        }
        let m = (y1 - y0) / (x1 - x0);
        OffLine { c: y0 - m * x0, m }
    };
    let k = fan.len();
    let bev: Vec<bool> = fan.iter().map(|c| bev_edges.contains(&edge_key(v, c.next))).collect();
    let idx: Vec<usize> = (0..k).filter(|&j| bev[j]).collect();
    let nb = idx.len();
    let mut gaps = Vec::with_capacity(nb);
    let mut gap_after = HashMap::default();
    let mut gap_before = HashMap::default();
    let mut recs = Vec::with_capacity(nb);
    for (gi, &b) in idx.iter().enumerate() {
        let b2 = idx[(gi + 1) % nb];
        let count = if nb == 1 { k } else { (b2 + k - b) % k };
        let cs: Vec<usize> = (0..count).map(|i| (b + i) % k).collect();
        let mut rel = Vec::with_capacity(count + 1);
        rel.push(0.0);
        for &c in &cs {
            let last = *rel.last().expect("rel starts with 0.0");
            rel.push(last + fan[c].ang);
        }
        let theta = rel[count];
        // Each edge's offset line on the side of this gap's faces.
        let la = line_on(b, b, false);
        let lb = line_on(b2, cs[count - 1], true);
        let (o_a, o_b) = (la.c, lb.c);
        let on_a = |a: f64| la.along(a).ok_or_else(|| Fail::Fit(format!("vertex {v}: an edge runs along the bevel boundary")));
        let on_b = |a: f64| lb.along(theta - a).ok_or_else(|| Fail::Fit(format!("vertex {v}: an edge runs along the bevel boundary")));
        let last = cs[count - 1];
        let mut rec = GapRec { v, e1: (fan[b].next, fan[b].face), e2: (fan[b2].next, fan[last].face), eon: false, sr: 1.0 };
        let mut gap = Gap { cs, rel, entries: Vec::new(), pa: 0, pb: 0, miter: Vec::new() };
        // (angle lo, angle hi, position-or-origin, kind) ; kind 0 = regular, 1 = P / Pa, 2 = Pb
        let mut raw: Vec<(f64, f64, Option<Vec3>, u8)> = Vec::new();
        // Unbevelled edges between the two bevelled ones: Blender's `build_boundary`, which makes
        // ONE boundary corner for the whole gap (every face of the gap takes it), so a vertex with
        // several unbevelled edges (a fine or triangulated mesh beside the bevel) leaves no
        // cluster of nearby corners. (`percent` / `absolute` lines past one in-between edge keep
        // the per-edge cuts below.)
        let mut blender_done = false;
        if nb >= 2 && count >= 2 && slide.blender && theta < TAU - 1e-6 && (count == 2 || side.is_none()) {
            let (c0, c1) = (gap.cs[0], gap.cs[count - 1]);
            let dir = |j: usize| (mesh.verts[fan[j].next] - p0).normalized();
            let d1 = dir(b);
            let d2 = dir(b2);
            // Blender's `eh_on_plane` for in-between edge `i` (fan edge cs[i], faces cs[i-1], cs[i]).
            let on_plane = |i: usize| {
                let nd = fan[gap.cs[i - 1]].n.dot(fan[gap.cs[i]].n);
                (nd + 1.0).abs() <= 1e-4 || (nd - 1.0).abs() <= 1e-4
            };
            let (mut n_in, mut n_out, mut eip, mut enip) = (0usize, 0usize, None, None);
            for i in 1..count {
                if on_plane(i) {
                    n_in += 1;
                    eip = Some(i);
                } else {
                    n_out += 1;
                    enip = Some(i);
                }
            }
            let vno = vertex_normal(&fan);
            // Loop Slide on the one not-in-plane in-between edge (or the one in-plane edge when
            // all are in plane), when neither side sees a reflex angle.
            let mid = match (n_out, n_in) {
                (1, _) => enip,
                (0, 1) => eip,
                _ => None,
            };
            if let (true, Some(i)) = (slide.on, mid) {
                let other = fan[gap.cs[i]].next;
                let dm = dir(gap.cs[i]);
                if let (Some(a1), Some(a2)) = (meet_angle(d1, dm, vno), meet_angle(dm, d2, vno)) {
                    // The corner slides along that edge, half way between where the two offset
                    // lines cross it (`offset_on_edge_between`).
                    let ts = if count == 2 {
                        (la.along(gap.rel[1]), lb.along(theta - gap.rel[1]))
                    } else {
                        (Some(la.c / a1.fsin()), Some(lb.c / a2.fsin()))
                    };
                    if let (Some(t1), Some(t2)) = ts {
                        let t = 0.5 * (t1 + t2);
                        cuts.push(Cut { v, other, t });
                        let span = if count == 2 { (gap.rel[1], gap.rel[1]) } else { (0.0, theta) };
                        raw.push((span.0, span.1, Some(p0 + dm * t), 1));
                        rec.eon = true;
                        rec.sr = a2.fsin() / a1.fsin();
                        blender_done = true;
                    }
                }
            }
            if !blender_done {
                // `offset_meet`: the two offset lines meet in 3D (their nearest points' midpoint
                // when they pass each other), dropped onto the first face between the edges
                // that takes it inside its corner (not onto a face beside an in-plane edge);
                // in-between edges all in plane count as none. All faces of the gap take that
                // one corner.
                let in_plane = n_out == 0;
                let (u1, mut n1) = frame(b, c0, false);
                let (u2, mut n2) = frame(b2, c1, true);
                if !in_plane {
                    // Blender takes each line's plane from the edge and its neighbour in the gap
                    // (their cross product, turned to the face's side), not from the face: where
                    // the two run straight on (an edge through the vertex), there is no plane and
                    // the offset line is the edge itself, so the corner stays on that edge's
                    // faces' common line.
                    let plane = |a: Vec3, b: Vec3, f: Vec3| {
                        let c = a.cross(b);
                        if c.len_sq() <= 1e-24 * a.len_sq() * b.len_sq() {
                            Vec3::ZERO
                        } else if c.dot(f) < 0.0 {
                            c.normalized() * -1.0
                        } else {
                            c.normalized()
                        }
                    };
                    let into = |u: Vec3, n: Vec3, back: bool| {
                        let p = if back { u.cross(n) } else { n.cross(u) };
                        if p.len_sq() > 0.0 { p.normalized() } else { Vec3::ZERO }
                    };
                    let (dm1, dm2) = (dir(gap.cs[1]), dir(gap.cs[count - 1]));
                    n1 = into(u1, plane(dm1, d1 * -1.0, fan[c0].n), false);
                    n2 = into(u2, plane(d2, dm2 * -1.0, fan[c1].n), true);
                }
                let ang = (d1 * -1.0).dot(d2).clamp(-1.0, 1.0).facos();
                let eps = 2f64.to_radians();
                let q = if ang < eps {
                    let nv = if in_plane {
                        fan[c0].n
                    } else {
                        gap.cs.iter().fold(Vec3::ZERO, |s, &c| s + fan[c].n).normalized()
                    };
                    let perp = ((d2 - d1).cross(nv)).normalized();
                    Some(p0 + perp * (la.c.fmax(lb.c) / (0.5 * ang).fcos()))
                } else if (ang - PI).abs() < eps {
                    let len = (mesh.verts[fan[b2].next] - p0).len();
                    let d = la.c.fmax(lb.c);
                    Some(p0 + d2 * if d > len { len - 5e-5 } else { d })
                } else {
                    let skip_n = eip.filter(|_| n_out > 0).map(|i| fan[gap.cs[i]].n);
                    let small = 10f64.to_radians().fcos();
                    meet_lines(p0 + n1 * la.c, u1 + n1 * la.m, p0 + n2 * lb.c, u2 + n2 * lb.m).map(|mut q| {
                        if !in_plane {
                            for &c in &gap.cs {
                                let n = fan[c].n;
                                if skip_n.is_some_and(|sn| sn.dot(n).abs() > small) {
                                    continue;
                                }
                                let drop = q - n * n.dot(q - p0);
                                if point_between(drop, p0, dir(c), (mesh.verts[fan[c].prev] - p0).normalized(), n) {
                                    q = drop;
                                    break;
                                }
                            }
                        }
                        q
                    })
                };
                if let Some(q) = q {
                    raw.push((0.0, theta, Some(q), 1));
                    blender_done = true;
                }
            }
        }
        if nb >= 2 && !blender_done {
            if theta >= TAU - 1e-6 {
                return Err(Fail::Hard(format!("vertex {v}: the faces between two bevelled edges wrap all the way round")));
            }
            let (s, c) = theta.fsin_cos();
            let den = s - (la.m + lb.m) * c - la.m * lb.m * s;
            let (px, py) = if den.abs() < 1e-7 {
                (0.0, 0.5 * (o_a + o_b))
            } else {
                let px = (o_b + o_a * (c + lb.m * s)) / den;
                (px, o_a + la.m * px)
            };
            let phi_p = py.fatan2(px);
            if !(phi_p > ANG_EPS && phi_p < theta - ANG_EPS) {
                return fit(format!("vertex {v}: the offset lines of two bevelled edges do not meet on the surface"));
            }
            let rp = (px * px + py * py).sqrt();
            let mut p_on_edge = false;
            for i in 1..count {
                let a = gap.rel[i];
                let j = gap.cs[i];
                let dir = (mesh.verts[fan[j].next] - p0).normalized();
                let t = if (a - phi_p).abs() < ANG_EPS {
                    p_on_edge = true;
                    rp
                } else if a < phi_p {
                    on_a(a)?
                } else {
                    on_b(a)?
                };
                cuts.push(Cut { v, other: fan[j].next, t });
                let kind = if (a - phi_p).abs() < ANG_EPS { 1 } else { 0 };
                raw.push((a, a, Some(p0 + dir * t), kind));
            }
            if !p_on_edge {
                let pos = chart_point(mesh, v, &fan, &gap, phi_p, rp);
                raw.push((phi_p, phi_p, Some(pos), 1));
            }
        } else if nb < 2 {
            if theta <= PI + 1e-6 {
                return fit(format!("vertex {v}: the bevel cannot stop at this vertex (its corner is too sharp); select the continuing edges too"));
            }
            // The bevel ends where its offset lines meet the two edges next to it, as Blender's
            // terminal edge does (on a slanted end face too); an offset line that would meet its
            // edge only far away (a face corner near 180 degrees) ends square to the edge instead.
            // Lines through points on those edges (`percent`, `absolute`) meet them there, as
            // Blender slides the end along them.
            let legs = side.is_some_and(|m| m.contains_key(&(edge_key(v, fan[b].next), fan[b].face)));
            let meets = |ang: f64| count >= 3 && (ang.fsin() > 0.25 || legs);
            let lo = if meets(gap.rel[1]) { gap.rel[1] } else { FRAC_PI_2 };
            let hi = if meets(theta - gap.rel[count - 1]) { gap.rel[count - 1] } else { theta - FRAC_PI_2 };
            let mut pa_on_edge = false;
            let mut pb_on_edge = false;
            for i in 1..count {
                let a = gap.rel[i];
                let j = gap.cs[i];
                let dir = (mesh.verts[fan[j].next] - p0).normalized();
                if (a - lo).abs() < ANG_EPS {
                    pa_on_edge = true;
                    let t = on_a(a)?;
                    cuts.push(Cut { v, other: fan[j].next, t });
                    raw.push((a, a, Some(p0 + dir * t), 1));
                } else if (a - hi).abs() < ANG_EPS {
                    pb_on_edge = true;
                    let t = on_b(a)?;
                    cuts.push(Cut { v, other: fan[j].next, t });
                    raw.push((a, a, Some(p0 + dir * t), 2));
                } else if a < lo {
                    let t = on_a(a)?;
                    cuts.push(Cut { v, other: fan[j].next, t });
                    raw.push((a, a, Some(p0 + dir * t), 0));
                } else if a > hi {
                    let t = on_b(a)?;
                    cuts.push(Cut { v, other: fan[j].next, t });
                    raw.push((a, a, Some(p0 + dir * t), 0));
                }
            }
            if !pa_on_edge {
                raw.push((lo, lo, Some(chart_point(mesh, v, &fan, &gap, lo, on_a(lo)?)), 1));
            }
            if !pb_on_edge {
                raw.push((hi, hi, Some(chart_point(mesh, v, &fan, &gap, hi, on_b(hi)?)), 2));
            }
            raw.push((lo, hi, None, 3));
        }
        // Sort by angle; the origin span sits between Pa and Pb.
        raw.sort_by(|x, y| {
            let kx = if x.3 == 3 { x.0 + (x.1 - x.0) * 0.5 } else { x.0 };
            let ky = if y.3 == 3 { y.0 + (y.1 - y.0) * 0.5 } else { y.0 };
            kx.total_cmp(&ky)
        });
        for (i, (lo, hi, pos, kind)) in raw.into_iter().enumerate() {
            let vid = match pos {
                Some(q) => {
                    verts.push(q);
                    verts.len() - 1
                }
                None => v,
            };
            if kind == 1 {
                gap.pa = i;
                if nb >= 2 {
                    gap.pb = i;
                }
            } else if kind == 2 {
                gap.pb = i;
            }
            gap.entries.push(Entry { lo, hi, vid });
        }
        gap_after.insert(b, gaps.len());
        gap_before.insert(b2, gaps.len());
        gaps.push(gap);
        recs.push(rec);
    }
    if slide.miter.active() && nb >= 2 {
        apply_miters(mesh, v, &fan, &idx, &mut gaps, verts, slide.miter);
    }
    if slide.record {
        slide.recs.extend(recs);
    }
    Ok(VertexPlan { fan, gaps, gap_after, gap_before, bev })
}

/// Blender's miters (`build_boundary`, `adjust_miter_inner_coords`, `adjust_miter_coords`):
/// a gap whose two bevelled edges meet at a reflex angle (the first such gap, at a vertex with
/// three or more bevelled edges) takes the outer miter, one under 180 degrees the inner miter
/// (`edges_angle_kind`: the turn from the first edge to the second against the normal of the face
/// after the first; in line within 2 degrees = no miter). Its one corner `co` (where the offset
/// lines meet) becomes two corners `v1` (on the first edge's side) and `v3`, with `co` kept
/// between them for a patch: inside, each moved out along its edge by `spread`; outside (after the
/// inner ones), each onto the plane square to its edge through the neighbouring corner. An arc
/// runs round `co` from `v1` to `v3`. The in-between unbevelled edges of an arc attach at its ends
/// and middle (Blender's `profile_index`), those of a patch at `co`.
fn apply_miters(mesh: &PolyMesh, v: usize, fan: &[Corner], idx: &[usize], gaps: &mut [Gap], verts: &mut Vec<Vec3>, m: MiterPlan) {
    let nb = idx.len();
    let p0 = mesh.verts[v];
    let dir = |j: usize| (mesh.verts[fan[j].next] - p0).normalized();
    let par = 1.0 - 2f64.to_radians().fcos();
    // (gap, pattern, outer, co)
    let mut todo: Vec<(usize, Miter, bool, Vec3)> = Vec::new();
    let mut emiter = false;
    for (gi, g) in gaps.iter().enumerate() {
        let vid = g.entries[g.pa].vid;
        if g.pa != g.pb || g.entries.iter().any(|e| e.vid != vid) || vid == v {
            continue;
        }
        let (d1, d2) = (dir(idx[gi]), dir(idx[(gi + 1) % nb]));
        if (d1.dot(d2).abs() - 1.0).abs() <= par {
            continue;
        }
        let larger = d1.cross(d2).normalized().dot(fan[g.cs[0]].n) < 0.0;
        if larger && nb >= 3 && m.outer != Miter::Sharp && !emiter {
            emiter = true;
            todo.push((gi, m.outer, true, verts[vid]));
        } else if !larger && m.inner != Miter::Sharp {
            todo.push((gi, Miter::Arc, false, verts[vid]));
        }
    }
    if todo.is_empty() {
        return;
    }
    // Boundary corners of every gap, first and last (for the outer miter's neighbours).
    let mut ends: Vec<(Vec3, Vec3)> = gaps.iter().map(|g| (verts[g.entries[g.pa].vid], verts[g.entries[g.pb].vid])).collect();
    let mut corners: HashMap<usize, (Vec3, Vec3)> = HashMap::default();
    for &(gi, _, outer, co) in &todo {
        if !outer {
            let (d1, d2) = (dir(idx[gi]), dir(idx[(gi + 1) % nb]));
            let c = (co + d1 * m.spread, co + d2 * m.spread);
            corners.insert(gi, c);
            ends[gi] = c;
        }
    }
    for &(gi, _, outer, co) in &todo {
        if outer {
            let gn = (gi + 1) % nb;
            let gp = (gi + nb - 1) % nb;
            // The plane square to the edge (direction from its far end into the vertex) through
            // the neighbouring corner; Blender's fallback moves `offset / (segs / 2)` along it.
            let onto = |d: Vec3, through: Vec3| {
                let ed = d * -1.0;
                co + ed * (through - co).dot(ed)
            };
            let c = (onto(dir(idx[gi]), ends[gp].1), onto(dir(idx[gn]), ends[gn].0));
            corners.insert(gi, c);
            ends[gi] = c;
        }
    }
    let segs = m.segs;
    for (gi, pattern, _, co) in todo {
        let (c1, c3) = corners[&gi];
        let mut pts: Vec<Vec3> = vec![c1];
        let count = gaps[gi].cs.len();
        let between = count - 1;
        let attach: Vec<usize> = if pattern == Miter::Patch {
            for k in 1..=segs {
                pts.push(c1 + (co - c1) * (k as f64 / segs as f64));
            }
            for k in 1..=segs {
                pts.push(co + (c3 - co) * (k as f64 / segs as f64));
            }
            vec![segs; between]
        } else {
            let arc = profile_points_affine(c1, co, c3, segs, m.profile);
            pts.extend(arc[1..segs].iter().copied());
            pts.push(c3);
            let (bet2, odd) = (between / 2, between % 2 == 1);
            (0..between).map(|i| if i < bet2 { 0 } else if odd && i == bet2 { segs / 2 } else { segs }).collect()
        };
        let first = verts.len();
        verts.extend(pts.iter().copied());
        let ids: Vec<usize> = (first..verts.len()).collect();
        let g = &mut gaps[gi];
        // Point `q` lies in face corners `c` with a[c] <= q <= a[c + 1] (a[0] = 0, a[count] = last).
        let mut a = vec![0usize];
        a.extend(attach);
        a.push(ids.len() - 1);
        let mut entries = Vec::with_capacity(ids.len());
        for (q, &vid) in ids.iter().enumerate() {
            let cs: Vec<usize> = (0..count).filter(|&c| a[c] <= q && q <= a[c + 1]).collect();
            let (cmin, cmax) = (cs[0], cs[cs.len() - 1]);
            let lo = g.rel[cmin] + 0.25 * (g.rel[cmin + 1] - g.rel[cmin]);
            let hi = g.rel[cmax + 1] - 0.25 * (g.rel[cmax + 1] - g.rel[cmax]);
            entries.push(Entry { lo, hi, vid });
        }
        g.entries = entries;
        g.pa = 0;
        g.pb = ids.len() - 1;
        g.miter = if pattern == Miter::Patch {
            vec![MiterSide { ids: ids[..=segs].to_vec(), mid: (c1 + co) * 0.5, r: 1.0 }, MiterSide { ids: ids[segs..].to_vec(), mid: (co + c3) * 0.5, r: 1.0 }]
        } else {
            vec![MiterSide { ids, mid: co, r: profile_exponent(m.profile) }]
        };
    }
}

/// Collapse gap `gi` of a vertex plan to its single offset corner P (two offset lines meeting):
/// every face of the gap then takes P as its corner. False when the gap has no single P.
fn slide_gap(plan: &mut VertexPlan, gi: usize) -> bool {
    let gap = &mut plan.gaps[gi];
    if gap.pa != gap.pb || gap.entries.is_empty() || gap.entries.iter().any(|e| e.hi > e.lo) {
        return false;
    }
    let vid = gap.entries[gap.pa].vid;
    let theta = *gap.rel.last().unwrap_or(&0.0);
    gap.entries = vec![Entry { lo: 0.0, hi: theta, vid }];
    gap.pa = 0;
    gap.pb = 0;
    true
}

/// The new corner sequence (face order = decreasing chart angle) for each corner of a gap.
fn gap_corner_seqs(gap: &Gap) -> Vec<Vec<usize>> {
    let m = gap.cs.len();
    let mut out = Vec::with_capacity(m);
    for i in 0..m {
        let (a, b) = (gap.rel[i], gap.rel[i + 1]);
        let mut seq: Vec<usize> = gap
            .entries
            .iter()
            .filter(|e| {
                if e.hi > e.lo {
                    e.lo < b - ANG_EPS && e.hi > a + ANG_EPS
                } else {
                    e.lo >= a - ANG_EPS && e.lo <= b + ANG_EPS
                }
            })
            .map(|e| e.vid)
            .collect();
        seq.reverse();
        out.push(seq);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------------------------

/// Superellipse exponent for a Blender profile value (0.5 -> 2 = circle, 0.25 -> 1 = line), in
/// single precision as Blender's `bp.pro_super_r = -logf(2) / logf(sqrtf(profile))`, snapped to
/// the line and circle within 1e-4 as there. (Blender's square profiles, 0.95 and over, are
/// approximated by exponent 40.)
fn profile_exponent(profile: f64) -> f64 {
    let p = profile.clamp(1e-4, 0.966) as f32;
    let r = -(2.0f32.fln()) / p.sqrt().fln();
    let r = if (r - 2.0).abs() < 1e-4 {
        2.0
    } else if (r - 1.0).abs() < 1e-4 {
        1.0
    } else {
        r
    };
    f64::from(r).clamp(0.15, 40.0)
}

/// `segs + 1` frame coefficients `(x, y)` from `(1, 0)` to `(0, 1)`: the profile point is
/// `M + x A + y B`. `beta` is the angle between the frame axes in the edge cross-section, used to
/// make circular profiles true circular arcs.
pub(crate) fn profile_coeffs(segs: usize, profile: f64, beta: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(segs + 1);
    let round = (profile - 0.5).abs() < 1e-9;
    if round && beta < PI - 1e-4 && beta > 1e-4 {
        let (sb, cb) = beta.fsin_cos();
        let o = (1.0, sb / (1.0 + cb));
        let a = (1.0 - o.0, -o.1);
        let b = (cb - o.0, sb - o.1);
        let total = (a.0 * b.1 - a.1 * b.0).fatan2(a.0 * b.0 + a.1 * b.1);
        for i in 0..=segs {
            let th = total * i as f64 / segs as f64;
            let (s, c) = th.fsin_cos();
            let px = o.0 + a.0 * c - a.1 * s;
            let py = o.1 + a.0 * s + a.1 * c;
            let y = py / sb;
            let x = px - y * cb;
            out.push((x, y));
        }
    } else if round {
        for i in 0..=segs {
            let s = i as f64 / segs as f64;
            out.push((1.0 - s, s));
        }
    } else {
        // Blender's spacing: equal chords along the superellipse |X|^r + |Y|^r = 1 (X = 1 - x,
        // Y = 1 - y), from (X, Y) = (0, 1) to (1, 0).
        for (xx, yy) in even_superellipse_chords(segs, profile_exponent(profile)) {
            out.push((1.0 - xx, 1.0 - yy));
        }
    }
    out[0] = (1.0, 0.0);
    out[segs] = (0.0, 1.0);
    out
}

/// Blender's `superellipse_co`: y of `x^r + y^r = 1` in the first quadrant; for `r <= 1` the
/// curve mirrored about the diagonal, which keeps the range numerically stable.
fn superellipse_co(x: f64, r: f64, rbig: bool) -> f64 {
    if rbig {
        (1.0 - x.fpowf(r)).fpowf(1.0 / r)
    } else {
        1.0 - (1.0 - (1.0 - x).fpowf(r)).fpowf(1.0 / r)
    }
}

/// Blender's `find_superellipse_chord_endpoint`: x past `x0` whose curve point lies `d` from
/// the point at `x0` (Illinois false position, ten steps).
fn superellipse_chord_end(x0: f64, d: f64, r: f64, rbig: bool) -> f64 {
    let y0 = superellipse_co(x0, r, rbig);
    let err = |x: f64, y: f64| ((x - x0).powi(2) + (y - y0).powi(2)).sqrt() - d;
    let mut xmin = (x0 + FRAC_1_SQRT_2 * d).fmin(1.0);
    let mut xmax = (x0 + d).fmin(1.0);
    let mut dmaxerr = err(xmax, superellipse_co(xmax, r, rbig));
    let mut dminerr = err(xmin, superellipse_co(xmin, r, rbig));
    let mut xnew = xmax - dmaxerr * (xmax - xmin) / (dmaxerr - dminerr);
    let mut upper = true;
    for _ in 0..10 {
        let e = err(xnew, superellipse_co(xnew, r, rbig));
        if e.abs() < 1e-13 {
            break;
        }
        if e < 0.0 {
            xmin = xnew;
            dminerr = e;
            xnew = if upper { xmax - dmaxerr * (xmax - xmin) / (dmaxerr - dminerr) } else { (dmaxerr / 2.0 * xmin - dminerr * xmax) / (dmaxerr / 2.0 - dminerr) };
            upper = false;
        } else {
            xmax = xnew;
            dmaxerr = e;
            xnew = if upper { (dmaxerr * xmin - dminerr / 2.0 * xmax) / (dmaxerr - dminerr / 2.0) } else { xmax - dmaxerr * (xmax - xmin) / (dmaxerr - dminerr) };
            upper = true;
        }
    }
    xnew
}

/// `n + 1` points of the superellipse of exponent `r` from (0, 1) to (1, 0), spaced as Blender
/// spaces its profiles (`find_even_superellipse_chords`, ported step for step): ten rounds of
/// moving the points to the mean chord, from the end to the diagonal (even `n`) or to the middle
/// chord across it, counted as half a chord (odd `n`); the rest mirrored about the diagonal.
pub(crate) fn profile_spacing(n: usize, r: f64) -> Vec<(f64, f64)> {
    even_superellipse_chords(n, r)
}

fn even_superellipse_chords(n: usize, r: f64) -> Vec<(f64, f64)> {
    let seg = n.max(1);
    if (r - 1.0).abs() < 1e-12 {
        return (0..=seg).map(|i| (i as f64 / seg as f64, 1.0 - i as f64 / seg as f64)).collect();
    }
    if (r - 2.0).abs() < 1e-12 {
        let t = FRAC_PI_2 / seg as f64;
        return (0..=seg).map(|i| ((i as f64 * t).fsin(), (i as f64 * t).fcos())).collect();
    }
    let imax = seg.div_ceil(2) - 1;
    let odd = seg % 2 == 1;
    let rbig = r > 1.0;
    let mx = if rbig { 0.5f64.fpowf(1.0 / r) } else { 1.0 - 0.5f64.fpowf(1.0 / r) };
    let mut xv = vec![0.0; seg + 1];
    let mut yv = vec![0.0; seg + 1];
    for i in 0..=imax {
        xv[i] = i as f64 * mx / seg as f64 * 2.0;
        yv[i] = superellipse_co(xv[i], r, rbig);
    }
    yv[0] = 1.0;
    for _ in 0..10 {
        let (mut sum, mut dmin, mut dmax) = (0.0f64, 2.0f64, 0.0f64);
        for i in 0..imax {
            let d = ((xv[i + 1] - xv[i]).powi(2) + (yv[i + 1] - yv[i]).powi(2)).sqrt();
            sum += d;
            dmax = dmax.fmax(d);
            dmin = dmin.fmin(d);
        }
        let davg = if odd {
            sum += FRAC_1_SQRT_2 * (yv[imax] - xv[imax]);
            sum / (imax as f64 + 0.5)
        } else {
            sum += ((xv[imax] - mx).powi(2) + (yv[imax] - mx).powi(2)).sqrt();
            sum / (imax as f64 + 1.0)
        };
        // (Blender's stop test: `dmin - davg < tol` always holds, so all ten rounds run.)
        if dmax - davg <= 1e-7 && dmin - davg >= 1e-7 {
            break;
        }
        for i in 1..=imax {
            xv[i] = superellipse_chord_end(xv[i - 1], davg, r, rbig);
            yv[i] = superellipse_co(xv[i], r, rbig);
        }
    }
    if !odd {
        xv[imax + 1] = mx;
        yv[imax + 1] = mx;
    }
    for i in (imax + 1)..=seg {
        yv[i] = xv[seg - i];
        xv[i] = yv[seg - i];
    }
    let mut out: Vec<(f64, f64)> = xv.into_iter().zip(yv).collect();
    if !rbig {
        for p in &mut out {
            *p = (1.0 - p.1, 1.0 - p.0);
        }
    }
    out
}

/// Profile points (including both ends) from `p1` to `p2` around corner `m`; `t` is the edge
/// direction used to measure the cross-section angle.
pub(crate) fn profile_points(p1: Vec3, m: Vec3, p2: Vec3, t: Vec3, segs: usize, profile: f64) -> Vec<Vec3> {
    let a = p1 - m;
    let b = p2 - m;
    let ap = a - t * a.dot(t);
    let bp = b - t * b.dot(t);
    let beta = if ap.len_sq() > 1e-24 && bp.len_sq() > 1e-24 {
        ap.normalized().dot(bp.normalized()).clamp(-1.0, 1.0).facos()
    } else {
        a.normalized().dot(b.normalized()).clamp(-1.0, 1.0).facos()
    };
    profile_coeffs(segs, profile, beta).into_iter().map(|(x, y)| m + a * x + b * y).collect()
}

/// Blender's profile (`calculate_profile`): the unit quarter superellipse mapped onto the frame
/// `p1 - m`, `p2 - m`, so where the frame is not square (faces meeting at other than 90 degrees)
/// a round profile is the affine image of a quarter circle, an ellipse arc.
fn profile_points_affine(p1: Vec3, m: Vec3, p2: Vec3, segs: usize, profile: f64) -> Vec<Vec3> {
    let (a, b) = (p1 - m, p2 - m);
    profile_coeffs(segs, profile, FRAC_PI_2).into_iter().map(|(x, y)| m + a * x + b * y).collect()
}

/// A custom profile's samples for one bevel (Blender's `set_profile_spacing` custom branch) and,
/// per bevelled edge end `(v, other)`, whether its profile starts at the boundary point before
/// the edge going counter-clockwise round `v` seen from outside (Blender's `leftv` and
/// `is_profile_start`).
struct CustomSides {
    /// Samples at the segment count and at Blender's power-of-two `seg_2`.
    tab: Vec<(f32, f32)>,
    tab2: Vec<(f32, f32)>,
    /// `find_profile_fullness`: the mean of the samples' x + y, over 2 (end points left out).
    full: f64,
    start: HashMap<(usize, usize), bool>,
}

impl CustomSides {
    fn new(cp: &crate::curve_profile::CustomProfile, segs: usize, mesh: &PolyMesh, plans: &BTreeMap<usize, VertexPlan>, verts: &[Vec3], bev: &HashSet<(usize, usize)>) -> Self {
        let tab = cp.samples(segs, segs);
        let seg2 = crate::bevel_vmesh::seg2_of(segs);
        let tab2 = if seg2 == segs { tab.clone() } else { cp.samples(segs, seg2) };
        let mut full = 0.0f32;
        for q in tab.iter().take(segs) {
            full += (q.1 + q.0) / (2.0 * segs as f32);
        }
        let start = if plans.is_empty() { HashMap::default() } else { profile_starts(mesh, plans, verts, bev) };
        Self { tab, tab2, full: f64::from(full), start }
    }

    /// Whether the profile at edge end `(v, other)` runs from its far side (Blender's
    /// `reverse_profile`).
    fn reversed(&self, v: usize, other: usize) -> bool {
        !self.start.get(&(v, other)).copied().unwrap_or(true)
    }

    /// `adj_vmesh`'s centre for a custom profile: `fullness` measured from the boundary corners'
    /// centre mirrored through the vertex (`negative_fullest`), twice as far: as a fraction from
    /// the centre towards the vertex, `2 fullness - 1`.
    fn adj_fullness(&self) -> f64 {
        2.0 * self.full - 1.0
    }
}

/// Blender's `regularize_profile_orientation`: walking the chains of bevelled edges (through a
/// vertex with two of them, or on to the one most in line, by at least 10 degrees more than the
/// next, with more), every profile of a chain starts on the same side; each chain takes the side
/// of its first edge in Blender's edge order (a mesh read from .obj numbers its edges by first
/// appearance, each face's from its last corner round, from the lower vertex): there, the lower
/// of its two boundary points at its lower vertex, or the one after the edge where they are level.
fn profile_starts(mesh: &PolyMesh, plans: &BTreeMap<usize, VertexPlan>, verts: &[Vec3], bev: &HashSet<(usize, usize)>) -> HashMap<(usize, usize), bool> {
    let mut order: Vec<(usize, usize)> = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::default();
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let e = edge_key(f.verts[(i + n - 1) % n], f.verts[i]);
            if bev.contains(&e) && seen.insert(e) {
                order.push(e);
            }
        }
    }
    // The two boundary points of edge end (v, o): before and after the edge round v.
    let ends = |v: usize, o: usize| -> Option<(Vec3, Vec3)> {
        let plan = plans.get(&v)?;
        let j = (0..plan.fan.len()).find(|&j| plan.fan[j].next == o)?;
        let gb = &plan.gaps[*plan.gap_before.get(&j)?];
        let ga = &plan.gaps[*plan.gap_after.get(&j)?];
        Some((verts[gb.entries[gb.pb].vid], verts[ga.entries[ga.pa].vid]))
    };
    // `next_edgehalf_bev` across v from edge (v, o).
    let small = 1.0 - (10.0f32).to_radians().fcos();
    let across = |v: usize, o: usize| -> Option<usize> {
        let plan = plans.get(&v)?;
        let k = plan.fan.len();
        let j0 = (0..k).find(|&j| plan.fan[j].next == o)?;
        let others: Vec<usize> = (1..k).map(|d| (j0 + d) % k).filter(|&j| plan.bev[j]).collect();
        match others.len() {
            0 => None,
            1 => Some(plan.fan[others[0]].next),
            _ => {
                let pv = mesh.verts[v];
                let d0 = (pv - mesh.verts[o]).normalized();
                let (mut best, mut second, mut pick) = (0.0f64, 0.0f64, None);
                for &j in &others {
                    let dot = (mesh.verts[plan.fan[j].next] - pv).normalized().dot(d0);
                    if dot > best {
                        second = best;
                        best = dot;
                        pick = Some(plan.fan[j].next);
                    } else if dot > second {
                        second = dot;
                    }
                }
                if pick.is_some() && (best - second).abs() <= f64::from(small) {
                    None
                } else {
                    pick
                }
            }
        }
    };
    let mut start: HashMap<(usize, usize), bool> = HashMap::default();
    for &(a, b) in &order {
        if start.contains_key(&(a, b)) {
            continue;
        }
        let Some((l, r)) = ends(a, b) else { continue };
        // (Level within float noise counts as level.)
        let right_highest = l.z < r.z - 1e-9 * (1.0 + l.z.abs() + r.z.abs());
        start.insert((a, b), right_highest);
        for i in 0..2 {
            let mut toward = i == 0;
            let mut cur = (a, b);
            loop {
                let next = if toward { across(cur.0, cur.1).map(|o| (cur.0, o)) } else { Some((cur.1, cur.0)) };
                let Some(e) = next else { break };
                if start.contains_key(&e) {
                    break;
                }
                start.insert(e, if i == 0 { toward ^ right_highest } else { !toward ^ right_highest });
                toward = !toward;
                cur = e;
            }
        }
    }
    start
}

/// Blender's tri-corner test (`tri_corner_test`): a vertex where exactly three bevelled edges of
/// one offset meet, every other edge there flat, none folded sharper than 135 degrees, and the
/// three bends adding up to within 45 degrees of three right angles (11.25 with a square
/// profile). Its patch is the cube corner's, mapped onto the three boundary points and the vertex.
fn tri_corner(mesh: &PolyMesh, topo: &Topo, v: usize, plan: &VertexPlan, offs: &HashMap<(usize, usize), f64>, opts: &BevelOptions) -> bool {
    if opts.mode == WidthMode::Radius || opts.vertices || opts.profile < 1e-4 || opts.custom_profile.is_some() || plan.bev.iter().filter(|&&b| b).count() != 3 {
        return false;
    }
    let mut first: Option<f64> = None;
    let mut total = 0.0;
    for (j, c) in plan.fan.iter().enumerate() {
        let e = edge_key(v, c.next);
        let Some(ang) = signed_bend(mesh, topo, v, c.next) else { return false };
        if ang.abs() <= FRAC_PI_4 {
            if plan.bev[j] {
                return false;
            }
            // (A bend of 135 degrees exactly counts as too sharp: Blender's single-precision angle
            // lands on or past it, as at a 45-degree slanted end.)
        } else if ang.abs() >= 3.0 * FRAC_PI_4 - 1e-6 || !plan.bev[j] {
            return false;
        }
        if plan.bev[j] {
            let o = offs[&e];
            if first.is_some_and(|f| (f - o).abs() > 1e-6) {
                return false;
            }
            first = Some(o);
        }
        total += ang;
    }
    let lim = if opts.profile > 1.0 - 1e-4 { PI / 16.0 } else { FRAC_PI_4 };
    (total.abs() - 3.0 * FRAC_PI_2).abs() <= lim
}

/// Whether the cube-corner map may take a three-edge corner: every bevelled edge sits at the same
/// distance from its boundary points. Blender's `tri_corner_test` compares only the left offsets
/// (`offset_l`, after the loop-slide evening of `adjust_offsets`: the boundary point before the
/// edge in the fan), so where the evening skews the other side alone it maps the corner anyway and
/// the profiles can bulge out past the faces, on one side of a symmetric part. `CornerRule::Inside`
/// requires both sides, so such corners take the general patch, stay inside the part and mirror
/// with the input. (`absolute` and `percent` widths are not evened out: there the specified
/// offsets decide, as in Blender.)
fn even_tri_offsets(mesh: &PolyMesh, plan: &VertexPlan, bidx: &[usize], verts: &[Vec3], pv: Vec3, rule: CornerRule) -> bool {
    let mut dist = Vec::with_capacity(2 * bidx.len());
    for &j in bidx {
        let t = (mesh.verts[plan.fan[j].next] - pv).normalized();
        let (gb, ga) = (&plan.gaps[plan.gap_before[&j]], &plan.gaps[plan.gap_after[&j]]);
        let left = gb.entries[gb.pb].vid;
        let sides = match rule {
            CornerRule::Blender => [left, left],
            CornerRule::Inside => [left, ga.entries[ga.pa].vid],
        };
        for q in sides {
            let d = verts[q] - pv;
            dist.push((d - t * d.dot(t)).len());
        }
    }
    dist.iter().all(|d| (d - dist[0]).abs() <= 1e-6 * dist[0].fmax(1.0))
}

/// Angle between the normals of the two faces of edge `a`-`b`, positive where it is convex
/// (Blender's `BM_edge_calc_face_angle_signed`).
fn signed_bend(mesh: &PolyMesh, topo: &Topo, a: usize, b: usize) -> Option<f64> {
    let (&(f0, _), &(f1, _)) = (topo.dir.get(&(a, b))?, topo.dir.get(&(b, a))?);
    let (n0, n1) = (topo.normals[f0], topo.normals[f1]);
    let ang = n0.dot(n1).clamp(-1.0, 1.0).facos();
    // Convex when the other face's far side lies behind this face.
    let far = mesh.faces[f1].verts.iter().map(|&q| (mesh.verts[q] - mesh.verts[a]).dot(n0)).fold(0.0, |s: f64, d| if d.abs() > s.abs() { d } else { s });
    Some(if far > 0.0 { -ang } else { ang })
}

/// The point of the line `p + t d` (`d` unit) nearest the line through `a` and `b` (Blender's
/// `project_to_edge`); `None` when they are parallel.
fn nearest_on_line(p: Vec3, d: Vec3, a: Vec3, b: Vec3) -> Option<Vec3> {
    let e = b - a;
    let w = p - a;
    let (dd, de, ee) = (d.dot(d), d.dot(e), e.dot(e));
    let den = dd * ee - de * de;
    if den.abs() <= 1e-12 * dd * ee {
        return None;
    }
    let t = (de * e.dot(w) - ee * d.dot(w)) / den;
    Some(p + d * t)
}

// ---------------------------------------------------------------------------------------------
// Patches
// ---------------------------------------------------------------------------------------------

type Poly = SmallVec<[usize; 4]>;

/// Fill the disc bounded by `sides` (each `n + 1` vertex ids, consecutive sides sharing their end
/// points, traversed in outward winding order) with concentric quad rings.
fn ring_fill(verts: &mut Vec<Vec3>, sides: &[Vec<usize>]) -> Vec<Poly> {
    let nb = sides.len();
    let mut faces: Vec<Poly> = Vec::new();
    let first_new = verts.len();
    let boundary: Vec<usize> = sides.iter().flat_map(|s| s[..s.len() - 1].iter().copied()).collect();
    let centroid = boundary.iter().fold(Vec3::ZERO, |acc, &i| acc + verts[i]) / boundary.len() as f64;
    let mut cur: Vec<Vec<usize>> = sides.to_vec();
    loop {
        let n = cur[0].len() - 1;
        if n == 1 {
            let poly: Vec<usize> = cur.iter().map(|s| s[0]).collect();
            if poly.len() == 3 {
                faces.push(SmallVec::from_slice(&poly));
            } else {
                verts.push(centroid);
                let c = verts.len() - 1;
                for i in 0..poly.len() {
                    faces.push(SmallVec::from_slice(&[poly[i], poly[(i + 1) % poly.len()], c]));
                }
            }
            break;
        }
        if n == 2 {
            verts.push(centroid);
            let c = verts.len() - 1;
            for i in 0..nb {
                let pv = &cur[(i + nb - 1) % nb];
                faces.push(SmallVec::from_slice(&[pv[1], cur[i][0], cur[i][1], c]));
            }
            break;
        }
        // n >= 3: next ring has n - 2 segments per side.
        let corners: Vec<usize> = (0..nb)
            .map(|_| {
                verts.push(centroid);
                verts.len() - 1
            })
            .collect();
        let mut nxt: Vec<Vec<usize>> = Vec::with_capacity(nb);
        for i in 0..nb {
            let mut s = Vec::with_capacity(n - 1);
            s.push(corners[i]);
            for _ in 1..(n - 2) {
                verts.push(centroid);
                s.push(verts.len() - 1);
            }
            s.push(corners[(i + 1) % nb]);
            nxt.push(s);
        }
        for i in 0..nb {
            let pv = &cur[(i + nb - 1) % nb];
            faces.push(SmallVec::from_slice(&[pv[n - 1], cur[i][0], cur[i][1], nxt[i][0]]));
            for k in 1..=(n - 2) {
                faces.push(SmallVec::from_slice(&[cur[i][k], cur[i][k + 1], nxt[i][k], nxt[i][k - 1]]));
            }
        }
        cur = nxt;
    }
    // Relax the interior (boundary fixed), then snap onto the corner sphere when the boundary
    // lies on one.
    let nv = verts.len();
    if nv > first_new {
        let mut nbrs: Vec<Vec<usize>> = vec![Vec::new(); nv - first_new];
        for f in &faces {
            let m = f.len();
            for i in 0..m {
                let (a, b) = (f[i], f[(i + 1) % m]);
                if a >= first_new && !nbrs[a - first_new].contains(&b) {
                    nbrs[a - first_new].push(b);
                }
                if b >= first_new && !nbrs[b - first_new].contains(&a) {
                    nbrs[b - first_new].push(a);
                }
            }
        }
        let n_seg = sides[0].len() - 1;
        let iters = (4 * n_seg * n_seg + 60).min(4000);
        for _ in 0..iters {
            for i in 0..nbrs.len() {
                if nbrs[i].is_empty() {
                    continue;
                }
                let s = nbrs[i].iter().fold(Vec3::ZERO, |acc, &j| acc + verts[j]);
                verts[first_new + i] = s / nbrs[i].len() as f64;
            }
        }
        if let Some((c, r)) = fit_sphere(&boundary.iter().map(|&i| verts[i]).collect::<Vec<_>>()) {
            for vert in verts.iter_mut().skip(first_new) {
                let d = *vert - c;
                if d.len_sq() > 1e-24 {
                    *vert = c + d.normalized() * r;
                }
            }
        }
    }
    faces
}

/// Blender's vertex normal: the face normals weighted by their corner angles.
fn vertex_normal(fan: &[Corner]) -> Vec3 {
    fan.iter().fold(Vec3::ZERO, |s, c| s + c.n * c.ang.fmin(TAU - c.ang)).normalized()
}

/// Blender's `pipe_test`: three or four bevelled edges, two of them (with one between) in line
/// through the vertex and every face around it parallel to that line.
fn is_pipe(mesh: &PolyMesh, plan: &VertexPlan, v: usize) -> bool {
    let k = plan.fan.len();
    let bidx: Vec<usize> = (0..k).filter(|&j| plan.bev[j]).collect();
    let nb = bidx.len();
    if !(3..=4).contains(&nb) {
        return false;
    }
    let pv = mesh.verts[v];
    let dir = |j: usize| (mesh.verts[plan.fan[j].next] - pv).normalized();
    (0..nb).any(|i| {
        let (d1, d3) = (dir(bidx[i]) * -1.0, dir(bidx[(i + 2) % nb]));
        d1.dot(d3).clamp(-1.0, 1.0).facos() < 2f64.to_radians() && plan.fan.iter().all(|c| d1.dot(c.n).abs() <= 1e-4)
    })
}

/// Blender's Cutoff vertex mesh (`bevel_build_cutoff`): below each boundary corner (the start of
/// side `i`), a corner point moved along the line where the planes of the two profiles there
/// meet, away from the vertex normal `vno`, by the mean of their heights over sqrt(2) (height =
/// |2 middle - start - end|, as Blender's unit-square map gives it); one face per profile (the
/// profile and the two corner points below its ends) and one face through the corner points,
/// or, at three corners that coincide (a cube corner), no centre face. `mids`: each profile's
/// middle. None when a profile is straight (no height), as the grid fill then stands.
fn cutoff_fill(verts: &mut Vec<Vec3>, sides: &[Vec<usize>], mids: &[Vec3], vno: Vec3) -> Option<Vec<Poly>> {
    let nb = sides.len();
    if mids.len() != nb {
        return None;
    }
    let mut height = Vec::with_capacity(nb);
    let mut plane = Vec::with_capacity(nb);
    for (s, &m) in sides.iter().zip(mids) {
        let (a, b) = (verts[s[0]], verts[*s.last()?]);
        let h = (m * 2.0 - a - b).len();
        let pn = (m - a).normalized().cross((m - b).normalized());
        if h <= 1e-12 || pn.len_sq() < 1e-24 {
            return None;
        }
        height.push(h);
        plane.push(pn.normalized());
    }
    let corners: Vec<Vec3> = (0..nb)
        .map(|i| {
            let ip = (i + nb - 1) % nb;
            let mut down = plane[i].cross(plane[ip]);
            if down.dot(vno) > 0.0 {
                down = down * -1.0;
            }
            verts[sides[i][0]] + down * ((height[i] / 2f64.sqrt() + height[ip] / 2f64.sqrt()) / 2.0)
        })
        .collect();
    let centre = nb != 3 || (0..3).all(|i| (corners[i] - corners[(i + 1) % 3]).len_sq() > 1e-6);
    let first_new = verts.len();
    let ids: Vec<usize> = if centre {
        corners
            .iter()
            .map(|&c| {
                verts.push(c);
                verts.len() - 1
            })
            .collect()
    } else {
        verts.push(corners[0]);
        vec![verts.len() - 1; nb]
    };
    let mut faces: Vec<Poly> = Vec::with_capacity(nb + 1);
    for (i, s) in sides.iter().enumerate() {
        let mut f: Poly = SmallVec::new();
        f.push(ids[i]);
        f.extend(s.iter().copied());
        if centre {
            f.push(ids[(i + 1) % nb]);
        }
        faces.push(f);
    }
    if centre {
        faces.push(SmallVec::from_slice(&ids));
    }
    // Where the profiles' planes meet at a steep angle, Blender's corner points land under the
    // far end of a profile and its cutoff faces cross themselves (the frustum's, prism's and
    // pyramid's base corners); the grid fill stands there.
    if faces.iter().any(|f| !face_ok(verts, f, newell(verts, f))) {
        verts.truncate(first_new);
        return None;
    }
    Some(faces)
}

/// Least-squares sphere through `pts`, returned only when every point lies on it (relative
/// residual below 1e-6) and the points are not coplanar.
fn fit_sphere(pts: &[Vec3]) -> Option<(Vec3, f64)> {
    if pts.len() < 5 {
        return None;
    }
    let c0 = pts.iter().fold(Vec3::ZERO, |a, &p| a + p) / pts.len() as f64;
    // |q|^2 = 2 c.q + d with q = p - c0
    let mut ata = [[0.0f64; 4]; 4];
    let mut atb = [0.0f64; 4];
    for &p in pts {
        let q = p - c0;
        let row = [2.0 * q.x, 2.0 * q.y, 2.0 * q.z, 1.0];
        let rhs = q.len_sq();
        for i in 0..4 {
            for j in 0..4 {
                ata[i][j] += row[i] * row[j];
            }
            atb[i] += row[i] * rhs;
        }
    }
    let x = solve4(ata, atb)?;
    let c = Vec3::new(x[0], x[1], x[2]);
    let r2 = x[3] + c.len_sq();
    if r2.partial_cmp(&0.0) != Some(Ordering::Greater) {
        return None;
    }
    let r = r2.sqrt();
    let scale = pts.iter().map(|&p| (p - c0).len()).fold(0.0, f64::fmax);
    if r > scale * 50.0 {
        return None;
    }
    let ok = pts.iter().all(|&p| ((p - c0 - c).len() - r).abs() <= r * 1e-6);
    ok.then_some((c + c0, r))
}

fn solve4(mut a: [[f64; 4]; 4], mut b: [f64; 4]) -> Option<[f64; 4]> {
    let scale = a.iter().flatten().fold(0.0f64, |m, &x| m.fmax(x.abs())).fmax(1e-300);
    for col in 0..4 {
        let piv = (col..4).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col].abs() < scale * 1e-12 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in 0..4 {
            if r != col {
                let f = a[r][col] / a[col][col];
                let pivot_row = a[col];
                for (x, &p) in a[r].iter_mut().zip(&pivot_row).skip(col) {
                    *x -= f * p;
                }
                b[r] -= f * b[col];
            }
        }
    }
    Some([b[0] / a[0][0], b[1] / a[1][1], b[2] / a[2][2], b[3] / a[3][3]])
}

// ---------------------------------------------------------------------------------------------
// Face emission helpers
// ---------------------------------------------------------------------------------------------

fn newell(verts: &[Vec3], poly: &[usize]) -> Vec3 {
    let n = poly.len();
    let o = verts[poly[0]];
    let mut s = Vec3::ZERO;
    for i in 0..n {
        let a = verts[poly[i]] - o;
        let b = verts[poly[(i + 1) % n]] - o;
        s += a.cross(b);
    }
    s
}

/// Emit a strip quad whole, warped or not, as Blender keeps it; two triangles only where the
/// whole quad would fold (on either diagonal its two triangles turn more than a right angle
/// apart, or one of them has no area), split on a diagonal that does not fold (the shorter when
/// both or neither do). A quad with a repeated point is its triangle.
fn push_quad(out: &mut Vec<Poly>, verts: &[Vec3], q: [usize; 4]) {
    let p: Vec<Vec3> = q.iter().map(|&i| verts[i]).collect();
    let mut dedup: Poly = SmallVec::new();
    for &i in &q {
        if dedup.last() != Some(&i) && dedup.first() != Some(&i) {
            dedup.push(i);
        }
    }
    if dedup.len() < 3 {
        return;
    }
    if dedup.len() == 3 {
        out.push(dedup);
        return;
    }
    let size = (p[2] - p[0]).len_sq().fmax((p[3] - p[1]).len_sq());
    // Diagonal k: triangles (k, k+1, k+2) and (k, k+2, k+3).
    let folds = |k: usize| {
        let (a, b, c, d) = (p[k], p[(k + 1) % 4], p[(k + 2) % 4], p[(k + 3) % 4]);
        let (n1, n2) = ((b - a).cross(c - a), (c - a).cross(d - a));
        let tiny = size * size * 1e-24;
        n1.len_sq() <= tiny || n2.len_sq() <= tiny || n1.dot(n2) <= 0.0
    };
    let (f0, f1) = (folds(0), folds(1));
    if !f0 && !f1 {
        out.push(dedup);
        return;
    }
    let short0 = (p[0] - p[2]).len_sq() <= (p[1] - p[3]).len_sq();
    let k = match (f0, f1) {
        (false, true) => 0,
        (true, false) => 1,
        _ => usize::from(!short0),
    };
    if k == 0 {
        out.push(SmallVec::from_slice(&[q[0], q[1], q[2]]));
        out.push(SmallVec::from_slice(&[q[0], q[2], q[3]]));
    } else {
        out.push(SmallVec::from_slice(&[q[0], q[1], q[3]]));
        out.push(SmallVec::from_slice(&[q[1], q[2], q[3]]));
    }
}

/// Triangulate the band between `bot` (traversed forwards) and `top` (traversed backwards) so the
/// band's boundary reads `top[0] -> bot[0] .. bot[n] -> top[m] .. top[0]`. Points are matched by
/// their parameter along `axis`. Returns false when a chain runs backwards (the bevel overlaps
/// itself).
fn zipper(out: &mut Vec<Poly>, verts: &[Vec3], bot: &[usize], top: &[usize], axis: Vec3) -> bool {
    let params = |c: &[usize]| -> Option<Vec<f64>> {
        let s0 = verts[c[0]].dot(axis);
        let s1 = verts[*c.last().expect("a chain has at least one vertex")].dot(axis);
        let len = s1 - s0;
        if len <= 0.0 {
            return None;
        }
        let ps: Vec<f64> = c.iter().map(|&i| (verts[i].dot(axis) - s0) / len).collect();
        if ps.windows(2).any(|w| w[1] < w[0] - 1e-9) {
            return None;
        }
        Some(ps)
    };
    let (Some(sb), Some(st)) = (params(bot), params(top)) else { return false };
    if bot.len() == 2 && top.len() == 2 {
        push_quad(out, verts, [top[0], bot[0], bot[1], top[1]]);
        return true;
    }
    let (mut i, mut j) = (0usize, 0usize);
    while i + 1 < bot.len() || j + 1 < top.len() {
        let adv_bot = j + 1 >= top.len() || (i + 1 < bot.len() && sb[i + 1] <= st[j + 1]);
        if adv_bot {
            out.push(SmallVec::from_slice(&[top[j], bot[i], bot[i + 1]]));
            i += 1;
        } else {
            out.push(SmallVec::from_slice(&[bot[i], top[j + 1], top[j]]));
            j += 1;
        }
    }
    true
}

/// Lay Blender's grid `vm` into the patch bounded by `sides` (each `segs + 1` ids, consecutive
/// sides sharing their ends): the boundary points move onto the grid's (the profiles, resampled
/// where `segs` is not a power of two, as Blender's), the inner points are added; returns its faces.
fn grid_fill(verts: &mut Vec<Vec3>, sides: &[Vec<usize>], vm: &crate::bevel_vmesh::VMesh, segs: usize) -> Vec<Poly> {
    let n = sides.len();
    for (i, side) in sides.iter().enumerate() {
        for (kk, &id) in side.iter().enumerate().take(segs).skip(1) {
            let (a, b, c) = vm.canon(i, 0, kk);
            verts[id] = vm.get(a, b, c);
        }
    }
    let mut inner: HashMap<(usize, usize, usize), usize> = HashMap::default();
    for i in 0..n {
        for jj in 1..=segs / 2 {
            for kk in 1..=segs {
                if vm.is_canon(i, jj, kk) {
                    verts.push(vm.get(i, jj, kk));
                    inner.insert((i, jj, kk), verts.len() - 1);
                }
            }
        }
    }
    let vid = |i: usize, jj: usize, kk: usize| -> usize {
        let (mut i, mut jj, mut kk) = (i, jj, kk);
        for _ in 0..4 {
            if jj == 0 {
                return sides[i][kk];
            }
            if kk == 0 {
                return sides[(i + n - 1) % n][segs - jj];
            }
            if let Some(&id) = inner.get(&(i, jj, kk)) {
                return id;
            }
            (i, jj, kk) = vm.canon(i, jj, kk);
        }
        unreachable!("every grid slot resolves to a canonical one")
    };
    crate::bevel_vmesh::grid_faces(vm, &vid).into_iter().map(|f| f.into_iter().collect()).collect()
}

/// Whether a corner patch folds: a face that is degenerate or crosses itself in its own plane, or
/// two faces sharing an edge whose normals turn by more than a right angle (a patch that bends
/// round a steep corner turns by well under that between neighbours: 65 degrees at a pyramid's
/// base with a full profile).
fn patch_folds(verts: &[Vec3], faces: &[Poly], custom: bool) -> bool {
    // A custom profile's coincident samples are welded later (`weld_profile_doubles`): judge the
    // patch as it will be, and let faces meet at right angles (a Steps profile's treads).
    let welded: Vec<Poly>;
    let faces = match custom.then(|| coincident(verts, faces.iter().flat_map(|f| f.iter().copied()))).flatten() {
        Some(rep) => {
            welded = faces
                .iter()
                .filter_map(|f| {
                    let mut c: Vec<usize> = f.iter().map(|&v| rep[v]).collect();
                    unspike(&mut c, |&x| x);
                    (c.len() >= 3).then(|| c.into_iter().collect())
                })
                .collect();
            &welded[..]
        }
        None => faces,
    };
    let back = if custom { -1e-6 } else { 0.0 };
    let normals: Vec<Vec3> = faces.iter().map(|f| newell(verts, f)).collect();
    if faces.iter().zip(&normals).any(|(f, &n)| !face_ok(verts, f, n)) {
        return true;
    }
    let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in faces.iter().enumerate() {
        for i in 0..f.len() {
            owner.insert((f[i], f[(i + 1) % f.len()]), fi);
        }
    }
    owner.iter().any(|(&(a, b), &fi)| owner.get(&(b, a)).is_some_and(|&gi| normals[fi].normalized().dot(normals[gi].normalized()) <= back))
}

/// True when `poly` is a simple polygon whose winding agrees with `n`.
fn face_ok(verts: &[Vec3], poly: &[usize], n: Vec3) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let nw = newell(verts, poly);
    let span = poly.iter().map(|&i| (verts[i] - verts[poly[0]]).len()).fold(0.0, f64::fmax);
    if nw.len() <= span * span * 1e-12 || nw.dot(n) <= 0.0 {
        return false;
    }
    let u = if n.x.abs() < 0.9 { n.cross(Vec3::X).normalized() } else { n.cross(Vec3::Y).normalized() };
    let w = n.cross(u).normalized();
    let pts: Vec<(f64, f64)> = poly.iter().map(|&i| (verts[i].dot(u), verts[i].dot(w))).collect();
    let m = pts.len();
    let eps = span * span * 1e-14;
    let orient = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    for i in 0..m {
        let (a, b) = (pts[i], pts[(i + 1) % m]);
        for j in (i + 2)..m {
            if (j + 1) % m == i {
                continue;
            }
            let (c, d) = (pts[j], pts[(j + 1) % m]);
            let o1 = orient(a, b, c);
            let o2 = orient(a, b, d);
            let o3 = orient(c, d, a);
            let o4 = orient(c, d, b);
            if ((o1 > eps && o2 < -eps) || (o1 < -eps && o2 > eps)) && ((o3 > eps && o4 < -eps) || (o3 < -eps && o4 > eps)) {
                return false;
            }
        }
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Edge bevel
// ---------------------------------------------------------------------------------------------

struct EdgeInfo {
    /// Face containing directed v0 -> v1 (left), and the other one.
    fl: usize,
    beta: f64,
}

fn edge_infos(mesh: &PolyMesh, topo: &Topo, edges: &[(usize, usize)]) -> HashMap<(usize, usize), EdgeInfo> {
    let mut out = HashMap::default();
    for &(u, v) in edges {
        let (Some(&(fl, _)), Some(&(fr, _))) = (topo.dir.get(&(u, v)), topo.dir.get(&(v, u))) else { continue };
        let t = (mesh.verts[v] - mesh.verts[u]).normalized();
        let ml = topo.normals[fl].cross(t);
        let mr = topo.normals[fr].cross(t * -1.0);
        let beta = ml.normalized().dot(mr.normalized()).clamp(-1.0, 1.0).facos();
        let _ = fr;
        out.insert(edge_key(u, v), EdgeInfo { fl, beta });
    }
    out
}

/// Per-edge offset (distance from the edge to each new edge along the faces).
/// An edge's width factor (1 without per-edge factors; 0 = not bevelled).
fn edge_factor(opts: &BevelOptions, e: (usize, usize)) -> f64 {
    opts.edge_scale.as_ref().map_or(1.0, |m| m.get(&e).copied().unwrap_or(0.0))
}

/// A vertex's width factor (1 without per-vertex factors; 0 = not bevelled).
fn vertex_factor(opts: &BevelOptions, v: usize) -> f64 {
    opts.vertex_scale.as_ref().map_or(1.0, |w| w.get(v).copied().unwrap_or(0.0))
}

fn edge_offset(mode: WidthMode, w: f64, beta: f64, neighbour_len: f64) -> f64 {
    let half = 0.5 * beta;
    match mode {
        // (Absolute: the offset along the faces where the edges beside run square to the edge;
        // the rebuild lays each new edge through the points `w` along them, `leg_lines`.)
        WidthMode::Offset | WidthMode::Absolute => w,
        WidthMode::Width => w / (2.0 * half.fsin()).fmax(1e-9),
        WidthMode::Depth => w / half.fcos().fmax(1e-9),
        WidthMode::Percent => w * 0.01 * neighbour_len,
        WidthMode::Radius => w / half.ftan().fmax(1e-9),
    }
}

/// Run one edge bevel with fixed per-edge offsets.
#[expect(clippy::too_many_arguments, reason = "internal step of one bevel; an options struct would only rename the shared state it threads through")]
fn build_edge_bevel(
    mesh: &PolyMesh,
    topo: &Topo,
    bev: &HashSet<(usize, usize)>,
    infos: &HashMap<(usize, usize), EdgeInfo>,
    offs: &HashMap<(usize, usize), f64>,
    side: Option<&SideLines>,
    opts: &BevelOptions,
    op_id: u32,
) -> Result<PolyMesh, Fail> {
    let segs = opts.segments.max(1);
    let mut verts = mesh.verts.clone();
    let mut cuts: Vec<Cut> = Vec::new();
    let mut bverts: Vec<usize> = bev.iter().flat_map(|&(a, b)| [a, b]).collect();
    bverts.sort_unstable();
    bverts.dedup();
    let mut plans: BTreeMap<usize, VertexPlan> = BTreeMap::new();
    // The bevelled vertex each new vertex belongs to (for the band UVs).
    let mut owner: Vec<usize> = Vec::new();
    let mut slide = LoopSlide::new(opts);
    for &v in &bverts {
        plans.insert(v, plan_vertex_sided(mesh, topo, v, bev, offs, side, &mut slide, &mut verts, &mut cuts)?);
        owner.resize(verts.len() - mesh.verts.len(), v);
    }
    // Loop Slide: even out the offsets along the slid corners (not for `percent` / `absolute`,
    // as Blender), then plan again with them.
    if !matches!(opts.mode, WidthMode::Percent | WidthMode::Absolute) && slide.recs.iter().any(|r| r.eon) {
        slide.ovr = adjust_offsets(&slide.recs, offs, opts.corner_rule == CornerRule::Inside);
        slide.record = false;
        slide.recs.clear();
        verts.truncate(mesh.verts.len());
        cuts.clear();
        owner.clear();
        plans.clear();
        for &v in &bverts {
            plans.insert(v, plan_vertex_sided(mesh, topo, v, bev, offs, side, &mut slide, &mut verts, &mut cuts)?);
            owner.resize(verts.len() - mesh.verts.len(), v);
        }
    }
    // Cut points on unbevelled edges must stay on their edge (and not cross the other end's cut).
    let mut cut_sum: HashMap<(usize, usize), f64> = HashMap::default();
    for c in &cuts {
        *cut_sum.entry(edge_key(c.v, c.other)).or_insert(0.0) += c.t;
    }
    // Where an edge between two bevel boundaries is too short for its cut (thin slivers next to
    // the bevelled edge, as left by an imprint), slide that vertex's corner instead: the faces of
    // that gap take the offset corner P as their corner and keep their other vertices, so the
    // width is not limited by the short edge.
    let over: HashSet<(usize, usize)> = cut_sum
        .iter()
        .filter(|(&(a, b), &t)| t.partial_cmp(&((mesh.verts[a] - mesh.verts[b]).len() * (1.0 - 1e-6))) != Some(Ordering::Less))
        .map(|(&e, _)| e)
        .collect();
    if !over.is_empty() {
        let mut slid: HashSet<(usize, usize)> = HashSet::default();
        for (&v, plan) in plans.iter_mut() {
            for gi in 0..plan.gaps.len() {
                let gap = &plan.gaps[gi];
                let hit = gap.cs[1..].iter().any(|&c| over.contains(&edge_key(v, plan.fan[c].next)));
                if hit && slide_gap(plan, gi) {
                    let gap = &plan.gaps[gi];
                    for &c in &gap.cs[1..] {
                        slid.insert((v, plan.fan[c].next));
                    }
                }
            }
        }
        cuts.retain(|c| !slid.contains(&(c.v, c.other)));
        cut_sum.clear();
        for c in &cuts {
            *cut_sum.entry(edge_key(c.v, c.other)).or_insert(0.0) += c.t;
        }
    }
    let mut sums: Vec<(&(usize, usize), &f64)> = cut_sum.iter().collect();
    sums.sort_unstable_by_key(|&(e, _)| *e);
    for (&(a, b), &t) in sums {
        let len = (mesh.verts[a] - mesh.verts[b]).len();
        if t.partial_cmp(&(len * (1.0 - 1e-6))) != Some(Ordering::Less) {
            return fit(format!("the bevel runs past the end of edge {a}-{b} (length {len:.4})"));
        }
    }

    // Corner sequences of the original faces.
    let mut face_seq: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for (&v, plan) in &plans {
        for gap in &plan.gaps {
            for (i, seq) in gap_corner_seqs(gap).into_iter().enumerate() {
                let c = &plan.fan[gap.cs[i]];
                face_seq.insert((c.face, c.idx), seq);
            }
        }
        let _ = v;
    }

    // Blender's custom profile: its samples, and the side of each bevelled edge it starts on.
    let custom = opts.custom_profile.as_ref().filter(|_| segs > 1).map(|cp| CustomSides::new(cp, segs, mesh, &plans, &verts, bev));

    // Profiles at every bevelled edge end, oriented in increasing chart angle at that vertex.
    let mut prof: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    let mut new_faces: Vec<(Poly, &'static str, u16)> = Vec::new();
    let mut band: Vec<crate::bevel_uv::BandFace> = Vec::new();
    for (&v, plan) in &plans {
        let k = plan.fan.len();
        let bidx: Vec<usize> = (0..k).filter(|&j| plan.bev[j]).collect();
        let nb = bidx.len();
        let pv = mesh.verts[v];
        // Blender's cube-corner map at a tri-corner: its translation, (P0 + P1 + P2 - v) / 2.
        // Blender's Cutoff vertex mesh (not at a pipe, which keeps the grid, as Blender).
        let cutoff = opts.vmesh_cutoff && segs > 1 && nb >= 3 && !is_pipe(mesh, plan, v);
        let mut mids: Vec<Vec3> = Vec::new();
        // Blender's profile middle of each bevelled edge here (`project_to_edge`), for the grid.
        let mut bl_mid: HashMap<usize, Vec3> = HashMap::default();
        // (The grid's cube-corner map is kept aside under Cutoff: where a cutoff face would cross
        // itself, the corner falls back to the grid, profiles included.)
        let grid_tri = (nb == 3 && tri_corner(mesh, topo, v, plan, offs, opts)).then(|| {
            let ps: Vec<Vec3> = plan.gaps.iter().map(|g| verts[g.entries[g.pa].vid]).collect();
            (ps.len() == 3 && plan.gaps.iter().all(|g| g.pa == g.pb) && (matches!(opts.mode, WidthMode::Absolute | WidthMode::Percent) || even_tri_offsets(mesh, plan, &bidx, &verts, pv, opts.corner_rule)))
                .then(|| (ps[0] + ps[1] + ps[2] - pv) * 0.5)
        });
        let grid_tri = grid_tri.flatten();
        let tri = if cutoff { None } else { grid_tri };
        // Miters add sides to the corner patch (a pass-through vertex then gets one too).
        let mitred = plan.gaps.iter().any(|g| !g.miter.is_empty());
        for (n_i, &j) in bidx.iter().enumerate() {
            let other = plan.fan[j].next;
            let gb = &plan.gaps[plan.gap_before[&j]];
            let ga = &plan.gaps[plan.gap_after[&j]];
            let p1 = gb.entries[gb.pb].vid;
            let p2 = ga.entries[ga.pa].vid;
            if nb == 2 && n_i == 1 && !mitred {
                // Pass-through vertex: share the first edge's profile.
                let first = plan.fan[bidx[0]].next;
                let mut shared = prof[&(v, first)].clone();
                shared.reverse();
                prof.insert((v, other), shared);
                continue;
            }
            let tdir = (mesh.verts[other] - pv).normalized();
            let (m, t) = if nb == 2 && !mitred {
                let o2 = plan.fan[bidx[1]].next;
                let t2 = (mesh.verts[o2] - pv).normalized();
                let t = (t2 - tdir).normalized();
                if t.len_sq() < 0.5 {
                    return Err(Fail::Hard(format!("vertex {v}: two bevelled edges fold back onto each other")));
                }
                (pv, t)
            } else if nb >= 2 {
                // Blender's profile corner: the point of the edge's line nearest the line between
                // the two boundary points; at a tri-corner the cube-corner map's (P1 + P2 - o).
                let s = 0.5 * ((verts[p1] - pv).dot(tdir) + (verts[p2] - pv).dot(tdir));
                let near = nearest_on_line(pv, tdir, verts[p1], verts[p2]).unwrap_or(pv + tdir * s);
                bl_mid.insert(j, near);
                let m = match tri {
                    Some(o) => verts[p1] + verts[p2] - o,
                    None => near,
                };
                mids.push(m);
                (m, tdir)
            } else {
                (pv, tdir)
            };
            // (A rolling-ball round, `fillet`, keeps true circular arcs.)
            let pts = if let Some(cs) = &custom {
                let spec = crate::bevel_vmesh::ProfSpec { start: verts[p1], mid: m, end: verts[p2], r: 0.0 };
                crate::bevel_vmesh::custom_points(&spec, segs, &cs.tab, cs.reversed(v, other))
            } else if opts.mode == WidthMode::Radius {
                profile_points(verts[p1], m, verts[p2], t, segs, opts.profile)
            } else {
                profile_points_affine(verts[p1], m, verts[p2], segs, opts.profile)
            };
            let mut ids = Vec::with_capacity(segs + 1);
            ids.push(p1);
            for &q in &pts[1..segs] {
                verts.push(q);
                ids.push(verts.len() - 1);
            }
            ids.push(p2);
            prof.insert((v, other), ids);
        }
        if nb >= 3 || mitred {
            // Sides of the patch in order, with Blender's profile of each (start, middle, end,
            // exponent) for the grid.
            let r = profile_exponent(opts.profile);
            let mut sides: Vec<Vec<usize>> = Vec::with_capacity(nb + 2);
            let mut specs: Vec<crate::bevel_vmesh::ProfSpec> = Vec::with_capacity(nb + 2);
            let mut side_edge: Vec<Option<usize>> = Vec::with_capacity(nb + 2);
            for &j in &bidx {
                let ids = prof[&(v, plan.fan[j].next)].clone();
                let (a, b) = (verts[ids[0]], verts[ids[segs]]);
                specs.push(crate::bevel_vmesh::ProfSpec { start: a, mid: bl_mid.get(&j).copied().unwrap_or(pv), end: b, r });
                sides.push(ids);
                side_edge.push(Some(j));
                for ms in &plan.gaps[plan.gap_after[&j]].miter {
                    specs.push(crate::bevel_vmesh::ProfSpec { start: verts[ms.ids[0]], mid: ms.mid, end: verts[ms.ids[segs]], r: ms.r });
                    sides.push(ms.ids.clone());
                    side_edge.push(None);
                }
            }
            let mat = mesh.faces[plan.fan[bidx[0]].face].mat_id;
            // Whether the faces are Blender's grid layout (`bevel_build_rings` order), for the UVs.
            let mut grid = false;
            let faces = match cutoff.then(|| cutoff_fill(&mut verts, &sides, &mids, vertex_normal(&plan.fan))).flatten() {
                Some(faces) => faces,
                // One segment: one face through the corners (Blender's M_POLY).
                None if segs == 1 && opts.mode != WidthMode::Radius => vec![sides.iter().map(|s| s[0]).collect()],
                None if opts.mode != WidthMode::Radius => {
                    // Blender's grid (M_ADJ): the cube corner at a tri-corner, the pipe's profile at
                    // a pipe, else the subdivided control mesh.
                    let n = sides.len();
                    let vm = if n == 3 && grid_tri.is_some() {
                        crate::bevel_vmesh::tri_corner_vmesh([specs[0].start, specs[1].start, specs[2].start], pv, segs, r)
                    } else {
                        let profs: Vec<crate::bevel_vmesh::Prof> = specs
                            .iter()
                            .zip(&side_edge)
                            .map(|(&sp, se)| match (&custom, se) {
                                (Some(cs), Some(j)) => crate::bevel_vmesh::Prof::custom(sp, segs, &cs.tab, &cs.tab2, cs.reversed(v, plan.fan[*j].next)),
                                (Some(_), None) => crate::bevel_vmesh::Prof::new(sp, segs).rough(),
                                (None, _) => crate::bevel_vmesh::Prof::new(sp, segs),
                            })
                            .collect();
                        let full = match &custom {
                            Some(cs) => cs.adj_fullness(),
                            None => crate::bevel_vmesh::fullness(f64::from(opts.profile as f32), r, segs),
                        };
                        // Blender's `pipe_test`: three sides of bevelled edges in a row, the first
                        // and the third in line through the vertex, every face parallel to them.
                        let pipe = (n == 3 || n == 4) && (3..=4).contains(&nb) && is_pipe(mesh, plan, v);
                        let ipipe = pipe
                            .then(|| {
                                (0..n).find(|&i| {
                                    let (e1, e3) = (side_edge[i], side_edge[(i + 2) % n]);
                                    match (e1, side_edge[(i + 1) % n], e3) {
                                        (Some(a), Some(_), Some(c)) => {
                                            let d1 = (pv - mesh.verts[plan.fan[a].next]).normalized();
                                            let d3 = (mesh.verts[plan.fan[c].next] - pv).normalized();
                                            d1.dot(d3).clamp(-1.0, 1.0).facos() < 2f64.to_radians()
                                        }
                                        _ => false,
                                    }
                                })
                            })
                            .flatten();
                        match ipipe {
                            Some(i) => {
                                let e = side_edge[i].expect("a pipe side is a bevelled edge");
                                crate::bevel_vmesh::pipe_vmesh(&profs, pv, segs, full, i, mesh.verts[plan.fan[e].next] - pv)
                            }
                            None => crate::bevel_vmesh::adj_vmesh(&profs, pv, segs, full),
                        }
                    };
                    let faces = grid_fill(&mut verts, &sides, &vm, segs);
                    // Where Blender's patch would fold (a face crossing itself, or two
                    // neighbouring faces turned back onto each other), the relaxed ring fill is
                    // used instead, with a note.
                    if !patch_folds(&verts, &faces, custom.is_some()) {
                        grid = true;
                        faces
                    } else if mitred {
                        // A miter's patch that folds (Blender's own does, at a concave corner with
                        // an arc and three or more segments or a spread) is refused: a relaxed
                        // fill there leaves slivers.
                        return Err(Fail::Hard(format!(
                            "the {} miter's patch folds at the corner at ({:.4}, {:.4}, {:.4}) (Blender's own faces turn back on each other there); use fewer segments, spread=0 or miter_inner=\"sharp\"",
                            if plan.gaps.iter().any(|g| g.miter.len() == 1) { "arc" } else { "patch" },
                            pv.x,
                            pv.y,
                            pv.z
                        )));
                    } else {
                        PATCH_NOTES.with(|nn| nn.borrow_mut().push(format!("bevel: Blender's grid patch would fold at the corner at ({:.4}, {:.4}, {:.4}); that corner uses a relaxed fill", pv.x, pv.y, pv.z)));
                        ring_fill(&mut verts, &sides)
                    }
                }
                None => ring_fill(&mut verts, &sides),
            };
            for f in faces {
                new_faces.push((f, "bevel_corner", mat));
                band.push(crate::bevel_uv::BandFace::Corner { v, grid });
            }
        } else if nb == 1 {
            let j = bidx[0];
            let pr = prof[&(v, plan.fan[j].next)].clone();
            let gap = &plan.gaps[0];
            let pa = gap.entries[gap.pa].vid;
            let pb = gap.entries[gap.pb].vid;
            // Merge the cap into the end face when the whole end lies in one face.
            let mut merged = false;
            for &ci in &gap.cs {
                let c = &plan.fan[ci];
                if let Some(seq) = face_seq.get_mut(&(c.face, c.idx)) {
                    if seq.as_slice() == [pb, v, pa] {
                        *seq = pr.clone();
                        merged = true;
                        break;
                    }
                }
            }
            if !merged {
                let mut cap: Poly = SmallVec::from_slice(&pr);
                cap.push(v);
                let mat = mesh.faces[plan.fan[j].face].mat_id;
                new_faces.push((cap, "bevel_cap", mat));
                band.push(crate::bevel_uv::BandFace::Corner { v, grid: false });
            }
        }
        owner.resize(verts.len() - mesh.verts.len(), v);
    }

    // Strips.
    let mut edges_sorted: Vec<(usize, usize)> = bev.iter().copied().collect();
    edges_sorted.sort_unstable();
    for (a, b) in edges_sorted {
        let info = &infos[&(a, b)];
        // Orient so fl contains v0 -> v1.
        let fv = &mesh.faces[info.fl].verts;
        let n = fv.len();
        let forward = (0..n).any(|i| fv[i] == a && fv[(i + 1) % n] == b);
        let (v0, v1) = if forward { (a, b) } else { (b, a) };
        let axis = (mesh.verts[v1] - mesh.verts[v0]).normalized();
        let p0 = &plans[&v0];
        let p1 = &plans[&v1];
        let j0 = (0..p0.fan.len()).find(|&j| p0.fan[j].next == v1).expect("the edge end is in its vertex fan");
        let j1 = (0..p1.fan.len()).find(|&j| p1.fan[j].next == v0).expect("the edge end is in its vertex fan");
        let prof0 = &prof[&(v0, v1)];
        let mut prof1r = prof[&(v1, v0)].clone();
        prof1r.reverse();
        let gb0 = &p0.gaps[p0.gap_before[&j0]];
        let ga0 = &p0.gaps[p0.gap_after[&j0]];
        let gb1 = &p1.gaps[p1.gap_before[&j1]];
        let ga1 = &p1.gaps[p1.gap_after[&j1]];
        let mut fr_int: Vec<usize> = gb0.entries[gb0.pb + 1..].iter().map(|e| e.vid).collect();
        fr_int.extend(ga1.entries[..ga1.pa].iter().map(|e| e.vid));
        let mut fl_int: Vec<usize> = gb1.entries[gb1.pb + 1..].iter().map(|e| e.vid).collect();
        fl_int.extend(ga0.entries[..ga0.pa].iter().map(|e| e.vid));
        fl_int.reverse(); // now from v0 side to v1 side
        let mat = mesh.faces[info.fl].mat_id;
        let mut polys: Vec<Poly> = Vec::new();
        let mut strip: Vec<crate::bevel_uv::BandFace> = Vec::new();
        for kk in 0..segs {
            let mut bot = vec![prof0[kk]];
            if kk == 0 {
                bot.extend(&fr_int);
            }
            bot.push(prof1r[kk]);
            let mut top = vec![prof0[kk + 1]];
            if kk == segs - 1 {
                top.extend(&fl_int);
            }
            top.push(prof1r[kk + 1]);
            if !zipper(&mut polys, &verts, &bot, &top, axis) {
                return fit(format!("the bevel of edge {a}-{b} overlaps itself (width too large for its length)"));
            }
            strip.resize(polys.len(), crate::bevel_uv::BandFace::Strip { v0, v1, k: kk, low: bot });
        }
        for p in polys {
            new_faces.push((p, "bevel", mat));
        }
        band.extend(strip);
    }

    // Assemble.
    let mut out = mesh.clone();
    out.faces.clear();
    out.verts = verts;
    for (fi, f) in mesh.faces.iter().enumerate() {
        let touched = f.verts.iter().enumerate().any(|(i, _)| face_seq.contains_key(&(fi, i)));
        if !touched {
            out.faces.push(f.clone());
            continue;
        }
        let mut nv: Poly = SmallVec::new();
        for (i, &vi) in f.verts.iter().enumerate() {
            match face_seq.get(&(fi, i)) {
                Some(seq) => {
                    for &x in seq {
                        if nv.last() != Some(&x) {
                            nv.push(x);
                        }
                    }
                }
                None => {
                    if nv.last() != Some(&vi) {
                        nv.push(vi);
                    }
                }
            }
        }
        while nv.len() > 1 && nv.first() == nv.last() {
            nv.pop();
        }
        if !face_ok(&out.verts, &nv, topo.normals[fi]) {
            return fit(format!("face {fi} is used up by the bevel (width too large for it)"));
        }
        let mut nf = f.clone();
        nf.verts = nv;
        nf.uvs.clear();
        out.faces.push(nf);
    }
    let first_new = out.faces.len();
    for (p, tag, mat) in new_faces {
        let fi = out.add_face(p, op_id, Some(tag));
        out.faces[fi].mat_id = mat;
    }
    crate::bevel_uv::band_uvs(mesh, &mut out, bev, &owner, &band, segs);
    if opts.custom_profile.is_some() {
        weld_profile_doubles(&mut out, first_new);
    }
    out.compact_unused_verts();
    validate(mesh, &out)?;
    Ok(out)
}

fn validate(before: &PolyMesh, out: &PolyMesh) -> Result<(), Fail> {
    let inv = crate::invariants::MeshInvariants::compute(out);
    let changed = changed_faces(before, out);
    let degenerate = (0..out.faces.len()).filter(|&f| changed[f] && out.face_area(f) < 1e-12).count();
    if !inv.watertight || inv.non_manifold_edges > 0 || inv.boundary_edges > 0 || degenerate > 0 {
        return fit(format!(
            "result is not a clean solid (watertight={}, non-manifold edges={}, open edges={}, degenerate faces={})",
            inv.watertight, inv.non_manifold_edges, inv.boundary_edges, degenerate
        ));
    }
    if inv.signed_volume <= 0.0 {
        return fit("result turned inside out");
    }
    if crosses_where_changed(out, &changed) {
        return fit("the bevel surfaces cross each other or the part (width too large here)");
    }
    Ok(())
}

/// The faces of `out` that are not faces of `before` (by their corner positions, in order up to
/// rotation): what an operation built or changed. Checks for degenerate and crossing faces look
/// only at these, so an operation is not refused for a flaw elsewhere on the part (an earlier
/// operation's hair-thin face far away), and they take time in proportion to the change.
pub(crate) fn changed_faces(before: &PolyMesh, out: &PolyMesh) -> Vec<bool> {
    let key = |m: &PolyMesh, f: &crate::mesh::Face| -> Vec<(u64, u64, u64)> {
        let mut k: Vec<(u64, u64, u64)> = f.verts.iter().map(|&v| {
            let p = m.verts[v];
            ((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits())
        }).collect();
        if let Some(i) = (0..k.len()).min_by_key(|&i| k[i]) {
            k.rotate_left(i);
        }
        k
    };
    let old: HashSet<Vec<(u64, u64, u64)>> = before.faces.iter().map(|f| key(before, f)).collect();
    out.faces.iter().map(|f| !old.contains(&key(out, f))).collect()
}

/// Whether a face flagged in `changed` crosses another face of `m`.
pub(crate) fn crosses_where_changed(m: &PolyMesh, changed: &[bool]) -> bool {
    changed.iter().any(|&c| c) && crate::boolean::check_self_intersections_near(m, changed, u64::MAX).0 == crate::boolean::OverlapCheck::Overlap
}

// ---------------------------------------------------------------------------------------------
// Swept-profile fallback for closed loops
// ---------------------------------------------------------------------------------------------

/// The bevelled edges as closed loops (every bevelled vertex has exactly two bevelled edges), or
/// None.
fn closed_loops(bev: &HashSet<(usize, usize)>) -> Option<Vec<Vec<usize>>> {
    let mut adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(a, b) in bev {
        adj.entry(a).or_default().push(b);
        adj.entry(b).or_default().push(a);
    }
    if adj.values().any(|n| n.len() != 2 || n[0] == n[1]) {
        return None;
    }
    let mut seen: HashSet<usize> = HashSet::default();
    let mut loops = Vec::new();
    for &s in adj.keys() {
        if seen.contains(&s) {
            continue;
        }
        let mut lp = vec![s];
        seen.insert(s);
        let (mut prev, mut cur) = (s, adj[&s][0].min(adj[&s][1]));
        while cur != s {
            if !seen.insert(cur) {
                return None;
            }
            lp.push(cur);
            let n = &adj[&cur];
            let nx = if n[0] == prev { n[1] } else { n[0] };
            prev = cur;
            cur = nx;
        }
        if lp.len() < 3 {
            return None;
        }
        loops.push(lp);
    }
    Some(loops)
}

/// Split into triangles the faces with a point that is not in `old` (made by this edit) that
/// are no longer flat (a merged hair moved one of their points off their plane); faces made
/// only of old points are left alone.
fn split_bent_new_faces(mesh: &mut PolyMesh, old: &HashSet<(u64, u64, u64)>) {
    // (The boolean's faces are flat to round-off; a merged point bends a face by far more.)
    let bb = mesh.aabb();
    let tol = if bb.is_valid() { bb.size().len().fmax(1e-12) * 1e-10 } else { 1e-11 };
    let mut faces = Vec::with_capacity(mesh.faces.len());
    for fi in 0..mesh.faces.len() {
        let f = &mesh.faces[fi];
        let bent = f.verts.len() > 3 && f.verts.iter().any(|&v| !old.contains(&crate::bevel_curve::pkey(mesh.verts[v]))) && {
            let n = mesh.face_normal(fi);
            let c = mesh.face_centroid(fi);
            n.len_sq() < 0.5 || f.verts.iter().any(|&v| (mesh.verts[v] - c).dot(n).abs() > tol)
        };
        if !bent {
            faces.push(f.clone());
            continue;
        }
        for [a, b, c] in mesh.triangulate_face_corners(fi) {
            let mut t = f.clone();
            t.verts = SmallVec::from_slice(&[f.verts[a], f.verts[b], f.verts[c]]);
            if f.uvs.len() == f.verts.len() {
                t.uvs = vec![f.uvs[a], f.uvs[b], f.uvs[c]];
            } else {
                t.uvs.clear();
            }
            faces.push(t);
        }
    }
    mesh.faces = faces;
}

/// Edges of the swept bevel's imprint shorter than this fraction of the width are merged.
const TUBE_HAIR: f64 = 0.1;

/// Fallback for closed loops of edges on finely tessellated or curved side surfaces, where the
/// faces next to the chain are crossed by the bevel boundary in ways the topological rebuild cannot
/// follow (an edge from one chain vertex crossing the band of a non-adjacent chain edge): sweep the
/// bevel profile along each loop into a closed tube (profile + a cap outside the material) and
/// subtract it (convex loop) or add it (concave loop) with the exact boolean. The boolean imprints
/// the bevel boundary into the side faces, wherever their edges run.
#[expect(clippy::too_many_arguments, reason = "internal step of one bevel; an options struct would only rename the shared state it threads through")]
fn tube_bevel(
    original: &PolyMesh,
    mesh: &PolyMesh,
    topo: &Topo,
    loops: &[Vec<usize>],
    bev: &HashSet<(usize, usize)>,
    offs: &HashMap<(usize, usize), f64>,
    opts: &BevelOptions,
    op_id: u32,
) -> Result<PolyMesh, Fail> {
    let segs = opts.segments.max(1);
    let mut scratch = mesh.verts.clone();
    let mut cuts = Vec::new();
    let mut out = original.clone();
    let mat = |v: usize, next: usize| topo.dir.get(&(v, next)).map(|&(f, _)| mesh.faces[f].mat_id).unwrap_or(0);
    for lp in loops {
        let n = lp.len();
        // Orient the loop so the face left of each step v -> next is `fl` (the loop is a cycle of
        // edges; either direction works as long as left/right are read per step).
        let mut sections: Vec<Vec<Vec3>> = Vec::with_capacity(n);
        let mut convex_votes = (0usize, 0usize);
        for i in 0..n {
            let (prev, v, next) = (lp[(i + n - 1) % n], lp[i], lp[(i + 1) % n]);
            let plan = plan_vertex(mesh, topo, v, bev, offs, &mut scratch, &mut cuts)?;
            let jn = (0..plan.fan.len()).find(|&j| plan.fan[j].next == next).ok_or_else(|| Fail::Hard(format!("vertex {v}: lost loop edge")))?;
            let jp = (0..plan.fan.len()).find(|&j| plan.fan[j].next == prev).ok_or_else(|| Fail::Hard(format!("vertex {v}: lost loop edge")))?;
            let gl = &plan.gaps[plan.gap_after[&jn]];
            let gr = &plan.gaps[plan.gap_after[&jp]];
            let pl = scratch[gl.entries[gl.pa].vid];
            let pr = scratch[gr.entries[gr.pa].vid];
            let face_n = |a: usize, b: usize| topo.dir.get(&(a, b)).map(|&(f, _)| topo.normals[f]).unwrap_or(Vec3::new(0.0, 0.0, 0.0));
            let nl = (face_n(v, next) + face_n(prev, v)).normalized();
            let nr = (face_n(v, prev) + face_n(next, v)).normalized();
            if nl.len_sq() < 0.5 || nr.len_sq() < 0.5 {
                return Err(Fail::Hard(format!("vertex {v}: degenerate side faces")));
            }
            let pv = mesh.verts[v];
            let t = (mesh.verts[next] - mesh.verts[prev]).normalized();
            if nl.cross(nr).dot(t) > 0.0 {
                convex_votes.0 += 1;
            } else {
                convex_votes.1 += 1;
            }
            let o = offs[&edge_key(v, next)].fmax(offs[&edge_key(v, prev)]);
            sections.push(vec![pl, pv, pr, nl, nr, Vec3::new(o, 0.0, 0.0), t]);
        }
        let convex = match convex_votes {
            (_, 0) => true,
            (0, _) => false,
            _ => return fit("a loop mixes convex and concave edges (bevel it in parts)"),
        };
        let s = if convex { 1.0 } else { -1.0 };
        let mut tool = PolyMesh::new();
        let mut rings: Vec<Vec<usize>> = Vec::with_capacity(n);
        for sec in &sections {
            let (pl, pv, pr, nl, nr, o, t) = (sec[0], sec[1], sec[2], sec[3], sec[4], sec[5].x, sec[6]);
            // Start the profile a hair off the surface (outside for a cut, inside for an add) so the
            // boolean never sees the profile edge lying exactly in a side face.
            let eps = 1e-3 * o;
            let (l, r) = (pl + nl * (s * eps), pr + nr * (s * eps));
            let arc = profile_points(l, pv + (nl + nr).normalized() * (s * eps), r, t, segs, opts.profile);
            let delta = 0.5 * o;
            let mut ring: Vec<usize> = arc.iter().map(|&p| tool.add_vert(p)).collect();
            ring.push(tool.add_vert(r + nr * (s * delta)));
            ring.push(tool.add_vert(pv + (nl + nr).normalized() * (s * 1.5 * delta)));
            ring.push(tool.add_vert(l + nl * (s * delta)));
            rings.push(ring);
        }
        let m = rings[0].len();
        for i in 0..n {
            let (a, b) = (&rings[i], &rings[(i + 1) % n]);
            for k in 0..m {
                let k2 = (k + 1) % m;
                tool.add_face(vec![a[k], a[k2], b[k2]], op_id, None);
                tool.add_face(vec![a[k], b[k2], b[k]], op_id, None);
            }
        }
        tool.ensure_outward_winding();
        let inv = crate::invariants::MeshInvariants::compute(&tool);
        if !inv.watertight || inv.degenerate_faces > 0 || crate::boolean::has_self_intersections(&tool) {
            return fit("the swept bevel profile crosses itself (width too large for the curve)");
        }
        let op = if convex { crate::boolean::BoolOp::Difference } else { crate::boolean::BoolOp::Union };
        let before = out.signed_volume();
        out = crate::boolean::boolean_op(&out, &tool, op, Some("bevel"), op_id).map_err(|e| Fail::Fit(format!("swept bevel boolean failed: {e}")))?;
        let after = out.signed_volume();
        if (convex && after > before) || (!convex && after < before) {
            return fit("the swept bevel changed the volume the wrong way");
        }
        let m0 = mat(lp[0], lp[1]);
        for f in out.faces.iter_mut() {
            if f.tags.iter().any(|t| t == "bool:bevel") {
                f.tags.retain(|t| t != "bool:bevel");
                f.tags.push("bevel".into());
                f.mat_id = m0;
            }
        }
    }
    // The swept profile crosses a tessellated surface's facet edges right beside its own ring
    // edges, so the imprinted borders carry edges a hair long (hundreds on a fine hull): merge
    // those between two new points (less than a tenth of the width; nothing of the part
    // before the bevel moves).
    {
        let old: HashSet<(u64, u64, u64)> = original.verts.iter().map(|&p| crate::bevel_curve::pkey(p)).collect();
        let new: Vec<bool> = out.verts.iter().map(|&p| !old.contains(&crate::bevel_curve::pkey(p))).collect();
        let w = offs.values().copied().fold(f64::INFINITY, f64::fmin);
        if w.is_finite() && w > 0.0 {
            let n = crate::bevel_curve::merge_hairs(&mut out, &new, &HashSet::default(), TUBE_HAIR * w);
            if n > 0 {
                out.compact_unused_verts();
                split_bent_new_faces(&mut out, &old);
            }
        }
    }
    // Same checks as `validate`, except that sub-1e-12-area slivers (which the boolean can leave
    // where the profile meets the side faces almost tangentially) are accepted, as for any boolean.
    let comps_in = crate::invariants::MeshInvariants::compute(original).components;
    let inv = crate::invariants::MeshInvariants::compute(&out);
    if !inv.is_valid_solid() || inv.boundary_edges > 0 || inv.signed_volume <= 0.0 {
        return fit("the swept bevel did not give a clean solid");
    }
    if crosses_where_changed(&out, &changed_faces(mesh, &out)) {
        return fit("the bevel surfaces cross each other or the part (width too large here)");
    }
    if inv.components != comps_in {
        return fit("the swept bevel split or merged parts (width too large here)");
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Vertex bevel
// ---------------------------------------------------------------------------------------------

fn build_vertex_bevel(
    mesh: &PolyMesh,
    topo: &Topo,
    sel: &[usize],
    width: f64,
    opts: &BevelOptions,
    op_id: u32,
) -> Result<PolyMesh, Fail> {
    let segs = opts.segments.max(1);
    let selset: HashSet<usize> = sel.iter().copied().collect();
    let custom = opts.custom_profile.as_ref().filter(|_| segs > 1).map(|cp| CustomSides::new(cp, segs, mesh, &BTreeMap::new(), &[], &HashSet::default()));
    let mut verts = mesh.verts.clone();
    let mut face_seq: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    let mut new_faces: Vec<(Poly, &'static str, u16)> = Vec::new();
    let mut cut_sum: HashMap<(usize, usize), f64> = HashMap::default();
    for &v in sel {
        let fan = topo.fan(mesh, v)?;
        let k = fan.len();
        let pv = mesh.verts[v];
        // Point on every edge.
        let mut rp: Vec<usize> = Vec::with_capacity(k);
        for c in &fan {
            let d = mesh.verts[c.next] - pv;
            let len = d.len();
            let w = width * vertex_factor(opts, v);
            let t = if opts.mode == WidthMode::Percent { w * 0.01 * len } else { w };
            *cut_sum.entry(edge_key(v, c.next)).or_insert(0.0) += t;
            verts.push(pv + d / len * t);
            rp.push(verts.len() - 1);
        }
        let mut sides: Vec<Vec<usize>> = Vec::with_capacity(k);
        for j in 0..k {
            let c = &fan[j];
            if c.ang >= PI - 1e-9 {
                return fit(format!("vertex {v}: a face corner there is not convex; vertex bevel needs convex corners"));
            }
            let (r0, r1) = (rp[j], rp[(j + 1) % k]);
            // Arc from R_j to R_{j+1} in the face plane, around the vertex (a custom profile
            // reversed, as Blender's vertex bevel leaves no side its start).
            let pts = match &custom {
                Some(cs) => crate::bevel_vmesh::custom_points(&crate::bevel_vmesh::ProfSpec { start: verts[r0], mid: pv, end: verts[r1], r: 0.0 }, segs, &cs.tab, true),
                None => profile_points_affine(verts[r0], pv, verts[r1], segs, opts.profile),
            };
            let mut ids = vec![r0];
            for &q in &pts[1..segs] {
                verts.push(q);
                ids.push(verts.len() - 1);
            }
            ids.push(r1);
            let mut seq = ids.clone();
            seq.reverse();
            face_seq.insert((c.face, c.idx), seq);
            sides.push(ids);
        }
        let mat = mesh.faces[fan[0].face].mat_id;
        if k >= 3 {
            // Blender's grid (`adj_vmesh`) on the profiles round the vertex; one segment: one face
            // (a relaxed ring fill where the grid would fold).
            let faces = if segs > 1 && opts.mode != WidthMode::Radius {
                let r = profile_exponent(opts.profile);
                let profs: Vec<crate::bevel_vmesh::Prof> = sides
                    .iter()
                    .map(|sd| {
                        let spec = crate::bevel_vmesh::ProfSpec { start: verts[sd[0]], mid: pv, end: verts[sd[segs]], r };
                        match &custom {
                            Some(cs) => crate::bevel_vmesh::Prof::custom(spec, segs, &cs.tab, &cs.tab2, true),
                            None => crate::bevel_vmesh::Prof::new(spec, segs),
                        }
                    })
                    .collect();
                let full = match &custom {
                    Some(cs) => cs.adj_fullness(),
                    None => crate::bevel_vmesh::fullness(f64::from(opts.profile as f32), r, segs),
                };
                let vm = crate::bevel_vmesh::adj_vmesh(&profs, pv, segs, full);
                let saved = verts.len();
                let old: Vec<Vec3> = sides.iter().flat_map(|sd| sd.iter().map(|&i| verts[i])).collect();
                let faces = grid_fill(&mut verts, &sides, &vm, segs);
                if patch_folds(&verts, &faces, custom.is_some()) {
                    verts.truncate(saved);
                    for (q, &i) in old.iter().zip(sides.iter().flatten()) {
                        verts[i] = *q;
                    }
                    ring_fill(&mut verts, &sides)
                } else {
                    faces
                }
            } else {
                ring_fill(&mut verts, &sides)
            };
            for f in faces {
                new_faces.push((f, "bevel_corner", mat));
            }
        }
        let _ = &selset;
    }
    let mut sums: Vec<(&(usize, usize), &f64)> = cut_sum.iter().collect();
    sums.sort_unstable_by_key(|&(e, _)| *e);
    for (&(a, b), &t) in sums {
        let len = (mesh.verts[a] - mesh.verts[b]).len();
        if t.partial_cmp(&(len * (1.0 - 1e-6))) != Some(Ordering::Less) {
            return fit(format!("the vertex bevel runs past the end of edge {a}-{b} (length {len:.4})"));
        }
    }
    let mut out = mesh.clone();
    out.faces.clear();
    out.verts = verts;
    for (fi, f) in mesh.faces.iter().enumerate() {
        let touched = (0..f.verts.len()).any(|i| face_seq.contains_key(&(fi, i)));
        if !touched {
            out.faces.push(f.clone());
            continue;
        }
        let mut nv: Poly = SmallVec::new();
        for (i, &vi) in f.verts.iter().enumerate() {
            match face_seq.get(&(fi, i)) {
                Some(seq) => {
                    for &x in seq {
                        if nv.last() != Some(&x) {
                            nv.push(x);
                        }
                    }
                }
                None => nv.push(vi),
            }
        }
        while nv.len() > 1 && nv.first() == nv.last() {
            nv.pop();
        }
        if !face_ok(&out.verts, &nv, topo.normals[fi]) {
            return fit(format!("face {fi} is used up by the vertex bevel (width too large for it)"));
        }
        let mut nf = f.clone();
        nf.verts = nv;
        nf.uvs.clear();
        out.faces.push(nf);
    }
    let first_new = out.faces.len();
    for (p, tag, mat) in new_faces {
        let fi = out.add_face(p, op_id, Some(tag));
        out.faces[fi].mat_id = mat;
    }
    if opts.custom_profile.is_some() {
        weld_profile_doubles(&mut out, first_new);
    }
    out.compact_unused_verts();
    validate(mesh, &out)?;
    Ok(out)
}

/// A custom profile can put two samples on one point (Support Loops repeats one; Steps can fold
/// onto the corner), and Blender keeps them as separate vertices joined by zero-area faces. A
/// Marmor solid has none, so the bevel's coincident vertices (those of its new faces) are welded,
/// each face's spikes (`x, y, x`) folded away and the faces left with under three corners
/// dropped. Nothing changes when no two of those vertices meet.
fn weld_profile_doubles(out: &mut PolyMesh, first_new: usize) {
    let Some(rep) = coincident(&out.verts, out.faces[first_new..].iter().flat_map(|f| f.verts.iter().copied())) else { return };
    out.faces.retain_mut(|f| {
        let has_uv = f.uvs.len() == f.verts.len();
        let mut c: Vec<(usize, [f32; 2])> = f.verts.iter().enumerate().map(|(i, &v)| (rep[v], if has_uv { f.uvs[i] } else { [0.0; 2] })).collect();
        unspike(&mut c, |x| x.0);
        if c.len() < 3 {
            return false;
        }
        f.verts = c.iter().map(|x| x.0).collect();
        if has_uv {
            f.uvs = c.iter().map(|x| x.1).collect();
        }
        true
    });
}

/// Among vertices `ids`, each one at the point of an earlier one (within 1e-9 of their extent)
/// mapped to it: `rep[v]` (identity elsewhere), or None when no two meet.
fn coincident(verts: &[Vec3], ids: impl Iterator<Item = usize>) -> Option<Vec<usize>> {
    let mut cand: Vec<usize> = ids.collect();
    cand.sort_unstable();
    cand.dedup();
    let (mut lo, mut hi) = (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY));
    for &i in &cand {
        lo = lo.min(verts[i]);
        hi = hi.max(verts[i]);
    }
    let tol = 1e-9 * (hi - lo).len().fmax(1.0);
    cand.sort_by(|&a, &b| verts[a].x.total_cmp(&verts[b].x).then(a.cmp(&b)));
    let mut rep: Vec<usize> = (0..verts.len()).collect();
    let mut kept: Vec<usize> = Vec::new();
    let mut any = false;
    for &i in &cand {
        let p = verts[i];
        match kept.iter().rev().take_while(|&&k| p.x - verts[k].x <= tol).find(|&&k| (p - verts[k]).len() <= tol) {
            Some(&k) => {
                rep[i] = k;
                any = true;
            }
            None => kept.push(i),
        }
    }
    any.then_some(rep)
}

/// A face's corners after a weld: repeats in a row merged and spikes (`x, y, x`) cut back to `x`.
fn unspike<T>(c: &mut Vec<T>, id: impl Fn(&T) -> usize) {
    loop {
        let before = c.len();
        c.dedup_by(|a, b| id(a) == id(b));
        while c.len() > 1 && id(&c[0]) == id(&c[c.len() - 1]) {
            c.pop();
        }
        let n = c.len();
        if n >= 3 {
            if let Some(i) = (0..n).find(|&i| id(&c[(i + n - 1) % n]) == id(&c[(i + 1) % n])) {
                let j = (i + 1) % n;
                c.remove(i.max(j));
                c.remove(i.min(j));
            }
        }
        if c.len() == before {
            break;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Region inset (Blender Inset Faces, region mode)
// ---------------------------------------------------------------------------------------------

/// The inset corner point of every border vertex of the face set `sel`: where the offset lines
/// (`amount` into the selection, measured along the unfolded faces) of its two border edges meet.
/// Err when a vertex has more than one stretch of selected faces or the lines do not meet.
pub(crate) fn inset_corner_points(mesh: &PolyMesh, sel: &HashSet<usize>, amount: f64, only: Option<&HashSet<usize>>) -> Result<HashMap<usize, Vec3>, String> {
    let topo = Topo::new(mesh);
    let mut bev: HashSet<(usize, usize)> = HashSet::default();
    for (&(a, b), &(f, _)) in &topo.dir {
        if let Some(&(g, _)) = topo.dir.get(&(b, a)) {
            if sel.contains(&f) && !sel.contains(&g) {
                bev.insert(edge_key(a, b));
            }
        }
    }
    let mut offs: HashMap<(usize, usize), f64> = bev.iter().map(|&e| (e, amount)).collect();
    let mut bverts: Vec<usize> = bev.iter().flat_map(|&(a, b)| [a, b]).collect();
    bverts.sort_unstable();
    bverts.dedup();
    if let Some(only) = only {
        bverts.retain(|v| only.contains(v));
    }
    let mut out = crate::hash::map_for(bverts.len());
    let mut scratch = mesh.verts.clone();
    for v in bverts {
        scratch.truncate(mesh.verts.len());
        let mut cuts = Vec::new();
        let plan = match plan_vertex(mesh, &topo, v, &bev, &offs, &mut scratch, &mut cuts) {
            Ok(p) => p,
            // Only the selected side matters: outside it (a saddle where more than a full turn
            // of faces lies outside, say), plan each face on its own.
            Err(first) => {
                let mut split = bev.clone();
                for &(fi, i) in &topo.vcorners[v] {
                    let fv = &mesh.faces[fi].verts;
                    let next = fv[(i + 1) % fv.len()];
                    let inside = sel.contains(&fi) && topo.dir.get(&(next, v)).is_some_and(|&(g, _)| sel.contains(&g));
                    if !inside {
                        split.insert(edge_key(v, next));
                        offs.entry(edge_key(v, next)).or_insert(amount);
                    }
                }
                scratch.truncate(mesh.verts.len());
                cuts.clear();
                plan_vertex(mesh, &topo, v, &split, &offs, &mut scratch, &mut cuts).map_err(|_| match first {
                    Fail::Fit(m) | Fail::Hard(m) => m,
                })?
            }
        };
        let active: Vec<&Gap> = plan.gaps.iter().filter(|g| sel.contains(&plan.fan[g.cs[0]].face)).collect();
        if active.len() != 1 || active[0].pa != active[0].pb {
            return Err(format!("vertex {v}: the selection touches itself here"));
        }
        out.insert(v, scratch[active[0].entries[active[0].pa].vid]);
    }
    Ok(out)
}

/// Inset a region of faces: every boundary loop of the region is offset by `amount` into the
/// region along the surface (the same unfolded-fan offset lines as the bevel, so the border is
/// `amount` wide on curved regions too), with a ring of `rim` faces between the old and the new
/// boundary. `outset` puts the rim outside the region instead. `depth` then moves the inner region
/// (with `outset`, the selected region) along its normals with even thickness: positive raises,
/// negative sinks. Inner faces keep their tags and gain `inner`.
pub fn inset_region(mesh: &PolyMesh, selected: &[usize], amount: f64, depth: f64, outset: bool, op_id: u32) -> Result<PolyMesh, String> {
    let mut out = inset_region_shape(mesh, selected, amount, depth, outset, op_id)?;
    // A cut point that landed a hair from a facet's corner (an imprinted outline's corner on a
    // tessellated hull) leaves a needle triangle on the new rim: thread it into its neighbour.
    absorb_edge_slivers(&mut out);
    if depth != 0.0 {
        mark_rim_sharp(mesh, &mut out, op_id);
    }
    Ok(out)
}

/// Whether `bevel` / `fillet` harden normals when the script does not say (`harden_normals=`):
/// on a smooth-shaded part (not `flat()`), unless it carries custom normals of its own. Custom
/// normals an earlier bevel or fillet hardened (the part has its faces) do not count: the next
/// bevel hardens too. (Blender's default is off; hardened normals keep the flat faces beside a
/// band flat instead of blending them with it.)
pub fn harden_by_default(mesh: &PolyMesh) -> bool {
    mesh.smooth_angle_deg.is_some()
        && (mesh.marks.custom_normals.is_empty() || mesh.faces.iter().any(|f| f.has_tag("bevel") || f.has_tag("bevel_corner") || f.has_tag("fillet")))
}

/// Bevel options that act on shading, after the bevel `out` of `before` (made as `op_id`):
/// `mark_sharp` marks the edges where the new faces meet the others sharp; `harden_normals` sets
/// custom normals so the new faces shade into their neighbours (Blender's Harden Normals): at a
/// point on the bevel's border every face takes the normal of the old faces there (per smooth
/// fan), so the flat faces beside a bevel stay flat and the band turns from their normal to the
/// next; points inside the band take Blender's band normals (`BandInner`). Where a band ends on a
/// cap that stands across it (one edge of a box, its upright edges), the cap keeps its own normal
/// and the band does not lean towards it.
pub fn finish_shading(before: &PolyMesh, out: &mut PolyMesh, op_id: u32, harden_normals: bool, mark_sharp: bool) {
    if !harden_normals && !mark_sharp {
        return;
    }
    let is_new = |f: &crate::mesh::Face| f.op_id == op_id && (f.has_tag("bevel") || f.has_tag("bevel_corner") || f.has_tag("bevel_cap") || f.has_tag("fillet"));
    let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in out.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let mut border: Vec<(usize, usize)> = Vec::new();
    for f in out.faces.iter().filter(|f| is_new(f)) {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if owner.get(&(b, a)).is_some_and(|&g| !is_new(&out.faces[g])) {
                border.push((a, b));
            }
        }
    }
    if let Some(carry) = crate::marks::MarksCarry::take(before) {
        let _ = carry.apply(out);
    }
    if mark_sharp && !border.is_empty() {
        crate::marks::set_edge_marks(out, crate::marks::EdgeMark::Sharp, Some(&border), true);
    }
    if !harden_normals {
        return;
    }
    let corners = out.compute_corner_normals();
    let sharp = crate::marks::edge_marks(out, crate::marks::EdgeMark::Sharp);
    let (fan, off) = crate::normals::corner_fans(out, out.smooth_angle_deg, &sharp);
    let on_border: HashSet<usize> = border.iter().flat_map(|&(a, b)| [a, b]).collect();
    // The old faces' area-weighted normal at each border point: per smooth fan for the old
    // faces (a sharp edge of theirs stays sharp), over the whole point for the new faces.
    let mut fan_n: HashMap<usize, Vec3> = HashMap::default();
    let mut point_n: HashMap<usize, Vec3> = HashMap::default();
    // Inside the band (points only new faces share): the new faces' area-weighted normal, so the
    // band blends from one segment to the next whatever the part's auto-smooth angle (two
    // segments on a right angle turn 45 degrees each).
    let mut band_n: HashMap<usize, Vec3> = HashMap::default();
    let mut bands: HashMap<usize, Vec<Vec3>> = HashMap::default();
    for (fi, f) in out.faces.iter().enumerate().filter(|(_, f)| is_new(f)) {
        let n = out.face_normal(fi);
        if n.len_sq() > 1e-30 {
            let (unit, n) = (n.normalized(), n.normalized() * out.face_area(fi));
            for &v in &f.verts {
                *band_n.entry(v).or_insert(Vec3::ZERO) += n;
                if on_border.contains(&v) {
                    bands.entry(v).or_default().push(unit);
                }
            }
        }
    }
    // A face the band runs along turns at most half a corner away from it, 60 degrees on the edge
    // of a triangular bar; one that stands further off is where the band ends.
    let across = 68.0_f64.to_radians().fcos();
    for (fi, f) in out.faces.iter().enumerate() {
        if is_new(f) {
            continue;
        }
        let n = out.face_normal(fi);
        if n.len_sq() <= 1e-30 {
            continue;
        }
        let (unit, n) = (n.normalized(), n.normalized() * out.face_area(fi));
        for (ci, &v) in f.verts.iter().enumerate() {
            if on_border.contains(&v) {
                *fan_n.entry(fan[off[fi] + ci]).or_insert(Vec3::ZERO) += n;
                if bands.get(&v).is_some_and(|b| b.iter().any(|m| m.dot(unit) > across)) {
                    *point_n.entry(v).or_insert(Vec3::ZERO) += n;
                }
            }
        }
    }
    let inner = BandInner::new(out, op_id);
    let after: Vec<Vec<Vec3>> = out
        .faces
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            let new = is_new(f);
            f.verts
                .iter()
                .enumerate()
                .map(|(ci, &v)| {
                    let blender = (new && !point_n.contains_key(&v)).then(|| inner.normal(fi, v)).flatten();
                    let n = if !new {
                        fan_n.get(&fan[off[fi] + ci])
                    } else {
                        point_n.get(&v).or(blender.as_ref()).or_else(|| band_n.get(&v))
                    };
                    match n {
                        Some(n) if n.len_sq() > 1e-30 => n.normalized(),
                        _ => corners[fi][ci],
                    }
                })
                .collect()
        })
        .collect();
    crate::marks::set_custom_normals(out, &after);
}

/// Blender's Material, Face Strength and Mark Seams options on a bevel's result `out` (made from
/// `before` by op `op_id`).
pub fn finish_marks(before: &PolyMesh, out: &mut PolyMesh, op_id: u32, opts: &BevelOptions) {
    // 1 = band, 2 = corner patch or end cap, 0 = an old face.
    let kind = |f: &crate::mesh::Face| -> u8 {
        if f.op_id != op_id {
            0
        } else if f.has_tag("bevel") {
            1
        } else if f.has_tag("bevel_corner") || f.has_tag("bevel_cap") {
            2
        } else {
            0
        }
    };
    if let Some(m) = opts.material {
        for f in out.faces.iter_mut().filter(|f| kind(f) > 0) {
            f.mat_id = m;
        }
    }
    let seams = if opts.mark_seam { band_seams(before, out, &kind) } else { Vec::new() };
    if seams.is_empty() && opts.face_strength == FaceStrengthMode::None {
        return;
    }
    // The part's own marks first (unless the bevel already set them, `finish_shading`).
    if out.marks.topo != crate::marks::topo_hash(out) {
        if let Some(carry) = crate::marks::MarksCarry::take(before) {
            let _ = carry.apply(out);
        }
    }
    if !seams.is_empty() {
        crate::marks::set_edge_marks(out, crate::marks::EdgeMark::Seam, Some(&seams), true);
    }
    if opts.face_strength == FaceStrengthMode::None {
        return;
    }
    let kinds: Vec<u8> = out.faces.iter().map(kind).collect();
    // Old faces keep the strength they had (found by their plane and centre).
    let old = old_strengths(before, out, &kinds);
    let mut new_pt = vec![false; out.verts.len()];
    for (f, _) in out.faces.iter().zip(&kinds).filter(|(_, &k)| k > 0) {
        for &v in &f.verts {
            new_pt[v] = true;
        }
    }
    use crate::marks::FaceStrength as S;
    let strength: Vec<u8> = out
        .faces
        .iter()
        .zip(&kinds)
        .enumerate()
        .map(|(fi, (f, &k))| match (k, opts.face_strength) {
            (2, _) => S::Weak as u8,
            (1, _) => S::Medium as u8,
            (_, FaceStrengthMode::All) => S::Strong as u8,
            (_, FaceStrengthMode::Affected) if f.verts.iter().any(|&v| new_pt[v]) => S::Strong as u8,
            _ => old.as_ref().map_or(S::Medium as u8, |o| o[fi]),
        })
        .collect();
    crate::marks::refresh(out);
    out.marks.face_strength = strength;
}

/// The band borders that take a seam with `mark_seam`: each border edge of a band (`kind` 1)
/// whose nearest bevelled edge of `before` (an edge it runs along, gone from `out`) was a seam.
fn band_seams(before: &PolyMesh, out: &PolyMesh, kind: &dyn Fn(&crate::mesh::Face) -> u8) -> Vec<(usize, usize)> {
    let marked = crate::marks::edge_marks(before, crate::marks::EdgeMark::Seam);
    if marked.is_empty() {
        return Vec::new();
    }
    // Edges of `before` that `out` no longer has (by the positions of their ends).
    let bits = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    let at: HashMap<[u64; 3], usize> = out.verts.iter().enumerate().map(|(i, &p)| (bits(p), i)).collect();
    let kept = crate::marks::mesh_edges(out);
    let mut gone: Vec<((usize, usize), bool)> = crate::marks::mesh_edges(before)
        .into_iter()
        .filter(|&(a, b)| match (at.get(&bits(before.verts[a])), at.get(&bits(before.verts[b]))) {
            (Some(&x), Some(&y)) => !kept.contains(&edge_key(x, y)),
            _ => true,
        })
        .map(|e| (e, marked.contains(&e)))
        .collect();
    if !gone.iter().any(|g| g.1) {
        return Vec::new();
    }
    gone.sort_unstable();
    // How far the middle of segment p-q lies from edge (a, b) of `before`, when it runs along it
    // (nearly parallel, its middle beside the edge).
    let along = |p: Vec3, q: Vec3, (a, b): (usize, usize)| -> Option<f64> {
        let (ea, eb) = (before.verts[a], before.verts[b]);
        let e = eb - ea;
        let l2 = e.len_sq();
        let d = q - p;
        if l2 < 1e-30 || d.len_sq() < 1e-30 || e.dot(d).abs() < 0.98 * (l2 * d.len_sq()).sqrt() {
            return None;
        }
        let mid = (p + q) * 0.5;
        let t = (mid - ea).dot(e) / l2;
        (-1e-9..=1.0 + 1e-9).contains(&t).then(|| (mid - (ea + e * t)).len())
    };
    let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in out.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let mut res = Vec::new();
    for f in out.faces.iter().filter(|f| kind(f) == 1) {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if !owner.get(&(b, a)).is_some_and(|&g| kind(&out.faces[g]) == 0) {
                continue;
            }
            let (p, q) = (out.verts[a], out.verts[b]);
            let best = gone
                .iter()
                .filter_map(|&(e, seam)| along(p, q, e).map(|d| (d, seam)))
                .min_by(|x, y| x.0.total_cmp(&y.0));
            if best.is_some_and(|(_, seam)| seam) {
                res.push(edge_key(a, b));
            }
        }
    }
    res
}

/// The face strengths `before` had, put on the old faces of `out` (`kinds` 0): each takes the
/// strength of the face of `before` in its plane that holds its centre. `None` when `before`
/// had none.
fn old_strengths(before: &PolyMesh, out: &PolyMesh, kinds: &[u8]) -> Option<Vec<u8>> {
    if !crate::marks::marks_valid(before) || before.marks.face_strength.len() != before.faces.len() {
        return None;
    }
    let had = &before.marks.face_strength;
    let bb = before.aabb();
    let eps = if bb.is_valid() { bb.size().len() * 1e-7 } else { 1e-9 };
    let key = |n: Vec3| [(n.x * 1e5).round() as i64, (n.y * 1e5).round() as i64, (n.z * 1e5).round() as i64];
    let mut by_normal: HashMap<[i64; 3], Vec<usize>> = HashMap::default();
    for fi in 0..before.faces.len() {
        let n = before.face_normal(fi);
        if n.len_sq() > 1e-30 {
            by_normal.entry(key(n.normalized())).or_default().push(fi);
        }
    }
    let centre = |m: &PolyMesh, fi: usize| m.faces[fi].verts.iter().fold(Vec3::ZERO, |s, &v| s + m.verts[v]) / m.faces[fi].verts.len() as f64;
    Some(
        (0..out.faces.len())
            .map(|fi| {
                let medium = crate::marks::FaceStrength::Medium as u8;
                if kinds[fi] != 0 {
                    return medium;
                }
                let n = out.face_normal(fi);
                if n.len_sq() <= 1e-30 {
                    return medium;
                }
                let n = n.normalized();
                let c = centre(out, fi);
                let cands = by_normal.get(&key(n)).map(Vec::as_slice).unwrap_or(&[]);
                cands
                    .iter()
                    .copied()
                    .filter(|&g| (c - centre(before, g)).dot(n).abs() <= eps)
                    .min_by(|&g, &h| (centre(before, g) - c).len_sq().total_cmp(&(centre(before, h) - c).len_sq()))
                    .map_or(medium, |g| had[g])
            })
            .collect(),
    )
}

/// Blender's Harden Normals inside a bevel (points only the new faces share): a band face's
/// corner takes the sum of the band faces' normals at that point (Blender adds the two profile
/// segments beside the corner; along a straight edge those repeat, and on a curved chain the sum
/// keeps the band smooth along its length), and so does a corner patch face beside a band; a
/// patch face in the middle of a corner patch takes the point's angle-weighted normal. Fillet
/// faces keep the band's averaged normal.
struct BandInner {
    /// 0 = old face, 1 = band (`bevel`), 2 = corner patch or end cap, 3 = other new face.
    kind: Vec<u8>,
    /// Sum of the band faces' unit normals at each point.
    band: Vec<Vec3>,
    /// Angle-weighted normal of each point (Blender's vertex normal).
    point: Vec<Vec3>,
}

impl BandInner {
    fn new(out: &PolyMesh, op_id: u32) -> Self {
        let kind: Vec<u8> = out
            .faces
            .iter()
            .map(|f| {
                if f.op_id != op_id {
                    0
                } else if f.has_tag("bevel") {
                    1
                } else if f.has_tag("bevel_corner") || f.has_tag("bevel_cap") {
                    2
                } else if f.has_tag("fillet") {
                    3
                } else {
                    0
                }
            })
            .collect();
        let mut band = vec![Vec3::ZERO; out.verts.len()];
        let mut point = vec![Vec3::ZERO; out.verts.len()];
        for (fi, (f, &k)) in out.faces.iter().zip(&kind).enumerate() {
            let n = out.face_normal(fi);
            let m = f.verts.len();
            for i in 0..m {
                let (p, v, q) = (f.verts[(i + m - 1) % m], f.verts[i], f.verts[(i + 1) % m]);
                let (d1, d2) = ((out.verts[q] - out.verts[v]).normalized(), (out.verts[p] - out.verts[v]).normalized());
                point[v] += n * d1.dot(d2).clamp(-1.0, 1.0).facos();
                if k == 1 {
                    band[v] += n;
                }
            }
        }
        Self { kind, band, point }
    }

    fn normal(&self, fi: usize, v: usize) -> Option<Vec3> {
        let n = match self.kind[fi] {
            1 => self.band[v],
            2 if self.band[v].len_sq() > 1e-30 => self.band[v],
            2 => self.point[v],
            _ => return None,
        };
        (n.len_sq() > 1e-30).then(|| n.normalized())
    }
}

/// A raised or sunk rim shades as its own band: the edges where it meets the part and the inner
/// region are marked sharp (the part's own marks are carried over first).
fn mark_rim_sharp(before: &PolyMesh, out: &mut PolyMesh, op_id: u32) {
    let is_rim = |f: &crate::mesh::Face| f.op_id == op_id && f.has_tag("rim");
    let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in out.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let mut edges = Vec::new();
    for f in out.faces.iter().filter(|f| is_rim(f)) {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if owner.get(&(b, a)).is_some_and(|&g| !is_rim(&out.faces[g])) {
                edges.push((a, b));
            }
        }
    }
    if edges.is_empty() {
        return;
    }
    if let Some(carry) = crate::marks::MarksCarry::take(before) {
        let _ = carry.apply(out);
    }
    crate::marks::set_edge_marks(out, crate::marks::EdgeMark::Sharp, Some(&edges), true);
}

fn inset_region_shape(mesh: &PolyMesh, selected: &[usize], amount: f64, depth: f64, outset: bool, op_id: u32) -> Result<PolyMesh, String> {
    if selected.is_empty() {
        return Err("inset: face selector matched 0 faces".into());
    }
    if !amount.is_finite() || amount <= 0.0 {
        return Err(format!("inset: amount must be a finite distance > 0 (got {amount})"));
    }
    if !depth.is_finite() {
        return Err(format!("inset: depth must be finite (got {depth})"));
    }
    let inv = crate::invariants::MeshInvariants::compute(mesh);
    if !inv.watertight {
        return Err("inset: the part is not a closed manifold solid".into());
    }
    let sel: HashSet<usize> = selected.iter().copied().collect();
    let topo = Topo::new(mesh);
    let mut bev: HashSet<(usize, usize)> = HashSet::default();
    for (&(a, b), &(f, _)) in &topo.dir {
        if let Some(&(g, _)) = topo.dir.get(&(b, a)) {
            if sel.contains(&f) && !sel.contains(&g) {
                bev.insert(edge_key(a, b));
            }
        }
    }
    if bev.is_empty() {
        return Err("inset: the selection covers the whole closed surface, so it has no border to inset from (use individual=true)".into());
    }
    let active = |f: usize| sel.contains(&f) != outset;
    let offs: HashMap<(usize, usize), f64> = bev.iter().map(|&e| (e, amount)).collect();
    let fit_err = |m: String| format!("inset: amount {amount} does not fit the selected region ({m})");
    let inner = |f: usize| sel.contains(&f);
    // Exact first (the border points stay on the original edges); where cuts run far along
    // edges, slide those border vertices instead; then slide them all; flat regions can finally
    // be rebuilt from their offset outline.
    let mut first_fit: Option<String> = None;
    let mut depth_err: Option<String> = None;
    let mut region_err: Option<String> = None;
    let n0 = sel.iter().next().map(|&f| mesh.face_normal(f)).unwrap_or(Vec3::ZERO);
    let flat = sel.iter().all(|&f| mesh.face_normal(f).dot(n0) > 1.0 - 1e-12);
    enum CurveErr {
        Depth(String),
        Fit(String),
        Region(String),
    }
    let try_curve = || -> Result<PolyMesh, CurveErr> {
        let ci = crate::inset_curve::inset_by_curve(mesh, &sel, amount, depth != 0.0, op_id).map_err(|e| match e.strip_prefix("region: ") {
            Some(r) => CurveErr::Region(r.to_string()),
            None => CurveErr::Fit(e),
        })?;
        validate(&ci.base, &ci.mesh).map_err(|(Fail::Fit(m) | Fail::Hard(m))| CurveErr::Fit(m))?;
        curve_inset_depth(&ci.base, &ci.mesh, &ci.inner, &ci.curves, &ci.spokes, &ci.sel, depth).map_err(CurveErr::Depth)
    };
    let note = |e: CurveErr, depth_err: &mut Option<String>, first_fit: &mut Option<String>, region_err: &mut Option<String>| match e {
        CurveErr::Depth(m) => {
            depth_err.get_or_insert(m);
        }
        CurveErr::Fit(m) => {
            first_fit.get_or_insert(m);
        }
        CurveErr::Region(m) => *region_err = Some(m),
    };
    for slide in [Slide::Never, Slide::LongCuts, Slide::All] {
        match build_inset(mesh, &topo, &bev, &offs, &active, &inner, slide, op_id) {
            Ok(out) => match inset_depth(mesh, &out, &sel, depth) {
                Ok(m) => return Ok(m),
                Err(e) => {
                    depth_err.get_or_insert(e);
                }
            },
            Err(Fail::Hard(m)) => return Err(format!("inset: {m}")),
            Err(Fail::Fit(m)) => {
                first_fit.get_or_insert(m);
            }
        }
        // The border did not fit the faces as they are: imprint the offset border curve instead,
        // through whatever faces it crosses (limited only by the region's own size). Flat regions
        // try sliding and the rebuild from their outline first (exact straight rims).
        if slide == Slide::Never && !outset && !flat {
            match try_curve() {
                Ok(m) => return Ok(m),
                Err(e) => note(e, &mut depth_err, &mut first_fit, &mut region_err),
            }
        }
    }
    if !outset {
        match inset_planar_refill(mesh, &topo, &sel, amount, op_id) {
            Ok(Some((out, inner_faces))) => {
                if depth == 0.0 {
                    return Ok(out);
                }
                let mut moved = out.clone();
                let mut done: HashSet<usize> = HashSet::default();
                for &(f, n) in &inner_faces {
                    for &v in &out.faces[f].verts {
                        if done.insert(v) {
                            moved.verts[v] += n * depth;
                        }
                    }
                }
                match validate(mesh, &moved) {
                    Ok(()) => return Ok(moved),
                    Err(Fail::Fit(m) | Fail::Hard(m)) => {
                        depth_err.get_or_insert(format!("inset: depth {depth} folds the inset region ({m})"));
                    }
                }
            }
            Ok(None) => {}
            Err(Fail::Fit(m) | Fail::Hard(m)) => {
                first_fit.get_or_insert(m);
            }
        }
        if flat {
            match try_curve() {
                Ok(m) => return Ok(m),
                Err(e) => note(e, &mut depth_err, &mut first_fit, &mut region_err),
            }
        }
    }
    if let Some(e) = depth_err {
        return Err(e);
    }
    Err(fit_err(region_err.or(first_fit).unwrap_or_default()))
}

/// Depth for the imprinted-curve inset: the original vertices take the even-thickness field, the
/// new border points its interpolation inside the original face they lie on.
fn curve_inset_depth(
    mesh: &PolyMesh,
    out: &PolyMesh,
    inner: &[usize],
    curves: &[Vec<Vec3>],
    spokes: &[Vec<(usize, usize)>],
    sel: &HashSet<usize>,
    depth: f64,
) -> Result<PolyMesh, String> {
    if depth == 0.0 {
        let mut m = out.clone();
        m.compact_unused_verts();
        return Ok(m);
    }
    let mut moving: Vec<usize> = sel.iter().copied().collect();
    moving.sort_unstable();
    let normals: Vec<Vec3> = (0..mesh.faces.len()).map(|f| mesh.face_normal(f)).collect();
    let field = crate::extrude::even_offsets(mesh, &moving, &normals, depth).map_err(|e| e.replacen("extrude:", "inset:", 1))?;
    let n_orig = mesh.verts.len();
    let mut region = mesh.clone();
    region.faces = moving.iter().map(|&f| mesh.faces[f].clone()).collect();
    let bvh = crate::bvh::TriBvh::build(&region);
    let at = |p: Vec3| bvh.closest_point(p).and_then(|hit| interp_on_face(mesh, moving[hit.face_idx], p, &field));
    // The new border points move linearly along each segment of the offset curve: points of one
    // segment then move by one affine map, so the thin pieces the cut leaves along the curve
    // (where it runs beside a sliver of the tessellation) keep their orientation.
    let mut segs: Vec<(Vec3, Vec3, Vec3, Vec3)> = Vec::new();
    for c in curves {
        let d: Vec<Vec3> = c.iter().map(|&p| at(p).ok_or_else(|| format!("inset: depth {depth}: no offset on the border curve"))).collect::<Result<_, _>>()?;
        for q in 0..c.len() {
            let r = (q + 1) % c.len();
            segs.push((c[q], c[r], d[q], d[r]));
        }
    }
    let on_curve = |p: Vec3| -> Option<Vec3> {
        let mut best: Option<(f64, Vec3)> = None;
        for &(a, b, da, db) in &segs {
            let e = b - a;
            let l2 = e.len_sq();
            let t = if l2 > 0.0 { ((p - a).dot(e) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let dist = (p - (a + e * t)).len();
            if best.is_none_or(|b| dist < b.0) {
                best = Some((dist, da * (1.0 - t) + db * t));
            }
        }
        best.map(|b| b.1)
    };
    let mut offsets: BTreeMap<usize, Vec3> = BTreeMap::new();
    let rim_verts: HashSet<usize> = out.faces.iter().filter(|f| f.has_tag("rim")).flat_map(|f| f.verts.iter().copied()).collect();
    for &f in inner {
        for &v in &out.faces[f].verts {
            if offsets.contains_key(&v) {
                continue;
            }
            let o = if v < n_orig {
                field.get(&v).copied()
            } else if rim_verts.contains(&v) {
                on_curve(out.verts[v])
            } else {
                at(out.verts[v])
            };
            offsets.insert(v, o.ok_or_else(|| format!("inset: depth {depth}: no offset for vertex {v}"))?);
        }
    }
    // Points inside the rim (original vertices the border passed near, and the cut's points on the
    // edges crossing the rim) follow its slope: the share of the move given by where they sit
    // between the border and the new curve.
    // (inset_by_curve puts the untouched faces first, then the cut region.)
    let first_region = mesh.faces.len() - sel.len();
    let rim_faces: Vec<usize> = (first_region..out.faces.len()).filter(|&f| out.faces[f].has_tag("rim")).collect();
    let inner_set: HashSet<usize> = inner.iter().copied().collect();
    let mut dir_owner: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in out.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            dir_owner.insert((f.verts[i], f.verts[(i + 1) % n]), fi);
        }
    }
    let (mut border_segs, mut curve_segs) = (Vec::new(), Vec::new());
    for &f in &rim_faces {
        let fv = &out.faces[f].verts;
        let n = fv.len();
        for i in 0..n {
            let (a, b) = (fv[i], fv[(i + 1) % n]);
            match dir_owner.get(&(b, a)) {
                Some(g) if inner_set.contains(g) => curve_segs.push((out.verts[a], out.verts[b])),
                Some(g) if !out.faces[*g].has_tag("rim") => border_segs.push((out.verts[a], out.verts[b])),
                _ => {}
            }
        }
    }
    let seg_dist = |segs: &[(Vec3, Vec3)], p: Vec3| {
        segs.iter()
            .map(|&(a, b)| {
                let e = b - a;
                let l2 = e.len_sq();
                let t = if l2 > 0.0 { ((p - a).dot(e) / l2).clamp(0.0, 1.0) } else { 0.0 };
                (p - (a + e * t)).len()
            })
            .fold(f64::INFINITY, f64::fmin)
    };
    let border_verts: HashSet<usize> = rim_faces
        .iter()
        .flat_map(|&f| out.faces[f].verts.iter().copied())
        .filter(|&v| v < n_orig && seg_dist(&border_segs, out.verts[v]) == 0.0)
        .collect();
    for &f in &rim_faces {
        for &v in &out.faces[f].verts {
            if offsets.contains_key(&v) || border_verts.contains(&v) {
                continue;
            }
            let p = out.verts[v];
            let (db, dc) = (seg_dist(&border_segs, p), seg_dist(&curve_segs, p));
            if db == 0.0 {
                continue;
            }
            let t = db / (db + dc);
            let o = if v < n_orig { field.get(&v).copied() } else { at(p) };
            if let Some(o) = o {
                offsets.insert(v, o * t);
            }
        }
    }
    let mut moved = out.clone();
    for (v, o) in offsets {
        moved.verts[v] += o;
    }
    // Rim polygons span the fixed border and the moved curve, and cut pieces of the inner region
    // move unevenly: split the flat polygons that bent, using their flat (pre-move) triangulation
    // so concave pieces stay inside their outline.
    let flat_in = |m: &PolyMesh, fi: usize| {
        let f = &m.faces[fi];
        let n = m.face_normal(fi);
        let p0 = m.verts[f.verts[0]];
        let span = f.verts.iter().map(|&v| (m.verts[v] - p0).len()).fold(0.0, f64::fmax);
        n.len_sq() > 0.5 && f.verts.iter().all(|&v| (m.verts[v] - p0).dot(n).abs() <= 1e-9 * span)
    };
    let rim_set: HashSet<usize> = rim_faces.iter().copied().collect();
    let split_bent = |keep_rim: bool| -> (Vec<crate::mesh::Face>, HashSet<usize>, HashSet<usize>) {
        let (mut faces, mut rims, mut inners) = (Vec::with_capacity(moved.faces.len()), HashSet::default(), HashSet::default());
        for (fi, f) in moved.faces.iter().enumerate() {
            let bent = f.verts.len() > 3 && flat_in(out, fi) && !flat_in(&moved, fi);
            let tris = if bent && !(keep_rim && rim_set.contains(&fi)) { delaunay_tris(out, fi) } else { Vec::new() };
            let start = faces.len();
            if tris.is_empty() {
                faces.push(f.clone());
            }
            for tri in tris {
                let mut nf = f.clone();
                nf.verts = SmallVec::from_slice(&tri);
                nf.uvs.clear();
                faces.push(nf);
            }
            let set = if rim_set.contains(&fi) { &mut rims } else if inner_set.contains(&fi) { &mut inners } else { continue };
            set.extend(start..faces.len());
        }
        (faces, rims, inners)
    };
    // The rim becomes a clean band spanning the border and the moved curve; when its pieces do
    // not line up for that, they are kept and split where they bent.
    let (faces, rims, inners) = split_bent(true);
    let mut banded = moved.clone();
    banded.faces = faces;
    match crate::inset_curve::rebuild_band(&banded, &rims, &inners, spokes) {
        Some(m) => moved = m,
        None => moved.faces = split_bent(false).0,
    }
    moved.compact_unused_verts();
    validate(mesh, &moved).map_err(|e| match e {
        Fail::Fit(m) | Fail::Hard(m) => format!("inset: depth {depth} folds the inset region ({m})"),
    })?;
    Ok(moved)
}

/// Triangles of flat face `fi`, Delaunay-flipped in its plane: the cut leaves runs of nearly
/// collinear points along the curve, and an ear across such a run becomes a sliver that folds as
/// soon as the points move.
fn delaunay_tris(m: &PolyMesh, fi: usize) -> Vec<[usize; 3]> {
    let mut tris: Vec<[usize; 3]> = m.triangulate_face(fi).into_iter().collect();
    let n = m.face_normal(fi);
    let v = &m.verts;
    let angle = |apex: usize, p: usize, q: usize| {
        let (a, b) = (v[p] - v[apex], v[q] - v[apex]);
        a.cross(b).len().fatan2(a.dot(b))
    };
    let area = |t: [usize; 3]| (v[t[1]] - v[t[0]]).cross(v[t[2]] - v[t[0]]).dot(n);
    for _ in 0..4 * tris.len() {
        let mut flipped = false;
        'pairs: for i in 0..tris.len() {
            for k in 0..3 {
                let (u, w, a) = (tris[i][k], tris[i][(k + 1) % 3], tris[i][(k + 2) % 3]);
                for j in i + 1..tris.len() {
                    let Some(l) = (0..3).find(|&l| tris[j][l] == w && tris[j][(l + 1) % 3] == u) else { continue };
                    let b = tris[j][(l + 2) % 3];
                    if angle(a, u, w) + angle(b, w, u) <= std::f64::consts::PI + 1e-9 {
                        continue;
                    }
                    let (t1, t2) = ([u, b, a], [b, w, a]);
                    let floor = 1e-6 * (v[a] - v[b]).len_sq();
                    if area(t1) <= floor || area(t2) <= floor {
                        continue;
                    }
                    tris[i] = t1;
                    tris[j] = t2;
                    flipped = true;
                    break 'pairs;
                }
            }
        }
        if !flipped {
            break;
        }
    }
    tris
}

/// Move the inner region of an inset (outset: the selected region) by `depth` along its normals.
/// Faces keep their indices through build_inset (rims are appended after them).
fn inset_depth(mesh: &PolyMesh, out: &PolyMesh, sel: &HashSet<usize>, depth: f64) -> Result<PolyMesh, String> {
    if depth == 0.0 {
        return Ok(out.clone());
    }
    let mut moving: Vec<usize> = sel.iter().copied().collect();
    moving.sort_unstable();
    // The displacement is a continuous field over the original region: even-thickness offsets at
    // the original vertices, interpolated (mean value coordinates) inside each original face for
    // the new border points. Border points a hair apart then move alike, so slivers never fold.
    let normals: Vec<Vec3> = (0..mesh.faces.len()).map(|f| mesh.face_normal(f)).collect();
    let field = crate::extrude::even_offsets(mesh, &moving, &normals, depth).map_err(|e| e.replacen("extrude:", "inset:", 1))?;
    let n_orig = mesh.verts.len();
    let same_verts = out.verts.len() >= n_orig && (0..n_orig).all(|i| out.verts[i] == mesh.verts[i]);
    let mut offsets: HashMap<usize, Vec3> = HashMap::default();
    if same_verts {
        // Home face of each new point: the moving original face that contains it (else the first).
        let mut homes: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &f in &moving {
            for &v in &out.faces[f].verts {
                homes.entry(v).or_default().push(f);
            }
        }
        for (v, fs) in homes {
            let o = if v < n_orig {
                field.get(&v).copied()
            } else {
                let p = out.verts[v];
                let f = fs.iter().copied().find(|&f| inside_face(mesh, f, p)).unwrap_or(fs[0]);
                interp_on_face(mesh, f, p, &field)
            };
            offsets.insert(v, o.ok_or_else(|| format!("inset: depth {depth}: no offset for vertex {v}"))?);
        }
    } else {
        let normals: Vec<Vec3> = (0..out.faces.len()).map(|f| out.face_normal(f)).collect();
        offsets = crate::extrude::even_offsets(out, &moving, &normals, depth).map_err(|e| e.replacen("extrude:", "inset:", 1))?;
    }
    let mut moved = out.clone();
    for (v, o) in offsets {
        moved.verts[v] += o;
    }
    for f in moved.faces.iter_mut() {
        f.uvs.clear();
    }
    validate(mesh, &moved).map_err(|e| match e {
        Fail::Fit(m) | Fail::Hard(m) => format!("inset: depth {depth} folds the inset region ({m})"),
    })?;
    Ok(moved)
}

/// Face projection frame: (u, w) spanning the plane of face `f`.
fn face_frame(mesh: &PolyMesh, f: usize) -> (Vec3, Vec3) {
    let nrm = mesh.face_normal(f);
    let u = if nrm.x.abs() < 0.9 { Vec3::X.cross(nrm) } else { Vec3::Y.cross(nrm) }.normalized();
    (u, nrm.cross(u))
}

/// Whether `p`, projected to the plane of face `f`, lies inside it (boundary counts).
fn inside_face(mesh: &PolyMesh, f: usize, p: Vec3) -> bool {
    let (u, w) = face_frame(mesh, f);
    let pts: Vec<(f64, f64)> = mesh.faces[f].verts.iter().map(|&v| {
        let d = mesh.verts[v] - p;
        (d.dot(u), d.dot(w))
    }).collect();
    let n = pts.len();
    let scale = pts.iter().map(|&(x, y)| x.abs() + y.abs()).fold(0.0, f64::fmax);
    let (mut pos, mut neg) = (false, false);
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let c = a.0 * b.1 - a.1 * b.0;
        if c > 1e-12 * scale * scale {
            pos = true;
        } else if c < -1e-12 * scale * scale {
            neg = true;
        }
    }
    // Convex faces: inside when all edges see p on one side. Non-convex: winding number.
    if !(pos && neg) {
        return true;
    }
    let mut wind = 0.0;
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        wind += (a.0 * b.1 - a.1 * b.0).fatan2(a.0 * b.0 + a.1 * b.1);
    }
    wind.abs() > PI
}

/// Mean-value interpolation of per-vertex vectors over face `f` (projected to its plane) at `p`;
/// exact at the corners and linear along the edges. None if a corner has no value.
fn interp_on_face(mesh: &PolyMesh, f: usize, p: Vec3, vals: &HashMap<usize, Vec3>) -> Option<Vec3> {
    let fv = &mesh.faces[f].verts;
    let n = fv.len();
    let (u, w) = face_frame(mesh, f);
    let s: Vec<(f64, f64)> = fv.iter().map(|&v| {
        let d = mesh.verts[v] - p;
        (d.dot(u), d.dot(w))
    }).collect();
    let r: Vec<f64> = s.iter().map(|&(x, y)| (x * x + y * y).sqrt()).collect();
    let scale = r.iter().copied().fold(0.0, f64::fmax).fmax(1e-300);
    let val = |i: usize| vals.get(&fv[i]).copied();
    if let Some(i) = r.iter().position(|&ri| ri < 1e-12 * scale) {
        return val(i);
    }
    let mut tans = vec![0.0; n];
    for i in 0..n {
        let j = (i + 1) % n;
        let a = s[i].0 * s[j].1 - s[i].1 * s[j].0;
        let d = s[i].0 * s[j].0 + s[i].1 * s[j].1;
        if a.abs() < 1e-12 * r[i] * r[j] && d < 0.0 {
            // On the edge i-j: linear.
            let t = r[i] / (r[i] + r[j]);
            return Some(val(i)? * (1.0 - t) + val(j)? * t);
        }
        tans[i] = (r[i] * r[j] - d) / a;
    }
    let mut sum = Vec3::new(0.0, 0.0, 0.0);
    let mut wsum = 0.0;
    for i in 0..n {
        let wi = (tans[(i + n - 1) % n] + tans[i]) / r[i];
        sum += val(i)? * wi;
        wsum += wi;
    }
    if wsum.abs().partial_cmp(&1e-300) != Some(Ordering::Greater) || !wsum.is_finite() {
        return None;
    }
    Some(sum * (1.0 / wsum))
}

/// The rebuilt mesh and each new inner face with its component normal.
type RefilledInset = (PolyMesh, Vec<(usize, Vec3)>);
/// An offset loop: 2D points, their mesh vertices, and the loop's signed area.
type OffsetLoop = (Vec<(f64, f64)>, Vec<usize>, f64);
/// A 2D segment of an offset loop: ends, loop index, segment index.
type LoopSeg = ((f64, f64), (f64, f64), usize, usize);

/// Inset of flat regions by rebuilding them: each connected planar component of the selection is
/// replaced by its offset boundary loops (one n-gon, or triangles when it has holes) and rim quads.
/// Handles regions whose triangulation fans thin slivers out of a corner (boolean caps), where
/// cutting or sliding the existing faces folds them. None when a component is not planar or its
/// boundary pinches; returns the mesh and each new inner face with its component normal.
fn inset_planar_refill(
    mesh: &PolyMesh,
    topo: &Topo,
    sel: &HashSet<usize>,
    amount: f64,
    op_id: u32,
) -> Result<Option<RefilledInset>, Fail> {
    // Connected components of the selection.
    let mut sorted: Vec<usize> = sel.iter().copied().collect();
    sorted.sort_unstable();
    let mut comp_of: HashMap<usize, usize> = HashMap::default();
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for &s in &sorted {
        if comp_of.contains_key(&s) {
            continue;
        }
        let ci = comps.len();
        let mut stack = vec![s];
        let mut members = Vec::new();
        comp_of.insert(s, ci);
        while let Some(f) = stack.pop() {
            members.push(f);
            let fv = &mesh.faces[f].verts;
            for i in 0..fv.len() {
                let (a, b) = (fv[i], fv[(i + 1) % fv.len()]);
                if let Some(&(g, _)) = topo.dir.get(&(b, a)) {
                    if sel.contains(&g) && !comp_of.contains_key(&g) {
                        comp_of.insert(g, ci);
                        stack.push(g);
                    }
                }
            }
        }
        members.sort_unstable();
        comps.push(members);
    }
    let mut out = mesh.clone();
    out.faces = mesh.faces.iter().enumerate().filter(|(f, _)| !sel.contains(f)).map(|(_, f)| f.clone()).collect();
    let mut inner_faces: Vec<(usize, Vec3)> = Vec::new();
    let mut new_faces: Vec<(Poly, usize, bool, Vec3)> = Vec::new(); // (poly, template face, inner?, normal)
    for comp in &comps {
        let n = topo.normals[comp[0]];
        let origin = mesh.verts[mesh.faces[comp[0]].verts[0]];
        let span = comp
            .iter()
            .flat_map(|&f| mesh.faces[f].verts.iter())
            .map(|&v| (mesh.verts[v] - origin).len())
            .fold(0.0, f64::fmax)
            .fmax(1e-12);
        let planar = comp.iter().all(|&f| topo.normals[f].dot(n) > 1.0 - 1e-9)
            && comp.iter().flat_map(|&f| mesh.faces[f].verts.iter()).all(|&v| (mesh.verts[v] - origin).dot(n).abs() < 1e-9 * span.fmax(1.0));
        if !planar {
            return Ok(None);
        }
        // Boundary loops (region on the left of each directed edge).
        let cset: HashSet<usize> = comp.iter().copied().collect();
        let mut next: BTreeMap<usize, usize> = BTreeMap::new();
        for &f in comp {
            let fv = &mesh.faces[f].verts;
            for i in 0..fv.len() {
                let (a, b) = (fv[i], fv[(i + 1) % fv.len()]);
                let inside = topo.dir.get(&(b, a)).is_some_and(|&(g, _)| cset.contains(&g));
                if !inside && next.insert(a, b).is_some() {
                    return Ok(None); // the region touches itself at a vertex
                }
            }
        }
        let (u, w) = {
            let u = if n.x.abs() < 0.9 { Vec3::X.cross(n) } else { Vec3::Y.cross(n) }.normalized();
            (u, n.cross(u))
        };
        let to2 = |p: Vec3| ((p - origin).dot(u), (p - origin).dot(w));
        let mut seen: HashSet<usize> = HashSet::default();
        let mut loops: Vec<Vec<usize>> = Vec::new();
        for &s in next.keys() {
            if seen.contains(&s) {
                continue;
            }
            let mut lp = vec![s];
            seen.insert(s);
            let mut cur = next[&s];
            while cur != s {
                if !seen.insert(cur) {
                    return Ok(None);
                }
                lp.push(cur);
                cur = *next.get(&cur).ok_or_else(|| Fail::Hard("open region boundary".into()))?;
            }
            loops.push(lp);
        }
        // Offset corners.
        let mut off_loops: Vec<OffsetLoop> = Vec::new();
        for lp in &loops {
            let m = lp.len();
            let pts: Vec<(f64, f64)> = lp.iter().map(|&v| to2(mesh.verts[v])).collect();
            let mut opts = Vec::with_capacity(m);
            for i in 0..m {
                let (a, v, b) = (pts[(i + m - 1) % m], pts[i], pts[(i + 1) % m]);
                let nrm = |x: (f64, f64)| {
                    let l = (x.0 * x.0 + x.1 * x.1).sqrt();
                    (x.0 / l, x.1 / l)
                };
                let e1 = nrm((v.0 - a.0, v.1 - a.1));
                let e2 = nrm((b.0 - v.0, b.1 - v.1));
                let (l1, l2) = ((-e1.1, e1.0), (-e2.1, e2.0));
                let det = l1.0 * l2.1 - l1.1 * l2.0;
                let cos = e1.0 * e2.0 + e1.1 * e2.1;
                let p = if det.abs() < 1e-9 {
                    if cos < 0.0 {
                        return fit(format!("the region border doubles back at vertex {}", lp[i]));
                    }
                    (v.0 + l1.0 * amount, v.1 + l1.1 * amount)
                } else {
                    // P.l1 = v.l1 + amount, P.l2 = v.l2 + amount
                    let r1 = v.0 * l1.0 + v.1 * l1.1 + amount;
                    let r2 = v.0 * l2.0 + v.1 * l2.1 + amount;
                    ((r1 * l2.1 - r2 * l1.1) / det, (l1.0 * r2 - l2.0 * r1) / det)
                };
                opts.push(p);
            }
            // Every offset edge keeps its direction (else the border is used up there).
            for i in 0..m {
                let j = (i + 1) % m;
                let d0 = (pts[j].0 - pts[i].0, pts[j].1 - pts[i].1);
                let d1 = (opts[j].0 - opts[i].0, opts[j].1 - opts[i].1);
                if d0.0 * d1.0 + d0.1 * d1.1 <= 1e-12 * span * span {
                    return fit(format!("the border along edge {}-{} is used up", lp[i], lp[j]));
                }
            }
            let area: f64 = (0..m).map(|i| {
                let (a, b) = (opts[i], opts[(i + 1) % m]);
                a.0 * b.1 - a.1 * b.0
            }).sum::<f64>() * 0.5;
            let mut ids = Vec::with_capacity(m);
            for &(x, y) in &opts {
                out.verts.push(origin + u * x + w * y);
                ids.push(out.verts.len() - 1);
            }
            off_loops.push((opts, ids, area));
        }
        // Offset loops must be simple and apart from each other.
        let segs: Vec<LoopSeg> = off_loops
            .iter()
            .enumerate()
            .flat_map(|(li, (p, _, _))| (0..p.len()).map(move |i| (p[i], p[(i + 1) % p.len()], li, i)))
            .collect();
        let orient = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        let eps = 1e-14 * span * span;
        for x in 0..segs.len() {
            for y in (x + 1)..segs.len() {
                let (a, b, la, ia) = segs[x];
                let (c, d, lb, ib) = segs[y];
                if la == lb {
                    let len = off_loops[la].0.len();
                    if (ia + 1) % len == ib || (ib + 1) % len == ia {
                        continue;
                    }
                }
                let (o1, o2, o3, o4) = (orient(a, b, c), orient(a, b, d), orient(c, d, a), orient(c, d, b));
                if ((o1 > eps && o2 < -eps) || (o1 < -eps && o2 > eps)) && ((o3 > eps && o4 < -eps) || (o3 < -eps && o4 > eps)) {
                    return fit("the offset border crosses itself".to_string());
                }
            }
        }
        let outer: Vec<usize> = (0..off_loops.len()).filter(|&i| off_loops[i].2 > 0.0).collect();
        if outer.len() != 1 {
            return fit("the inset region splits or vanishes".to_string());
        }
        let oi = outer[0];
        // Rims.
        for (lp, (_, ids, _)) in loops.iter().zip(&off_loops) {
            let m = lp.len();
            for i in 0..m {
                let j = (i + 1) % m;
                let tmpl = topo.dir[&(lp[i], lp[j])].0;
                let poly: Poly = SmallVec::from_slice(&[lp[i], lp[j], ids[j], ids[i]]);
                new_faces.push((poly, tmpl, false, n));
            }
        }
        // Inner region.
        if off_loops.len() == 1 {
            new_faces.push((SmallVec::from_slice(&off_loops[oi].1), comp[0], true, n));
        } else {
            let holes: Vec<crate::curves::HoleLoop2d> =
                (0..off_loops.len()).filter(|&i| i != oi).map(|i| (off_loops[i].0.clone(), off_loops[i].1.clone())).collect();
            let tris = crate::curves::triangulate_polygon_with_holes_2d(&off_loops[oi].0, &off_loops[oi].1, &holes);
            let total: usize = off_loops.iter().map(|l| l.1.len()).sum();
            if tris.len() != total + 2 * holes.len() - 2 {
                return fit("the inset region could not be filled".to_string());
            }
            for t in tris {
                new_faces.push((SmallVec::from_slice(&t), comp[0], true, n));
            }
        }
    }
    for (poly, tmpl, inner, n) in new_faces {
        if !face_ok(&out.verts, &poly, n) {
            return fit("a rim or inner face is used up by the border".to_string());
        }
        let mut nf = mesh.faces[tmpl].clone();
        nf.verts = poly;
        nf.uvs.clear();
        if inner {
            nf.add_tag("inner");
            inner_faces.push((out.faces.len(), n));
            out.faces.push(nf);
        } else {
            let (mat, lineage) = (nf.mat_id, nf.lineage);
            let fi = out.add_face(nf.verts, op_id, Some("rim"));
            out.faces[fi].mat_id = mat;
            out.faces[fi].lineage = lineage;
        }
    }
    out.compact_unused_verts();
    validate(mesh, &out)?;
    Ok(Some((out, inner_faces)))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Slide {
    Never,
    LongCuts,
    All,
}

#[expect(clippy::too_many_arguments, reason = "internal step of one bevel; an options struct would only rename the shared state it threads through")]
fn build_inset(
    mesh: &PolyMesh,
    topo: &Topo,
    bev: &HashSet<(usize, usize)>,
    offs: &HashMap<(usize, usize), f64>,
    active: &dyn Fn(usize) -> bool,
    inner: &dyn Fn(usize) -> bool,
    slide: Slide,
    op_id: u32,
) -> Result<PolyMesh, Fail> {
    let mut verts = mesh.verts.clone();
    let mut cuts: Vec<Cut> = Vec::new();
    let mut bverts: Vec<usize> = bev.iter().flat_map(|&(a, b)| [a, b]).collect();
    bverts.sort_unstable();
    bverts.dedup();
    let mut plans: BTreeMap<usize, VertexPlan> = BTreeMap::new();
    for &v in &bverts {
        plans.insert(v, plan_vertex(mesh, topo, v, bev, offs, &mut verts, &mut cuts)?);
    }
    // Sliding: the border vertex moves to its offset corner P and every active face around it
    // takes P as its corner (Blender's inset), instead of cutting the edges inside the region.
    // Used where cuts would run far along edges nearly parallel to the border (fan triangulations).
    let active_edge = |a: usize, b: usize| match (topo.dir.get(&(a, b)), topo.dir.get(&(b, a))) {
        (Some(&(f, _)), Some(&(g, _))) => active(f) && active(g),
        _ => false,
    };
    let sliding: HashSet<usize> = match slide {
        Slide::Never => HashSet::default(),
        Slide::All => bverts.iter().copied().collect(),
        Slide::LongCuts => cuts
            .iter()
            .filter(|c| active_edge(c.v, c.other) && c.t > 0.45 * (mesh.verts[c.v] - mesh.verts[c.other]).len())
            .map(|c| c.v)
            .collect(),
    };
    if !sliding.is_empty() {
        cuts.retain(|c| !sliding.contains(&c.v));
        for (&v, plan) in plans.iter_mut() {
            if !sliding.contains(&v) {
                continue;
            }
            for gi in 0..plan.gaps.len() {
                if active(plan.fan[plan.gaps[gi].cs[0]].face) {
                    slide_gap(plan, gi);
                }
            }
        }
    }
    // Cut points on edges inside the active side must stay on their edge.
    let mut cut_sum: HashMap<(usize, usize), f64> = HashMap::default();
    for c in &cuts {
        let (Some(&(f, _)), Some(&(g, _))) = (topo.dir.get(&(c.v, c.other)), topo.dir.get(&(c.other, c.v))) else { continue };
        if active(f) && active(g) {
            *cut_sum.entry(edge_key(c.v, c.other)).or_insert(0.0) += c.t;
        }
    }
    let mut cut_sum: Vec<((usize, usize), f64)> = cut_sum.into_iter().collect();
    cut_sum.sort_unstable_by_key(|&(e, _)| e);
    for &((a, b), t) in &cut_sum {
        let len = (mesh.verts[a] - mesh.verts[b]).len();
        if t.partial_cmp(&(len * (1.0 - 1e-6))) != Some(Ordering::Less) {
            return fit(format!("the border runs past the end of edge {a}-{b} (length {len:.4})"));
        }
    }
    let mut face_seq: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for plan in plans.values() {
        for gap in &plan.gaps {
            if !active(plan.fan[gap.cs[0]].face) {
                continue;
            }
            for (i, seq) in gap_corner_seqs(gap).into_iter().enumerate() {
                let c = &plan.fan[gap.cs[i]];
                face_seq.insert((c.face, c.idx), seq);
            }
        }
    }
    // Rim strips between each boundary edge and its offset polyline, inside the active face. They
    // take its material and lineage: their corners read that face (Blender interpolates the rim
    // loops in it), also once a depth moves them off it.
    let mut rims: Vec<(Poly, u16, u64)> = Vec::new();
    let mut edges: Vec<(usize, usize)> = bev.iter().copied().collect();
    edges.sort_unstable();
    for (a, b) in edges {
        let (v0, v1) = match topo.dir.get(&(a, b)) {
            Some(&(f, _)) if active(f) => (a, b),
            _ => (b, a),
        };
        let f = topo.dir[&(v0, v1)].0;
        let p0 = &plans[&v0];
        let p1 = &plans[&v1];
        let j0 = (0..p0.fan.len()).find(|&j| p0.fan[j].next == v1).ok_or_else(|| Fail::Hard(format!("lost edge {v0}-{v1}")))?;
        let j1 = (0..p1.fan.len()).find(|&j| p1.fan[j].next == v0).ok_or_else(|| Fail::Hard(format!("lost edge {v0}-{v1}")))?;
        let ga0 = &p0.gaps[p0.gap_after[&j0]];
        let gb1 = &p1.gaps[p1.gap_before[&j1]];
        let mut line: Vec<usize> = ga0.entries[..=ga0.pa].iter().rev().map(|e| e.vid).collect();
        line.extend(gb1.entries[gb1.pb..].iter().rev().map(|e| e.vid));
        let axis = (mesh.verts[v1] - mesh.verts[v0]).normalized();
        let mut polys = Vec::new();
        if !zipper(&mut polys, &verts, &[v0, v1], &line, axis) {
            return fit(format!("the border along edge {a}-{b} overlaps itself"));
        }
        let (mat, lineage) = (mesh.faces[f].mat_id, mesh.faces[f].lineage);
        rims.extend(polys.into_iter().map(|p| (p, mat, lineage)));
    }
    let mut out = mesh.clone();
    out.faces.clear();
    out.verts = verts;
    for (fi, f) in mesh.faces.iter().enumerate() {
        let mut nf = f.clone();
        if face_seq.keys().any(|&(g, _)| g == fi) {
            let mut nv: Poly = SmallVec::new();
            for (i, &vi) in f.verts.iter().enumerate() {
                let seq: &[usize] = face_seq.get(&(fi, i)).map(|s| s.as_slice()).unwrap_or(std::slice::from_ref(&vi));
                for &x in seq {
                    if nv.last() != Some(&x) {
                        nv.push(x);
                    }
                }
            }
            while nv.len() > 1 && nv.first() == nv.last() {
                nv.pop();
            }
            if !face_ok(&out.verts, &nv, topo.normals[fi]) {
                return fit(format!("face {fi} is used up by the border"));
            }
            nf.verts = nv;
            nf.uvs.clear();
        }
        // The selected region is the inner part (for an inset and an outset alike).
        if inner(fi) {
            nf.add_tag("inner");
        }
        out.faces.push(nf);
    }
    for (p, mat, lineage) in rims {
        let fi = out.add_face(p, op_id, Some("rim"));
        out.faces[fi].mat_id = mat;
        out.faces[fi].lineage = lineage;
    }
    // Where the border crosses a crease right next to the corner point, the corner and the crease
    // cut lie a hair apart; the sliver between them folds as soon as the region is moved (the two
    // points take different normals), so merge them when the result stays clean.
    let tol = 0.05 * offs.values().copied().fold(f64::INFINITY, f64::fmin);
    let merged = merge_close_new_verts(&out, mesh.verts.len(), mesh.faces.len(), tol).map(|mut m| {
        m.compact_unused_verts();
        m
    });
    out.compact_unused_verts();
    validate(mesh, &out)?;
    if let Some(merged) = merged {
        if validate(mesh, &merged).is_ok() {
            return Ok(merged);
        }
    }
    Ok(out)
}

/// Merge pairs of new vertices (index >= `first_new`) joined by an edge shorter than `tol`,
/// keeping the one with more faces; faces that collapse below three corners are dropped. None if
/// nothing was merged or one of the first `keep_faces` faces would vanish (their indices must hold).
pub(crate) fn merge_close_new_verts(mesh: &PolyMesh, first_new: usize, keep_faces: usize, tol: f64) -> Option<PolyMesh> {
    let mut valence = vec![0usize; mesh.verts.len()];
    let mut short: Vec<(f64, usize, usize)> = Vec::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            valence[a] += 1;
            if a < b && a >= first_new && b >= first_new {
                let d = (mesh.verts[a] - mesh.verts[b]).len();
                if d < tol {
                    short.push((d, a, b));
                }
            }
        }
    }
    if short.is_empty() {
        return None;
    }
    short.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    let mut map: Vec<usize> = (0..mesh.verts.len()).collect();
    let mut touched = vec![false; mesh.verts.len()];
    for (_, a, b) in short {
        if touched[a] || touched[b] {
            continue;
        }
        touched[a] = true;
        touched[b] = true;
        let (keep, drop) = if valence[b] > valence[a] { (b, a) } else { (a, b) };
        map[drop] = keep;
    }
    let mut out = mesh.clone();
    out.faces.clear();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let mut nv: Poly = SmallVec::new();
        for &v in &f.verts {
            let m = map[v];
            if nv.last() != Some(&m) {
                nv.push(m);
            }
        }
        while nv.len() > 1 && nv.first() == nv.last() {
            nv.pop();
        }
        if nv.len() < 3 {
            if fi < keep_faces {
                return None;
            }
            continue;
        }
        let mut nf = f.clone();
        if nf.verts != nv {
            nf.uvs.clear();
        }
        nf.verts = nv;
        out.faces.push(nf);
    }
    // Vertex numbers stay (the merged ones are left unused): callers hold on to them.
    Some(out)
}

/// Bevel the edges matched by `sel` (or their vertices with `opts.vertices`).
pub fn bevel(mesh: &PolyMesh, sel: &EdgeSelector, opts: &BevelOptions, op_id: u32) -> Result<BevelOutcome, String> {
    let edges = sel.select(mesh);
    if edges.is_empty() {
        return Err("bevel: edge selector matched 0 edges".into());
    }
    bevel_edge_list(mesh, &edges, opts, op_id)
}

/// Whether a selector picks edges by shape alone (`concave`, `sharp or convex`): nothing in it
/// narrows the choice by place, so a round may follow a seam past its angle.
fn shape_only(sel: &EdgeSelector) -> bool {
    match sel {
        EdgeSelector::All | EdgeSelector::Sharp { .. } | EdgeSelector::Convex { .. } | EdgeSelector::Concave { .. } => true,
        EdgeSelector::And(a, b) | EdgeSelector::Or(a, b) => shape_only(a) && shape_only(b),
        _ => false,
    }
}

/// The bend (between face normals) under which `fillet` leaves a selected edge sharp: the facet
/// edges of a tessellated curved surface.
const FILLET_MIN_BEND: f64 = 30.0 * PI / 180.0;

/// The bend of manifold edge `a`-`b` (angle between its faces' normals) and whether it is convex.
fn edge_bend(mesh: &PolyMesh, topo: &Topo, a: usize, b: usize) -> Option<(f64, bool)> {
    let (&(f0, _), &(f1, _)) = (topo.dir.get(&(a, b))?, topo.dir.get(&(b, a))?);
    if f0 == f1 {
        return None;
    }
    let (n0, n1) = (topo.normals[f0], topo.normals[f1]);
    let ang = n0.dot(n1).clamp(-1.0, 1.0).facos();
    // `f0` runs a -> b: convex when n0 x n1 points along it.
    Some((ang, n0.cross(n1).dot(mesh.verts[b] - mesh.verts[a]) > 0.0))
}

/// Whether an unselected edge at a vertex of the selection bends between half a degree and 60
/// degrees: the selection runs through a faceted (tessellated) surface.
fn faceted_around(mesh: &PolyMesh, topo: &Topo, bev: &HashSet<(usize, usize)>) -> bool {
    let mut vs: Vec<usize> = bev.iter().flat_map(|&(a, b)| [a, b]).collect();
    vs.sort_unstable();
    vs.dedup();
    vs.into_iter().any(|v| {
        topo.vcorners[v].iter().any(|&(f, i)| {
            let fv = &mesh.faces[f].verts;
            let o = fv[(i + 1) % fv.len()];
            !bev.contains(&edge_key(v, o)) && edge_bend(mesh, topo, v, o).is_some_and(|(ang, _)| (0.5..60.0).contains(&ang.to_degrees()))
        })
    })
}

/// Edges that close the gaps of `sel`'s open chains along the seam they lie on: from a chain end
/// the walk follows unselected edges bending the same way (concave or convex, at least half a
/// degree), the straightest first and turning at most 100 degrees, until it reaches another
/// chain end within 16 edges; walks that do not are dropped. The seam where two round parts of
/// equal radius meet flattens out towards its two saddle points, below any angle limit.
fn complete_seams(mesh: &PolyMesh, topo: &Topo, sel: &[(usize, usize)]) -> Vec<(usize, usize)> {
    const MAX_STEPS: usize = 16;
    let min_bend = 0.5f64.to_radians();
    let max_turn = 100f64.to_radians();
    let chosen: HashSet<(usize, usize)> = sel.iter().map(|&(a, b)| edge_key(a, b)).collect();
    let mut nbr: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(a, b) in sel {
        nbr.entry(a).or_default().push(b);
        nbr.entry(b).or_default().push(a);
    }
    let ends: Vec<usize> = nbr.iter().filter(|(_, n)| n.len() == 1).map(|(&v, _)| v).collect();
    let mut added: Vec<(usize, usize)> = Vec::new();
    let mut taken: HashSet<(usize, usize)> = HashSet::default();
    let mut closed: HashSet<usize> = HashSet::default();
    for &start in &ends {
        if closed.contains(&start) {
            continue;
        }
        let Some(&first) = nbr.get(&start).and_then(|n| n.first()) else { continue };
        let Some((_, convex)) = edge_bend(mesh, topo, first, start) else { continue };
        let (mut prev, mut cur) = (first, start);
        let mut path: Vec<(usize, usize)> = Vec::new();
        let mut reached = None;
        for _ in 0..MAX_STEPS {
            let d = (mesh.verts[cur] - mesh.verts[prev]).normalized();
            let mut best: Option<(f64, usize)> = None;
            for &(fi, i) in &topo.vcorners[cur] {
                let fv = &mesh.faces[fi].verts;
                let w = fv[(i + 1) % fv.len()];
                let e = edge_key(cur, w);
                if w == prev || chosen.contains(&e) || taken.contains(&e) || path.contains(&e) {
                    continue;
                }
                let Some((ang, cv)) = edge_bend(mesh, topo, cur, w) else { continue };
                if cv != convex || ang < min_bend {
                    continue;
                }
                let turn = d.dot((mesh.verts[w] - mesh.verts[cur]).normalized()).clamp(-1.0, 1.0).facos();
                if turn > max_turn {
                    continue;
                }
                if best.is_none_or(|(t, bw)| turn < t - 1e-12 || ((turn - t).abs() <= 1e-12 && w < bw)) {
                    best = Some((turn, w));
                }
            }
            let Some((_, w)) = best else { break };
            path.push(edge_key(cur, w));
            if nbr.get(&w).is_some_and(|n| n.len() == 1) {
                reached = Some(w);
                break;
            }
            if nbr.contains_key(&w) {
                break;
            }
            (prev, cur) = (cur, w);
        }
        if let Some(w) = reached {
            closed.insert(start);
            closed.insert(w);
            taken.extend(path.iter().copied());
            added.extend(path);
        }
    }
    added
}

/// `fillet(r, edges, segs)`: the rolling-ball fillet of [`crate::fillet`] (exact straight runs,
/// mitred joints, ball corners); where it cannot work (curved or finely tessellated edge chains,
/// such as boolean intersection curves) the general bevel in radius mode rounds the same edges with
/// a circular profile of radius `r`. Errors from both are reported when neither fits.
pub fn fillet_any(mesh: &PolyMesh, sel: &EdgeSelector, r: f64, segs: usize, op_id: u32) -> Result<crate::fillet::FilletResult, String> {
    let picked = sel.select(mesh);
    // Where two round parts meet at equal radii (a pipe tee) the seam flattens out towards the
    // two saddle points, under the selector's and the round's angle limits: the round runs over
    // the whole seam (`complete_seams`), its radius-mode offsets tapering to nothing where the
    // parts become tangent (the rolling ball's own limit).
    let seam = shape_only(sel) && {
        let topo = Topo::new(mesh);
        let sharp: Vec<(usize, usize)> = picked.iter().copied().filter(|&(a, b)| edge_bend(mesh, &topo, a, b).is_some_and(|(ang, _)| ang >= FILLET_MIN_BEND)).collect();
        !complete_seams(mesh, &topo, &sharp).is_empty()
    };
    let round = BevelOptions {
        width: r,
        segments: segs.clamp(1, MAX_BEVEL_SEGMENTS),
        mode: WidthMode::Radius,
        // Same edge filter and clamping as `bevel`: facet edges of a tessellated curved surface
        // (a few degrees) stay sharp, and a radius that cannot fit shrinks with a warning.
        angle_deg: FILLET_MIN_BEND.to_degrees(),
        clamp: true,
        complete_seams: shape_only(sel),
        ..Default::default()
    };
    if seam && r.is_finite() && r > 0.0 {
        if let Ok(out) = bevel(mesh, sel, &round, op_id) {
            return Ok(crate::fillet::FilletResult { mesh: out.mesh, warnings: out.warnings, segments: out.count });
        }
    }
    // Chains of edges much shorter than the radius, or bending a little at most of their joints
    // (an outline imprinted across a tessellation), go straight to the general round: the rolling
    // ball cuts a tool per edge and leaves crumbs between them.
    let short_chain = {
        let edges = &picked;
        let short = edges.iter().filter(|&&(a, b)| (mesh.verts[a] - mesh.verts[b]).len() < r).count();
        let mut at: HashMap<usize, Vec<usize>> = HashMap::default();
        for &(a, b) in edges {
            at.entry(a).or_default().push(b);
            at.entry(b).or_default().push(a);
        }
        let (mut joints, mut bent) = (0usize, 0usize);
        for (&v, n) in &at {
            if n.len() != 2 {
                continue;
            }
            joints += 1;
            let (d1, d2) = ((mesh.verts[v] - mesh.verts[n[0]]).normalized(), (mesh.verts[n[1]] - mesh.verts[v]).normalized());
            let turn = d1.dot(d2).clamp(-1.0, 1.0).facos().to_degrees();
            if turn > 1.0 && turn < 25.0 {
                bent += 1;
            }
        }
        !edges.is_empty() && (4 * short > edges.len() || (joints >= 8 && 4 * bent > joints))
    };
    let rolled = if short_chain { Err("fillet: the edges are much shorter than the radius".to_string()) } else { crate::fillet::fillet_edges(mesh, sel, r, segs, op_id) };
    let first = match rolled {
        // Its tools are cut per edge: along chains of edges much shorter than the radius (an
        // outline imprinted across a tessellation) they leave crumbs and folds; round those
        // with the general bevel instead.
        Ok(res) if !adds_crumbs(mesh, &res.mesh) => return Ok(res),
        Ok(_) => "fillet: the rolling-ball fillet leaves slivers along these edges".to_string(),
        Err(e) => e,
    };
    if !(r.is_finite() && r > 0.0) {
        return Err(first);
    }
    let e = match bevel(mesh, sel, &round, op_id) {
        Ok(out) => return Ok(crate::fillet::FilletResult { mesh: out.mesh, warnings: out.warnings, segments: out.count }),
        Err(e) => e,
    };
    // Radius mode sets each edge's tangent length from its bend, which may not fit where short
    // edges of a chain bend differently; the plain offset (the same round on a right angle) may.
    let plain = BevelOptions { mode: WidthMode::Offset, ..round };
    match bevel(mesh, sel, &plain, op_id) {
        Ok(out) => Ok(crate::fillet::FilletResult { mesh: out.mesh, warnings: out.warnings, segments: out.count }),
        Err(_) => Err(format!("{first}; general round also failed: {}", e.trim_start_matches("bevel: "))),
    }
}

/// Whether `out` gained needle faces (area under a millionth of the longest side squared) and
/// pairs of neighbouring faces folded back past 120 degrees over `before`, more than one for
/// every twenty faces (a few at the ball corners of straight runs are the rolling ball's own).
fn adds_crumbs(before: &PolyMesh, out: &PolyMesh) -> bool {
    let count = |m: &PolyMesh| -> (usize, usize) {
        let needle = |fi: usize| {
            let f = &m.faces[fi].verts;
            let k = f.len();
            let longest = (0..k).map(|i| (m.verts[f[(i + 1) % k]] - m.verts[f[i]]).len_sq()).fold(0.0, f64::fmax);
            m.face_area(fi) < 1e-6 * longest
        };
        let small = (0..m.faces.len()).filter(|&f| needle(f)).count();
        let mut owner: HashMap<(usize, usize), usize> = crate::hash::map_for(m.faces.len() * 4);
        for (fi, f) in m.faces.iter().enumerate() {
            let k = f.verts.len();
            for i in 0..k {
                owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
            }
        }
        let cos120 = -0.5;
        let folds = owner
            .iter()
            .filter(|(&(a, b), &f)| {
                a < b && owner.get(&(b, a)).is_some_and(|&g| m.face_normal(f).normalized().dot(m.face_normal(g).normalized()) < cos120)
            })
            .count();
        (small, folds)
    };
    let (s0, f0) = count(before);
    let (s1, f1) = count(out);
    20 * (s1.saturating_sub(s0) + f1.saturating_sub(f0)) > out.faces.len()
}

/// Bevel an explicit list of edges (vertex index pairs).
pub fn bevel_edge_list(mesh: &PolyMesh, edges: &[(usize, usize)], opts: &BevelOptions, op_id: u32) -> Result<BevelOutcome, String> {
    PATCH_NOTES.with(|n| n.borrow_mut().clear());
    let mut out = bevel_edges_searching(mesh, edges, opts, op_id, true, true);
    let mut notes: Vec<String> = PATCH_NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()));
    notes.sort();
    notes.dedup();
    if let (Ok(o), Some(first)) = (&mut out, notes.first()) {
        o.warnings.push(format!("{first}{}", if notes.len() > 1 { format!(" (and {} more corners)", notes.len() - 1) } else { String::new() }));
    }
    out
}

thread_local! {
    /// Corners where Blender's grid patch would fold and the relaxed ring fill was used instead
    /// (collected over the tries of one bevel; the last try's notes are the ones reported).
    static PATCH_NOTES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The bend (radians, between the two face normals) an edge must exceed to be bevelled under
/// `angle=` degrees: Blender's Bevel modifier (limit method Angle) bevels an edge when
/// `dot(n_a, n_b) < cos(angle + 0.000000175)`, so an edge exactly at the angle stays sharp (a
/// 12-sided prism's sides at 30 degrees). The floor of 0.01 degrees keeps coplanar splits out.
pub fn angle_limit_rad(angle_deg: f64) -> f64 {
    angle_deg.fmax(0.01).to_radians() + 1.75e-7
}

/// `bevel_edge_list`; with `search` false a width that does not fit fails at once (no clamp
/// search and no "largest width that fits" hint, each of which costs several full tries); with
/// `split` false the edges are bevelled as one selection (not chain by chain).
fn bevel_edges_searching(mesh: &PolyMesh, edges: &[(usize, usize)], opts: &BevelOptions, op_id: u32, search: bool, split: bool) -> Result<BevelOutcome, String> {
    if !opts.width.is_finite() || opts.width <= 0.0 {
        return Err(format!("bevel: width must be a finite amount > 0 (got {})", opts.width));
    }
    if opts.segments == 0 || opts.segments > MAX_BEVEL_SEGMENTS {
        return Err(format!("bevel: segs must be 1..={MAX_BEVEL_SEGMENTS} (got {})", opts.segments));
    }
    if !opts.profile.is_finite() || !(0.0..=1.0).contains(&opts.profile) {
        return Err(format!("bevel: profile must be in 0..1 (0.5 = round, 0.25 = straight; got {})", opts.profile));
    }
    if !opts.angle_deg.is_finite() || !(0.0..180.0).contains(&opts.angle_deg) {
        return Err(format!("bevel: angle must be in 0..180 degrees (got {})", opts.angle_deg));
    }
    if opts.custom_profile.is_some() && opts.mode == WidthMode::Radius {
        return Err("bevel: a custom profile takes a width mode (offset, width, depth, percent or absolute), not radius".into());
    }
    if opts.mode == WidthMode::Percent && opts.width >= 100.0 {
        return Err(format!("bevel: percent width must be below 100 (got {})", opts.width));
    }
    if let Some(m) = &opts.edge_scale {
        if opts.vertices {
            return Err("bevel: per-edge width factors apply to edge bevels; a vertex bevel takes per-vertex factors".into());
        }
        let mut bad: Vec<((usize, usize), f64)> = m.iter().filter(|(_, w)| !(w.is_finite() && **w >= 0.0)).map(|(e, w)| (*e, *w)).collect();
        bad.sort_unstable_by_key(|x| x.0);
        if let Some(((a, b), w)) = bad.first() {
            return Err(format!("bevel: the width factor of edge {a}-{b} must be a finite number >= 0 (got {w})"));
        }
    }
    if let Some(w) = &opts.vertex_scale {
        if !opts.vertices {
            return Err("bevel: per-vertex width factors apply to vertex bevels (vertices=true); an edge bevel takes per-edge factors".into());
        }
        if let Some((v, x)) = w.iter().enumerate().find(|(_, x)| !(x.is_finite() && **x >= 0.0)) {
            return Err(format!("bevel: the width factor of vertex {v} must be a finite number >= 0 (got {x})"));
        }
    }
    let inv = crate::invariants::MeshInvariants::compute(mesh);
    if !inv.watertight {
        return Err("bevel: the part is not a closed manifold solid".into());
    }
    let topo = Topo::new(mesh);
    let mut warnings = Vec::new();
    // Filter: manifold edges sharper than the angle limit (Blender's rule, `angle_limit_rad`).
    let min_bend = angle_limit_rad(opts.angle_deg);
    let mut flat = 0usize;
    let mut unweighted = 0usize;
    let mut bev: HashSet<(usize, usize)> = HashSet::default();
    let mut flat_edges: Vec<(usize, usize)> = Vec::new();
    for &(u, v) in edges {
        let (Some(&(f0, _)), Some(&(f1, _))) = (topo.dir.get(&(u, v)), topo.dir.get(&(v, u))) else { continue };
        if f0 == f1 {
            continue;
        }
        if edge_factor(opts, edge_key(u, v)) <= 0.0 {
            unweighted += 1;
            continue;
        }
        let bend = topo.normals[f0].dot(topo.normals[f1]).clamp(-1.0, 1.0).facos();
        if bend <= min_bend {
            flat += 1;
            flat_edges.push(edge_key(u, v));
            continue;
        }
        bev.insert(edge_key(u, v));
    }
    // A selected closed loop that is mostly sharper than the limit (the rim of an inset panel on
    // a curved surface, whose slope dips under it in places) is bevelled whole: leaving its flatter
    // edges sharp would break one rim into pieces.
    if !flat_edges.is_empty() && !bev.is_empty() {
        flat -= keep_mostly_sharp_loops(mesh, &mut bev, &flat_edges);
    }
    let mut seam_completed = false;
    // (Not with per-edge or per-vertex width factors: an edge left out at factor 0 is meant
    // to stay sharp.)
    if opts.complete_seams && !opts.vertices && opts.edge_scale.is_none() && opts.vertex_scale.is_none() && !bev.is_empty() {
        let mut have: Vec<(usize, usize)> = bev.iter().copied().collect();
        have.sort_unstable();
        for e in complete_seams(mesh, &topo, &have) {
            seam_completed = true;
            if flat_edges.contains(&e) {
                flat -= 1;
            }
            bev.insert(e);
        }
    }
    if bev.is_empty() && flat == 0 && unweighted > 0 {
        return Err(format!("bevel: no selected edge has a width factor above 0 ({unweighted} edge(s) at 0 or without one)"));
    }
    if bev.is_empty() {
        return Err(format!(
            "bevel: no selected edge is sharper than angle={} deg ({flat} flatter edge(s) skipped; lower angle= to include them)",
            opts.angle_deg
        ));
    }
    if flat > 0 {
        warnings.push(format!("bevel: {flat} selected edge(s) flatter than angle={} deg left sharp", opts.angle_deg));
    }
    let list: Vec<(usize, usize)> = {
        let mut l: Vec<_> = bev.iter().copied().collect();
        l.sort_unstable();
        l
    };

    if opts.vertices {
        let mut vs: Vec<usize> = list.iter().flat_map(|&(a, b)| [a, b]).collect();
        vs.sort_unstable();
        vs.dedup();
        vs.retain(|&v| vertex_factor(opts, v) > 0.0);
        if vs.is_empty() {
            return Err("bevel: no selected vertex has a width factor above 0".into());
        }
        // Blender's clamp (`vertex_collide_offset`) where the full width does not fit (always with
        // `clamp_blender`); narrower if Marmor's checks need it.
        let mut sb = if opts.clamp { blender_vertex_limit(mesh, &vs, opts).fmin(1.0) } else { 1.0 };
        let full = (sb < 1.0 && !opts.clamp_blender).then(|| build_vertex_bevel(mesh, &topo, &vs, opts.width, opts, op_id).ok()).flatten();
        let (s, out) = match full {
            Some(m) => {
                sb = 1.0;
                (1.0, m)
            }
            None => choose_scale(opts, &|s: f64| build_vertex_bevel(mesh, &topo, &vs, opts.width * s * sb, opts, op_id), search)?,
        };
        let s = s * sb;
        if s < 1.0 {
            warnings.push(format!("bevel: width={} clamped to {:.4} to fit edge geometry", opts.width, opts.width * s));
        }
        return Ok(BevelOutcome { mesh: out, warnings, count: vs.len(), width_used: opts.width * s });
    }

    // Fail early (and clearly) when a mode cannot measure an edge.
    // Blender's clamp (`bevel_limit_offset`): the share of the width the whole selection is
    // narrowed to (where the full width does not fit, or always with `clamp_blender`) before
    // anything is built; Marmor narrows further only where its checks refuse. (Not without
    // `search`: a chain beside an earlier bevel's band is tried once at the full width and left
    // sharp when it does not fit, never narrowed to a sliver.)
    let sb = {
        let infos = edge_infos(mesh, &topo, &list);
        let offs = offsets_for(mesh, &topo, &bev, &infos, opts, 1.0).map_err(|e| format!("bevel: {e}"))?;
        if opts.clamp && search { blender_limit(mesh, &bev, &offs, opts).fmin(1.0) } else { 1.0 }
    };
    let sb_cell = std::cell::Cell::new(sb);
    let merged = merge_coplanar_side_faces(mesh, &bev, opts.loop_slide && !opts.vertices && opts.mode != WidthMode::Radius);
    let loops = closed_loops(&bev);
    // The curve bevel and the swept tube offset every edge by one amount: with per-edge width
    // factors that differ they are not used (and a failure says why).
    let mixed = opts.edge_scale.is_some() && {
        let (lo, hi) = list.iter().map(|&e| edge_factor(opts, e)).fold((f64::INFINITY, 0.0f64), |(lo, hi), f| (lo.fmin(f), hi.fmax(f)));
        hi > lo * (1.0 + 1e-9)
    };
    let curve_live = std::cell::Cell::new(!mixed);
    // Blender's clamp first: while set, `run` is the edge-by-edge rebuild alone (no curve bevel,
    // tube or merged band vertices), so a part the rebuild fits at a narrower width is clamped
    // as Blender clamps it rather than handed to a fallback at the full width.
    let rebuild_only = std::cell::Cell::new(false);
    // Set while the rebuild is tried just under Blender's limit, where Blender's own bands squeeze
    // the faces between them to nothing: the rebuild's thin faces there are Blender's.
    let at_limit = std::cell::Cell::new(false);
    // (A custom profile too is built only by the edge-by-edge rebuild: the curve bevel and the
    // swept tube know the superellipse alone.)
    let mitre_opts = ((opts.miter_outer != Miter::Sharp || opts.miter_inner != Miter::Sharp) && !opts.vertices && opts.mode != WidthMode::Radius && !opts.vmesh_cutoff) || opts.custom_profile.is_some();
    let seam_round = seam_completed && opts.mode == WidthMode::Radius && !mixed;
    let run_at = |s: f64| -> Result<PolyMesh, Fail> {
        // 1. Rebuild the faces around the edges (clean topology, exact corners).
        let topo = Topo::new(&merged);
        let infos = edge_infos(&merged, &topo, &list);
        let offs = offsets_for(&merged, &topo, &bev, &infos, opts, s).map_err(Fail::Hard)?;
        // (A face the edge-by-edge rebuild cannot read around a vertex may still be fine for
        // the curve bevel below, which does not walk vertex fans.)
        let side = leg_lines(&merged, &topo, &bev, opts.width * s, opts);
        // A round over a seam that flattens out to tangency (completed above): the curve bevel
        // at the rolling ball's tangent length where the seam is sharpest, so the radius holds
        // there and the round blends wider (softer) towards the tangent points. (The rebuild
        // lays each edge's own offset along the facets and zigzags across a tessellated part.)
        if seam_round {
            let amount = offs.values().copied().fold(0.0f64, f64::fmax);
            // (When it does not fit, the steps below may: the curve bevel at the edges' mean
            // offset, which is narrower.)
            if let Ok((m, _)) = crate::bevel_curve::curve_bevel_full(mesh, &bev, amount, opts.segments.max(1), opts.profile, op_id) {
                return Ok(m);
            }
        }
        let (first, hard, built) = match build_edge_bevel(&merged, &topo, &bev, &infos, &offs, side.as_ref(), opts, op_id) {
            // Slivers mean the chain's edges are short against the width (the rebuild squeezes
            // a band between near neighbours): the curve bevel below does better there.
            // (Miters are built only here: the steps below would drop them.)
            Ok(m) if !has_slivers(&m, op_id, offs.values().copied().fold(f64::INFINITY, f64::fmin) / opts.segments.max(1) as f64) || mitre_opts => return Ok(m),
            Ok(m) => (String::new(), false, Some(m)),
            Err(Fail::Hard(e)) => (e, true, None),
            Err(Fail::Fit(e)) => (e, false, None),
        };
        if rebuild_only.get() {
            if at_limit.get() {
                if let Some(m) = built {
                    return Ok(m);
                }
            }
            return Err(match (hard, built.is_some()) {
                (true, _) => Fail::Hard(first),
                (false, true) => Fail::Fit("its band would have slivers".into()),
                (false, false) => Fail::Fit(first),
            });
        }
        let mut first = if mixed && built.is_none() {
            format!("{first} (the curve bevel that could take these edges offsets them by one width, and their width factors differ)")
        } else {
            first
        };
        // 2. Chains of edges short against the width: offset them as curves on both surfaces.
        // (Once it fails for a reason a smaller width does not change, the narrower tries of the
        // clamp search skip it.)
        if curve_live.get() && !mitre_opts {
            if let Some(amount) = uniform_offset(mesh, &bev, &offs, opts.mode == WidthMode::Radius) {
                match crate::bevel_curve::curve_bevel_full(mesh, &bev, amount, opts.segments.max(1), opts.profile, op_id) {
                    // Under a clamp, a strip the curve bevel had to narrow is one the clamp
                    // closes exactly (two bands meeting): the rebuild below meets them in quads.
                    Ok((m, narrowed)) if !(narrowed && s < 1.0 && built.is_some()) => return Ok(m),
                    Ok(_) => {}
                    // (A cut the exact boolean could not make depends on where the offset curve
                    // runs, so a narrower try may still make it.)
                    Err(e) => {
                        if !crate::bevel_curve::width_bound(&e) && !e.contains("could not cut the part cleanly") {
                            curve_live.set(false);
                        }
                        // (Name both stages, so a failure that a narrower width does not cure
                        // says where it comes from.)
                        if built.is_none() && !hard {
                            first = format!("the edge-by-edge rebuild failed: {first}; the curve bevel failed: {e}");
                        }
                    }
                }
            }
        }
        if let Some(m) = built {
            return Ok(m);
        }
        if hard {
            return Err(Fail::Hard(first));
        }
        // (A single try at the full width, beside an earlier band: the steps below would squeeze
        // the new band in by merging the old band's points.)
        if !search {
            return Err(Fail::Fit(first));
        }
        // 3. Closed loops on tessellated surfaces: sweep the profile and let the boolean imprint it.
        if let Some(loops) = loops.as_ref().filter(|_| !mixed && !mitre_opts) {
            if let Ok(m) = tube_bevel(mesh, &merged, &topo, loops, &bev, &offs, opts, op_id) {
                return Ok(m);
            }
        }
        // 4. Merge side vertices that sit inside the band into the chain, then rebuild.
        let mut work = merged.clone();
        let mut forbidden: HashSet<(usize, usize)> = HashSet::default();
        let mut changed = false;
        for _ in 0..64 {
            let topo = Topo::new(&work);
            let infos = edge_infos(&work, &topo, &list);
            let offs = offsets_for(&work, &topo, &bev, &infos, opts, s).map_err(Fail::Hard)?;
            if !collapse_band_vertices(&mut work, &topo, &bev, &offs, &mut forbidden) {
                break;
            }
            changed = true;
        }
        if !changed {
            return Err(Fail::Fit(first));
        }
        let topo = Topo::new(&work);
        let infos = edge_infos(&work, &topo, &list);
        let offs = offsets_for(&work, &topo, &bev, &infos, opts, s).map_err(Fail::Hard)?;
        let side = leg_lines(&work, &topo, &bev, opts.width * s, opts);
        // (A failure of this fallback, on a part it changed, is not the part's own: the first
        // reason stands, and narrower tries go on.)
        build_edge_bevel(&work, &topo, &bev, &infos, &offs, side.as_ref(), opts, op_id).map_err(|_| Fail::Fit(first))
    };
    // Scales are shares of Blender's clamped width. At exactly that width two offset lines meet
    // on an edge, which Marmor's crossing check reads as touching bands: a hair narrower then
    // (1e-6 of it; 5e-4 where an edge between two bands would be left so short that its strip
    // quads count as folded, as a slab's sides thinner than two widths).
    let run = |s: f64| -> Result<PolyMesh, Fail> {
        let sb = sb_cell.get();
        match run_at(s * sb) {
            Err(Fail::Fit(e)) if sb < 1.0 && s == 1.0 => run_at(sb * (1.0 - 1e-6))
                .or_else(|_| {
                    at_limit.set(true);
                    let r = run_at(sb * (1.0 - 5e-4));
                    at_limit.set(false);
                    r
                })
                .map_err(|_| Fail::Fit(e)),
            r => r,
        }
    };
    // Several separate chains (the rims of two panels) are clamped each on its own, as Blender
    // clamps per edge: one tight chain does not narrow the others.
    let chains = if split && opts.clamp && !seam_completed && opts.edge_scale.is_none() { edge_chains(&list) } else { Vec::new() };
    // A chain along an earlier bevel's band is tried on its own: it may have to stay sharp.
    if chains.iter().any(|c| beside_band(mesh, c, Some(op_id))) {
        return bevel_chains(mesh, &chains, opts, op_id, warnings);
    }
    // The rebuild alone, clamped as Blender clamps (one width for the whole selection) down to
    // REBUILD_SHARE of the width: the fallbacks below build each side from its own offset curve
    // or chain by chain, so their result depends on the order the part was built in (a slotted
    // block and its mirror image bevelled differently by up to the whole width).
    // (Not on a completed seam: a pipe joint's round closes over the whole seam at its full
    // width, which only the curve bevel builds.)
    // Nor beside a faceted surface (a tessellated round part, a hull: unselected edges at the
    // chain bending between half a degree and 60): chains there are offset as curves at the
    // full width, as before.
    let use_pre = opts.clamp && search && !seam_completed && !mitre_opts && !faceted_around(mesh, &topo, &bev);
    // Marmor's default clamp keeps the full width where it fits (as built below without a clamp:
    // the rebuild alone where the clamp would try it first), and takes Blender's limit only where
    // it does not; `clamp_blender` always takes Blender's limit, as the Bevel modifier does.
    // (The full width as the steps below build it unclamped: the rebuild alone first where the
    // clamp tries it first; where that is refused but fits at REBUILD_SHARE or more, the part is
    // one that needs narrowing; otherwise the fallbacks at the full width.)
    let full = if sb < 1.0 && !opts.clamp_blender {
        sb_cell.set(1.0);
        let r = if use_pre {
            rebuild_only.set(true);
            let first = run(1.0);
            let narrower = matches!(first, Err(Fail::Fit(_))) && largest_fit(&run, REBUILD_SHARE).is_ok();
            rebuild_only.set(false);
            match first {
                Ok(m) => Some(m),
                Err(_) if narrower => None,
                Err(_) => run(1.0).ok(),
            }
        } else {
            run(1.0).ok()
        };
        if r.is_none() {
            sb_cell.set(sb);
        }
        r
    } else {
        None
    };
    let pre = if let Some(m) = full {
        Some((1.0, m))
    } else if use_pre {
        rebuild_only.set(true);
        let r = match run(1.0) {
            Ok(m) => Some((1.0, m)),
            Err(Fail::Fit(_)) => largest_fit(&run, REBUILD_SHARE).ok(),
            Err(Fail::Hard(_)) => None,
        };
        rebuild_only.set(false);
        r
    } else {
        None
    };
    let (s, mut out) = if let Some(p) = pre {
        p
    } else if chains.len() > 1 {
        match run(1.0) {
            Ok(m) => (1.0, m),
            Err(Fail::Hard(e)) => return Err(format!("bevel: {e}")),
            Err(Fail::Fit(_)) => return bevel_chains(mesh, &chains, opts, op_id, warnings),
        }
    } else {
        choose_scale(opts, &run, search)?
    };
    let s = s * sb_cell.get();
    if s < 1.0 {
        warnings.push(format!("bevel: width={} clamped to {:.4} to fit edge geometry", opts.width, opts.width * s));
    }
    if seam_completed && !seam_round {
        // Where the seam kinks (the saddle points of a tee) the band's mitred corner can land
        // just past a facet edge of the part, leaving a sliver between them.
        absorb_edge_slivers(&mut out);
    }
    Ok(BevelOutcome { mesh: out, warnings, count: list.len(), width_used: opts.width * s })
}

/// The selected edges grouped into chains (sets of edges joined at shared vertices), each sorted,
/// in order of their first edge.
fn edge_chains(list: &[(usize, usize)]) -> Vec<Vec<(usize, usize)>> {
    let mut parent: BTreeMap<usize, usize> = BTreeMap::new();
    fn find(p: &mut BTreeMap<usize, usize>, v: usize) -> usize {
        let mut r = v;
        while let Some(&q) = p.get(&r).filter(|&&q| q != r) {
            r = q;
        }
        p.insert(v, r);
        r
    }
    for &(a, b) in list {
        parent.entry(a).or_insert(a);
        parent.entry(b).or_insert(b);
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra != rb {
            parent.insert(ra.max(rb), ra.min(rb));
        }
    }
    let mut groups: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
    for &(a, b) in list {
        let r = find(&mut parent, a);
        groups.entry(r).or_default().push((a, b));
    }
    let mut out: Vec<Vec<(usize, usize)>> = groups.into_values().collect();
    for g in &mut out {
        g.sort_unstable();
    }
    out.sort_unstable_by_key(|g| g[0]);
    out
}

/// Whether a face of an earlier bevel or fillet band (tagged `bevel` / `bevel_corner`; with
/// `skip`, not made by that op) lies along one of `edges`.
fn beside_band(m: &PolyMesh, edges: &[(usize, usize)], skip: Option<u32>) -> bool {
    let set: HashSet<(usize, usize)> = edges.iter().map(|&(a, b)| edge_key(a, b)).collect();
    m.faces.iter().any(|f| {
        Some(f.op_id) != skip
            && (f.has_tag("bevel") || f.has_tag("bevel_corner"))
            && f.verts.iter().zip(f.verts.iter().cycle().skip(1)).any(|(&u, &v)| set.contains(&edge_key(u, v)))
    })
}

/// The narrowest strip of an earlier band along `edges`: over the band faces on those edges, the
/// smallest distance from the edge's line to the face's farthest corner.
fn band_strip_width(m: &PolyMesh, edges: &[(usize, usize)]) -> f64 {
    let set: HashSet<(usize, usize)> = edges.iter().map(|&(a, b)| edge_key(a, b)).collect();
    let mut best = f64::INFINITY;
    for f in m.faces.iter().filter(|f| f.has_tag("bevel") || f.has_tag("bevel_corner")) {
        for (&u, &v) in f.verts.iter().zip(f.verts.iter().cycle().skip(1)) {
            if !set.contains(&edge_key(u, v)) {
                continue;
            }
            let (a, b) = (m.verts[u], m.verts[v]);
            let e = b - a;
            let l2 = e.len_sq();
            if l2 <= 0.0 {
                continue;
            }
            let far = f.verts.iter().map(|&w| {
                let p = m.verts[w] - a;
                (p - e * (p.dot(e) / l2)).len()
            });
            best = best.fmin(far.fold(0.0, f64::fmax));
        }
    }
    best
}

/// Faces anywhere in `m` that are slivers (longest edge squared above 400 times the area).
fn count_slivers(m: &PolyMesh) -> usize {
    (0..m.faces.len())
        .filter(|&fi| {
            let f = &m.faces[fi];
            let k = f.verts.len();
            let longest = (0..k).map(|i| (m.verts[f.verts[(i + 1) % k]] - m.verts[f.verts[i]]).len_sq()).fold(0.0, f64::fmax);
            longest > 400.0 * m.face_area(fi)
        })
        .count()
}

/// Bevels separate chains one after another, each at the largest width up to `opts.width` that
/// fits it (Blender clamps per edge, not the whole selection). A chain that only fits with
/// slivers, or not at all, is left sharp; each warning names the chain and why (a chain beside an
/// earlier bevel's band is limited by that band's narrow strips).
fn bevel_chains(mesh: &PolyMesh, chains: &[Vec<(usize, usize)>], opts: &BevelOptions, op_id: u32, mut warnings: Vec<String>) -> Result<BevelOutcome, String> {
    let sub = BevelOptions { angle_deg: 0.0, complete_seams: false, ..opts.clone() };
    let key = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    let mut cur = mesh.clone();
    let (mut done, mut count, mut used) = (0usize, 0usize, 0.0f64);
    let mut band_only = true;
    for (k, chain) in chains.iter().enumerate() {
        let mid = chain.iter().fold(Vec3::new(0.0, 0.0, 0.0), |acc, &(a, b)| acc + (mesh.verts[a] + mesh.verts[b]) * 0.5) * (1.0 / chain.len() as f64);
        let name = format!("chain {} of {} ({} edges around ({:.2}, {:.2}, {:.2}))", k + 1, chains.len(), chain.len(), mid.x, mid.y, mid.z);
        let index: HashMap<[u64; 3], usize> = cur.verts.iter().enumerate().map(|(i, &p)| (key(p), i)).collect();
        let edges: Option<Vec<(usize, usize)>> = chain.iter().map(|&(a, b)| Some((*index.get(&key(mesh.verts[a]))?, *index.get(&key(mesh.verts[b]))?))).collect();
        let Some(edges) = edges else {
            warnings.push(format!("bevel: {name} left sharp: an earlier chain's band took its edges"));
            continue;
        };
        let beside_band = beside_band(&cur, &edges, None);
        // A band strip along the chain narrower than the width: the new band cannot fit on it.
        if beside_band {
            let strip = band_strip_width(&cur, &edges);
            if strip < opts.width {
                warnings.push(format!(
                    "bevel: {name} left sharp: it runs along an earlier bevel's band, whose strips there are {strip:.4} wide, narrower than the width {}",
                    opts.width
                ));
                continue;
            }
        }
        let why = if beside_band { " (it runs along an earlier bevel's band)" } else { "" };
        let slivers = count_slivers(&cur);
        // (Needle triangles along a straight run of the new band's border, where the faces
        // beside it were split, are threaded into their neighbours first.)
        // Beside an earlier band the limit is that band's narrow strips: the full width is
        // tried once, and the chain left sharp when it does not fit.
        let tried = bevel_edges_searching(&cur, &edges, &sub, op_id, !beside_band, false).map(|mut o| {
            absorb_edge_slivers(&mut o.mesh);
            o
        });
        match tried {
            Ok(o) if count_slivers(&o.mesh) <= slivers => {
                if o.width_used < opts.width * (1.0 - 1e-9) {
                    warnings.push(format!("bevel: {name} clamped to {:.4}{why}", o.width_used));
                }
                warnings.extend(o.warnings.into_iter().filter(|w| !w.contains("clamped")));
                cur = o.mesh;
                done += 1;
                count += o.count;
                used = used.fmax(o.width_used);
            }
            Ok(o) => {
                band_only &= beside_band;
                warnings.push(format!("bevel: {name} left sharp: at the width that fits it ({:.4}) its band would have slivers{why}", o.width_used));
            }
            Err(e) => {
                band_only &= beside_band;
                warnings.push(format!("bevel: {name} left sharp: {}{why}", e.trim_start_matches("bevel: ")));
            }
        }
    }
    // Chains that stay sharp only because they run along an earlier band leave the part as it
    // was, with the warning saying why; otherwise nothing fitting is an error, as before.
    if done == 0 && band_only {
        return Ok(BevelOutcome { mesh: cur, warnings, count: 0, width_used: 0.0 });
    }
    if done == 0 {
        return Err(format!("bevel: width {} does not fit any of the {} chains: {}", opts.width, chains.len(), warnings.join("; ")));
    }
    Ok(BevelOutcome { mesh: cur, warnings, count, width_used: used })
}

/// Removes sliver faces that hug one of their own edges: a face whose longest edge A-B has every
/// other corner within 1% of its length from it (a shallow notch along a facet edge) is dropped
/// and its corners are threaded into the neighbour across A-B instead, which keeps the solid
/// closed. Returns how many were removed.
fn absorb_edge_slivers(m: &mut PolyMesh) -> usize {
    let mut removed = 0;
    loop {
        let mut owner: HashMap<(usize, usize), usize> = crate::hash::map_for(m.faces.len() * 4);
        for (fi, f) in m.faces.iter().enumerate() {
            let k = f.verts.len();
            for (i, &v) in f.verts.iter().enumerate() {
                owner.insert((v, f.verts[(i + 1) % k]), fi);
            }
        }
        let mut hit: Option<(usize, usize, usize, usize, Vec<usize>)> = None;
        for (fi, f) in m.faces.iter().enumerate() {
            let k = f.verts.len();
            if k < 3 {
                continue;
            }
            let Some(i) = (0..k).max_by(|&x, &y| {
                let lx = (m.verts[f.verts[(x + 1) % k]] - m.verts[f.verts[x]]).len_sq();
                let ly = (m.verts[f.verts[(y + 1) % k]] - m.verts[f.verts[y]]).len_sq();
                lx.total_cmp(&ly).then(y.cmp(&x))
            }) else {
                continue;
            };
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            let (pa, pb) = (m.verts[a], m.verts[b]);
            let ab = pb - pa;
            let l2 = ab.len_sq();
            if l2 <= 1e-24 {
                continue;
            }
            // The other corners, in order from B round to A.
            let chain: Vec<usize> = (2..k).map(|j| f.verts[(i + j) % k]).collect();
            let hugs = chain.iter().all(|&c| {
                let t = ((m.verts[c] - pa).dot(ab) / l2).clamp(0.0, 1.0);
                (m.verts[c] - (pa + ab * t)).len_sq() <= 1e-4 * l2
            });
            if !hugs {
                continue;
            }
            let Some(&g) = owner.get(&(b, a)) else { continue };
            if g == fi || chain.iter().any(|c| m.faces[g].verts.contains(c)) {
                continue;
            }
            hit = Some((fi, g, a, b, chain));
            break;
        }
        let Some((fi, g, a, b, chain)) = hit else { break };
        // In `g` the edge runs B -> A; the sliver's corners go between, B -> c1 .. cm -> A.
        let gf = &mut m.faces[g];
        let k = gf.verts.len();
        let Some(p) = (0..k).find(|&j| gf.verts[j] == b && gf.verts[(j + 1) % k] == a) else { break };
        let mut nv: SmallVec<[usize; 4]> = SmallVec::with_capacity(k + chain.len());
        nv.extend(gf.verts.iter().copied().take(p + 1));
        nv.extend(chain.iter().copied());
        nv.extend(gf.verts.iter().copied().skip(p + 1));
        gf.verts = nv;
        gf.uvs.clear();
        m.faces.remove(fi);
        removed += 1;
    }
    removed
}

/// Adds to `bev` the `flat` edges that close a selected loop (every vertex of which has two
/// selected edges) whose length is mostly in `bev` already. Returns how many were added.
fn keep_mostly_sharp_loops(mesh: &PolyMesh, bev: &mut HashSet<(usize, usize)>, flat: &[(usize, usize)]) -> usize {
    let flat_set: HashSet<(usize, usize)> = flat.iter().copied().collect();
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::default();
    for &(a, b) in bev.iter().chain(flat) {
        adj.entry(a).or_default().push(b);
        adj.entry(b).or_default().push(a);
    }
    let mut seen: HashSet<usize> = HashSet::default();
    let mut add: Vec<(usize, usize)> = Vec::new();
    let mut starts: Vec<usize> = flat.iter().map(|e| e.0).collect();
    starts.sort_unstable();
    for s in starts {
        if seen.contains(&s) {
            continue;
        }
        // Follow the component; it must be one closed loop.
        let mut comp = vec![s];
        seen.insert(s);
        let mut stack = vec![s];
        let mut simple = true;
        while let Some(v) = stack.pop() {
            simple &= adj[&v].len() == 2;
            for &n in &adj[&v] {
                if seen.insert(n) {
                    comp.push(n);
                    stack.push(n);
                }
            }
        }
        if !simple {
            continue;
        }
        let (mut sharp_len, mut flat_len) = (0.0, 0.0);
        let mut loop_flat = Vec::new();
        for &v in &comp {
            for &n in &adj[&v] {
                if v < n {
                    let l = (mesh.verts[v] - mesh.verts[n]).len();
                    if flat_set.contains(&(v, n)) {
                        flat_len += l;
                        loop_flat.push((v, n));
                    } else {
                        sharp_len += l;
                    }
                }
            }
        }
        if sharp_len > flat_len {
            add.extend(loop_flat);
        }
    }
    let n = add.len();
    bev.extend(add);
    n
}

/// Whether the new bevel faces of `out` include slivers (longest edge squared over twice the
/// area above 200, a triangle 100 times longer than high) that are also narrower (area over
/// longest edge) than a twentieth of `step`, the narrowest offset over the segment count.
fn has_slivers(out: &PolyMesh, op_id: u32, step: f64) -> bool {
    (0..out.faces.len()).any(|fi| {
        let f = &out.faces[fi];
        if f.op_id != op_id || !(f.has_tag("bevel") || f.has_tag("bevel_corner")) {
            return false;
        }
        let k = f.verts.len();
        let longest = (0..k).map(|i| (out.verts[f.verts[(i + 1) % k]] - out.verts[f.verts[i]]).len_sq()).fold(0.0, f64::fmax);
        // Long against its area, and narrow against the profile's step (a long straight band of
        // many segments is long and thin too, as in Blender, and is not squeezed).
        let area = out.face_area(fi);
        longest > 400.0 * area && area * area < longest * (0.05 * step).powi(2)
    })
}

/// One offset for the whole selection (length-weighted mean of the per-edge offsets) when they
/// agree within 25%, as the curve bevel offsets each surface by one amount.
/// The edges' common offset (length-weighted mean) when they agree within 25%; with `any`, the
/// mean however they vary (a fillet's tangent length follows each edge's bend, which along a
/// shallow outline swings widely while the round should not).
fn uniform_offset(mesh: &PolyMesh, bev: &HashSet<(usize, usize)>, offs: &HashMap<(usize, usize), f64>, any: bool) -> Option<f64> {
    let (mut sum, mut len, mut lo, mut hi) = (0.0, 0.0, f64::INFINITY, 0.0f64);
    // In edge order: a sum in hash order differs in its last bits from run to run.
    let mut edges: Vec<(usize, usize)> = bev.iter().copied().collect();
    edges.sort_unstable();
    for (a, b) in edges {
        let o = *offs.get(&(a, b))?;
        let l = (mesh.verts[a] - mesh.verts[b]).len();
        sum += o * l;
        len += l;
        lo = lo.fmin(o);
        hi = hi.fmax(o);
    }
    (len > 0.0 && (any || hi <= 1.25 * lo)).then_some(sum / len)
}

type Runner<'a> = &'a dyn Fn(f64) -> Result<PolyMesh, Fail>;

/// The full width when it fits; with `clamp`, the largest fitting fraction (bisection).
fn choose_scale(opts: &BevelOptions, run: Runner<'_>, search: bool) -> Result<(f64, PolyMesh), String> {
    let first = match run(1.0) {
        Ok(m) => return Ok((1.0, m)),
        Err(Fail::Hard(m)) => return Err(format!("bevel: {m}")),
        Err(Fail::Fit(m)) if !search => return Err(format!("bevel: width {} does not fit: {m}", opts.width)),
        Err(Fail::Fit(m)) if !opts.clamp => {
            let hint = largest_fit(run, CLAMP_FLOOR)
                .ok()
                .map(|(s, _)| format!(" (largest width that fits: about {:.4}; clamp=true shrinks it automatically)", opts.width * s))
                .unwrap_or_default();
            return Err(format!("bevel: width {} does not fit: {m}{hint}", opts.width));
        }
        Err(Fail::Fit(m)) => m,
    };
    // (Under 5% of the width the clamp would be a near no-op that hides the reason: an error.
    // One that fails at 5% as well comes from the shape there rather than from the width.)
    largest_fit(run, CLAMP_FLOOR).map_err(|floor| {
        let full = if floor == first { String::new() } else { format!(" (at the full width: {first})") };
        format!("bevel: width {} does not fit this geometry, even when reduced to 5% of it, so the shape there rather than the width stops it: {floor}{full}", opts.width)
    })
}

/// Blender's `bevel_limit_offset` for an edge bevel (`geometry_collide_offset` over every edge
/// end at a bevelled vertex): the share of the width at which the first edge collapses, the
/// offset lines of its neighbours meeting on it, or where an unbevelled side edge in line with it
/// lets the band slide to the far side of the face. `offs`: each bevelled edge's offset at the
/// full width (Blender's offset specs). `f64::INFINITY` when nothing limits it.
///
/// With `clamp_blender` the corner angles are Blender's single-precision ones: where an edge's
/// neighbour in a face runs straight on from it, Blender's angle is `M_PI` rounded up, whose sine
/// is a tiny negative number instead of 0, so the offsets meet "far beyond" the edge and the limit
/// comes out near 0 (a boolean's coplanar faces split by in-line vertices: Blender then bevels
/// nothing). Otherwise the angles are exact and such corners do not limit the width.
fn blender_limit(mesh: &PolyMesh, bev: &HashSet<(usize, usize)>, offs: &HashMap<(usize, usize), f64>, opts: &BevelOptions) -> f64 {
    if opts.mode == WidthMode::Radius || opts.width <= 0.0 {
        return f64::INFINITY;
    }
    let bv: HashSet<usize> = bev.iter().flat_map(|&(a, b)| [a, b]).collect();
    let spec = |x: usize, y: usize| offs.get(&edge_key(x, y)).copied().unwrap_or(0.0);
    let p = |i: usize| mesh.verts[i];
    let single = opts.clamp_blender;
    let angle = |a: usize, b: usize, c: usize| {
        let (u, v) = ((p(a) - p(b)).normalized(), (p(c) - p(b)).normalized());
        if single {
            // Blender's `angle_normalized_v3v3`, in single precision.
            let t = if u.dot(v) >= 0.0 { 2.0 * ((u - v).len() / 2.0).fmin(1.0).fasin() } else { std::f64::consts::PI - 2.0 * ((u + v).len() / 2.0).fmin(1.0).fasin() };
            f64::from(t as f32)
        } else {
            u.dot(v).clamp(-1.0, 1.0).facos()
        }
    };
    let safe_div = |a: f64, b: f64| if b != 0.0 { a / b } else { 0.0 };
    let mut limit = f64::INFINITY;
    for f in &mesh.faces {
        let fv = &f.verts;
        let n = fv.len();
        if n < 3 {
            continue;
        }
        for i in 0..n {
            // Face loop a -> b -> c -> d; the edge end is b's half of edge b-c (Blender's `eb`).
            let (a, b, c, d) = (fv[(i + n - 1) % n], fv[i], fv[(i + 1) % n], fv[(i + 2) % n]);
            if !bv.contains(&b) {
                continue;
            }
            let (ka, kb) = (spec(a, b), spec(b, c));
            let c_bev = bv.contains(&c);
            if matches!(opts.mode, WidthMode::Percent | WidthMode::Absolute) {
                if ka > 0.0 && c_bev && spec(c, d) > 0.0 {
                    let l = if opts.mode == WidthMode::Percent {
                        50.0
                    } else {
                        let blen = (p(b) - p(c)).len();
                        if opts.width > blen / 2.0 { blen / 2.0 } else { blen }
                    };
                    limit = limit.fmin(l / opts.width);
                }
                continue;
            }
            let kc = if c_bev { spec(c, d) } else { 0.0 };
            if a == c || d == b {
                continue;
            }
            let (th1, th2) = (angle(a, b, c), angle(b, c, d));
            let blen = (p(b) - p(c)).len();
            let proj = safe_div(ka + th1.fcos() * kb, th1.fsin()) + safe_div(kc + th2.fcos() * kb, th2.fsin());
            if proj > 1e-6 && blen / proj * opts.width > 1e-6 {
                limit = limit.fmin(blen / proj);
            }
            // The slide cases: a side edge not bevelled; walk on along the face while its edges
            // run in line with this one.
            if kb > f64::from(f32::EPSILON) && (ka == 0.0 || kc == 0.0) {
                if ka == 0.0 {
                    let (mut slide, mut ext, mut j) = (0.0, std::f64::consts::PI - th1, (i + n - 1) % n);
                    slide += (p(fv[j]) - p(fv[(j + 1) % n])).len() * ext.fsin();
                    let mut steps = 0;
                    while ext < 1e-4 && steps < n {
                        j = (j + n - 1) % n;
                        ext += std::f64::consts::PI - angle(fv[j], fv[(j + 1) % n], fv[(j + 2) % n]);
                        slide += (p(fv[j]) - p(fv[(j + 1) % n])).len() * ext.fsin();
                        steps += 1;
                    }
                    limit = limit.fmin(slide / kb);
                }
                if kc == 0.0 {
                    let (mut slide, mut ext, mut j) = (0.0, std::f64::consts::PI - th2, (i + 1) % n);
                    slide += (p(fv[j]) - p(fv[(j + 1) % n])).len() * ext.fsin();
                    let mut steps = 0;
                    while ext < 1e-4 && steps < n {
                        j = (j + 1) % n;
                        ext += std::f64::consts::PI - angle(fv[(j + n - 1) % n], fv[j], fv[(j + 1) % n]);
                        slide += (p(fv[j]) - p(fv[(j + 1) % n])).len() * ext.fsin();
                        steps += 1;
                    }
                    limit = limit.fmin(slide / kb);
                }
            }
        }
    }
    limit
}

/// Blender's `vertex_collide_offset` over the bevelled vertices: the share of the width at which
/// two corner cuts meet along an edge.
fn blender_vertex_limit(mesh: &PolyMesh, vs: &[usize], opts: &BevelOptions) -> f64 {
    let sel: HashSet<usize> = vs.iter().copied().collect();
    let mut seen: HashSet<(usize, usize)> = HashSet::default();
    let mut limit = f64::INFINITY;
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            for (x, y) in [(a, b), (b, a)] {
                if !sel.contains(&x) || !seen.insert((x, y)) {
                    continue;
                }
                let kab = vertex_factor(opts, x) + if sel.contains(&y) { vertex_factor(opts, y) } else { 0.0 };
                if kab > 0.0 {
                    limit = limit.fmin((mesh.verts[x] - mesh.verts[y]).len() / kab / opts.width);
                }
            }
        }
    }
    limit
}

/// Smallest share of the width the clamp search settles for (5%).
const CLAMP_FLOOR: f64 = 0.05;
/// Smallest share of the width the rebuild-only clamp settles for before the fallbacks get the
/// full width.
const REBUILD_SHARE: f64 = 0.5;
/// Most tries one clamp search makes after the full width failed.
const CLAMP_TRIES: usize = 12;

/// The largest fitting scale (at least `floor`) and its mesh; the reason the smallest scale fails
/// when none fits.
fn largest_fit(run: Runner<'_>, floor: f64) -> Result<(f64, PolyMesh), String> {
    // Fail fast: when the smallest width the search would settle for fails as well, nothing in
    // between is tried. Then find a working scale (halving) and bisect to within 1% of the
    // limit, keeping 0.2% back from it, in a fixed number of tries.
    let tries = std::cell::Cell::new(0usize);
    let attempt = |s: f64| {
        tries.set(tries.get() + 1);
        run(s * 0.998).ok().map(|m| (s * 0.998, m))
    };
    tries.set(1);
    let mut best = match run(floor * 0.998) {
        Ok(m) => (floor * 0.998, m),
        Err(Fail::Hard(e) | Fail::Fit(e)) => return Err(e),
    };
    let (mut lo, mut hi) = (floor, 1.0f64);
    let mut s = 0.5;
    while s > floor && tries.get() < CLAMP_TRIES {
        if let Some(b) = attempt(s) {
            lo = s;
            best = b;
            break;
        }
        hi = s;
        s *= 0.5;
    }
    while hi - lo > 0.01 * hi && tries.get() < CLAMP_TRIES {
        let mid = 0.5 * (lo + hi);
        if let Some(b) = attempt(mid) {
            lo = mid;
            best = b;
        } else {
            hi = mid;
        }
    }
    Ok(best)
}

/// Per-edge offsets for the whole selection, scaled by `s`.
fn offsets_for(
    mesh: &PolyMesh,
    topo: &Topo,
    bev: &HashSet<(usize, usize)>,
    infos: &HashMap<(usize, usize), EdgeInfo>,
    opts: &BevelOptions,
    s: f64,
) -> Result<HashMap<(usize, usize), f64>, String> {
    let mut out = crate::hash::map_for(bev.len());
    for &(a, b) in bev {
        let info = infos.get(&(a, b)).ok_or_else(|| format!("edge {a}-{b} is no longer a manifold edge"))?;
        let nlen = if opts.mode == WidthMode::Percent { neighbour_len(mesh, topo, bev, a, b) } else { 0.0 };
        let o = edge_offset(opts.mode, opts.width, info.beta, nlen) * edge_factor(opts, (a, b)) * s;
        if !o.is_finite() || o <= 0.0 {
            return Err(format!("edge {a}-{b} cannot take a {} of {}", opts.mode.name(), opts.width));
        }
        out.insert((a, b), o);
    }
    Ok(out)
}

/// Vertices of the side faces that lie inside the bevel band (an unbevelled edge from a bevelled
/// vertex ends before the offset line crosses it) would be swallowed by the bevel. Merge each such
/// vertex into the bevelled vertex it hangs off (an edge collapse); the surface there is replaced
/// by the bevel anyway. Collapses that would flip a face or break manifoldness are skipped.
/// Returns true when anything changed.
fn collapse_band_vertices(
    mesh: &mut PolyMesh,
    topo: &Topo,
    bev: &HashSet<(usize, usize)>,
    offs: &HashMap<(usize, usize), f64>,
    forbidden: &mut HashSet<(usize, usize)>,
) -> bool {
    let bverts: HashSet<usize> = bev.iter().flat_map(|&(a, b)| [a, b]).collect();
    let mut sorted: Vec<usize> = bverts.iter().copied().collect();
    sorted.sort_unstable();
    let mut scratch = mesh.verts.clone();
    let mut cuts = Vec::new();
    for &v in &sorted {
        let _ = plan_vertex(mesh, topo, v, bev, offs, &mut scratch, &mut cuts);
    }
    // (bends, ratio, u, v): far vertex u inside the band of bevelled vertex v. A vertex inside the
    // bands of two bevelled vertices goes first to the one that keeps its polygons flat (a point
    // on a flat face's border moved onto the chain end on that face, not onto a chain vertex off
    // it, which would fold the face).
    let mut cands: Vec<(bool, f64, usize, usize)> = cuts
        .iter()
        .filter(|c| !bverts.contains(&c.other) && !forbidden.contains(&(c.other, c.v)))
        .filter_map(|c| {
            let len = (mesh.verts[c.other] - mesh.verts[c.v]).len();
            let ratio = c.t / len.fmax(1e-300);
            (ratio >= 0.97).then(|| (collapse_bends(mesh, topo, c.other, c.v), ratio, c.other, c.v))
        })
        .collect();
    if cands.is_empty() {
        return false;
    }
    let flat_target: HashSet<usize> = cands.iter().filter(|c| !c.0).map(|c| c.2).collect();
    cands.retain(|c| !c.0 || !flat_target.contains(&c.2));
    cands.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.2.cmp(&b.2)).then(a.3.cmp(&b.3)));
    let mut touched: HashSet<usize> = HashSet::default();
    let mut changed = false;
    for (_, _, u, v) in cands {
        if touched.contains(&u) || touched.contains(&v) {
            continue;
        }
        if touched.iter().any(|&t| topo.vcorners[u].iter().chain(&topo.vcorners[v]).any(|&(fi, _)| mesh.faces[fi].verts.contains(&t))) {
            continue;
        }
        if try_collapse(mesh, topo, u, v) {
            changed = true;
            // Faces around u and v changed: leave their vertices alone until the next round.
            for &(fi, _) in topo.vcorners[u].iter().chain(topo.vcorners[v].iter()) {
                touched.extend(mesh.faces[fi].verts.iter().copied());
            }
            touched.insert(u);
            touched.insert(v);
        } else {
            forbidden.insert((u, v));
        }
    }
    // Drop the faces the collapses emptied (indices stayed stable during the round).
    mesh.faces.retain(|f| f.verts.len() >= 3);
    changed
}

/// Whether merging `u` into `v` moves a corner of a polygon (four or more corners, without `v`)
/// off its plane by more than 3 degrees as seen from `u`.
fn collapse_bends(mesh: &PolyMesh, topo: &Topo, u: usize, v: usize) -> bool {
    let d = mesh.verts[v] - mesh.verts[u];
    let len = d.len();
    len > 0.0
        && topo.vcorners[u].iter().any(|&(fi, _)| {
            let f = &mesh.faces[fi].verts;
            f.len() >= 4 && !f.contains(&v) && topo.normals[fi].normalized().dot(d).abs() > 0.05 * len
        })
}

/// Merge vertex `u` into `v` (both ends of an edge). Faces that degenerate are left empty (removed
/// by the caller). Returns false (mesh untouched) when the result would flip or pinch a face or
/// stop being manifold.
fn try_collapse(mesh: &mut PolyMesh, topo: &Topo, u: usize, v: usize) -> bool {
    let mut faces = mesh.faces.clone();
    let mut changed: Vec<usize> = Vec::new();
    for &(fi, _) in &topo.vcorners[u] {
        let f = &mut faces[fi];
        let mut nv: SmallVec<[usize; 4]> = SmallVec::new();
        for &x in f.verts.iter() {
            let x = if x == u { v } else { x };
            if nv.last() != Some(&x) {
                nv.push(x);
            }
        }
        while nv.len() > 1 && nv.first() == nv.last() {
            nv.pop();
        }
        if nv.len() < 3 {
            f.verts.clear();
            continue;
        }
        if nv.iter().filter(|&&x| x == v).count() > 1 {
            return false;
        }
        f.verts = nv;
        f.uvs.clear();
        changed.push(fi);
    }
    let mut trial = mesh.clone();
    trial.faces = faces;
    // Faces around the merged vertex must keep their orientation.
    for &fi in &changed {
        let n = trial.face_normal(fi);
        if n.len_sq() < 0.5 || topo.normals[fi].dot(n) < 0.2 {
            return false;
        }
    }
    let mut check = trial.clone();
    check.faces.retain(|f| f.verts.len() >= 3);
    let inv = crate::invariants::MeshInvariants::compute(&check);
    if !inv.watertight || inv.non_manifold_edges > 0 || inv.non_manifold_verts > 0 || !every_vertex_has_three_faces(&check) {
        return false;
    }
    *mesh = trial;
    true
}

/// Every used vertex keeps at least two faces.
fn every_vertex_has_three_faces(mesh: &PolyMesh) -> bool {
    let mut count = vec![0u32; mesh.verts.len()];
    for f in &mesh.faces {
        for &v in f.verts.iter() {
            count[v] += 1;
        }
    }
    count.iter().all(|&c| c == 0 || c >= 2)
}

/// Merge coplanar faces across unbevelled edges that touch a bevelled vertex: such edges are
/// triangulation artefacts (a boolean or loft splits a planar facet into triangles) and long thin
/// ones cross the bevel band in ways no offset polyline can follow. Same material only; the merged
/// face keeps the first face's tags and lineage.
/// With `slide` (Loop Slide on), an edge that is the one unbevelled edge between two bevelled
/// ones at a bevelled end, at angles Blender slides along, stays: Blender slides the corner along
/// it even where its two faces are coplanar.
fn merge_coplanar_side_faces(mesh: &PolyMesh, bev: &HashSet<(usize, usize)>, slide: bool) -> PolyMesh {
    let bverts: HashSet<usize> = bev.iter().flat_map(|&(a, b)| [a, b]).collect();
    let mut out = mesh.clone();
    for _ in 0..64 {
        let topo = Topo::new(&out);
        let mut busy = vec![false; out.faces.len()];
        let mut changed = false;
        let mut keys: Vec<(usize, usize)> = topo.dir.keys().copied().filter(|&(a, b)| a < b).collect();
        keys.sort_unstable();
        keys.retain(|&(a, b)| !bev.contains(&(a, b)) && (bverts.contains(&a) || bverts.contains(&b)));
        // (Decided before any face of this pass is merged: the fans read the faces as they are.)
        if slide {
            keys.retain(|&(a, b)| ![(a, b), (b, a)].iter().any(|&(v, o)| bverts.contains(&v) && slides_along(&out, &topo, bev, v, o)));
        }
        for (a, b) in keys {
            let (Some(&(f, i)), Some(&(g, j))) = (topo.dir.get(&(a, b)), topo.dir.get(&(b, a))) else { continue };
            if f == g || busy[f] || busy[g] || out.faces[f].mat_id != out.faces[g].mat_id {
                continue;
            }
            let (nf, ng) = (topo.normals[f], topo.normals[g]);
            if nf.len_sq() < 0.5 || ng.len_sq() < 0.5 || nf.dot(ng) < 1.0 - 1e-10 {
                continue;
            }
            let fv = out.faces[f].verts.clone();
            let gv = out.faces[g].verts.clone();
            let (n, m) = (fv.len(), gv.len());
            let scale = fv.iter().chain(gv.iter()).map(|&x| (out.verts[x] - out.verts[a]).len()).fold(0.0, f64::fmax);
            if gv.iter().any(|&x| (out.verts[x] - out.verts[a]).dot(nf).abs() > 1e-9 * scale.fmax(1e-300)) {
                continue;
            }
            // f: .. a(i) b(i+1) ..; g: .. b(j) a(j+1) ..  ->  b .. a (from f), then g after a up to before b.
            let mut merged: SmallVec<[usize; 4]> = SmallVec::new();
            for s in 0..n {
                merged.push(fv[(i + 1 + s) % n]);
            }
            for s in 2..m {
                merged.push(gv[(j + s) % m]);
            }
            let uniq: HashSet<usize> = merged.iter().copied().collect();
            if uniq.len() != merged.len() || !face_ok(&out.verts, &merged, nf) {
                continue;
            }
            out.faces[f].verts = merged;
            out.faces[f].uvs.clear();
            out.faces[g].verts.clear();
            busy[f] = true;
            busy[g] = true;
            changed = true;
        }
        out.faces.retain(|f| f.verts.len() >= 3);
        if !changed {
            break;
        }
    }
    out
}

/// Whether unbevelled edge (v, o) is the only edge between two bevelled edges at `v`, at angles
/// of more than 0.1 rad from each and from straight on (Blender's `good_offset_on_edge_between`).
fn slides_along(mesh: &PolyMesh, topo: &Topo, bev: &HashSet<(usize, usize)>, v: usize, o: usize) -> bool {
    let Ok(fan) = topo.fan(mesh, v) else { return false };
    let k = fan.len();
    let Some(j) = (0..k).find(|&j| fan[j].next == o) else { return false };
    let is_bev = |i: usize| bev.contains(&edge_key(v, fan[i % k].next));
    if k < 3 || !is_bev(j + k - 1) || !is_bev(j + 1) {
        return false;
    }
    let p = mesh.verts[v];
    let dir = |i: usize| (mesh.verts[fan[i % k].next] - p).normalized();
    let ok = |a: Vec3, b: Vec3| {
        let t = a.dot(b).clamp(-1.0, 1.0).facos();
        t > 0.1 && t < PI - 0.1
    };
    ok(dir(j + k - 1), dir(j)) && ok(dir(j), dir(j + 1))
}

/// Shortest unbevelled edge next to edge (a, b) in the fans at both ends (or the edge itself).
/// `mode="percent"` as in Blender: on each side of a bevelled edge the offset is `pct` percent
/// of the length of the face's other edge at the edge's end (the edge the boundary slides
/// along), averaged over the two ends.
fn leg_lines(mesh: &PolyMesh, topo: &Topo, bev: &HashSet<(usize, usize)>, amount: f64, opts: &BevelOptions) -> Option<SideLines> {
    let percent = match opts.mode {
        WidthMode::Percent => true,
        WidthMode::Absolute => false,
        _ => return None,
    };
    let mut out = crate::hash::map_for(bev.len() * 2);
    for &(a, b) in bev {
        let key = edge_key(a, b);
        let amount = amount * edge_factor(opts, key);
        for (u, w) in [(a, b), (b, a)] {
            let Some(&(f, iu)) = topo.dir.get(&(u, w)) else { continue };
            let fv = &mesh.faces[f].verts;
            let k = fv.len();
            // In face f: ... p -> u -> w -> q ...; the new edge runs through the points `amount`
            // along u -> p and w -> q (or that percentage of their lengths).
            let (p, q) = (fv[(iu + k - 1) % k], fv[(iu + 2) % k]);
            let leg = |from: usize, to: usize| {
                let d = mesh.verts[to] - mesh.verts[from];
                let t = if percent { amount * 0.01 * d.len() } else { amount };
                mesh.verts[from] + d.normalized() * t
            };
            let (pu, pw) = (leg(u, p), leg(w, q));
            out.insert((key, f), if u == key.0 { [pu, pw] } else { [pw, pu] });
        }
    }
    Some(out)
}

fn neighbour_len(mesh: &PolyMesh, topo: &Topo, bev: &HashSet<(usize, usize)>, a: usize, b: usize) -> f64 {
    let mut best = f64::INFINITY;
    for (v, o) in [(a, b), (b, a)] {
        let Ok(fan) = topo.fan(mesh, v) else { continue };
        let k = fan.len();
        if let Some(j) = (0..k).find(|&j| fan[j].next == o) {
            for jj in [(j + 1) % k, (j + k - 1) % k] {
                let n = fan[jj].next;
                if !bev.contains(&edge_key(v, n)) {
                    best = best.fmin((mesh.verts[n] - mesh.verts[v]).len());
                }
            }
        }
    }
    if best.is_finite() { best } else { (mesh.verts[a] - mesh.verts[b]).len() }
}

#[cfg(test)]
mod local_check_tests {
    use super::*;
    use crate::primitives::make_box;

    #[test]
    fn changed_faces_are_tested_against_every_face_of_the_part() {
        // A 2-cube with a small box (unchanged) poking up through its top: the top crosses it.
        let mut m = make_box(2.0, 2.0, 2.0, 1);
        let small = make_box(0.5, 0.5, 0.5, 1);
        let base = m.verts.len();
        for &p in &small.verts {
            m.add_vert(p + Vec3::new(0.0, 0.0, 1.0));
        }
        for f in &small.faces {
            let vs: Vec<usize> = f.verts.iter().map(|&v| v + base).collect();
            m.add_face(vs, 1, None);
        }
        let n = m.faces.len();
        // (The big box's six faces come first.)
        let only = |pick: &dyn Fn(Vec3) -> bool| -> Vec<bool> { (0..n).map(|f| f < 6 && pick(m.face_normal(f))).collect() };
        // Only the big box's top changed: it is still tested against the small box's faces.
        assert!(crosses_where_changed(&m, &only(&|nrm| nrm.z > 0.9)));
        // Only its bottom changed: nothing crosses that (the old crossing is not this edit's).
        assert!(!crosses_where_changed(&m, &only(&|nrm| nrm.z < -0.9)));
    }
}
