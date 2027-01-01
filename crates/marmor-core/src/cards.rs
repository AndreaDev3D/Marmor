//! Cards in a game asset: hair, brows, leaves, feathers.
//!
//! A sheet with a picture of strands on it is see-through, so `game_ready` leaves it out of the
//! baked texture. Cards that cross may not share a part, so a head of hair comes in twenty, and
//! each would be a draw call of its own with all its triangles at every distance. Here the parts of
//! one piece that wear the same material become one mesh for each level. A strip of a few triangles
//! has nothing to collapse, so a lower level leaves whole cards out, first where many lie on each
//! other, and where the ground would lie bare the nearest card grows wider.

use crate::attributes as at;
use crate::bvh::{closest_pt_on_tri, TriBvh};
use crate::fmath::Fmath;
use crate::hash::HashMap;
use crate::math::{Aabb, Vec3};
use crate::mesh::{Material, PolyMesh};
use crate::separate::shell_ids;
use crate::texture::AlphaMode;
use std::collections::BTreeSet;

/// Parts of one kind are cards when they have this many loose shells or more ...
const MIN_CARDS: usize = 8;
/// ... of this many triangles at most, on average.
const CARD_TRIS: usize = 64;
/// A sheet with a cut-out picture may have more: a wide leaf or a sail needs them to bend.
const SHEET_TRIS: usize = 256;
/// A card grows up to this many times its own area: more, and hair turns into planks.
const WIDEST: f64 = 3.0;

/// Parts that become one mesh for each level.
pub(crate) struct Set {
    pub name: String,
    pub parts: Vec<String>,
    /// The parts by kind (names that differ only in the number at the end), as places in `parts`.
    /// Brows are smaller than the locks beside them; each kind loses its own share.
    kinds: Vec<Vec<usize>>,
}

/// The name without the number at its end: `head_hair_12` is a `head_hair`.
fn kind(name: &str) -> &str {
    let k = name.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches(['_', '.', '-']);
    if k.is_empty() { name } else { k }
}

fn tris(m: &PolyMesh, f: usize) -> usize {
    m.faces[f].verts.len().saturating_sub(2)
}

/// How many triangles a card of this part may have.
fn most_tris(m: &PolyMesh) -> usize {
    let cut_out = only_material(m).and_then(|m| m.maps.as_deref()).is_some_and(|m| matches!(m.alpha, AlphaMode::Mask(_)));
    if m.surface && cut_out { SHEET_TRIS } else { CARD_TRIS }
}

fn are_cards<'a>(parts: impl Iterator<Item = &'a PolyMesh>) -> bool {
    let (n, t, most) = parts.fold((0, 0, 0), |(n, t, most), m| {
        let k = shell_ids(m).1;
        (n + k, t + (0..m.faces.len()).map(|f| tris(m, f)).sum::<usize>(), most + k * most_tris(m))
    });
    n >= MIN_CARDS && t <= most
}

/// However few they are: is each loose shell, on average, as small as a card?
fn small_cards(m: &PolyMesh) -> bool {
    let n = shell_ids(m).1;
    n > 0 && (0..m.faces.len()).map(|f| tris(m, f)).sum::<usize>() <= n * most_tris(m)
}

/// The one material that all faces wear.
fn only_material(m: &PolyMesh) -> Option<&Material> {
    let id = m.faces.first()?.mat_id;
    m.faces.iter().all(|f| f.mat_id == id).then(|| m.materials.get(id as usize))?
}

/// Which of the see-through `parts` of one piece become a mesh together: those that wear the same
/// material, when there are cards among them. `piece`: the name of the piece's own meshes and of its
/// group; `alone`: the piece has no other mesh, so the first set takes its name.
pub(crate) fn sets(parts: &[(&str, &PolyMesh)], piece: &str, group: &str, alone: bool, taken: &mut Vec<String>) -> Vec<Set> {
    let mut by: Vec<(&Material, Vec<usize>)> = Vec::new();
    for (i, (_, m)) in parts.iter().enumerate() {
        let Some(mat) = only_material(m) else { continue };
        match by.iter_mut().find(|b| b.0 == mat) {
            Some(b) => b.1.push(i),
            None => by.push((mat, vec![i])),
        }
    }
    let mut out = Vec::new();
    for (mat, own) in by {
        let mut kinds: Vec<(&str, Vec<usize>)> = Vec::new();
        for (k, &i) in own.iter().enumerate() {
            let what = kind(parts[i].0);
            match kinds.iter_mut().find(|x| x.0 == what) {
                Some(x) => x.1.push(k),
                None => kinds.push((what, vec![k])),
            }
        }
        // A few cut-out cards (three feathers tied together) count when a group asks for them.
        let few = || !group.is_empty() && mat.maps.as_deref().is_some_and(|m| matches!(m.alpha, AlphaMode::Mask(_))) && own.iter().all(|&i| small_cards(parts[i].1));
        if !kinds.iter().any(|(_, ks)| are_cards(ks.iter().map(|&k| parts[own[k]].1))) && !few() {
            continue;
        }
        let what = if kinds.len() == 1 { kinds[0].0 } else { mat.name.as_str() };
        let what = what.strip_prefix(group).map_or(what, |w| w.trim_start_matches('_'));
        let what: String = what.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let base = format!("{piece}_{}", if what.is_empty() { "cards" } else { &what });
        let name = if alone && out.is_empty() { piece.to_string() } else { (1..).map(|k| if k == 1 { base.clone() } else { format!("{base}_{k}") }).find(|n| !taken.contains(n)).unwrap_or(base) };
        taken.push(name.clone());
        out.push(Set { name, parts: own.iter().map(|&i| parts[i].0.to_string()).collect(), kinds: kinds.into_iter().map(|k| k.1).collect() });
    }
    out
}

struct Card {
    part: usize,
    faces: Vec<usize>,
    tris: usize,
    area: f64,
    at: Vec3,
}

/// The cards of one kind, all their faces as one mesh, and the card of each of these.
fn cards(parts: &[&PolyMesh], of: &[usize]) -> (Vec<Card>, PolyMesh, Vec<usize>) {
    let (mut out, mut all, mut card_of): (Vec<Card>, _, _) = (Vec::new(), PolyMesh::new(), Vec::new());
    for &part in of {
        let m = parts[part];
        let (ids, n) = shell_ids(m);
        let first = out.len();
        out.extend((0..n).map(|_| Card { part, faces: Vec::new(), tris: 0, area: 0.0, at: Vec3::ZERO }));
        for (f, id) in ids.into_iter().enumerate() {
            let (c, a) = (&mut out[first + id], m.face_area(f));
            c.faces.push(f);
            c.tris += tris(m, f);
            c.area += a;
            c.at += m.face_centroid(f) * a;
            card_of.push(first + id);
        }
        out[first..].iter_mut().for_each(|c| c.at = c.at * (1.0 / c.area.fmax(1e-300)));
        all.append_mesh(m);
    }
    (out, all, card_of)
}

/// How much of what lies under them the cards hide: the part of their picture that is not cut out.
fn solid(m: &PolyMesh) -> f64 {
    let Some(maps) = only_material(m).and_then(|x| x.maps.as_ref()) else { return 0.6 };
    let (Some(image), AlphaMode::Mask(cut)) = (maps.base_color.as_ref(), maps.alpha) else { return 0.6 };
    let (mut all, mut hides) = (0.0f64, 0.0f64);
    for f in m.faces.iter().filter(|f| f.uvs.len() == f.verts.len()) {
        let n = f.uvs.len() as f32;
        let mid: [f32; 2] = std::array::from_fn(|k| f.uvs.iter().map(|q| q[k]).sum::<f32>() / n);
        for q in &f.uvs {
            all += 1.0;
            hides += if image.sample(std::array::from_fn(|k| (q[k] + mid[k]) * 0.5), 0)[3] >= cut { 1.0 } else { 0.0 };
        }
    }
    if all > 0.0 { (hides / all).clamp(0.1, 0.9) } else { 0.6 }
}

/// A place on the head: how much of it there is, how many cards lay over it, and how many are left.
struct Spot {
    size: f64,
    all: usize,
    left: usize,
}

/// A number that sorts like `x`.
fn sorts_like(x: f64) -> u64 {
    let b = x.to_bits();
    if b >> 63 == 1 { !b } else { b | 1 << 63 }
}

/// Leaves cards out until one fewer would be below `want` triangles: always the one that covers
/// least of what no other covers, for each triangle it costs. So the many layers on the crown go
/// before the one thin layer over the ears. Per card how much larger it must be to hide what the
/// ones beside it hid; `None` when it goes.
fn thin(cards: &[Card], all: &PolyMesh, card_of: &[usize], want: usize) -> Vec<Option<f64>> {
    let bvh = TriBvh::build(all);
    let near = 0.25 * (cards.iter().map(|c| c.area).sum::<f64>() / cards.len() as f64).sqrt();
    let lie: Vec<(Spot, Vec<u32>)> = crate::par::each(all.faces.len(), |f| {
        let p = all.face_centroid(f);
        let (r, mut found) = (Vec3::new(near, near, near), Vec::new());
        bvh.query_aabb(&Aabb { min: p - r, max: p + r }, 0.0, &mut found);
        let mut under: Vec<u32> = found.into_iter().map(|t| &bvh.tris()[t]).filter(|t| (closest_pt_on_tri(p, t.v0, t.v1, t.v2) - p).len() <= near).map(|t| card_of[t.face_idx] as u32).collect();
        under.push(card_of[f] as u32);
        under.sort_unstable();
        under.dedup();
        // Where four cards lie on each other, each has a quarter of the ground.
        (Spot { size: all.face_area(f) / under.len() as f64, all: under.len(), left: under.len() }, under)
    });
    let mut over: Vec<Vec<u32>> = vec![Vec::new(); cards.len()];
    lie.iter().enumerate().for_each(|(k, (_, under))| under.iter().for_each(|&c| over[c as usize].push(k as u32)));
    let mut spots: Vec<Spot> = lie.into_iter().map(|x| x.0).collect();
    // A spot of `left` cards loses `size * solid * (1 - solid)^(left - 1)` with one of them. Under a
    // hundred layers that is next to nothing, but it still tells the crown from its rim, which has
    // half as many: so it is the logarithm that counts. Per triangle of the card.
    let solid = solid(all);
    let through = (1.0 - solid).fln();
    let dim: Vec<f64> = std::iter::successors(Some(1.0), |x| Some(x * (1.0 - solid))).take_while(|x| *x > 1e-18).collect();
    let rank = |c: usize, spots: &[Spot]| {
        let least = over[c].iter().map(|&k| spots[k as usize].left).min().unwrap_or(0);
        let lost: f64 = over[c].iter().map(|&k| &spots[k as usize]).map(|s| s.size * dim.get(s.left - least).copied().unwrap_or(0.0)).sum();
        (sorts_like(least as f64 * through + (lost / cards[c].tris.max(1) as f64).fmax(1e-300).fln()), c)
    };
    // The next to go is first. What a card costs only grows, so it is measured again when it comes up.
    let mut queue: BTreeSet<(u64, usize)> = crate::par::each(cards.len(), |c| rank(c, &spots)).into_iter().collect();
    let mut left: usize = cards.iter().map(|c| c.tris).sum();
    let mut stays = vec![true; cards.len()];
    while queue.len() > 1 {
        let Some(first) = queue.pop_first() else { break };
        let now = rank(first.1, &spots);
        if now > first && queue.first().is_some_and(|n| *n < now) {
            queue.insert(now);
            continue;
        }
        let gone = first.1;
        if left < want + cards[gone].tris {
            break;
        }
        left -= cards[gone].tris;
        stays[gone] = false;
        over[gone].iter().for_each(|&k| spots[k as usize].left -= 1);
    }
    let mut kept = all.clone();
    let mut at = 0;
    kept.faces.retain(|_| {
        at += 1;
        stays[card_of[at - 1]]
    });
    let face_card: Vec<usize> = card_of.iter().copied().filter(|&c| stays[c]).collect();
    let kept = TriBvh::build(&kept);
    let next: Vec<Option<usize>> = crate::par::each(spots.len(), |k| if spots[k].left == spots[k].all { None } else { kept.closest_point(all.face_centroid(k)).map(|h| face_card[h.face_idx]) });
    let mut larger = vec![1.0; cards.len()];
    for (s, c) in spots.iter().zip(next).filter_map(|(s, c)| Some((s, c?))) {
        let through = |cards: usize| (1.0 - solid).fpowf(cards as f64);
        let lost = through(s.left) - through(s.all);
        larger[c] += s.size * lost / (solid * cards[c].area.fmax(1e-300));
    }
    larger.into_iter().zip(stays).map(|(f, s)| s.then_some(f)).collect()
}

/// Where the points of a card go when it gets `f` times as large: across its strands, which run
/// along the longer side of its piece of the picture. One without a flat picture grows as a whole.
fn widened(m: &PolyMesh, c: &Card, f: f64) -> Vec<(usize, Vec3)> {
    // Per point: its place in the picture and the ways along u and v, weighted by area.
    let mut at: HashMap<usize, ([f64; 2], [Vec3; 2], f64)> = HashMap::default();
    let mut flat = true;
    for &fi in &c.faces {
        let face = &m.faces[fi];
        if face.uvs.len() != face.verts.len() {
            flat = false;
            break;
        }
        for t in m.triangulate_face_corners(fi) {
            let p = t.map(|k| m.verts[face.verts[k]]);
            let q = t.map(|k| [f64::from(face.uvs[k][0]), f64::from(face.uvs[k][1])]);
            let (e, g) = (p[1] - p[0], p[2] - p[0]);
            let (a, b) = ([q[1][0] - q[0][0], q[1][1] - q[0][1]], [q[2][0] - q[0][0], q[2][1] - q[0][1]]);
            let det = a[0] * b[1] - a[1] * b[0];
            let area = e.cross(g).len();
            let ways = if det.abs() > 1e-14 { [(e * b[1] - g * a[1]) * (area / det), (g * a[0] - e * b[0]) * (area / det)] } else { [Vec3::ZERO; 2] };
            let area = if det.abs() > 1e-14 { area } else { 0.0 };
            for (k, uv) in t.iter().zip(q) {
                let x = at.entry(face.verts[*k]).or_insert((uv, [Vec3::ZERO; 2], 0.0));
                flat &= (x.0[0] - uv[0]).abs() < 1e-5 && (x.0[1] - uv[1]).abs() < 1e-5;
                x.1[0] += ways[0];
                x.1[1] += ways[1];
                x.2 += area;
            }
        }
    }
    let mut points: Vec<usize> = c.faces.iter().flat_map(|&f| m.faces[f].verts.iter().copied()).collect();
    points.sort_unstable();
    points.dedup();
    if !flat || points.iter().any(|v| at.get(v).is_none_or(|x| x.2 <= 0.0)) {
        let s = f.sqrt();
        return points.into_iter().map(|v| (v, c.at + (m.verts[v] - c.at) * s)).collect();
    }
    let of = |v: usize, k: usize| (at[&v].0[k], at[&v].1[k] * (1.0 / at[&v].2));
    let side = |k: usize| {
        let (lo, hi) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| (lo.fmin(of(v, k).0), hi.fmax(of(v, k).0)));
        ((lo + hi) * 0.5, (hi - lo) * points.iter().map(|&v| of(v, k).1.len()).sum::<f64>() / points.len() as f64)
    };
    let (u, v) = (side(0), side(1));
    // A card that is about as wide as long grows both ways.
    let grow = if u.1 * 1.4 < v.1 { [f, 1.0] } else if v.1 * 1.4 < u.1 { [1.0, f] } else { [f.sqrt(); 2] };
    points.into_iter().map(|p| (p, m.verts[p] + of(p, 0).1 * ((of(p, 0).0 - u.0) * (grow[0] - 1.0)) + of(p, 1).1 * ((of(p, 1).0 - v.0) * (grow[1] - 1.0)))).collect()
}

/// The cards of a part that stay, with their bones, keys and shading.
fn take(m: &PolyMesh, keep: &[bool], moved: &[(usize, Vec3)]) -> Result<(PolyMesh, Vec<Vec<Vec3>>), String> {
    let normals = m.compute_corner_normals().into_iter().zip(keep).filter(|x| *x.1).map(|x| x.0).collect();
    // A point that several cards share goes to the middle of where they want it.
    let mut wide = m.clone();
    let mut moved = moved.to_vec();
    moved.sort_by_key(|x| x.0);
    for of in moved.chunk_by(|a, b| a.0 == b.0) {
        let v = of[0].0;
        wide.verts[v] = m.verts[v] + of.iter().fold(Vec3::ZERO, |s, x| s + (x.1 - m.verts[v])) * (1.0 / of.len() as f64);
    }
    let (mut out, old) = crate::mask_extract::keep_faces(&wide, keep);
    out.attrs = Default::default();
    out.marks = Default::default();
    out.materials = only_material(m).into_iter().cloned().collect();
    out.faces.iter_mut().for_each(|f| f.mat_id = 0);
    for b in at::bones(m) {
        let Some(w) = at::point_weights(m, &b.name) else { continue };
        let mut g = crate::vgroups::Group::open(&mut out, &b.name)?;
        old.iter().enumerate().filter(|(_, &v)| w[v] > 0.0).for_each(|(i, &v)| g.set(i, w[v]));
        g.write(&mut out);
    }
    at::set_bones(&mut out, at::bones(m).to_vec());
    crate::shape_keys::pick(&mut out, m, &old)?;
    Ok((out, normals))
}

/// The mesh of a set at `share` of its triangles, on the skeleton `bones`.
pub(crate) fn level(set: &Set, parts: &[&PolyMesh], share: f64, bones: &[at::Bone]) -> Result<PolyMesh, String> {
    let mut keep: Vec<Vec<bool>> = parts.iter().map(|m| vec![true; m.faces.len()]).collect();
    let mut moved: Vec<Vec<(usize, Vec3)>> = vec![Vec::new(); parts.len()];
    for of in &set.kinds {
        // A few sheets among the cards (lashes in one strip) stay as they are.
        if share >= 1.0 || !are_cards(of.iter().map(|&k| parts[k])) {
            continue;
        }
        let (cards, all, card_of) = cards(parts, of);
        let full: usize = cards.iter().map(|c| c.tris).sum();
        for (c, larger) in cards.iter().zip(thin(&cards, &all, &card_of, (full as f64 * share).round() as usize)) {
            match larger {
                None => c.faces.iter().for_each(|&f| keep[c.part][f] = false),
                Some(f) if f > 1.0 + 1e-9 => moved[c.part].extend(widened(parts[c.part], c, f.fmin(WIDEST))),
                Some(_) => {}
            }
        }
    }
    let taken = parts.iter().zip(&keep).zip(&moved).filter(|((_, k), _)| k.contains(&true)).map(|((m, k), v)| take(m, k, v)).collect::<Result<Vec<_>, _>>()?;
    let refs: Vec<&PolyMesh> = taken.iter().map(|t| &t.0).collect();
    let mut out = PolyMesh::new();
    refs.iter().for_each(|m| out.append_mesh(m));
    out.smooth_angle_deg = refs.first().and_then(|m| m.smooth_angle_deg);
    crate::armature::join_rigs(&mut out, &refs, bones)?;
    crate::shape_keys::join(&mut out, &refs)?;
    // Hair is shaded like the round head it lies on: every card keeps the normals it had.
    let normals: Vec<Vec<Vec3>> = taken.iter().flat_map(|t| t.1.iter().cloned()).collect();
    crate::marks::set_custom_normals(&mut out, &normals);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_that_two_cards_share_goes_to_the_middle() {
        let mut m = PolyMesh::new();
        for p in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]] {
            m.add_vert(Vec3::new(p[0], p[1], 0.0));
        }
        m.add_face(vec![0, 1, 2, 3], 0, None);
        m.add_face(vec![2, 4, 5, 6], 0, None);
        let (a, b) = (Vec3::new(1.2, 1.0, 0.0), Vec3::new(1.0, 0.6, 0.0));
        for moved in [[(2, a), (2, b)], [(2, b), (2, a)]] {
            let (out, _) = take(&m, &[true, true], &moved).expect("both cards");
            assert!((out.verts[2] - Vec3::new(1.1, 0.8, 0.0)).len() < 1e-12, "{:?}", out.verts[2]);
        }
    }
}
