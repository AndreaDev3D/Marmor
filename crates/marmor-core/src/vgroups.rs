//! Vertex groups (Blender's vertex groups, parity backlog F3): float point layers with
//! [`Role::VertexGroup`] and Blender's weight tools (assign, normalize, invert, smooth, levels,
//! clean, quantize, mirror, limit total). Weights live in `0..=1`. Membership is explicit, as in
//! Blender: a hidden bool layer ([`Role::Members`], `<group>!m`) says which vertices belong to
//! the group, so "in the group with weight 0" differs from "not in the group" (a vertex outside
//! the group always stores weight 0). Groups from before membership was stored count the
//! vertices with a weight above 0 as members. Geometry is never touched.

use crate::fmath::Fmath;
use crate::attributes::{self as at, AttrType, Domain, Role};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::shape_keys::SCULPT_MASK;
use std::collections::HashMap;

/// How `assign` combines a new weight with the stored one (Blender's Assign / Add / Subtract).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignMode {
    Replace,
    Add,
    Subtract,
}

impl AssignMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "replace" | "set" | "assign" => Self::Replace,
            "add" => Self::Add,
            "subtract" | "sub" | "remove" => Self::Subtract,
            o => return Err(format!("unknown mode '{o}' (use \"replace\", \"add\" or \"subtract\")")),
        })
    }
}

/// Index of vertex group `name`, created (empty: no members) when missing. A non-float or
/// non-point layer of that name is an error. The membership layer is created with it.
/// `sculpt_mask` is not a group but the sculpt mask: [`crate::shape_keys::ensure_mask`] keeps it a
/// plain float point layer, whose members are the vertices with a weight above 0.
pub fn ensure(mesh: &mut PolyMesh, name: &str) -> Result<usize, String> {
    if name == SCULPT_MASK {
        return crate::shape_keys::ensure_mask(mesh);
    }
    let li = at::ensure_layer(mesh, name, Domain::Point, AttrType::Float, Role::VertexGroup)?;
    ensure_members(mesh, name)?;
    Ok(li)
}

/// Index of the membership layer of group `name`, created from the weights (members = weight
/// above 0) when missing.
pub fn ensure_members(mesh: &mut PolyMesh, name: &str) -> Result<usize, String> {
    let mname = at::members_name(name);
    // The mask stores no membership: it is read from the weights every time.
    let existed = at::layer(mesh, &mname).is_some() && name != SCULPT_MASK;
    let mi = at::ensure_layer(mesh, &mname, Domain::Point, AttrType::Bool, Role::Members)?;
    if !existed {
        if let Some(gi) = mesh.attrs.layers.iter().position(|l| l.name == name) {
            let m: Vec<f32> = mesh.attrs.layers[gi].data.iter().map(|&w| if w > 0.0 { 1.0 } else { 0.0 }).collect();
            mesh.attrs.layers[mi].data = m;
        }
    }
    Ok(mi)
}

/// Which vertices belong to group (or float point layer) `name`: the stored membership, or the
/// vertices with a weight above 0 when none is stored. `None` when there is no such layer.
pub fn members(mesh: &PolyMesh, name: &str) -> Option<Vec<bool>> {
    if let Some(l) = at::layer(mesh, &at::members_name(name)).filter(|_| name != SCULPT_MASK) {
        if l.len() == mesh.verts.len() {
            return Some(l.data.iter().map(|&x| x > 0.5).collect());
        }
    }
    at::point_weights(mesh, name).map(|w| w.into_iter().map(|x| x > 0.0).collect())
}

/// A group's weights and membership, read for editing.
pub struct Group {
    pub li: usize,
    pub mi: usize,
    pub w: Vec<f64>,
    pub member: Vec<bool>,
}

impl Group {
    /// Read group `name` (it must exist).
    pub fn read(mesh: &mut PolyMesh, name: &str) -> Result<Self, String> {
        let li = index(mesh, name)?;
        let mi = ensure_members(mesh, name)?;
        let li = mesh.attrs.layers.iter().position(|l| l.name == name).unwrap_or(li);
        let w = mesh.attrs.layers[li].data.iter().map(|&x| x as f64).collect();
        let member = mesh.attrs.layers[mi].data.iter().map(|&x| x > 0.5).collect();
        Ok(Self { li, mi, w, member })
    }
    /// Read group `name`, creating it when missing.
    pub fn open(mesh: &mut PolyMesh, name: &str) -> Result<Self, String> {
        ensure(mesh, name)?;
        Self::read(mesh, name)
    }
    /// Put the vertex in the group with weight `w` (clamped).
    pub fn set(&mut self, v: usize, w: f64) {
        self.member[v] = true;
        self.w[v] = w.clamp(0.0, 1.0);
    }
    /// Take the vertex out of the group.
    pub fn remove(&mut self, v: usize) {
        self.member[v] = false;
        self.w[v] = 0.0;
    }
    /// Store the weights and membership (non-members store 0).
    pub fn write(self, mesh: &mut PolyMesh) {
        let Self { li, mi, w, member } = self;
        let wl = &mut mesh.attrs.layers[li].data;
        for (i, x) in w.iter().enumerate() {
            if i < wl.len() {
                wl[i] = if member[i] { *x as f32 } else { 0.0 };
            }
        }
        let ml = &mut mesh.attrs.layers[mi].data;
        for (i, m) in member.iter().enumerate() {
            if i < ml.len() {
                ml[i] = if *m { 1.0 } else { 0.0 };
            }
        }
        // The sculpt mask keeps no membership layer.
        if mesh.attrs.layers[li].name == SCULPT_MASK {
            let m = at::members_name(SCULPT_MASK);
            mesh.attrs.layers.retain(|l| l.name != m);
        }
    }
}

/// Index of an existing vertex group (or float point layer) `name`.
pub fn index(mesh: &PolyMesh, name: &str) -> Result<usize, String> {
    let ls = at::layers(mesh);
    match ls.iter().position(|l| l.name == name) {
        Some(i) if ls[i].domain == Domain::Point && ls[i].ty == AttrType::Float => Ok(i),
        Some(i) => Err(format!("'{name}' is a {} {} attribute, not a vertex group", ls[i].domain.name(), ls[i].ty.name())),
        None => {
            let have = at::vertex_groups(mesh);
            Err(format!(
                "the part has no vertex group '{name}'{}",
                if have.is_empty() { String::new() } else { format!(" (it has: {})", have.join(", ")) }
            ))
        }
    }
}

/// Indices of the vertex groups to work on: `name`, or every group when `None`.
pub fn targets(mesh: &PolyMesh, name: Option<&str>) -> Result<Vec<usize>, String> {
    match name {
        Some(n) => Ok(vec![index(mesh, n)?]),
        None => {
            let v: Vec<usize> = at::layers(mesh).iter().enumerate().filter(|(_, l)| l.role == Role::VertexGroup).map(|(i, _)| i).collect();
            if v.is_empty() {
                return Err("the part has no vertex groups".into());
            }
            Ok(v)
        }
    }
}

fn group_names(mesh: &PolyMesh) -> Vec<String> {
    at::vertex_groups(mesh)
}

/// Assign weights: `(vertex, weight)` pairs combined by `mode` (Blender's `vgroup_nr_vert_add`):
/// Replace puts the vertex in the group with the weight; Add adds to a member's weight (at
/// most 1) or puts a non-member in with the weight; Subtract lowers a member's weight and takes
/// it out at 0 or below (non-members stay out). Returns the number of vertices written.
pub fn assign(mesh: &mut PolyMesh, name: &str, weights: &[(usize, f64)], mode: AssignMode) -> Result<usize, String> {
    let mut g = Group::open(mesh, name)?;
    let n = mesh.verts.len();
    let mut count = 0;
    for &(v, w) in weights {
        if v >= n || !w.is_finite() {
            continue;
        }
        match mode {
            AssignMode::Replace => g.set(v, w),
            AssignMode::Add => {
                if g.member[v] {
                    g.w[v] = (g.w[v] + w).fmin(1.0);
                } else {
                    g.set(v, w);
                }
            }
            AssignMode::Subtract => {
                if g.member[v] {
                    g.w[v] -= w;
                    if g.w[v] <= 0.0 {
                        g.remove(v);
                    }
                }
            }
        }
        count += 1;
    }
    g.write(mesh);
    Ok(count)
}

/// Blender "Normalize": scale the group so its largest member weight is 1.
pub fn normalize(mesh: &mut PolyMesh, name: &str) -> Result<f64, String> {
    let mut g = Group::read(mesh, name)?;
    let max = (0..g.w.len()).filter(|&v| g.member[v]).fold(0f64, |m, v| m.fmax(g.w[v]));
    if max > 0.0 {
        for v in 0..g.w.len() {
            if g.member[v] {
                g.w[v] = (g.w[v] / max).clamp(0.0, 1.0);
            }
        }
    }
    g.write(mesh);
    Ok(max)
}

/// Blender "Normalize All" (`BKE_defvert_normalize_ex`): per vertex, the member weights of all
/// groups are scaled to sum to 1; a vertex in exactly one group gets weight 1; a vertex whose
/// weights are all 0 is left alone. `lock` keeps one group's weights (Blender's Lock Active) and
/// shares what is left among the others. Returns the number of vertices changed.
pub fn normalize_all(mesh: &mut PolyMesh, lock: Option<&str>) -> Result<usize, String> {
    let names = group_names(mesh);
    if names.is_empty() {
        return Err("the part has no vertex groups".into());
    }
    if let Some(l) = lock {
        index(mesh, l)?;
    }
    let mut gs: Vec<Group> = names.iter().map(|n| Group::read(mesh, n)).collect::<Result<_, _>>()?;
    // Locked groups (Blender's per-group Lock) keep their weights, as `lock` does.
    let stored = locked_groups(mesh);
    let locked: Vec<bool> = names.iter().map(|n| Some(n.as_str()) == lock || stored.contains(n)).collect();
    let mut changed = 0;
    for v in 0..mesh.verts.len() {
        let ins: Vec<usize> = (0..gs.len()).filter(|&k| gs[k].member[v]).collect();
        if ins.is_empty() {
            continue;
        }
        if ins.len() == 1 {
            let k = ins[0];
            if !locked[k] && gs[k].w[v] != 1.0 {
                gs[k].w[v] = 1.0;
                changed += 1;
            }
            continue;
        }
        let lockw: f64 = ins.iter().filter(|&&k| locked[k]).map(|&k| gs[k].w[v]).sum();
        let reg: f64 = ins.iter().filter(|&&k| !locked[k]).map(|&k| gs[k].w[v]).sum();
        if reg <= 0.0 {
            continue;
        }
        let scale = (1.0 - lockw).fmax(0.0) / reg;
        if (scale - 1.0).abs() > 1e-7 {
            changed += 1;
        }
        for &k in &ins {
            if !locked[k] {
                gs[k].w[v] = (gs[k].w[v] * scale).clamp(0.0, 1.0);
            }
        }
    }
    for g in gs {
        g.write(mesh);
    }
    Ok(changed)
}

/// Blender "Invert": with `add` (Add Weights, default) every vertex joins the group first; each
/// member's weight becomes `1 - w`; with `remove` (Remove Weights, default) members left at 0
/// leave the group.
pub fn invert(mesh: &mut PolyMesh, name: &str, add: bool, remove: bool) -> Result<(), String> {
    let mut g = Group::read(mesh, name)?;
    for v in 0..g.w.len() {
        if add && !g.member[v] {
            g.set(v, 0.0);
        }
        if g.member[v] {
            g.w[v] = (1.0 - g.w[v]).clamp(0.0, 1.0);
            if remove && g.w[v] <= 0.0 {
                g.remove(v);
            }
        }
    }
    g.write(mesh);
    Ok(())
}

/// Blender "Smooth" (`vgroup_smooth_subset`): `repeat` passes over the vertices with an edge,
/// each moving the weight `factor` of the way to the mean of its edge neighbours (non-members
/// count as 0). `expand` > 0 favours higher neighbours, < 0 lower ones (Blender's Expand/
/// Contract). Afterwards a vertex with a weight above 0 is in the group and one at 0 is out.
pub fn smooth(mesh: &mut PolyMesh, name: &str, factor: f64, repeat: usize, expand: f64) -> Result<(), String> {
    let mut g = Group::read(mesh, name)?;
    let edges = at::mesh_edges(mesh);
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); mesh.verts.len()];
    for &(a, b) in &edges {
        adj[a].push(b);
        adj[b].push(a);
    }
    let (sign, ex) = (expand.signum() as i32 * (expand != 0.0) as i32, expand.abs());
    let mut prev: Vec<f64> = (0..g.w.len()).map(|v| if g.member[v] { g.w[v] } else { 0.0 }).collect();
    for _ in 0..repeat {
        let mut cur = prev.clone();
        for (v, nb) in adj.iter().enumerate() {
            if nb.is_empty() {
                continue;
            }
            let (mut sum, mut tot) = (0.0, 0.0);
            for &u in nb {
                let mut wo = prev[u];
                let mut tf = 1.0;
                if (sign == 1 && wo < prev[v]) || (sign == -1 && wo > prev[v]) {
                    wo = prev[v] * ex + wo * (1.0 - ex);
                    tf = 1.0 - ex;
                }
                sum += tf * wo;
                tot += tf;
            }
            if tot != 0.0 {
                cur[v] = (prev[v] * (1.0 - factor) + (sum / tot) * factor).clamp(0.0, 1.0);
            }
        }
        prev = cur;
    }
    for (v, &w) in prev.iter().enumerate() {
        if w > 0.0 {
            g.set(v, w);
        } else if g.member[v] {
            g.remove(v);
        }
    }
    g.write(mesh);
    Ok(())
}

/// Blender "Levels": `w = gain * (w + offset)`, clamped, on members only.
pub fn levels(mesh: &mut PolyMesh, name: &str, offset: f64, gain: f64) -> Result<(), String> {
    let mut g = Group::read(mesh, name)?;
    for v in 0..g.w.len() {
        if g.member[v] {
            g.w[v] = (gain * (g.w[v] + offset)).clamp(0.0, 1.0);
        }
    }
    g.write(mesh);
    Ok(())
}

/// Blender "Clean": members whose weight is at or below `limit` leave the group; with
/// `keep_single` a vertex in only one group keeps it. Returns how many left.
pub fn clean(mesh: &mut PolyMesh, name: &str, limit: f64, keep_single: bool) -> Result<usize, String> {
    let all = group_names(mesh);
    let counts: Vec<usize> = if keep_single {
        let ms: Vec<Vec<bool>> = all.iter().filter_map(|n| members(mesh, n)).collect();
        (0..mesh.verts.len()).map(|v| ms.iter().filter(|m| m[v]).count()).collect()
    } else {
        Vec::new()
    };
    let mut g = Group::read(mesh, name)?;
    let mut count = 0;
    let single = |v: usize| keep_single && counts[v] <= 1;
    for v in 0..g.w.len() {
        if g.member[v] && g.w[v] <= limit && !single(v) {
            g.remove(v);
            count += 1;
        }
    }
    g.write(mesh);
    Ok(count)
}

/// Blender "Quantize": member weights rounded to `steps` levels (`floor(w * steps + 0.5) / steps`).
pub fn quantize(mesh: &mut PolyMesh, name: &str, steps: usize) -> Result<(), String> {
    let mut g = Group::read(mesh, name)?;
    let s = steps.max(1) as f64;
    for v in 0..g.w.len() {
        if g.member[v] {
            g.w[v] = (((g.w[v] * s) + 0.5).floor() / s).clamp(0.0, 1.0);
        }
    }
    g.write(mesh);
    Ok(())
}

/// Blender "Limit Total": per vertex keep the `limit` largest group weights; the vertex leaves
/// the other groups. Returns the number of memberships removed.
pub fn limit_total(mesh: &mut PolyMesh, limit: usize) -> Result<usize, String> {
    let names = group_names(mesh);
    if names.is_empty() {
        return Err("the part has no vertex groups".into());
    }
    let mut gs: Vec<Group> = names.iter().map(|n| Group::read(mesh, n)).collect::<Result<_, _>>()?;
    let mut removed = 0;
    for v in 0..mesh.verts.len() {
        let mut ws: Vec<(f64, usize)> = (0..gs.len()).filter(|&k| gs[k].member[v]).map(|k| (gs[k].w[v], k)).collect();
        if ws.len() <= limit {
            continue;
        }
        ws.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for &(_, k) in &ws[limit..] {
            gs[k].remove(v);
            removed += 1;
        }
    }
    for g in gs {
        g.write(mesh);
    }
    Ok(removed)
}

/// The left/right counterpart of a group name (`hand.L` <-> `hand.R`, `_l` <-> `_r`,
/// `Left` <-> `Right`), as Blender's name flipping does.
pub fn flip_name(name: &str) -> Option<String> {
    for (a, b) in [(".L", ".R"), ("_L", "_R"), ("-L", "-R"), (".l", ".r"), ("_l", "_r"), ("-l", "-r")] {
        if let Some(stem) = name.strip_suffix(a) {
            return Some(format!("{stem}{b}"));
        }
        if let Some(stem) = name.strip_suffix(b) {
            return Some(format!("{stem}{a}"));
        }
    }
    for (a, b) in [("Left", "Right"), ("left", "right"), ("LEFT", "RIGHT")] {
        if name.contains(a) {
            return Some(name.replacen(a, b, 1));
        }
        if name.contains(b) {
            return Some(name.replacen(b, a, 1));
        }
    }
    None
}

/// For every vertex, the vertex at its mirror position across `axis` (0 = x) through the origin
/// (within `tol`), or `None`.
pub fn mirror_map(mesh: &PolyMesh, axis: usize, tol: f64) -> Vec<Option<usize>> {
    let cell = tol.fmax(1e-12) * 2.0;
    let key = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    for (i, p) in mesh.verts.iter().enumerate() {
        grid.entry(key(*p)).or_default().push(i);
    }
    mesh.verts
        .iter()
        .map(|p| {
            let mut q = *p;
            match axis {
                0 => q.x = -q.x,
                1 => q.y = -q.y,
                _ => q.z = -q.z,
            }
            let (kx, ky, kz) = key(q);
            let mut best: Option<(f64, usize)> = None;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &j in grid.get(&(kx + dx, ky + dy, kz + dz)).map(Vec::as_slice).unwrap_or(&[]) {
                            let d = (mesh.verts[j] - q).len();
                            if d <= tol && best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, j));
                            }
                        }
                    }
                }
            }
            best.map(|(_, j)| j)
        })
        .collect()
}

/// Blender "Mirror Vertex Group" (`vgroup_mirror`, object mode): every pair of mirror vertices
/// across `axis` (0 = x) swaps its weight and membership in the group (vertices on the plane and
/// vertices without a mirror are left alone). With `flip_names`, the group and its left/right
/// counterpart (`arm.L` <-> `arm.R`) then swap their values at both vertices, as Blender's flip
/// map does. With `all_groups`, every group is swapped (and every left/right pair flipped).
/// Returns how many vertex pairs were mirrored.
pub fn mirror(mesh: &mut PolyMesh, name: &str, axis: usize, flip_names: bool, all_groups: bool) -> Result<usize, String> {
    index(mesh, name)?;
    let bb = mesh.aabb();
    let diag = if bb.is_valid() { bb.size().len().fmax(1e-9) } else { 1.0 };
    let map = mirror_map(mesh, axis, 1e-5 * diag);
    let names: Vec<String> = if all_groups { group_names(mesh) } else { vec![name.to_string()] };
    let mut gs: Vec<(String, Group)> = Vec::new();
    for n in &names {
        gs.push((n.clone(), Group::read(mesh, n)?));
    }
    // Flip pairs (indices into gs, or into extra groups read for the flip only).
    let mut extra: Vec<(String, Group)> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new(); // indices into the joined list gs ++ extra
    if flip_names {
        for (i, n) in names.iter().enumerate() {
            let Some(o) = flip_name(n) else { continue };
            if index(mesh, &o).is_err() {
                continue;
            }
            if let Some(j) = names.iter().position(|x| *x == o) {
                if i < j {
                    pairs.push((i, j));
                }
            } else {
                extra.push((o.clone(), Group::read(mesh, &o)?));
                pairs.push((i, names.len() + extra.len() - 1));
            }
        }
    }
    let mut done = vec![false; mesh.verts.len()];
    let mut count = 0;
    for v in 0..mesh.verts.len() {
        let Some(m) = map[v] else { continue };
        if m == v || done[v] || done[m] {
            continue;
        }
        done[v] = true;
        done[m] = true;
        count += 1;
        for (_, g) in gs.iter_mut() {
            g.w.swap(v, m);
            g.member.swap(v, m);
        }
        for &(a, b) in &pairs {
            for x in [v, m] {
                let (wa, ma) = {
                    let g = if a < gs.len() { &gs[a].1 } else { &extra[a - gs.len()].1 };
                    (g.w[x], g.member[x])
                };
                let (wb, mb) = {
                    let g = if b < gs.len() { &gs[b].1 } else { &extra[b - gs.len()].1 };
                    (g.w[x], g.member[x])
                };
                {
                    let g = if a < gs.len() { &mut gs[a].1 } else { &mut extra[a - gs.len()].1 };
                    g.w[x] = wb;
                    g.member[x] = mb;
                }
                let g = if b < gs.len() { &mut gs[b].1 } else { &mut extra[b - gs.len()].1 };
                g.w[x] = wa;
                g.member[x] = ma;
            }
        }
    }
    for (_, g) in gs.into_iter().chain(extra) {
        g.write(mesh);
    }
    Ok(count)
}

/// Blend a deformation by per-vertex weights: `out` has `input`'s vertices moved (same count and
/// order); each vertex ends at `input + w * (out - input)`. The result keeps `input`'s faces and
/// goes through the deformer checks again (bent faces triangulated, folds refused).
pub fn blend_deform(input: &PolyMesh, out: &PolyMesh, w: &[f64], what: &str) -> Result<PolyMesh, String> {
    if out.verts.len() != input.verts.len() {
        return Err(format!(
            "{what}: vgroup= works on deformers that move vertices; this one changed the vertex count ({} -> {})",
            input.verts.len(),
            out.verts.len()
        ));
    }
    let mut res = input.clone();
    for (i, p) in res.verts.iter_mut().enumerate() {
        let k = w.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        *p = *p + (out.verts[i] - *p) * k;
    }
    crate::deformers::finish(input, res, what)
}

/// Groups whose weights are locked (Blender's per-group Lock), in group order.
pub fn locked_groups(mesh: &PolyMesh) -> Vec<String> {
    at::vertex_groups(mesh).into_iter().filter(|g| mesh.attrs.vgroup_locks.contains(g)).collect()
}

/// Is group `name` locked?
pub fn is_locked(mesh: &PolyMesh, name: &str) -> bool {
    mesh.attrs.vgroup_locks.iter().any(|g| g == name) && at::vertex_groups(mesh).iter().any(|g| g == name)
}

/// What [`set_lock`] does to each group (Blender's Lock / Unlock / Toggle / Invert).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockAction {
    Lock,
    Unlock,
    /// Lock all when none is locked, else unlock all (Blender's Toggle).
    Toggle,
    Invert,
}

impl LockAction {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "lock" => Self::Lock,
            "unlock" => Self::Unlock,
            "toggle" => Self::Toggle,
            "invert" => Self::Invert,
            o => return Err(format!("action must be \"lock\", \"unlock\", \"toggle\" or \"invert\", got '{o}'")),
        })
    }
}

/// Lock or unlock groups `names` (`None` = every group). Returns the locked groups after.
pub fn set_lock(mesh: &mut PolyMesh, names: Option<&[String]>, action: LockAction) -> Result<Vec<String>, String> {
    let all = at::vertex_groups(mesh);
    if all.is_empty() {
        return Err("the part has no vertex groups".into());
    }
    let pick: Vec<String> = match names {
        Some(ns) => {
            for n in ns {
                index(mesh, n)?;
            }
            ns.to_vec()
        }
        None => all.clone(),
    };
    let mut locks = locked_groups(mesh);
    let any = pick.iter().any(|g| locks.contains(g));
    for g in &pick {
        let on = locks.contains(g);
        let want = match action {
            LockAction::Lock => true,
            LockAction::Unlock => false,
            LockAction::Toggle => !any,
            LockAction::Invert => !on,
        };
        if want && !on {
            locks.push(g.clone());
        } else if !want && on {
            locks.retain(|x| x != g);
        }
    }
    mesh.attrs.vgroup_locks = all.into_iter().filter(|g| locks.contains(g)).collect();
    Ok(mesh.attrs.vgroup_locks.clone())
}

/// Blender's Sort Vertex Groups: by name (case-insensitive), or by bone hierarchy (groups named
/// after the part's bones in depth-first bone order, then the other groups as they were).
/// Returns the new group order.
pub fn sort(mesh: &mut PolyMesh, by_bone: bool) -> Result<Vec<String>, String> {
    let names = at::vertex_groups(mesh);
    if names.is_empty() {
        return Err("the part has no vertex groups".into());
    }
    let mut order = names.clone();
    if by_bone {
        let bones = &mesh.attrs.bones;
        if bones.is_empty() {
            return Err("sorting by bone hierarchy needs bones (armature)".into());
        }
        let mut seq: Vec<String> = Vec::new();
        fn visit(bones: &[at::Bone], i: usize, seq: &mut Vec<String>) {
            seq.push(bones[i].name.clone());
            for (j, b) in bones.iter().enumerate() {
                if b.parent == Some(i) {
                    visit(bones, j, seq);
                }
            }
        }
        for (i, b) in bones.iter().enumerate() {
            if b.parent.is_none_or(|p| p >= bones.len()) {
                visit(bones, i, &mut seq);
            }
        }
        let mut first: Vec<String> = seq.into_iter().filter(|b| names.contains(b)).collect();
        first.extend(names.iter().filter(|g| !first.contains(g)).cloned().collect::<Vec<_>>());
        order = first;
    } else {
        order.sort_by(|a, b| natural_cmp(a, b));
    }
    let slots: Vec<usize> = mesh.attrs.layers.iter().enumerate().filter(|(_, l)| l.role == Role::VertexGroup).map(|(i, _)| i).collect();
    let mut by_name: HashMap<String, at::Layer> = slots.iter().map(|&i| (mesh.attrs.layers[i].name.clone(), mesh.attrs.layers[i].clone())).collect();
    for (s, n) in slots.iter().zip(&order) {
        if let Some(l) = by_name.remove(n) {
            mesh.attrs.layers[*s] = l;
        }
    }
    Ok(order)
}

/// Blender's `BLI_strcasecmp_natural`: case-insensitive, digit runs compared as numbers (fewer
/// leading zeros first on a tie), `.` before any other character, a shorter string first when
/// one ends, and a plain byte comparison when the rest is equal.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (s1, s2) = (a.as_bytes(), b.as_bytes());
    let at = |s: &[u8], i: usize| s.get(i).copied().unwrap_or(0);
    let (mut d1, mut d2) = (0usize, 0usize);
    let mut tie = Ordering::Equal;
    loop {
        if at(s1, d1).is_ascii_digit() && at(s2, d2).is_ascii_digit() {
            let (mut p1, mut p2) = (d1, d2);
            let (mut z1, mut z2) = (0, 0);
            while at(s1, p1) == b'0' {
                p1 += 1;
                z1 += 1;
            }
            while at(s2, p2) == b'0' {
                p2 += 1;
                z2 += 1;
            }
            let mut n = 0;
            loop {
                let (a1, a2) = (at(s1, p1 + n).is_ascii_digit(), at(s2, p2 + n).is_ascii_digit());
                if a1 && a2 {
                    n += 1;
                    continue;
                }
                if a1 {
                    return Ordering::Greater;
                }
                if a2 {
                    return Ordering::Less;
                }
                break;
            }
            let c = s1[p1..p1 + n].cmp(&s2[p2..p2 + n]);
            if c != Ordering::Equal {
                return c;
            }
            if tie == Ordering::Equal {
                tie = z1.cmp(&z2);
            }
            d1 += 1;
            while at(s1, d1).is_ascii_digit() {
                d1 += 1;
            }
            d2 += 1;
            while at(s2, d2).is_ascii_digit() {
                d2 += 1;
            }
        }
        if at(s1, d1) == 0 || at(s2, d2) == 0 {
            break;
        }
        let (c1, c2) = (at(s1, d1).to_ascii_lowercase(), at(s2, d2).to_ascii_lowercase());
        if c1 != c2 {
            if c1 == b'.' {
                return Ordering::Less;
            }
            if c2 == b'.' {
                return Ordering::Greater;
            }
            return c1.cmp(&c2);
        }
        d1 += 1;
        d2 += 1;
    }
    if tie != Ordering::Equal {
        return tie;
    }
    s1.cmp(s2)
}

/// Blender's Copy Vertex Group: a copy of group `name` (weights, membership, lock) named
/// `<name>_copy` (a name already ending in `_copy` is kept), numbered `.001`, `.002` ... when
/// taken. Returns the new name.
pub fn copy(mesh: &mut PolyMesh, name: &str) -> Result<String, String> {
    index(mesh, name)?;
    let base = if name.ends_with("_copy") { name.to_string() } else { format!("{name}_copy") };
    let taken = |n: &str| at::layers(mesh).iter().any(|l| l.name == n);
    let mut new = base.clone();
    let mut k = 1;
    while taken(&new) {
        new = format!("{base}.{k:03}");
        k += 1;
    }
    let src = Group::read(mesh, name)?;
    let (w, member) = (src.w, src.member);
    let mut g = Group::open(mesh, &new)?;
    g.w = w;
    g.member = member;
    g.write(mesh);
    if is_locked(mesh, name) {
        mesh.attrs.vgroup_locks.push(new.clone());
    }
    Ok(new)
}
