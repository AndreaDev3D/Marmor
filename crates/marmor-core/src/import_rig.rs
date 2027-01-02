//! Bones, weights and clips of a `.glb`: what `armature` and `animate` write comes back in, and
//! so does the skeleton of another program.
//!
//! Marmor's bones stand unturned in the axes of the model, and a pose turns each about its head.
//! Bones of other programs have axes of their own. So the heads come from the bind pose (the inverse
//! bind matrices, which belong to the points of the mesh as they are stored), and every key of a
//! clip is turned from the axes of its bone into those of the model.

use crate::animation::{nearest_quat, Clip, Ease, Motion, Track, MAX_SECONDS, MIN_STEP, TURNTABLE};
use crate::attributes::{self as at, AttrType, Bone, Domain, Role};
use crate::fmath::Fmath;
use crate::hash::{HashMap, HashSet};
use crate::import::{mat4_mul, mat4_transform_pt, node_local_matrix};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use serde_json::Value;

pub(crate) type Mat = [[f64; 4]; 4];
type Mat3 = [[f64; 3]; 3];

/// A part holds 256 layers of data at most; some stay free for other uses.
const MAX_BONES: usize = 240;
/// Numbers of one accessor at most.
const MAX_NUMBERS: usize = 64_000_000;
/// A key every so many degrees at least: between keys a file turns on the shortest way, Marmor each
/// of its three angles by itself.
const STEP_DEG: f64 = 10.0;

/// A joint of the file that became a bone.
#[derive(Clone, Debug)]
pub(crate) struct Joint {
    node: usize,
    bone: String,
    /// Where the bone stands in the bind pose, in the model's axes.
    bind: Mat,
    /// The same for what it hangs on.
    above: Mat,
    /// How far its head is from that of its parent (from the model's origin without one).
    offset: Vec3,
}

/// The skeleton of a part while its meshes are read.
#[derive(Default)]
pub(crate) struct Rig {
    pub joints: Vec<Joint>,
    bones: Vec<Bone>,
    /// Per vertex: bones and weights.
    weights: Vec<Vec<(usize, f32)>>,
    pub warning: Option<String>,
}

/// The numbers of accessor `i`, and how many belong to one element. `None`: not there, or not readable.
fn numbers(gltf: &Value, bin: &[u8], i: usize) -> Option<(usize, Vec<f64>)> {
    let acc = gltf.get("accessors")?.get(i)?;
    let view = gltf.get("bufferViews")?.get(acc.get("bufferView")?.as_u64()? as usize)?;
    let int = |v: &Value, key: &str| v.get(key).and_then(Value::as_u64).map_or(Some(0), |x| usize::try_from(x).ok());
    let wide = match acc.get("type")?.as_str()? {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => return None,
    };
    let kind = int(acc, "componentType")?;
    let (size, full) = match kind {
        5120 => (1, 127.0),
        5121 => (1, 255.0),
        5122 => (2, 32767.0),
        5123 => (2, 65535.0),
        5125 => (4, 1.0),
        5126 => (4, 1.0),
        _ => return None,
    };
    let share = if acc.get("normalized").and_then(Value::as_bool).unwrap_or(false) { 1.0 / full } else { 1.0 };
    let (count, start) = (int(acc, "count")?, int(view, "byteOffset")?.checked_add(int(acc, "byteOffset")?)?);
    let stride = match int(view, "byteStride")? {
        0 => wide * size,
        s => s,
    };
    // Reading stops at the first number outside the file, so a false count costs nothing.
    if count.checked_mul(wide)? > MAX_NUMBERS || count.checked_sub(1)?.checked_mul(stride)?.checked_add(start)? >= bin.len() {
        return None;
    }
    let read = |o: usize| -> Option<f64> {
        let b = bin.get(o..o.checked_add(size)?)?;
        let x = match kind {
            5120 => f64::from(b[0] as i8),
            5121 => f64::from(b[0]),
            5122 => f64::from(i16::from_le_bytes([b[0], b[1]])),
            5123 => f64::from(u16::from_le_bytes([b[0], b[1]])),
            5125 => f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            _ => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        };
        (x * share).is_finite().then_some(x * share)
    };
    let all: Option<Vec<f64>> = (0..count).flat_map(|e| (0..wide).map(move |c| (e, c))).map(|(e, c)| read(start + e * stride + c * size)).collect();
    Some((wide, all?))
}

/// The inverse of a matrix that moves, turns and scales.
fn inverse(m: &Mat) -> Option<Mat> {
    let col = |c: usize| Vec3::new(m[0][c], m[1][c], m[2][c]);
    let (a, b, c, t) = (col(0), col(1), col(2), col(3));
    let det = a.dot(b.cross(c));
    // Relative to its own size: a skeleton in centimetres has small numbers throughout.
    if !det.is_finite() || det.abs() <= 1e-12 * a.len() * b.len() * c.len() || det == 0.0 {
        return None;
    }
    let rows = [b.cross(c) / det, c.cross(a) / det, a.cross(b) / det];
    let mut out = [[0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    for (o, r) in out.iter_mut().zip(rows) {
        *o = [r.x, r.y, r.z, -r.dot(t)];
    }
    Some(out)
}

/// The axes of a matrix without its sizes.
fn turn_of(m: &Mat) -> Mat3 {
    let axis = |c: usize| Vec3::new(m[0][c], m[1][c], m[2][c]).normalized();
    let (a, b, c) = (axis(0), axis(1), axis(2));
    [[a.x, b.x, c.x], [a.y, b.y, c.y], [a.z, b.z, c.z]]
}

fn mul3(a: &Mat3, b: &Mat3) -> Mat3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn flip3(a: &Mat3) -> Mat3 {
    std::array::from_fn(|i| std::array::from_fn(|j| a[j][i]))
}

/// Degrees about x, then y, then z, the way round that is nearest to `near`.
fn angles(r: &Mat3, near: [f64; 3]) -> [f64; 3] {
    let y = (-r[2][0]).clamp(-1.0, 1.0).fasin();
    let (x, z) = if r[2][0].abs() < 0.999_999_9 { (r[2][1].fatan2(r[2][2]), r[1][0].fatan2(r[0][0])) } else { ((-r[1][2]).fatan2(r[1][1]), 0.0) };
    let a = [x, y, z].map(f64::to_degrees);
    let wind = |a: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| a[i] + 360.0 * ((near[i] - a[i]) / 360.0).round()) };
    let far = |a: &[f64; 3]| (0..3).map(|i| (a[i] - near[i]).abs()).sum::<f64>();
    let (p, q) = (wind(a), wind([a[0] + 180.0, 180.0 - a[1], a[2] + 180.0]));
    if far(&q) < far(&p) { q } else { p }
}

fn between(a: [f64; 4], b: [f64; 4], u: f64) -> [f64; 4] {
    let b = nearest_quat(Some(a), b);
    let half = (0..4).map(|i| a[i] * b[i]).sum::<f64>().clamp(-1.0, 1.0).facos();
    let (p, q) = if half < 1e-6 { (1.0 - u, u) } else { (((1.0 - u) * half).fsin() / half.fsin(), (u * half).fsin() / half.fsin()) };
    std::array::from_fn(|i| a[i] * p + b[i] * q)
}

/// A name a script can use: layers and clips allow no spaces, brackets or quotes.
fn plain(name: &str, other: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_whitespace() || "()[],=<>!\"'@:".contains(c) { '_' } else { c }).take(48).collect();
    let mut s = if s.is_empty() { other.to_string() } else { s };
    while s.len() > 56 {
        s.pop();
    }
    s
}

fn own_name(name: String, taken: &mut HashSet<String>) -> String {
    let mut own = name.clone();
    let mut n = 1;
    while !taken.insert(own.clone()) {
        n += 1;
        own = format!("{name}_{n}");
    }
    own
}

/// What every node hangs on.
fn parents(gltf: &Value) -> HashMap<usize, usize> {
    let nodes = gltf.get("nodes").and_then(Value::as_array).into_iter().flatten().enumerate();
    nodes.flat_map(|(i, n)| n.get("children").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).map(move |c| (c as usize, i))).collect()
}

impl Rig {
    /// Add the joints of a skin, whose mesh stands at `world` (in the model's axes), and return the bone
    /// of each joint.
    pub fn skin(&mut self, gltf: &Value, bin: &[u8], skin: usize, world: &Mat) -> Option<Vec<usize>> {
        let skin = gltf.get("skins")?.get(skin)?;
        let nodes = gltf.get("nodes")?.as_array()?;
        let list: Vec<usize> = skin.get("joints")?.as_array()?.iter().map(|j| j.as_u64().map(|j| j as usize).filter(|j| *j < nodes.len())).collect::<Option<_>>()?;
        if let Some(all) = list.iter().map(|n| self.joints.iter().position(|j| j.node == *n)).collect::<Option<Vec<_>>>() {
            return Some(all);
        }
        if self.bones.len() + list.len() > MAX_BONES {
            self.warning = Some(format!("the skeleton of the file has {} bones, more than {MAX_BONES}: it is left out", self.bones.len() + list.len()));
            return None;
        }
        let Some((16, inv)) = skin.get("inverseBindMatrices").and_then(Value::as_u64).and_then(|a| numbers(gltf, bin, a as usize)) else {
            self.warning = Some("a skeleton of the file has no bind pose: it is left out".into());
            return None;
        };
        // glTF stores columns.
        let binds: Option<Vec<Mat>> = list.iter().enumerate().map(|(k, _)| {
            let m = inv.get(k * 16..k * 16 + 16)?;
            Some(mat4_mul(world, &inverse(&std::array::from_fn(|r| std::array::from_fn(|c| m[c * 4 + r])))?))
        }).collect();
        let Some(binds) = binds else {
            self.warning = Some("the bind pose of a skeleton of the file has no inverse: it is left out".into());
            return None;
        };
        // What a joint hangs on, past nodes that are no joints, and where those put it. The reader
        // has refused nodes that hang in a ring.
        let up = parents(gltf);
        let place: HashMap<usize, usize> = list.iter().enumerate().map(|(k, n)| (*n, k)).collect();
        let hang = |k: usize| -> (Option<usize>, Mat) {
            let mut m: Mat = std::array::from_fn(|r| std::array::from_fn(|c| f64::from(u8::from(r == c))));
            let mut n = list[k];
            while let Some(&p) = up.get(&n) {
                if let Some(&j) = place.get(&p) {
                    return (Some(j), m);
                }
                m = mat4_mul(&node_local_matrix(&nodes[p]), &m);
                n = p;
            }
            (None, m)
        };
        let hung: Vec<(Option<usize>, Mat)> = (0..list.len()).map(hang).collect();
        let depth = |k: usize| std::iter::successors(hung[k].0, |p| hung[*p].0).count();
        let mut order: Vec<usize> = (0..list.len()).collect();
        order.sort_by_key(|&k| depth(k));

        let mut taken: HashSet<String> = self.bones.iter().map(|b| b.name.clone()).collect();
        let head = |k: usize| mat4_transform_pt(&binds[k], Vec3::ZERO);
        let mut bone_of = vec![0; list.len()];
        for k in order {
            // Two skins of one part may share joints.
            if let Some(b) = self.joints.iter().position(|j| j.node == list[k]) {
                bone_of[k] = b;
                continue;
            }
            let node = &nodes[list[k]];
            let (parent, chain) = &hung[k];
            let above = match parent {
                Some(p) => mat4_mul(&binds[*p], chain),
                // What a root hangs on follows from where it stands itself.
                None => inverse(&node_local_matrix(node)).map_or(binds[k], |m| mat4_mul(&binds[k], &m)),
            };
            let tail = node.get("extras").and_then(|e| e.get("marmor_tail")).and_then(Value::as_array).and_then(|t| {
                let n = |i: usize| t.get(i).and_then(Value::as_f64).filter(|x| x.is_finite());
                Some(mat4_transform_pt(&binds[k], Vec3::new(n(0)?, n(1)?, n(2)?)))
            });
            let name = plain(node.get("name").and_then(Value::as_str).unwrap_or(""), &format!("bone_{}", self.bones.len()));
            bone_of[k] = self.bones.len();
            let parent_bone = parent.map(|p| bone_of[p]);
            let tail = tail.unwrap_or_else(|| {
                // Towards the bones that hang on it; the last one goes on as its parent does.
                let next: Vec<usize> = (0..list.len()).filter(|c| hung[*c].0 == Some(k)).collect();
                let along = if next.is_empty() { parent.map_or(Vec3::ZERO, |p| (head(k) - head(p)) * 0.5) } else { next.iter().fold(Vec3::ZERO, |s, c| s + head(*c)) / next.len() as f64 - head(k) };
                head(k) + along
            });
            let tail = if (tail - head(k)).len() > 1e-6 { tail } else { head(k) + Vec3::Z * 0.05 };
            let name = own_name(name, &mut taken);
            self.joints.push(Joint { node: list[k], bone: name.clone(), bind: binds[k], above, offset: head(k) });
            self.bones.push(Bone { name, head: head(k), tail, parent: parent_bone, ext: Default::default() });
        }
        Some(bone_of)
    }

    /// The weights of one mesh of the skin: `bone_of` from [`Self::skin`], `verts` the vertex each point
    /// of the file became.
    pub fn weigh(&mut self, gltf: &Value, bin: &[u8], prim: &Value, bone_of: &[usize], verts: &[usize]) {
        let Some(attrs) = prim.get("attributes") else { return };
        let read = |key: String| attrs.get(key)?.as_u64().and_then(|a| numbers(gltf, bin, a as usize)).filter(|(wide, v)| *wide == 4 && v.len() == verts.len() * 4);
        let most = verts.iter().max().map_or(0, |m| m + 1);
        if self.weights.len() < most {
            self.weights.resize(most, Vec::new());
        }
        // Points that were joined have the same weights: the first one gives them.
        let first: Vec<bool> = {
            let mut seen = HashSet::default();
            verts.iter().map(|v| self.weights[*v].is_empty() && seen.insert(*v)).collect()
        };
        for set in 0..8 {
            let (Some((_, joints)), Some((_, shares))) = (read(format!("JOINTS_{set}")), read(format!("WEIGHTS_{set}"))) else { return };
            for (i, &v) in verts.iter().enumerate().filter(|(i, _)| first[*i]) {
                for c in i * 4..i * 4 + 4 {
                    let (Some(&bone), share) = (bone_of.get(joints[c] as usize), shares[c] as f32) else { continue };
                    if share > 0.0 {
                        match self.weights[v].iter_mut().find(|w| w.0 == bone) {
                            Some(w) => w.1 += share,
                            None => self.weights[v].push((bone, share)),
                        }
                    }
                }
            }
        }
    }

    /// Put bones and weights on the finished mesh; `copies` are the vertices that were added to it
    /// since, each with the one it was made from.
    pub fn dress(&mut self, mesh: &mut PolyMesh, copies: &[(usize, usize)]) {
        if self.bones.is_empty() {
            return;
        }
        self.weights.resize(mesh.verts.len(), Vec::new());
        for &(from, to) in copies {
            if from < self.weights.len() && to < self.weights.len() {
                self.weights[to] = self.weights[from].clone();
            }
        }
        for (b, bone) in self.bones.iter().enumerate() {
            let of_bone: Vec<(usize, f32)> = self.weights.iter().enumerate().filter_map(|(v, w)| Some((v, w.iter().find(|w| w.0 == b)?.1))).collect();
            if of_bone.is_empty() {
                continue;
            }
            match at::ensure_layer(mesh, &bone.name, Domain::Point, AttrType::Float, Role::VertexGroup) {
                Ok(layer) => of_bone.iter().for_each(|&(v, w)| at::write(mesh, layer, &[v], |_| [w, 0.0, 0.0, 0.0])),
                Err(e) => self.warning = Some(format!("bone '{}': {e}", bone.name)),
            }
        }
        at::set_bones(mesh, std::mem::take(&mut self.bones));
    }
}

/// The clips of the file for the skeletons of its parts, and how many movements they have that are
/// left out (of nodes that are no bones, and of shapes).
pub(crate) fn clips(gltf: &Value, bin: &[u8], parts: &[(String, Vec<Joint>)]) -> (Vec<Clip>, usize) {
    let mut out: Vec<Clip> = Vec::new();
    let (mut lost, mut taken) = (0, HashSet::default());
    taken.insert(TURNTABLE.to_string());
    // Two skeletons may have a bone of the same name; then a track says which part it is for.
    let mut by_name: HashMap<&str, HashSet<usize>> = HashMap::default();
    parts.iter().flat_map(|p| &p.1).for_each(|j| { by_name.entry(&j.bone).or_default().insert(j.node); });
    for (i, a) in gltf.get("animations").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let mut clip = Clip::new("");
        clip.looped = a.get("extras").and_then(|e| e.get("marmor_loop")).and_then(Value::as_bool).unwrap_or(false);
        let mut end = 0.0f64;
        for ch in a.get("channels").and_then(Value::as_array).into_iter().flatten() {
            let Some((node, path, mut curve)) = channel(gltf, bin, a, ch) else {
                lost += 1;
                continue;
            };
            curve.keys.retain(|k| k.0 <= MAX_SECONDS);
            let of: Vec<(&String, &Joint)> = parts.iter().flat_map(|(n, js)| js.iter().filter(|j| j.node == node).map(move |j| (n, j))).collect();
            if of.is_empty() || curve.keys.is_empty() {
                lost += 1;
                continue;
            }
            end = end.fmax(curve.keys[curve.keys.len() - 1].0);
            for (part, joint) in of {
                let several = by_name.get(joint.bone.as_str()).is_some_and(|n| n.len() > 1);
                let Some((motion, keys)) = turned(gltf, joint, path, &curve.keys) else { continue };
                let ease = if curve.steps { Ease::Step } else { Ease::Linear };
                clip.put(Track { target: joint.bone.clone(), part: several.then(|| part.clone()), motion, ease, round: motion == Motion::Turn, keys });
            }
        }
        if clip.tracks.is_empty() {
            continue;
        }
        if end >= MIN_STEP {
            clip.length = Some(end);
        }
        clip.name = own_name(plain(a.get("name").and_then(Value::as_str).unwrap_or(""), &format!("clip_{i}")), &mut taken);
        if clip.looped {
            // The numbers of a file are rounded: a last pose that is the first is made so exactly.
            for t in &mut clip.tracks {
                let (first, last) = (t.keys[0].1, t.keys.len() - 1);
                let goal: [f64; 3] = std::array::from_fn(|k| if t.round { first[k] + 360.0 * ((t.keys[last].1[k] - first[k]) / 360.0).round() } else { first[k] });
                if last > 0 && (0..3).all(|k| (t.keys[last].1[k] - goal[k]).abs() < if t.round { 0.05 } else { 1e-4 }) {
                    t.keys[last].1 = goal;
                }
            }
        }
        if clip.check().is_err() {
            clip.looped = false;
        }
        out.push(clip);
    }
    (out, lost)
}

#[derive(Clone, Copy, PartialEq)]
enum Path {
    Turn,
    Move,
    Scale,
}

/// The values of a channel over time; three numbers, or the four of a rotation.
struct Keys {
    steps: bool,
    keys: Vec<(f64, [f64; 4])>,
}

fn channel(gltf: &Value, bin: &[u8], animation: &Value, channel: &Value) -> Option<(usize, Path, Keys)> {
    let target = channel.get("target")?;
    let (path, wide) = match target.get("path")?.as_str()? {
        "rotation" => (Path::Turn, 4),
        "translation" => (Path::Move, 3),
        "scale" => (Path::Scale, 3),
        _ => return None,
    };
    let sampler = animation.get("samplers")?.get(channel.get("sampler")?.as_u64()? as usize)?;
    let read = |key: &str| numbers(gltf, bin, sampler.get(key)?.as_u64()? as usize);
    let ((1, times), (w, values)) = (read("input")?, read("output")?) else { return None };
    let way = sampler.get("interpolation").and_then(Value::as_str).unwrap_or("LINEAR");
    let cubic = way == "CUBICSPLINE";
    if w != wide || values.len() != times.len() * wide * if cubic { 3 } else { 1 } || times.windows(2).any(|t| t[1] < t[0]) || times.first().is_some_and(|t| *t < 0.0) {
        return None;
    }
    // A cubic key has its slope before, its value and its slope after.
    let get = |k: usize, which: usize| -> [f64; 4] {
        let o = if cubic { (k * 3 + which) * wide } else { k * wide };
        std::array::from_fn(|i| if i < wide { values[o + i] } else { 0.0 })
    };
    let unit = |q: [f64; 4]| -> [f64; 4] {
        let l = q.iter().map(|x| x * x).sum::<f64>().sqrt();
        if path != Path::Turn { q } else if l > 1e-9 { q.map(|x| x / l) } else { [0.0, 0.0, 0.0, 1.0] }
    };
    let mut keys: Vec<(f64, [f64; 4])> = Vec::new();
    let mut add = |t: f64, v: [f64; 4]| {
        if keys.last().is_none_or(|k| t - k.0 >= MIN_STEP) {
            keys.push((t, unit(v)));
        }
    };
    for k in 0..times.len() {
        add(times[k], get(k, 1));
        let Some(&next) = times.get(k + 1) else { break };
        let (h, a, b) = (next - times[k], get(k, 1), get(k + 1, 1));
        if cubic {
            let (da, db) = (get(k, 2), get(k + 1, 0));
            for s in 1..8 {
                let u = f64::from(s) / 8.0;
                let (u2, u3) = (u * u, u * u * u);
                add(times[k] + h * u, std::array::from_fn(|i| (2.0 * u3 - 3.0 * u2 + 1.0) * a[i] + (u3 - 2.0 * u2 + u) * h * da[i] + (3.0 * u2 - 2.0 * u3) * b[i] + (u3 - u2) * h * db[i]));
            }
        } else if way == "LINEAR" && path == Path::Turn {
            let (a, b) = (unit(a), unit(b));
            let turn = 2.0 * (0..4).map(|i| a[i] * b[i]).sum::<f64>().abs().clamp(0.0, 1.0).facos().to_degrees();
            let n = (turn / STEP_DEG).ceil() as usize;
            (1..n).for_each(|s| add(times[k] + h * s as f64 / n as f64, between(a, b, s as f64 / n as f64)));
        }
    }
    Some((target.get("node")?.as_u64()? as usize, path, Keys { steps: way == "STEP", keys }))
}

/// The keys of one channel as Marmor holds them.
type Channel = (Motion, Vec<(f64, [f64; 3])>);

/// The keys of a joint as Marmor moves a bone, in the model's axes. `None`: it stays at rest.
fn turned(gltf: &Value, joint: &Joint, path: Path, keys: &[(f64, [f64; 4])]) -> Option<Channel> {
    let (own, above) = (turn_of(&joint.bind), turn_of(&joint.above));
    let (motion, out): (Motion, Vec<(f64, [f64; 3])>) = match path {
        Path::Turn => {
            let mut near = [0.0; 3];
            let list = keys.iter().map(|&(t, q)| {
                near = angles(&mul3(&mul3(&above, &crate::instancing::quat_to_mat3(q)), &flip3(&own)), near);
                (t, near)
            });
            (Motion::Turn, list.collect())
        }
        Path::Move => (Motion::Move, keys.iter().map(|&(t, v)| (t, (mat4_transform_pt(&joint.above, Vec3::new(v[0], v[1], v[2])) - joint.offset).to_array())).collect()),
        Path::Scale => {
            // Relative to the size at rest. Sizes along turned axes become those along the model's.
            let m = node_local_matrix(gltf.get("nodes")?.get(joint.node)?);
            let rest: [f64; 3] = std::array::from_fn(|c| Vec3::new(m[0][c], m[1][c], m[2][c]).len());
            if rest.iter().any(|r| *r < 1e-9) {
                return None;
            }
            (Motion::Scale, keys.iter().map(|&(t, v)| (t, std::array::from_fn(|i| (0..3).map(|j| own[i][j] * own[i][j] * v[j] / rest[j]).sum()))).collect())
        }
    };
    let (rest, small) = match motion {
        Motion::Turn => (0.0, 1e-3),
        Motion::Move => (0.0, 1e-7),
        _ => (1.0, 1e-5),
    };
    let still = out.iter().all(|k| k.1.iter().all(|x| (x - rest).abs() < small));
    (!still).then_some((motion, out))
}
