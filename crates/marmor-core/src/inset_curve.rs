//! Region inset by imprinting the offset border curve.
//!
//! The border loops of the selected region are offset `amount` into the region as polylines
//! (corner points from the unfolded faces around each border vertex, mitred; offset edges that
//! turn inside out are dropped, as in a polygon offset). A thin closed "ring" tool is swept along
//! each loop: its inner wall stands on the offset curve along the surface normals, its outer wall
//! just outside the border, top and bottom a little above and below the surface. The exact knife
//! kernel then splits the region's faces where the inner wall crosses them, so the new border
//! follows the surface through any tessellation (short edges, slivers, creases): the width is
//! limited only by the region itself, not by the edges the border crosses. The fragments inside
//! the tool are the rim, the rest the inner region.
//!
//! The kernel runs on the region alone, closed with a temporary skin below it (a copy pushed
//! inwards plus side walls), so the tool never touches the rest of the part.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};
use std::collections::BTreeMap;

pub(crate) struct CurveInset {
    pub mesh: PolyMesh,
    /// The inner faces (to move by the depth).
    pub inner: Vec<usize>,
    /// The offset curves (closed polylines) the new border follows.
    pub curves: Vec<Vec<Vec3>>,
    /// Per border loop, in order: each border vertex and the vertex on the inner curve its spoke
    /// runs to (empty when some spoke end was not found).
    pub spokes: Vec<Vec<(usize, usize)>>,
    /// The part the inset was built on (the input with hair-short border steps folded away),
    /// and its selected faces.
    pub base: PolyMesh,
    pub sel: HashSet<usize>,
}

const TMP: &str = "__inset_tmp";
const REG: &str = "__inset_region";
const RING: &str = "__inset_ring";

/// Cut points on the region's own border edges (the ring's slab grazing the border where the
/// region folds) are not on the faces outside the region: put them there too, in order along the
/// edge, so the part stays closed. `out`'s faces before `first` are the outside ones, vertices from
/// `n_orig` on are new.
fn heal_border_points(out: &mut PolyMesh, first: usize, n_orig: usize) {
    let mut dirs: HashSet<(usize, usize)> = crate::hash::set_for(out.faces.len() * 4);
    for f in &out.faces {
        let k = f.verts.len();
        for i in 0..k {
            dirs.insert((f.verts[i], f.verts[(i + 1) % k]));
        }
    }
    // New points at the end of an open edge of the region.
    let mut loose: Vec<usize> = Vec::new();
    for f in &out.faces[first..] {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if !dirs.contains(&(b, a)) {
                loose.extend([a, b].into_iter().filter(|&v| v >= n_orig));
            }
        }
    }
    if loose.is_empty() {
        return;
    }
    loose.sort_unstable();
    loose.dedup();
    for fi in 0..first {
        let fv = out.faces[fi].verts.clone();
        let k = fv.len();
        let uvs = out.faces[fi].uvs.clone();
        let has_uv = uvs.len() == k;
        let mut nv: SmallVec<[usize; 4]> = SmallVec::new();
        let mut nuv: Vec<[f32; 2]> = Vec::new();
        let mut grew = false;
        for i in 0..k {
            let (u, v) = (fv[i], fv[(i + 1) % k]);
            nv.push(u);
            if has_uv {
                nuv.push(uvs[i]);
            }
            if dirs.contains(&(v, u)) {
                continue;
            }
            let (pu, pv) = (out.verts[u], out.verts[v]);
            let e = pv - pu;
            let l2 = e.len_sq();
            if l2 <= 0.0 {
                continue;
            }
            // On the edge (to rounding).
            let mut on: Vec<(f64, usize)> = loose
                .iter()
                .filter_map(|&w| {
                    let t = (out.verts[w] - pu).dot(e) / l2;
                    let off2 = (out.verts[w] - (pu + e * t)).len_sq();
                    (t > 0.0 && t < 1.0 && off2 <= 1e-12 * l2).then_some((t, w))
                })
                .collect();
            on.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (t, w) in on {
                nv.push(w);
                if has_uv {
                    let (a, b) = (uvs[i], uvs[(i + 1) % k]);
                    let t = t as f32;
                    nuv.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                }
                grew = true;
            }
        }
        if grew {
            out.faces[fi].verts = nv.into_iter().collect();
            out.faces[fi].uvs = nuv;
        }
    }
}

/// Where the region folds sharply inside the rim (a sunk panel's wall turning a corner), the
/// ring's slab cannot hold the surface and its top or bottom slices off a crumb of the rim, which
/// then counts as inner. A true inner piece meets the rim along the offset curve (the ring's inner
/// wall) or reaches the faces outside the region past a fixed border; a crumb meets it elsewhere,
/// or touches the border that moves (`moving`, where the ring runs all along). Crumbs become rim.
/// `out`'s faces from `first` on are the cut region, `inner` lists the inner ones. Returns how many
/// faces changed.
fn claim_crumbs(out: &mut PolyMesh, first: usize, inner: &mut Vec<usize>, curves: &[&[Vec3]], moving: &[(Vec3, Vec3)], amount: f64) -> usize {
    let nf = out.faces.len();
    let is_inner: Vec<bool> = {
        let mut v = vec![false; nf];
        for &f in inner.iter() {
            v[f] = true;
        }
        v
    };
    let mut owner: HashMap<(usize, usize), usize> = crate::hash::map_for(nf * 4);
    for (fi, f) in out.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let near_curve = |p: Vec3| {
        let tol2 = (0.25 * amount) * (0.25 * amount);
        curves.iter().any(|c| (0..c.len()).any(|q| seg_seg_dist2(p, p, c[q], c[(q + 1) % c.len()]) <= tol2))
    };
    let mut comp = vec![usize::MAX; nf];
    let mut flips: Vec<usize> = Vec::new();
    for &s in inner.iter() {
        if comp[s] != usize::MAX {
            continue;
        }
        let mut faces = vec![s];
        comp[s] = s;
        let (mut outside, mut on_moving, mut on_curve, mut off_curve) = (false, false, 0usize, 0usize);
        let mut seen_pts: HashSet<usize> = HashSet::default();
        let mut q = 0;
        while q < faces.len() {
            let f = faces[q];
            q += 1;
            let k = out.faces[f].verts.len();
            for i in 0..k {
                let (a, b) = (out.faces[f].verts[i], out.faces[f].verts[(i + 1) % k]);
                let Some(&g) = owner.get(&(b, a)) else { continue };
                if g < first {
                    // Along the border that moves, the ring runs everywhere: an inner piece there
                    // is a crumb. Elsewhere (a fixed border) it reaches the rest of the part.
                    let mid = (out.verts[a] + out.verts[b]) * 0.5;
                    let tol2 = (1e-6 * amount) * (1e-6 * amount);
                    if moving.iter().any(|&(p, q)| seg_seg_dist2(mid, mid, p, q) <= tol2) {
                        on_moving = true;
                    } else {
                        outside = true;
                    }
                } else if is_inner[g] {
                    if comp[g] == usize::MAX {
                        comp[g] = s;
                        faces.push(g);
                    }
                } else {
                    for v in [a, b] {
                        if seen_pts.insert(v) {
                            if near_curve(out.verts[v]) {
                                on_curve += 1;
                            } else {
                                off_curve += 1;
                            }
                        }
                    }
                }
            }
        }
        if on_moving || (!outside && off_curve > on_curve) {
            flips.extend(faces);
        }
    }
    if flips.is_empty() {
        return 0;
    }
    let flip: HashSet<usize> = flips.iter().copied().collect();
    for &f in &flips {
        let face = &mut out.faces[f];
        face.tags.clear();
        face.add_tag("rim");
    }
    inner.retain(|f| !flip.contains(f));
    flips.len()
}

/// Exact position key (signed zeros folded together).
fn key(p: Vec3) -> (u64, u64, u64) {
    ((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits())
}

/// Squared distance between segments p0-p1 and q0-q1.
fn seg_seg_dist2(p0: Vec3, p1: Vec3, q0: Vec3, q1: Vec3) -> f64 {
    let (d1, d2, r) = (p1 - p0, q1 - q0, p0 - q0);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let (s, t);
    if a <= 1e-300 && e <= 1e-300 {
        return r.len_sq();
    }
    if a <= 1e-300 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(r);
        if e <= 1e-300 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let den = a * e - b * b;
            let mut s0 = if den > 1e-300 { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    ((p0 + d1 * s) - (q0 + d2 * t)).len_sq()
}

/// Inset the selected faces `sel` of the closed `mesh` by `amount` (no depth). Errors starting
/// with "region" mean the region itself is too small or narrow for the amount.
pub(crate) fn inset_by_curve(mesh: &PolyMesh, sel: &HashSet<usize>, amount: f64, fair: bool, op_id: u32) -> Result<CurveInset, String> {
    // An outline imprinted across a tessellation leaves border steps a hair long where it passes
    // an edge right beside one of its corners; each would become a sliver of the rim.
    let cleaned = clean_border(mesh, sel, 0.25 * amount, 0.02 * amount);
    let (base, s) = match &cleaned {
        Some((b, s)) => (b, s),
        None => (mesh, sel),
    };
    let wrap = |ci: CurveInset| match &cleaned {
        Some((b, s)) => CurveInset { base: b.clone(), sel: s.clone(), ..ci },
        None => ci,
    };
    match inset_on(base, s, amount, fair, None, false, Ring::USUAL, op_id) {
        Ok(ci) => Ok(wrap(ci)),
        // Border steps a hair long that could not be folded away (their ends sit on creases) can
        // still tangle the cut: retry robustly (hair steps of the offset curve merged, the tool's
        // normals smoothed along the border, its outer wall squared off, a rigid skin).
        Err(e) => inset_on(base, s, amount, fair, None, true, Ring::USUAL, op_id).map(wrap).map_err(|_| e),
    }
}

/// Offset only the border loops of `sel` made of edges in `along` (edge keys) by `amount` into
/// the region; its other border loops stay as they are (the region is a neighbourhood of the
/// edges, cut out of a larger surface). The border is not cleaned, the new curve is.
pub(crate) fn inset_along(mesh: &PolyMesh, sel: &HashSet<usize>, amount: f64, along: &HashSet<(usize, usize)>, op_id: u32) -> Result<CurveInset, String> {
    // Retried robustly as the full inset is (see `inset_by_curve`).
    let first = inset_on(mesh, sel, amount, false, Some(along), false, Ring::USUAL, op_id).or_else(|e| inset_on(mesh, sel, amount, false, Some(along), true, Ring::USUAL, op_id).map_err(|_| e));
    match first {
        // The exact cut could not be made: the cutting ring folds over itself (its outer wall
        // turning sharply between two border points a hair apart, where the border crosses a
        // facet edge of a curved part) or one of its edges runs through a point of the part.
        // Its outer wall and its height are free (the ring meets the surface along the offset
        // curve whatever they are): smooth the wall, then try other heights.
        Err(e) if e.contains("could not cut the part cleanly") => {
            for height in RING_HEIGHTS {
                if let Ok(ci) = inset_on(mesh, sel, amount, false, Some(along), false, Ring { height, smooth: true }, op_id) {
                    return Ok(ci);
                }
            }
            Err(e)
        }
        r => r,
    }
}

/// Heights of the cutting ring (shares of the inset amount) the curve bevel tries when the exact
/// cut fails with the usual ring.
const RING_HEIGHTS: [f64; 4] = [1.0, 0.55, 1.7, 0.3];

/// The shape of the cutting ring.
#[derive(Clone, Copy)]
struct Ring {
    /// Half-height of the ring (and depth of the temporary skin, over 3) as a share of the amount.
    height: f64,
    /// The outer wall's normals averaged along the border, as the robust inset does.
    smooth: bool,
}

impl Ring {
    const USUAL: Ring = Ring { height: 1.0, smooth: false };
}

/// `robust`: offset-curve steps under 2% of `amount` are merged into their neighbours, and the
/// temporary skin is the region moved rigidly along its mean normal where the region allows it
/// (vertex normals that turn sharply across hair-short steps fold a skin pushed along them).
/// `ring`: the cutting ring's shape.
#[expect(clippy::too_many_arguments, reason = "internal step of the curve inset; the arguments are its own settings")]
fn inset_on(
    mesh: &PolyMesh,
    sel: &HashSet<usize>,
    amount: f64,
    fair: bool,
    along: Option<&HashSet<(usize, usize)>>,
    robust: bool,
    ring: Ring,
    op_id: u32,
) -> Result<CurveInset, String> {
    let mut sorted: Vec<usize> = sel.iter().copied().collect();
    sorted.sort_unstable();
    // Directed border edges (region on the left) and their face.
    let mut dir_face: HashMap<(usize, usize), usize> = crate::hash::map_for(mesh.faces.len() * 4);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            dir_face.insert((f.verts[i], f.verts[(i + 1) % n]), fi);
        }
    }
    let mut next: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for &f in &sorted {
        let fv = &mesh.faces[f].verts;
        let n = fv.len();
        for i in 0..n {
            let (a, b) = (fv[i], fv[(i + 1) % n]);
            let twin = dir_face.get(&(b, a)).copied().ok_or("the part is not closed")?;
            if !sel.contains(&twin) && next.insert(a, (b, f)).is_some() {
                return Err("the selection touches itself at a vertex".into());
            }
        }
    }
    if next.is_empty() {
        return Err("the selection has no border".into());
    }
    let mut loops: Vec<Vec<usize>> = Vec::new();
    let mut seen: HashSet<usize> = HashSet::default();
    for &s in next.keys() {
        if seen.contains(&s) {
            continue;
        }
        let mut lp = vec![s];
        seen.insert(s);
        let mut cur = next[&s].0;
        while cur != s {
            if !seen.insert(cur) {
                return Err("the selection border is not a set of simple loops".into());
            }
            lp.push(cur);
            cur = next.get(&cur).ok_or("open selection border")?.0;
        }
        loops.push(lp);
    }
    // With `along`, only the loops of those edges move; the others are fixed.
    let mut fixed: Vec<Vec<usize>> = Vec::new();
    if let Some(along) = along {
        let mut moving = Vec::new();
        for lp in loops {
            let m = lp.len();
            let hits = (0..m).filter(|&i| along.contains(&crate::mesh::edge_key(lp[i], lp[(i + 1) % m]))).count();
            if hits == m {
                moving.push(lp);
            } else if hits == 0 {
                fixed.push(lp);
            } else {
                return Err("region: a border loop is only partly bevelled".into());
            }
        }
        if moving.is_empty() {
            return Err("region: no border loop to offset".into());
        }
        loops = moving;
    }
    let only: Option<HashSet<usize>> = along.map(|_| loops.iter().flatten().copied().collect());
    let corners = crate::bevel::inset_corner_points(mesh, sel, amount, only.as_ref())?;
    // Angle-weighted vertex normals over the region.
    let mut vn: HashMap<usize, Vec3> = HashMap::default();
    for &f in &sorted {
        let n = mesh.face_normal(f);
        let fv = &mesh.faces[f].verts;
        let k = fv.len();
        for i in 0..k {
            let p = mesh.verts[fv[i]];
            let a = (mesh.verts[fv[(i + 1) % k]] - p).normalized();
            let b = (mesh.verts[fv[(i + k - 1) % k]] - p).normalized();
            *vn.entry(fv[i]).or_insert(Vec3::new(0.0, 0.0, 0.0)) += n * a.dot(b).clamp(-1.0, 1.0).facos();
        }
    }
    for v in vn.values_mut() {
        *v = v.normalized();
    }
    let h = amount;
    let hr = amount * ring.height;
    let delta = 0.25 * amount;
    let mut region_only = mesh.clone();
    region_only.faces = sorted.iter().map(|&f| mesh.faces[f].clone()).collect();
    let bvh = crate::bvh::TriBvh::build(&region_only);

    // Offset curves.
    struct LoopCurve {
        c: Vec<Vec3>,
        nc: Vec<Vec3>,
        /// Surface normal at each border vertex (for the tool's outer wall).
        nb: Vec<Vec3>,
        map: Vec<usize>,
    }
    let mut curves: Vec<LoopCurve> = Vec::with_capacity(loops.len());
    for lp in &loops {
        let m = lp.len();
        let b: Vec<Vec3> = lp.iter().map(|&v| mesh.verts[v]).collect();
        let d: Vec<Vec3> = (0..m).map(|i| (b[(i + 1) % m] - b[i]).normalized()).collect();
        let fnrm: Vec<Vec3> = (0..m).map(|i| mesh.face_normal(next[&lp[i]].1)).collect();
        let o: Vec<Vec3> = (0..m).map(|i| b[i] + fnrm[i].cross(d[i]).normalized() * amount).collect();
        let corner = |j: usize, k: usize| -> Result<Vec3, String> {
            if k == (j + 1) % m {
                return corners.get(&lp[k]).copied().ok_or_else(|| format!("no corner point at vertex {}", lp[k]));
            }
            let nn = (fnrm[j] + fnrm[k]).normalized();
            if nn.len_sq() < 0.5 {
                return Err("region: the border folds back on itself".into());
            }
            let pj = |v: Vec3| v - nn * v.dot(nn);
            let (dj, dk) = (pj(d[j]).normalized(), pj(d[k]).normalized());
            let w = nn.cross(dj);
            let r = pj(o[k] - o[j]);
            let dkw = dk.dot(w);
            // (Nearly) parallel edges either side of a dropped hair step: their offset lines
            // (nearly) coincide and the mitre runs off, so meet halfway.
            if dkw.abs() < 1e-3 && dk.dot(dj) > 0.0 && r.dot(w).abs() <= 0.05 * amount {
                let on_j = o[j] + dj * r.dot(dj);
                return Ok((on_j + o[k]) * 0.5);
            }
            if dkw.abs() < 1e-9 {
                return Err("region: the border is too narrow here for this amount".into());
            }
            let t = -r.dot(w) / dkw;
            let s = r.dot(dj) + t * dk.dot(dj);
            Ok(o[j] + dj * s)
        };
        let mut kept: Vec<usize> = (0..m).collect();
        let min_len = if robust { 0.02 * amount } else { 1e-9 * amount };
        let pts = loop {
            let n = kept.len();
            if n < 3 {
                return Err(format!("region: the selected region is too small for an inset of {amount}"));
            }
            let pts: Vec<Vec3> = (0..n).map(|q| corner(kept[(q + n - 1) % n], kept[q])).collect::<Result<_, _>>()?;
            let mut worst: Option<(f64, usize)> = None;
            for q in 0..n {
                let len = (pts[(q + 1) % n] - pts[q]).dot(d[kept[q]]);
                if len <= min_len && worst.is_none_or(|w| len < w.0) {
                    worst = Some((len, q));
                }
            }
            match worst {
                None => break pts,
                Some((_, q)) => {
                    kept.remove(q);
                }
            }
        };
        // Border vertex i -> curve point: the start of the first kept edge at or after edge i.
        let map: Vec<usize> = (0..m).map(|i| kept.iter().position(|&e| e >= i).unwrap_or(0)).collect();
        // Surface normal at each curve point: the region's vertex normals blended over the face
        // nearest to it (smooth along the curve, so the tool's walls do not twist).
        // Robust: the border's vertex normals averaged along the loop over an arc of `h` either
        // way (tent weights), so normals that turn across hair steps do not tilt the walls apart.
        let nb: Vec<Vec3> = if robust || ring.smooth {
            let mut s_at = vec![0.0; m + 1];
            for i in 0..m {
                s_at[i + 1] = s_at[i] + (b[(i + 1) % m] - b[i]).len();
            }
            let total = s_at[m];
            (0..m)
                .map(|i| {
                    let mut acc = vn[&lp[i]];
                    for dir in [1usize, m - 1] {
                        let mut j = i;
                        loop {
                            j = (j + dir) % m;
                            if j == i {
                                break;
                            }
                            let mut ds = (s_at[j] - s_at[i]).abs();
                            ds = ds.fmin(total - ds);
                            if ds >= h {
                                break;
                            }
                            acc += vn[&lp[j]] * (1.0 - ds / h);
                        }
                    }
                    acc.normalized()
                })
                .collect()
        } else {
            lp.iter().map(|v| vn[v]).collect()
        };
        let nc: Vec<Vec3> = if robust {
            kept.iter().map(|&i| nb[i]).collect()
        } else {
            pts.iter()
                .map(|&c| {
                    let Some(hit) = bvh.closest_point(c) else { return Vec3::new(0.0, 0.0, 0.0) };
                    let fv = &mesh.faces[sorted[hit.face_idx]].verts;
                    let mut s = Vec3::new(0.0, 0.0, 0.0);
                    for &v in fv {
                        s += vn[&v] * (1.0 / ((mesh.verts[v] - hit.point).len() + 1e-12 * amount));
                    }
                    s.normalized()
                })
                .collect()
        };
        if nc.iter().chain(&nb).any(|v| v.len_sq() < 0.5) {
            return Err("region: the border normals cancel out".into());
        }
        curves.push(LoopCurve { c: pts, nc, nb, map });
    }
    // The offset curves must keep clear of each other (else the region is too narrow).
    let segs: Vec<(Vec3, Vec3, usize, usize)> = curves
        .iter()
        .enumerate()
        .flat_map(|(li, lc)| (0..lc.c.len()).map(move |q| (lc.c[q], lc.c[(q + 1) % lc.c.len()], li, q)))
        .collect();
    let min_gap2 = (1e-3 * amount) * (1e-3 * amount);
    // Arc position of each curve point, and the closest approach of curve stretches far apart
    // along the curves (or on different curves): whether its points may move a little.
    let arc: Vec<Vec<f64>> = curves
        .iter()
        .map(|lc| {
            let n = lc.c.len();
            let mut a = vec![0.0; n + 1];
            for q in 0..n {
                a[q + 1] = a[q] + (lc.c[(q + 1) % n] - lc.c[q]).len();
            }
            a
        })
        .collect();
    let mut closest2 = f64::INFINITY;
    for x in 0..segs.len() {
        for y in (x + 1)..segs.len() {
            let (p0, p1, la, qa) = segs[x];
            let (q0, q1, lb, qb) = segs[y];
            let mut far = la != lb;
            if la == lb {
                let n = curves[la].c.len();
                if (qa + 1) % n == qb || (qb + 1) % n == qa {
                    continue;
                }
                let total = arc[la][n];
                let d = (arc[la][qa] - arc[la][qb]).abs();
                far = d.fmin(total - d) > (4.0 * amount).fmax(0.1 * total);
            }
            let d2 = seg_seg_dist2(p0, p1, q0, q1);
            if far {
                closest2 = closest2.fmin(d2);
            }
            if d2 < min_gap2 {
                return Err(format!("region: the inset border of {amount} meets itself (the region is too narrow)"));
            }
        }
    }
    // ... and of the fixed border loops.
    let margin2 = (0.05 * amount) * (0.05 * amount);
    for lp in &fixed {
        let m = lp.len();
        for i in 0..m {
            let (q0, q1) = (mesh.verts[lp[i]], mesh.verts[lp[(i + 1) % m]]);
            if segs.iter().any(|&(p0, p1, _, _)| seg_seg_dist2(p0, p1, q0, q1) < margin2) {
                return Err("region: the offset curve leaves the region".into());
            }
        }
    }

    // The ring tool.
    let mut tool = mesh.clone();
    tool.verts.clear();
    tool.faces.clear();
    for (lp, lc) in loops.iter().zip(&curves) {
        let base = tool.verts.len();
        for (q, &c) in lc.c.iter().enumerate() {
            tool.verts.push(c - lc.nc[q] * hr);
            tool.verts.push(c + lc.nc[q] * hr);
        }
        let bbase = tool.verts.len();
        let m = lp.len();
        for (i, &v) in lp.iter().enumerate() {
            let p = mesh.verts[v];
            let n = lc.nb[i];
            let mut t = p - lc.c[lc.map[i]];
            if robust || ring.smooth {
                // Square off the border (its edges' outward normals, weighted by their length, so
                // a hair step counts for nothing): the outer wall then never runs backwards.
                let (w, u) = (lp[(i + m - 1) % m], lp[(i + 1) % m]);
                let out_of = |a: usize, b: usize| {
                    let e = mesh.verts[b] - mesh.verts[a];
                    e.cross(mesh.face_normal(next[&a].1).normalized())
                };
                let s = out_of(w, v) + out_of(v, u);
                if (s - n * s.dot(n)).len_sq() > 1e-24 {
                    t = s;
                }
            }
            t = (t - n * t.dot(n)).normalized();
            if t.len_sq() < 0.5 {
                return Err("region: a border point has no outward direction".into());
            }
            let bp = p + t * delta;
            tool.verts.push(bp - n * hr);
            tool.verts.push(bp + n * hr);
        }
        let section = |i: usize| -> [usize; 4] {
            let q = lc.map[i];
            [base + 2 * q, base + 2 * q + 1, bbase + 2 * i + 1, bbase + 2 * i]
        };
        for i in 0..m {
            let (s0, s1) = (section(i), section((i + 1) % m));
            for k in 0..4 {
                let raw = [s0[k], s0[(k + 1) % 4], s1[(k + 1) % 4], s1[k]];
                let mut poly: SmallVec<[usize; 4]> = SmallVec::new();
                for &x in &raw {
                    if poly.last() != Some(&x) {
                        poly.push(x);
                    }
                }
                while poly.len() > 1 && poly.first() == poly.last() {
                    poly.pop();
                }
                if poly.len() >= 3 {
                    tool.add_face(poly, op_id, None);
                }
            }
        }
    }
    tool.ensure_outward_winding();
    let tinv = crate::invariants::MeshInvariants::compute(&tool);
    if !tinv.watertight || tinv.non_manifold_edges > 0 {
        return Err("could not build the cutting ring".into());
    }

    // The region, closed with a temporary skin below it.
    let mut rv: Vec<usize> = sorted.iter().flat_map(|&f| mesh.faces[f].verts.iter().copied()).collect();
    rv.sort_unstable();
    rv.dedup();
    let amap: HashMap<usize, usize> = rv.iter().enumerate().map(|(i, &v)| (v, i)).collect();
    let nr = rv.len();
    let mut a = mesh.clone();
    a.verts = rv.iter().map(|&v| mesh.verts[v]).collect();
    // A region that is a height field over its mean normal (every face within 60 degrees of it)
    // can be closed by a rigid copy, which never folds.
    let rigid = robust
        .then(|| {
            let mut s = Vec3::new(0.0, 0.0, 0.0);
            for &f in &sorted {
                s += mesh.face_normal(f).normalized() * mesh.face_area(f);
            }
            let d = s.normalized();
            sorted.iter().all(|&f| mesh.face_area(f) <= 0.0 || mesh.face_normal(f).normalized().dot(d) > 0.5).then_some(d)
        })
        .flatten()
        .filter(|d| d.len_sq() > 0.5);
    match rigid {
        Some(d) => a.verts.extend(rv.iter().map(|&v| mesh.verts[v] - d * (3.0 * hr))),
        None => a.verts.extend(rv.iter().map(|&v| mesh.verts[v] - vn[&v] * (3.0 * hr))),
    }
    a.faces.clear();
    for &f in &sorted {
        let mut nf = mesh.faces[f].clone();
        nf.verts = nf.verts.iter().map(|v| amap[v]).collect();
        nf.add_tag(REG);
        a.faces.push(nf);
    }
    let nreg = a.faces.len();
    for &f in &sorted {
        let poly: SmallVec<[usize; 4]> = mesh.faces[f].verts.iter().rev().map(|v| amap[v] + nr).collect();
        a.add_face(poly, op_id, Some(TMP));
    }
    for (&av, &(bv, _)) in &next {
        let (x, y) = (amap[&av], amap[&bv]);
        a.add_face(SmallVec::from_slice(&[y, x, x + nr, y + nr]), op_id, Some(TMP));
    }
    let classify = |arr: &crate::knife::Arrangement| -> Vec<u8> {
        (0..arr.frags.len())
            .map(|fi| {
                let src = arr.tri_face[arr.frag_tri[fi] as usize] as usize;
                if src < nreg {
                    arr.frag_class[fi].min(1)
                } else {
                    0
                }
            })
            .collect()
    };
    let cut = crate::knife::imprint_classified(&a, &tool, &classify, RING, op_id)?;

    // Put the cut region back into the part.
    let orig: HashMap<(u64, u64, u64), usize> = rv.iter().map(|&v| (key(mesh.verts[v]), v)).collect();
    let mut out = mesh.clone();
    out.faces = mesh.faces.iter().enumerate().filter(|(f, _)| !sel.contains(f)).map(|(_, f)| f.clone()).collect();
    // Points the cut left twice at one position become one vertex.
    let mut fresh: HashMap<(u64, u64, u64), usize> = HashMap::default();
    let mut inner = Vec::new();
    let mut rims = 0usize;
    for f in &cut.faces {
        if !f.has_tag(REG) {
            continue;
        }
        let mut nf = f.clone();
        nf.verts = f
            .verts
            .iter()
            .map(|&v| {
                let p = cut.verts[v];
                if let Some(&o) = orig.get(&key(p)) {
                    return o;
                }
                *fresh.entry(key(p)).or_insert_with(|| {
                    out.verts.push(p);
                    out.verts.len() - 1
                })
            })
            .collect();
        nf.verts.dedup();
        while nf.verts.len() > 1 && nf.verts.first() == nf.verts.last() {
            nf.verts.pop();
        }
        if nf.verts.len() < 3 {
            continue;
        }
        nf.tags.retain(|t| t != REG);
        nf.uvs.clear();
        // Every face of the cut region is this operation's (the knife keeps a face it found
        // whole under its old id, and whether it splits one can vary from run to run).
        nf.op_id = op_id;
        if nf.has_tag(RING) {
            nf.tags.clear();
            nf.add_tag("rim");
            rims += 1;
        } else {
            nf.add_tag("inner");
            inner.push(out.faces.len());
        }
        out.faces.push(nf);
    }
    let first_region = mesh.faces.len() - sel.len();
    heal_border_points(&mut out, first_region, mesh.verts.len());
    let moving: Vec<(Vec3, Vec3)> = loops.iter().flat_map(|lp| (0..lp.len()).map(|i| (mesh.verts[lp[i]], mesh.verts[lp[(i + 1) % lp.len()]]))).collect();
    rims += claim_crumbs(&mut out, first_region, &mut inner, &curves.iter().map(|lc| lc.c.as_slice()).collect::<Vec<_>>(), &moving, amount);
    // The cut can leave two points a hair apart along the curve; their sliver folds once the
    // region moves.
    if let Some(m) = crate::bevel::merge_close_new_verts(&out, mesh.verts.len(), first_region, 1e-4 * amount) {
        out = m;
        inner = (first_region..out.faces.len()).filter(|&f| out.faces[f].has_tag("inner")).collect();
        rims = (first_region..out.faces.len()).filter(|&f| !out.faces[f].has_tag("inner")).count();
    }
    if rims == 0 || inner.is_empty() {
        return Err(format!("region: an inset of {amount} leaves no inner region"));
    }
    // Spoke ends: the cut's vertex on each curve point (where the tool's section stands).
    let curve_verts: Vec<usize> = {
        let in_inner: HashSet<usize> = inner.iter().flat_map(|&f| out.faces[f].verts.iter().copied()).collect();
        let mut v: Vec<usize> = (first_region..out.faces.len())
            .filter(|&f| !out.faces[f].has_tag("inner"))
            .flat_map(|f| out.faces[f].verts.iter().copied())
            .filter(|v| in_inner.contains(v))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let mut ends: Vec<Vec<Option<usize>>> = curves
        .iter()
        .map(|lc| {
            lc.c.iter()
                .zip(&lc.nc)
                .map(|(&c, &n)| {
                    curve_verts
                        .iter()
                        .copied()
                        .map(|v| {
                            let r = out.verts[v] - c;
                            ((r - n * r.dot(n)).len(), r.dot(n).abs(), v)
                        })
                        .filter(|x| x.0 <= 1e-4 * amount && x.1 <= h)
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|x| x.2)
                })
                .collect()
        })
        .collect();
    // Where the curve crossed an edge of the tessellation right beside one of its own points, the
    // two points are a hair apart; fold the free one onto the other, so the rim does not fan out
    // into slivers there. A region that moves may bend anywhere; one that stays (the faces beside
    // a bevel) only by a hair, or it would no longer be the part's surface. Where the curve keeps
    // well clear of itself, hair steps fold beside sharp turns and across creases too (a crumb of
    // the surface tilts by at most 2% of the width; else needles stay in the band there).
    let relax = along.is_some() && closest2 >= (0.25 * amount) * (0.25 * amount);
    let bend = if along.is_some() { if relax { 0.02 * amount } else { 2e-3 * amount } } else if fair { f64::INFINITY } else { 0.0 };
    let anchors: HashSet<usize> = if relax { ends.iter().flatten().flatten().copied().collect() } else { HashSet::default() };
    let cc = clean_chain(&out, first_region, mesh.verts.len(), 0.25 * amount, 0.02 * amount, bend, relax, &anchors);
    if let Some((m, folded)) = cc {
        out = m;
        inner = (first_region..out.faces.len()).filter(|&f| out.faces[f].has_tag("inner")).collect();
        for e in ends.iter_mut().flatten().flatten() {
            while let Some(&k) = folded.get(e) {
                *e = k;
            }
        }
    }
    // Spokes: each border vertex joined to its curve point, as the tool's sections run, so the
    // rim is a ruled strip (mitred at the corners) that stays straight when the region moves.
    for ((lp, lc), le) in loops.iter().zip(&curves).zip(&ends) {
        for (i, &b) in lp.iter().enumerate() {
            if let Some(c) = le[lc.map[i]] {
                split_on_spoke(&mut out, first_region, b, c);
            }
        }
    }
    let spokes: Vec<Vec<(usize, usize)>> = loops
        .iter()
        .zip(&curves)
        .zip(&ends)
        .map(|((lp, lc), le)| lp.iter().enumerate().filter_map(|(i, &b)| le[lc.map[i]].map(|c| (b, c))).collect::<Vec<_>>())
        .collect();
    let complete = spokes.iter().zip(&loops).all(|(s, lp)| s.len() == lp.len());
    let spokes = if complete { spokes } else { Vec::new() };
    Ok(CurveInset { mesh: out, inner, curves: curves.into_iter().map(|c| c.c).collect(), spokes, base: mesh.clone(), sel: sel.clone() })
}

/// Split the rim face (index >= `first`) holding both `a` and `b` along the segment a-b, when that
/// segment is a diagonal inside it. The new piece is appended.
fn split_on_spoke(m: &mut PolyMesh, first: usize, a: usize, b: usize) {
    let Some(fi) = (first..m.faces.len()).find(|&f| {
        let f = &m.faces[f];
        !f.has_tag("inner") && f.verts.contains(&a) && f.verts.contains(&b)
    }) else {
        return;
    };
    let fv = m.faces[fi].verts.clone();
    let k = fv.len();
    let (i, j) = (fv.iter().position(|&v| v == a).unwrap_or(0), fv.iter().position(|&v| v == b).unwrap_or(0));
    if (i + 1) % k == j || (j + 1) % k == i {
        return;
    }
    // In the face's plane: the segment must cross no other edge and run inside.
    let n = m.face_normal(fi);
    if n.len_sq() < 0.5 {
        return;
    }
    let u = (m.verts[fv[1]] - m.verts[fv[0]]).cross(n).normalized();
    let w = n.cross(u);
    let p2 = |v: usize| {
        let p = m.verts[v];
        (p.dot(u), p.dot(w))
    };
    let cross = |o: (f64, f64), p: (f64, f64), q: (f64, f64)| (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0);
    let (pa, pb) = (p2(a), p2(b));
    for e in 0..k {
        let (x, y) = (fv[e], fv[(e + 1) % k]);
        if x == a || x == b || y == a || y == b {
            continue;
        }
        let (px, py) = (p2(x), p2(y));
        let (d1, d2) = (cross(pa, pb, px), cross(pa, pb, py));
        let (d3, d4) = (cross(px, py, pa), cross(px, py, pb));
        if d1 * d2 <= 0.0 && d3 * d4 <= 0.0 {
            return;
        }
    }
    let mid = ((pa.0 + pb.0) * 0.5, (pa.1 + pb.1) * 0.5);
    let mut inside = false;
    for e in 0..k {
        let (p, q) = (p2(fv[e]), p2(fv[(e + 1) % k]));
        if (p.1 > mid.1) != (q.1 > mid.1) && mid.0 < p.0 + (mid.1 - p.1) * (q.0 - p.0) / (q.1 - p.1) {
            inside = !inside;
        }
    }
    if !inside {
        return;
    }
    let (lo, hi) = (i.min(j), i.max(j));
    let one: SmallVec<[usize; 4]> = fv[lo..=hi].iter().copied().collect();
    let two: SmallVec<[usize; 4]> = fv[hi..].iter().chain(fv[..=lo].iter()).copied().collect();
    let mut nf = m.faces[fi].clone();
    nf.verts = two.into_iter().collect();
    m.faces[fi].verts = one.into_iter().collect();
    m.faces.push(nf);
}
/// Directed rim edges along the inner curve (`x -> y` in a rim face, the other side inner), as
/// `fwd[y] = x` (the direction the border runs).
fn chain_fwd(m: &PolyMesh, first: usize) -> HashMap<usize, usize> {
    let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in m.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let mut fwd = HashMap::default();
    for fi in first..m.faces.len() {
        let f = &m.faces[fi];
        if f.has_tag("inner") {
            continue;
        }
        let k = f.verts.len();
        for i in 0..k {
            let (x, y) = (f.verts[i], f.verts[(i + 1) % k]);
            if owner.get(&(y, x)).is_some_and(|&g| g >= first && m.faces[g].has_tag("inner")) {
                fwd.insert(y, x);
            }
        }
    }
    fwd
}

/// Fold short steps of the inner curve: a new point inside one plane (all its faces coplanar)
/// moves onto its neighbour when they are closer than `eps` and the curve strays at most `tol`.
/// Points on creases may fold too when that bends their faces by at most `bend` (infinite when
/// the region is about to move anyway). With `relax` (the curve keeps clear of itself), a step
/// shorter than 12% of `eps` (20% onto a point in `anchors`) may cut a sharp turn by its length.
/// None when nothing changed or the result would not be clean.
#[expect(clippy::too_many_arguments, reason = "internal step of the curve inset; the folding limits are separate settings")]
fn clean_chain(m: &PolyMesh, first: usize, n_orig: usize, eps: f64, tol: f64, bend: f64, relax: bool, anchors: &HashSet<usize>) -> Option<(PolyMesh, HashMap<usize, usize>)> {
    // Each fold is checked around its vertex, and the result once as a whole; should that fail,
    // again checking the whole part after every fold (slow, but it keeps the good folds).
    // The new points lie only in the region's faces (from `first` on): fold within those.
    let fast = {
        let mut tail = PolyMesh::new();
        tail.verts = m.verts.clone();
        tail.faces = m.faces[first..].to_vec();
        clean_chain_with(&tail, 0, n_orig, eps, tol, bend, relax, anchors, true).and_then(|(t, folded)| {
            let mut out = m.clone();
            out.faces.truncate(first);
            out.faces.extend(t.faces);
            clean_solid_from(m, &out).then_some((out, folded))
        })
    };
    fast.or_else(|| clean_chain_with(m, first, n_orig, eps, tol, bend, relax, anchors, false))
}

#[expect(clippy::too_many_arguments, reason = "internal step of one inset; an options struct would only rename the state it threads through")]
fn clean_chain_with(
    m: &PolyMesh,
    first: usize,
    n_orig: usize,
    eps: f64,
    tol: f64,
    bend: f64,
    relax: bool,
    anchors: &HashSet<usize>,
    local: bool,
) -> Option<(PolyMesh, HashMap<usize, usize>)> {
    let mut out = m.clone();
    let mut changed = false;
    let mut folded: HashMap<usize, usize> = HashMap::default();
    let mut blocked: HashSet<usize> = HashSet::default();
    for _ in 0..10_000 {
        let fwd = chain_fwd(&out, first);
        let back: HashMap<usize, usize> = fwd.iter().map(|(&a, &b)| (b, a)).collect();
        let mut v_faces: HashMap<usize, Vec<usize>> = HashMap::default();
        for (fi, f) in out.faces.iter().enumerate() {
            for &v in &f.verts {
                v_faces.entry(v).or_default().push(fi);
            }
        }
        // `v` may fold onto its neighbour `onto` when all its faces lie in one plane and the
        // curve, running from its other neighbour straight to `onto`, strays at most `tol`.
        let free = |v: usize, onto: usize| -> bool {
            if v < n_orig || blocked.contains(&v) {
                return false;
            }
            let (Some(&a), Some(&b)) = (back.get(&v), fwd.get(&v)) else { return false };
            let other = if onto == a { b } else { a };
            if other == onto {
                return false;
            }
            let (p, q, r) = (out.verts[other], out.verts[onto], out.verts[v]);
            let e = q - p;
            let t = if e.len_sq() > 0.0 { ((r - p).dot(e) / e.len_sq()).clamp(0.0, 1.0) } else { 0.0 };
            // (A step a hair long next to a sharp turn may cut the turn by its own length.)
            // With `relax`, a hair step folds even beside a sharp turn: it cuts the turn by no
            // more than its own length (at most 3% of the width; 5% onto one of the curve's own
            // points, `anchors`, which stays where it is).
            let reach = if anchors.contains(&onto) { 0.2 * eps } else { 0.12 * eps };
            let tol = if relax { tol.fmax((r - q).len().fmin(reach)) } else { tol };
            if (r - (p + e * t)).len() > tol {
                return false;
            }
            if bend == f64::INFINITY {
                return true;
            }
            let fs = &v_faces[&v];
            let n = out.face_normal(fs[0]);
            if n.len_sq() < 0.5 {
                return false;
            }
            let p0 = out.verts[v];
            if fs.iter().all(|&f| out.faces[f].verts.iter().all(|&w| (out.verts[w] - p0).dot(n).abs() <= 1e-9 * eps.fmax(1e-12) * 1e3)) {
                return true;
            }
            // On a crease: the faces that take `onto` in place of `v` tilt by its height over them.
            bend > 0.0
                && fs.iter().all(|&f| {
                    let face = &out.faces[f];
                    if face.verts.contains(&onto) {
                        return true;
                    }
                    let n = out.face_normal(f);
                    n.len_sq() > 0.5 && (q - p0).dot(n).abs() <= bend
                })
        };
        // Shortest step with a free end.
        let mut best: Option<(f64, usize, usize)> = None;
        // In vertex order, so equal steps resolve the same way every run.
        let mut steps: Vec<(usize, usize)> = fwd.iter().map(|(&y, &x)| (y, x)).collect();
        steps.sort_unstable();
        for (y, x) in steps {
            let d = (out.verts[x] - out.verts[y]).len();
            if d >= eps || best.is_some_and(|b| d >= b.0) {
                continue;
            }
            if free(y, x) {
                best = Some((d, y, x));
            } else if free(x, y) {
                best = Some((d, x, y));
            }
        }
        let Some((_, gone, keep)) = best else { break };
        if !fold_keeps_faces(&out, &v_faces[&gone], gone, keep) {
            blocked.insert(gone);
            continue;
        }
        let mut faces = Vec::with_capacity(out.faces.len());
        for f in &out.faces {
            if let Some(nf) = fold_vertex(f, gone, keep) {
                faces.push(nf);
            }
        }
        // Faces before `first` never hold new points, so their indices stay.
        let old = std::mem::replace(&mut out.faces, faces);
        if !(if local { fold_ok(&out, keep) } else { clean_solid_from(m, &out) }) {
            out.faces = old;
            blocked.insert(gone);
            continue;
        }
        folded.insert(gone, keep);
        changed = true;
    }
    if !changed {
        return None;
    }
    if local {
        // The caller checks the whole part.
        return Some((out, folded));
    }
    if !clean_solid_from(m, &out) {
        return None;
    }
    Some((out, folded))
}

/// Replace the rim pieces of `m` (faces in `rim`) by a band of triangles spanning the border and
/// the inner curve: between each two spokes, a zipper from the border edge to the stretch of
/// curve between the spokes' ends. None when the pieces do not line up as expected.
pub(crate) fn rebuild_band(m: &PolyMesh, rim: &HashSet<usize>, inner: &HashSet<usize>, spokes: &[Vec<(usize, usize)>]) -> Option<PolyMesh> {
    let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in m.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let mut bnext: HashMap<usize, usize> = HashMap::default();
    let mut fwd: HashMap<usize, usize> = HashMap::default();
    for &fi in rim {
        let f = &m.faces[fi];
        let k = f.verts.len();
        for i in 0..k {
            let (x, y) = (f.verts[i], f.verts[(i + 1) % k]);
            match owner.get(&(y, x)) {
                Some(g) if inner.contains(g) => {
                    fwd.insert(y, x);
                }
                Some(g) if !rim.contains(g) => {
                    bnext.insert(x, y);
                }
                _ => {}
            }
        }
    }
    let chain: Vec<usize> = fwd.keys().copied().collect();
    if spokes.is_empty() {
        return None;
    }
    // Each new triangle takes the rim piece on its border edge as its template: tags, material
    // and lineage (the face its carried UVs and other corner data are read from), the same piece
    // on every run.
    let mut band: Vec<([usize; 3], usize)> = Vec::new();
    let mut covered = 0usize;
    for lp in spokes {
        let n = lp.len();
        // Border runs between consecutive spoke roots.
        for i in 0..n {
            if bnext.get(&lp[i].0) != Some(&lp[(i + 1) % n].0) {
                return None;
            }
        }
        let ends: Vec<usize> = lp.iter().map(|x| x.1).collect();
        if ends.iter().any(|e| !fwd.contains_key(e)) {
            return None;
        }
        for i in 0..n {
            let (b0, b1) = (lp[i].0, lp[(i + 1) % n].0);
            let piece = *owner.get(&(b0, b1))?;
            let mut run = vec![ends[i]];
            let mut cur = ends[i];
            while cur != ends[(i + 1) % n] {
                cur = *fwd.get(&cur)?;
                run.push(cur);
                if run.len() > chain.len() + 1 {
                    return None;
                }
            }
            covered += run.len() - 1;
            // Zipper: triangles (b0, b1, run[q]) once, (b, run[q+1], run[q]) along the run.
            let (mut on_b1, mut q) = (false, 0usize);
            while !(on_b1 && q + 1 == run.len()) {
                let b = if on_b1 { b1 } else { b0 };
                let step_border = !on_b1
                    && (q + 1 == run.len() || (m.verts[b1] - m.verts[run[q]]).len() <= (m.verts[b0] - m.verts[run[q + 1]]).len());
                if step_border {
                    band.push(([b0, b1, run[q]], piece));
                    on_b1 = true;
                } else {
                    band.push(([b, run[q + 1], run[q]], piece));
                    q += 1;
                }
            }
        }
    }
    if covered != chain.len() {
        return None;
    }
    let mut out = m.clone();
    out.faces = m.faces.iter().enumerate().filter(|(fi, _)| !rim.contains(fi)).map(|(_, f)| f.clone()).collect();
    for (t, piece) in band {
        let mut nf = m.faces[piece].clone();
        nf.verts = SmallVec::from_slice(&t);
        nf.uvs.clear();
        nf.tags.clear();
        nf.add_tag("rim");
        out.faces.push(nf);
    }
    Some(out)
}
/// Fold hair-short steps of the selection's border: a border vertex whose faces all lie in one
/// plane moves onto its neighbour along a step shorter than `eps`, when the border then strays
/// at most `tol` from where it was. Returns the new part and selection, None when nothing
/// changed or the result would not be clean.
fn clean_border(mesh: &PolyMesh, sel: &HashSet<usize>, eps: f64, tol: f64) -> Option<(PolyMesh, HashSet<usize>)> {
    clean_border_with(mesh, sel, eps, tol, true).or_else(|| clean_border_with(mesh, sel, eps, tol, false))
}

fn clean_border_with(mesh: &PolyMesh, sel: &HashSet<usize>, eps: f64, tol: f64, local: bool) -> Option<(PolyMesh, HashSet<usize>)> {
    let mut m = mesh.clone();
    let mut s = sel.clone();
    let mut changed = false;
    let mut blocked: HashSet<usize> = HashSet::default();
    let seg_dist = |p: Vec3, a: Vec3, b: Vec3| {
        let e = b - a;
        let t = if e.len_sq() > 0.0 { ((p - a).dot(e) / e.len_sq()).clamp(0.0, 1.0) } else { 0.0 };
        (p - (a + e * t)).len()
    };
    for _ in 0..10_000 {
        let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
        let mut v_faces: HashMap<usize, Vec<usize>> = HashMap::default();
        for (fi, f) in m.faces.iter().enumerate() {
            let k = f.verts.len();
            for i in 0..k {
                owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
                v_faces.entry(f.verts[i]).or_default().push(fi);
            }
        }
        let mut next: HashMap<usize, usize> = HashMap::default();
        for &fi in &s {
            let f = &m.faces[fi];
            let k = f.verts.len();
            for i in 0..k {
                let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
                if owner.get(&(b, a)).is_some_and(|g| !s.contains(g)) && next.insert(a, b).is_some() {
                    return None; // the border touches itself
                }
            }
        }
        let prev: HashMap<usize, usize> = next.iter().map(|(&a, &b)| (b, a)).collect();
        let flat = |v: usize| -> bool {
            let fs = &v_faces[&v];
            let n = m.face_normal(fs[0]);
            if n.len_sq() < 0.5 {
                return false;
            }
            let n = n.normalized();
            let p0 = m.verts[v];
            fs.iter().all(|&f| m.faces[f].verts.iter().all(|&w| (m.verts[w] - p0).dot(n).abs() <= 1e-9 * eps))
        };
        let mut best: Option<(f64, usize, usize)> = None;
        let mut steps: Vec<(usize, usize)> = next.iter().map(|(&a, &b)| (a, b)).collect();
        steps.sort_unstable();
        for (a, b) in steps {
            let d = (m.verts[b] - m.verts[a]).len();
            if d >= eps || best.is_some_and(|x| d >= x.0) {
                continue;
            }
            // Fold b onto a (the border then runs a -> next(b)), or a onto b (prev(a) -> b).
            let (pa, nb) = (prev[&a], next[&b]);
            if pa == b || nb == a {
                continue;
            }
            if !blocked.contains(&b) && flat(b) && seg_dist(m.verts[b], m.verts[a], m.verts[nb]) <= tol {
                best = Some((d, b, a));
            } else if !blocked.contains(&a) && flat(a) && seg_dist(m.verts[a], m.verts[pa], m.verts[b]) <= tol {
                best = Some((d, a, b));
            }
        }
        let Some((_, gone, keep)) = best else { break };
        if !fold_keeps_faces(&m, &v_faces[&gone], gone, keep) {
            blocked.insert(gone);
            continue;
        }
        let mut faces = Vec::with_capacity(m.faces.len());
        let mut ns = HashSet::default();
        for (fi, f) in m.faces.iter().enumerate() {
            let Some(nf) = fold_vertex(f, gone, keep) else { continue };
            if s.contains(&fi) {
                ns.insert(faces.len());
            }
            faces.push(nf);
        }
        let old = std::mem::replace(&mut m.faces, faces);
        if !(if local { fold_ok(&m, keep) } else { clean_solid_from(mesh, &m) }) {
            m.faces = old;
            blocked.insert(gone);
            continue;
        }
        s = ns;
        changed = true;
    }
    if !changed || s.is_empty() {
        return None;
    }
    if !clean_solid_from(mesh, &m) {
        return None;
    }
    Some((m, s))
}
/// Face `f` with vertex `gone` replaced by `keep` (repeated corners dropped, with their UVs);
/// None when fewer than three corners are left.
fn fold_vertex(f: &crate::mesh::Face, gone: usize, keep: usize) -> Option<crate::mesh::Face> {
    if !f.verts.contains(&gone) {
        return Some(f.clone());
    }
    let has_uv = f.uvs.len() == f.verts.len();
    let mut vs: SmallVec<[usize; 4]> = SmallVec::new();
    let mut uvs = Vec::new();
    for (i, &v) in f.verts.iter().enumerate() {
        let v = if v == gone { keep } else { v };
        if vs.last() != Some(&v) {
            vs.push(v);
            if has_uv {
                uvs.push(f.uvs[i]);
            }
        }
    }
    while vs.len() > 1 && vs.first() == vs.last() {
        vs.pop();
        if has_uv {
            uvs.pop();
        }
    }
    if vs.len() < 3 {
        return None;
    }
    let mut nf = f.clone();
    nf.verts = vs.into_iter().collect();
    nf.uvs = if has_uv { uvs.into_iter().collect() } else { Default::default() };
    Some(nf)
}
/// True when folding `gone` onto `keep` leaves every face around `gone` facing the way it did
/// (no face flips or collapses to a sliver).
fn fold_keeps_faces(m: &PolyMesh, faces: &[usize], gone: usize, keep: usize) -> bool {
    faces.iter().all(|&fi| {
        let before = m.face_normal(fi);
        let Some(nf) = fold_vertex(&m.faces[fi], gone, keep) else { return true };
        let mut tmp = PolyMesh::new();
        tmp.verts = nf.verts.iter().map(|&v| m.verts[v]).collect();
        let k = nf.verts.len();
        let mut f2 = nf;
        f2.verts = (0..k).collect();
        tmp.faces.push(f2);
        let after = tmp.face_normal(0);
        let area_ok = tmp.face_area(0) > 1e-6 * m.face_area(fi).fmax(1e-300);
        after.len_sq() > 0.5 && before.dot(after) > 0.9 && area_ok
    })
}
/// After folding a vertex onto `keep` in a mesh that was a clean solid: whether it still is,
/// checked around `keep` only (its faces whole, their edges each used once each way, and nothing
/// near them crossing them).
fn fold_ok(m: &PolyMesh, keep: usize) -> bool {
    let mut around: Vec<usize> = Vec::new();
    let mut half: HashMap<(usize, usize), u32> = HashMap::default();
    for (fi, f) in m.faces.iter().enumerate() {
        let k = f.verts.len();
        if !f.verts.contains(&keep) {
            continue;
        }
        around.push(fi);
        for i in 0..k {
            for j in i + 1..k {
                if f.verts[i] == f.verts[j] {
                    return false;
                }
            }
        }
        if m.face_area(fi) < 1e-12 {
            return false;
        }
    }
    let ring: HashSet<usize> = around.iter().flat_map(|&f| m.faces[f].verts.iter().copied()).collect();
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if a == keep || b == keep {
                *half.entry((a, b)).or_insert(0) += 1;
            }
        }
    }
    for &fi in &around {
        let f = &m.faces[fi];
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if (a == keep || b == keep) && (half.get(&(a, b)) != Some(&1) || half.get(&(b, a)) != Some(&1)) {
                return false;
            }
        }
    }
    // Faces near the changed ones, checked against them (and each other) for crossings.
    let (mut lo, mut hi) = (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY));
    for &v in &ring {
        let p = m.verts[v];
        lo = Vec3::new(lo.x.fmin(p.x), lo.y.fmin(p.y), lo.z.fmin(p.z));
        hi = Vec3::new(hi.x.fmax(p.x), hi.y.fmax(p.y), hi.z.fmax(p.z));
    }
    let pad = 1e-9 * (hi - lo).len().fmax(1e-12);
    let mut sub = PolyMesh::new();
    sub.verts = m.verts.clone();
    for f in &m.faces {
        let hit = f.verts.iter().any(|&v| ring.contains(&v)) || {
            let (mut a, mut b) = (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY));
            for &v in &f.verts {
                let p = m.verts[v];
                a = Vec3::new(a.x.fmin(p.x), a.y.fmin(p.y), a.z.fmin(p.z));
                b = Vec3::new(b.x.fmax(p.x), b.y.fmax(p.y), b.z.fmax(p.z));
            }
            a.x <= hi.x + pad && b.x >= lo.x - pad && a.y <= hi.y + pad && b.y >= lo.y - pad && a.z <= hi.z + pad && b.z >= lo.z - pad
        };
        if hit {
            sub.faces.push(f.clone());
        }
    }
    !crate::boolean::has_self_intersections(&sub)
}

/// `m` is a valid solid and the faces it changed from `before` are neither degenerate nor
/// crossing anything (flaws elsewhere on the part are not this step's).
fn clean_solid_from(before: &PolyMesh, m: &PolyMesh) -> bool {
    let inv = crate::invariants::MeshInvariants::compute(m);
    if !inv.is_valid_solid() {
        return false;
    }
    let changed = crate::bevel::changed_faces(before, m);
    (0..m.faces.len()).all(|f| !changed[f] || m.face_area(f) >= 1e-12) && !crate::bevel::crosses_where_changed(m, &changed)
}