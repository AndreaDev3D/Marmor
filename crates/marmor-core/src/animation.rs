//! Named clips that move joints and bones over time: `animate("open", "door", [(0, 0), (1, 80)])`.
//!
//! A clip holds tracks, each with keys (seconds, value). A part turns about or slides along the
//! axis of its joint; a bone turns, moves and grows from its rest pose in the axes of the model,
//! as `pose` writes it. [`Curve`] is the movement between the keys. The `.glb` and USD writers and
//! the pictures of a pose all read it, so they agree.

use crate::attributes::Bone;
use crate::export::NodeRig;
use crate::fmath::Fmath;
use crate::instancing::quat_to_mat3;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::rig::JointKind;
use crate::scene::{Scene, SceneError};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Longest clip, in seconds.
pub const MAX_SECONDS: f64 = 3600.0;
/// Largest angle of a key, in degrees: a thousand turns.
pub const MAX_ANGLE: f64 = 360_000.0;
/// Smallest time between two keys.
pub const MIN_STEP: f64 = 0.001;
/// The clip every scene has: the model turns once around, in this many seconds and film frames.
pub const TURNTABLE: &str = "turntable";
const TURN: f64 = 5.04;
const TURN_FRAMES: usize = 72;
/// Frames per second of a film, and its longest length in frames: a longer clip gets fewer a second.
const FILM_RATE: f64 = 25.0;
const MAX_FRAMES: usize = 750;
const EPS: f64 = 1e-9;

/// The movement from one key to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ease {
    /// Constant speed.
    Linear,
    /// Hold the value, then jump.
    Step,
    /// Speed up and slow down; at rest where the movement turns back. Never passes a key's value.
    Smooth,
}

impl Ease {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "linear" => Ok(Self::Linear),
            "step" | "constant" => Ok(Self::Step),
            "smooth" | "bezier" => Ok(Self::Smooth),
            other => Err(format!("unknown ease '{other}' (valid: smooth, linear, step)")),
        }
    }
}

/// What a track changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// A part, by its joint: degrees about the axis or a length along it (the first number).
    Joint,
    /// A bone: degrees about x, then y, then z.
    Turn,
    /// A bone: distance from its rest place.
    Move,
    /// A bone: size along x, y and z.
    Scale,
}

impl Motion {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Joint => "joint",
            Self::Turn => "turn",
            Self::Move => "move",
            Self::Scale => "scale",
        }
    }
}

/// One movement of one part or bone.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub target: String,
    /// Only the skeleton of this part (bones; `None` = every skeleton with such a bone).
    pub part: Option<String>,
    pub motion: Motion,
    pub ease: Ease,
    /// The value is an angle that may go round: 360 degrees more is the same pose.
    pub round: bool,
    /// (seconds, value), in order.
    pub keys: Vec<(f64, [f64; 3])>,
}

impl Track {
    /// Full turns to add to `first` so that it is the nearest pose after `last`.
    fn turns(&self, last: [f64; 3], first: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| {
            let x = (last[i] - first[i]) / 360.0;
            // Half a turn is as far either way: go back.
            if self.round { x.signum() * (x.abs() - 0.5 - EPS).ceil().fmax(0.0) * 360.0 } else { 0.0 }
        })
    }

    fn same_pose(&self, a: [f64; 3], b: [f64; 3]) -> bool {
        let t = self.turns(a, b);
        (0..3).all(|i| (a[i] - b[i] - t[i]).abs() < 1e-6)
    }
}

/// A named movement of the scene.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub name: String,
    /// Starts again at its end.
    pub looped: bool,
    /// Length in seconds; without it the last key ends the clip.
    pub length: Option<f64>,
    pub tracks: Vec<Track>,
}

impl Clip {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_string(), looped: false, length: None, tracks: Vec::new() }
    }

    pub fn seconds(&self) -> f64 {
        self.length.unwrap_or_else(|| self.tracks.iter().filter_map(|t| t.keys.last()).fold(0.0, |a, k| a.fmax(k.0)))
    }

    /// Add a track, in place of an earlier one for the same movement.
    pub fn put(&mut self, track: Track) {
        let same = |t: &Track| t.target == track.target && t.motion == track.motion && t.part == track.part;
        match self.tracks.iter_mut().find(|t| same(t)) {
            Some(t) => *t = track,
            None => self.tracks.push(track),
        }
    }

    /// Keys within the clip's length, and a loop that closes.
    pub fn check(&self) -> Result<(), String> {
        let end = self.seconds();
        for t in &self.tracks {
            let (Some(first), Some(last)) = (t.keys.first(), t.keys.last()) else { continue };
            if last.0 > end + EPS {
                return Err(format!("clip '{}' is {end} s long, but '{}' has a key at {} s", self.name, t.target, last.0));
            }
            if self.looped && last.0 - first.0 > end - EPS && !t.same_pose(last.1, first.1) {
                let show = |v: [f64; 3]| if t.motion == Motion::Joint { format!("{}", v[0]) } else { format!("({}, {}, {})", v[0], v[1], v[2]) };
                return Err(format!(
                    "clip '{}' loops, but '{}' starts at {} and ends at {}: end on the start value, or give a length= after the last key and it returns by itself",
                    self.name, t.target, show(first.1), show(last.1)
                ));
            }
        }
        Ok(())
    }
}

/// A track between its keys, for one round of its clip.
pub struct Curve {
    ease: Ease,
    looped: bool,
    end: f64,
    /// Time to which the clip holds the last value.
    hold: f64,
    keys: Vec<(f64, [f64; 3])>,
    slopes: Vec<[f64; 3]>,
}

impl Curve {
    pub fn new(clip: &Clip, t: &Track) -> Self {
        let end = clip.seconds();
        let mut keys = t.keys.clone();
        let (first, last) = (keys[0], keys[keys.len() - 1]);
        let mut led = false;
        if clip.looped && end > 0.0 && last.0 - first.0 < end - EPS {
            // Back to the first key of the next round, and here from the last key of the one before.
            let turns = t.turns(last.1, first.1);
            keys.push((first.0 + end, std::array::from_fn(|i| first.1[i] + turns[i])));
            if first.0 > EPS {
                keys.insert(0, (last.0 - end, std::array::from_fn(|i| last.1[i] - turns[i])));
                led = true;
            }
        }
        // Speeds at the keys: the mean of both sides, at rest where the movement turns back, and
        // small enough that the curve stays between the values of its keys.
        let n = keys.len();
        let speeds: Vec<[f64; 3]> = keys.windows(2).map(|w| std::array::from_fn(|k| (w[1].1[k] - w[0].1[k]) / (w[1].0 - w[0].0))).collect();
        let join = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|k| {
                let most = 3.0 * a[k].abs().fmin(b[k].abs());
                if a[k] * b[k] <= 0.0 { 0.0 } else { ((a[k] + b[k]) / 2.0).fmax(-most).fmin(most) }
            })
        };
        let mut slopes = vec![[0.0; 3]; n];
        for (s, w) in slopes.iter_mut().skip(1).zip(speeds.windows(2)) {
            *s = join(w[0], w[1]);
        }
        if clip.looped && n > 1 {
            (slopes[0], slopes[n - 1]) = if led {
                (slopes[n - 2], slopes[1])
            } else {
                let seam = join(speeds[n - 2], speeds[0]);
                (seam, seam)
            };
        }
        let hold = if clip.length.is_some() { end } else { last.0 };
        Self { ease: t.ease, looped: clip.looped && end > 0.0, end, hold, keys, slopes }
    }

    pub fn at(&self, t: f64) -> [f64; 3] {
        let t = if self.looped && (t < 0.0 || t > self.end) { t - self.end * (t / self.end).floor() } else { t };
        let next = self.keys.partition_point(|k| k.0 <= t + EPS);
        if next == 0 || next == self.keys.len() {
            return self.keys[next.max(1) - 1].1;
        }
        let (a, b) = (self.keys[next - 1], self.keys[next]);
        let h = b.0 - a.0;
        let u = ((t - a.0) / h).fmax(0.0);
        match self.ease {
            Ease::Step => a.1,
            Ease::Linear => std::array::from_fn(|k| a.1[k] + (b.1[k] - a.1[k]) * u),
            Ease::Smooth => {
                let (u2, u3) = (u * u, u * u * u);
                std::array::from_fn(|k| {
                    (2.0 * u3 - 3.0 * u2 + 1.0) * a.1[k]
                        + (u3 - 2.0 * u2 + u) * h * self.slopes[next - 1][k]
                        + (3.0 * u2 - 2.0 * u3) * b.1[k]
                        + (u3 - u2) * h * self.slopes[next][k]
                })
            }
        }
    }

    /// The times a file needs: straight steps between them follow the curve, and none of them
    /// turns by more than 30 degrees, because some programs (Blender) blend the four numbers of a
    /// rotation one by one, which is a degree off in a step of 90.
    pub fn times(&self, turning: bool) -> Vec<f64> {
        let (lo, hi) = if self.looped { (0.0, self.end) } else { (self.keys[0].0, self.hold) };
        let mut marks = vec![lo];
        marks.extend(self.keys.iter().map(|k| k.0).filter(|t| *t > lo + EPS && *t < hi - EPS));
        if hi > lo + EPS {
            marks.push(hi);
        }
        let mut out = vec![lo];
        for w in marks.windows(2) {
            let n = self.steps(w[0], w[1], turning);
            out.extend((1..=n).map(|k| if k == n { w[1] } else { w[0] + (w[1] - w[0]) * k as f64 / n as f64 }));
        }
        out
    }

    fn steps(&self, a: f64, b: f64, turning: bool) -> usize {
        let (p, q) = (self.at(a), self.at(b));
        let by: [f64; 3] = std::array::from_fn(|k| (q[k] - p[k]).abs());
        let moving = by.iter().filter(|d| **d > EPS).count();
        if self.ease == Ease::Step || moving == 0 {
            return 1;
        }
        // A smooth curve is up to three times as fast as its mean.
        let peak = if self.ease == Ease::Smooth { 3.0 } else { 1.0 };
        let turns = if turning { ((by[0] + by[1] + by[2]) * peak / 30.0 - EPS).ceil() as usize } else { 1 };
        // A turn about one axis at constant speed is exact between two rotations.
        if self.ease == Ease::Linear && (!turning || moving == 1) {
            return turns.max(1);
        }
        (((b - a) * 60.0 - EPS).ceil() as usize).clamp(4, 24).max(turns)
    }

    pub fn steps_only(&self) -> bool {
        self.ease == Ease::Step
    }
}

/// Quaternion `[x, y, z, w]` of a turn about a unit axis.
pub fn axis_quat(axis: Vec3, deg: f64) -> [f64; 4] {
    let (s, c) = (deg.to_radians() / 2.0).fsin_cos();
    [axis.x * s, axis.y * s, axis.z * s, c]
}

/// `a` after `b`.
pub fn quat_mul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// Degrees about x, then y, then z, as `pose` and `rot=` turn.
pub fn euler_quat(v: [f64; 3]) -> [f64; 4] {
    quat_mul(axis_quat(Vec3::Z, v[2]), quat_mul(axis_quat(Vec3::Y, v[1]), axis_quat(Vec3::X, v[0])))
}

/// `q` or `-q`, the same rotation, whichever is nearer to `prev`.
pub fn nearest_quat(prev: Option<[f64; 4]>, q: [f64; 4]) -> [f64; 4] {
    match prev {
        Some(p) if (0..4).map(|i| p[i] * q[i]).sum::<f64>() < 0.0 => q.map(|x| -x),
        _ => q,
    }
}

/// A skeleton in the glTF node list: its parts and the node of its first bone.
pub(crate) struct GltfSkeleton<'a> {
    pub parts: Vec<&'a str>,
    pub first: usize,
    pub bones: &'a [Bone],
}

/// The nodes a clip can move.
#[derive(Default)]
pub(crate) struct GltfTargets<'a> {
    pub parts: BTreeMap<&'a str, Vec<usize>>,
    pub skeletons: Vec<GltfSkeleton<'a>>,
}

/// The binary chunk of a glTF file and the lists that describe it.
pub(crate) struct GltfData<'a> {
    pub bin: &'a mut Vec<u8>,
    pub views: &'a mut Vec<Value>,
    pub accessors: &'a mut Vec<Value>,
}

impl GltfData<'_> {
    fn floats(&mut self, data: &[f32], wide: usize, extra: Value) -> usize {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let kind = ["SCALAR", "VEC2", "VEC3", "VEC4"][wide - 1];
        let mut a = json!({"bufferView": self.views.len(), "componentType": 5126, "count": data.len() / wide, "type": kind});
        if let (Some(a), Some(e)) = (a.as_object_mut(), extra.as_object()) {
            a.extend(e.clone());
        }
        self.views.push(json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": data.len() * 4}));
        data.iter().for_each(|x| self.bin.extend_from_slice(&x.to_le_bytes()));
        self.accessors.push(a);
        self.accessors.len() - 1
    }
}

/// glTF animations of the clips. Smooth movement is written as short straight steps: importers
/// differ in how they read cubic curves, and Blender leaves out their slopes.
pub(crate) fn write_gltf(clips: &[Clip], to: &GltfTargets<'_>, rig: &BTreeMap<&str, NodeRig<'_>>, nodes: &[Value], (yup, unit): (bool, f64), out: &mut GltfData<'_>) -> Vec<Value> {
    let vec = |v: [f64; 3]| if yup { [v[0], v[2], -v[1]] } else { v };
    let mut clocks: BTreeMap<Vec<u32>, usize> = BTreeMap::new();
    let mut list = Vec::new();
    for clip in clips {
        let (mut channels, mut samplers) = (Vec::new(), Vec::new());
        for t in &clip.tracks {
            let joint = rig.get(t.target.as_str()).and_then(|r| r.joint);
            let at: Vec<usize> = match t.motion {
                Motion::Joint => to.parts.get(t.target.as_str()).cloned().unwrap_or_default(),
                _ => {
                    let wanted = |s: &&GltfSkeleton<'_>| t.part.as_deref().is_none_or(|p| s.parts.contains(&p));
                    to.skeletons.iter().filter(wanted).filter_map(|s| Some(s.first + s.bones.iter().position(|b| b.name == t.target)?)).collect()
                }
            };
            let (path, axis) = match (t.motion, joint) {
                (Motion::Joint, Some(j)) if j.kind == JointKind::Revolute => ("rotation", j.axis),
                (Motion::Joint, Some(j)) if j.kind == JointKind::Prismatic => ("translation", j.axis),
                (Motion::Joint, _) => continue,
                (Motion::Turn, _) => ("rotation", Vec3::Z),
                (Motion::Move, _) => ("translation", Vec3::Z),
                (Motion::Scale, _) => ("scale", Vec3::Z),
            };
            if at.is_empty() {
                continue;
            }
            let curve = Curve::new(clip, t);
            let mut times: Vec<f64> = Vec::new();
            for x in curve.times(path == "rotation") {
                if times.last().is_none_or(|l| x as f32 > *l as f32) {
                    times.push(x);
                }
            }
            let clock: Vec<f32> = times.iter().map(|t| *t as f32).collect();
            let input = *clocks.entry(clock.iter().map(|t| t.to_bits()).collect()).or_insert_with(|| {
                out.floats(&clock, 1, json!({"min": [clock[0]], "max": [clock[clock.len() - 1]]}))
            });
            let way = if curve.steps_only() { "STEP" } else { "LINEAR" };
            let mut shared = None;
            for node in at {
                // Rotations and sizes are the same for every node; places start at the node's own.
                let output = shared.filter(|_| path != "translation").unwrap_or_else(|| {
                    let rest: [f64; 3] = std::array::from_fn(|i| nodes[node]["translation"][i].as_f64().unwrap_or(0.0));
                    let mut data: Vec<f32> = Vec::new();
                    let mut prev = None;
                    for &x in &times {
                        let v = curve.at(x);
                        match path {
                            "rotation" => {
                                let q = nearest_quat(prev, if t.motion == Motion::Joint { axis_quat(axis, v[0]) } else { euler_quat(v) });
                                prev = Some(q);
                                let u = vec([q[0], q[1], q[2]]);
                                data.extend([u[0], u[1], u[2], q[3]].map(|x| (x + 0.0) as f32));
                            }
                            "translation" => {
                                let by = vec(if t.motion == Motion::Joint { (axis * v[0]).to_array() } else { v });
                                data.extend((0..3).map(|i| (rest[i] + by[i] * unit + 0.0) as f32));
                            }
                            _ => data.extend(if yup { [v[0], v[2], v[1]] } else { v }.map(|x| x as f32)),
                        }
                    }
                    let wide = if path == "rotation" { 4 } else { 3 };
                    samplers.push(json!({"input": input, "output": out.floats(&data, wide, json!({})), "interpolation": way}));
                    samplers.len() - 1
                });
                shared = Some(output);
                channels.push(json!({"sampler": output, "target": {"node": node, "path": path}}));
            }
        }
        if !channels.is_empty() {
            list.push(json!({"name": clip.name, "channels": channels, "samplers": samplers, "extras": {"marmor_loop": clip.looped}}));
        }
    }
    list
}

/// Points without faces, which only widen the frame of a picture. The part keeps its layers.
fn add_loose_points(m: &mut PolyMesh, points: &[Vec3]) {
    let valid = crate::attributes::valid(m);
    m.verts.extend_from_slice(points);
    if valid {
        for l in m.attrs.layers.iter_mut().filter(|l| l.domain == crate::attributes::Domain::Point) {
            l.data.resize(l.data.len() + points.len() * l.comps(), 0.0);
        }
        m.attrs.topo = crate::marks::topo_hash(m);
    }
}

/// Where a posed thing stands relative to its rest: `p -> m * p + t`.
#[derive(Clone, Copy)]
struct Place {
    m: [[f64; 3]; 3],
    t: Vec3,
}

impl Place {
    const REST: Place = Place { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: Vec3::ZERO };

    fn of(&self, p: Vec3) -> Vec3 {
        p.mul_mat3(&self.m) + self.t
    }

    /// First `inner`, then this one.
    fn after(&self, inner: &Place) -> Place {
        let m = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| self.m[i][k] * inner.m[k][j]).sum()));
        Place { m, t: self.of(inner.t) }
    }

    /// The linear map `m` about `c`, which ends at `c + by`.
    fn about(m: [[f64; 3]; 3], c: Vec3, by: Vec3) -> Place {
        Place { m, t: c + by - c.mul_mat3(&m) }
    }
}

impl Scene {
    /// The clip with this name.
    pub fn clip(&self, name: &str) -> Result<&Clip, String> {
        self.clips.iter().find(|c| c.name == name).ok_or_else(|| {
            if self.clips.is_empty() {
                return format!("no clip '{name}': the scene has none yet (animate(\"{name}\", \"door\", [(0, 0), (1, 80)]))");
            }
            let have: Vec<&str> = self.clips.iter().map(|c| c.name.as_str()).collect();
            format!("no clip '{name}' (clips: {})", have.join(", "))
        })
    }

    /// Tracks whose part, joint or bone is no longer in the scene, one line per clip.
    pub fn lost_tracks(&self) -> Vec<String> {
        let mut out = Vec::new();
        for c in &self.clips {
            let mut lost: Vec<&str> = c.tracks.iter().filter(|t| !self.has_target(t)).map(|t| t.target.as_str()).collect();
            lost.dedup();
            if !lost.is_empty() {
                out.push(format!("clip '{}' moves {}, which the scene no longer has (del(\"{}\") removes the clip)", c.name, lost.join(", "), c.name));
            }
        }
        out
    }

    fn has_target(&self, t: &Track) -> bool {
        if t.motion == Motion::Joint {
            return self.get_part(&t.target).is_ok() && self.part_rig(&t.target).is_some_and(|r| r.joint.is_some());
        }
        self.part_names().iter().any(|n| self.track_reaches(t, n))
    }

    /// True when a bone track moves the skeleton of this part. Parts with the same bones share one.
    fn track_reaches(&self, t: &Track, part: &str) -> bool {
        let bones = |n: &str| self.get_part(n).map(|m| crate::attributes::bones(m)).unwrap_or(&[]);
        let own = bones(part);
        own.iter().any(|b| b.name == t.target) && t.part.as_deref().is_none_or(|p| p == part || bones(p) == own)
    }

    /// The scene as it stands `t` seconds into a clip, with every moved part in its new place.
    pub fn posed(&self, clip: &Clip, t: f64) -> Scene {
        let value = |k: &Track| Curve::new(clip, k).at(t);
        let own = |name: &str| -> Place {
            let Some((r, j)) = self.part_rig(name).and_then(|r| Some((r, r.joint?))) else { return Place::REST };
            let Some(k) = clip.tracks.iter().find(|k| k.motion == Motion::Joint && k.target == name) else { return Place::REST };
            let v = value(k)[0];
            match j.kind {
                JointKind::Fixed => Place::REST,
                JointKind::Revolute => Place::about(quat_to_mat3(axis_quat(j.axis, v)), r.pivot.unwrap_or(Vec3::ZERO), Vec3::ZERO),
                JointKind::Prismatic => Place { t: j.axis * v, ..Place::REST },
            }
        };
        self.with_meshes(|name, mesh| {
            let mut place = own(name);
            let (mut at, mut left) = (name, 64);
            while let Some(p) = self.part_rig(at).and_then(|r| r.parent.as_deref()).filter(|_| left > 0) {
                place = own(p).after(&place);
                (at, left) = (p, left - 1);
            }
            let bones = crate::attributes::bones(mesh);
            let tracks: Vec<&Track> = clip.tracks.iter().filter(|k| k.motion != Motion::Joint && self.track_reaches(k, name)).collect();
            if tracks.is_empty() {
                let moved = place.t != Vec3::ZERO || place.m != Place::REST.m;
                return moved.then(|| {
                    let mut m = mesh.clone();
                    m.verts.iter_mut().for_each(|v| *v = place.of(*v));
                    m
                });
            }
            let mut places: Vec<Place> = Vec::with_capacity(bones.len());
            for b in bones {
                let get = |m: Motion, rest: [f64; 3]| tracks.iter().find(|k| k.motion == m && k.target == b.name).map_or(rest, |k| value(k));
                let s = get(Motion::Scale, [1.0; 3]);
                let r = quat_to_mat3(euler_quat(get(Motion::Turn, [0.0; 3])));
                let m = std::array::from_fn(|i| std::array::from_fn(|j| r[i][j] * s[j]));
                let k = Place::about(m, b.head, Vec3::from_array(get(Motion::Move, [0.0; 3])));
                places.push(b.parent.map_or(place, |p| places[p]).after(&k));
            }
            let (joints, weights) = crate::armature::joints_weights(mesh)?;
            let mut m = mesh.clone();
            for (i, v) in m.verts.iter_mut().enumerate() {
                let p = *v;
                *v = (0..4).filter(|&k| weights[i][k] > 0.0).fold(Vec3::ZERO, |sum, k| sum + places[joints[i][k] as usize].of(p) * weights[i][k] as f64);
            }
            Some(m)
        })
    }

    /// A scene of this mesh alone with the clips that move its bones, if there are any, so that a
    /// file of one part keeps them too.
    pub(crate) fn animated_part(&self, name: &str, mesh: &PolyMesh) -> Option<Scene> {
        let bones = crate::attributes::bones(mesh);
        let mut clips = self.clips.clone();
        for c in &mut clips {
            c.length = Some(c.seconds());
            c.tracks.retain(|t| {
                let same = t.part.as_deref().is_none_or(|p| self.get_part(p).is_ok_and(|m| crate::attributes::bones(m) == bones));
                t.motion != Motion::Joint && same && bones.iter().any(|b| b.name == t.target)
            });
            c.tracks.iter_mut().for_each(|t| t.part = None);
        }
        clips.retain(|c| !c.tracks.is_empty());
        if clips.is_empty() {
            return None;
        }
        let mut s = Scene::new();
        (s.unit, s.clips) = (self.unit, clips);
        s.insert_asset_part(name, mesh.clone());
        Some(s)
    }

    /// Let the tracks go on with what became of their parts (old name, new name); `keep` leaves
    /// the old ones too.
    pub(crate) fn carry_clips(&mut self, renamed: &[(String, String)], keep: bool) {
        for c in &mut self.clips {
            let mut more = Vec::new();
            for t in &mut c.tracks {
                let old = if t.motion == Motion::Joint { Some(&t.target) } else { t.part.as_ref() };
                let Some((_, new)) = renamed.iter().find(|r| Some(&r.0) == old) else { continue };
                let mut copy = t.clone();
                if t.motion == Motion::Joint {
                    copy.target.clone_from(new);
                } else {
                    copy.part = Some(new.clone());
                }
                if keep {
                    more.push(copy);
                } else {
                    *t = copy;
                }
            }
            more.into_iter().for_each(|t| c.put(t));
        }
    }

    /// A picture of a clip when the view asks for one: `iso@open:0.5` is the pose at 0.5 s, and
    /// `iso@open` four moments of the clip, left to right and top to bottom. The clip `turntable`
    /// is always there and turns the model once around. `+gif` makes a film of the clip, or of the
    /// turntable when no clip is named. The frame stays the same for the whole clip. `scene` shows
    /// all parts, otherwise one.
    pub fn clip_picture(&self, part: Option<&str>, scene: bool, size: usize, view: &str) -> Option<Result<Vec<u8>, SceneError>> {
        let (view, what) = view.split_once('@').map_or((view, None), |(v, w)| (v, Some(w)));
        let film = crate::render::takes_film(view);
        let what = what.or(film.as_ref().map(|_| TURNTABLE))?;
        Some(self.draw_clip(part, scene, size, film.as_deref().unwrap_or(view), film.is_some(), what).map_err(SceneError::OpFailed))
    }

    fn draw_clip(&self, part: Option<&str>, all: bool, size: usize, view: &str, film: bool, what: &str) -> Result<Vec<u8>, String> {
        let (name, time) = match what.rsplit_once(':') {
            Some((n, t)) => {
                let secs = t.trim().trim_end_matches('s').parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0);
                (n, Some(secs.ok_or_else(|| format!("view '{view}@{what}': write the time in seconds, as in {view}@{n}:0.5"))?))
            }
            None => (what, None),
        };
        let merged = |s: &Scene| (if all { s.merged_scene_mesh() } else { s.merged_mesh(part) }).map_err(|e| e.to_string());
        let clip = match self.clip(name) {
            Err(_) if name == TURNTABLE => None,
            c => Some(c?),
        };
        let (end, looped) = clip.map_or((TURN, true), |c| (c.seconds(), c.looped));
        if let Some(t) = time.filter(|t| *t > end + 1e-6 && !looped) {
            return Err(format!("clip '{name}' is {end} s long, so it has no pose at {t} s"));
        }
        if film && time.is_some() {
            return Err(format!("a film shows the whole clip: write {view}@{name} without a time"));
        }
        // Four sides that turn at once say little: the turntable shows one.
        let view = match (clip, view.split_once('+').map_or((view, ""), |(a, _)| (a, &view[a.len()..]))) {
            (None, (name, rest)) if film && matches!(name.trim().to_ascii_lowercase().as_str(), "quad" | "all" | "") => &format!("iso{rest}"),
            _ => view,
        };
        // The model at rest and the axis it turns about on the turntable.
        let table = if clip.is_none() { Some(merged(self)?) } else { None };
        let middle = table.as_ref().map_or(Vec3::ZERO, |m| m.aabb().center());
        let posed = |t: f64| -> Result<PolyMesh, String> {
            match (clip, &table) {
                (Some(c), _) => merged(&self.posed(c, t)),
                (None, Some(m)) => {
                    let place = Place::about(quat_to_mat3(axis_quat(Vec3::Z, 360.0 * t / TURN)), middle, Vec3::ZERO);
                    let mut m = m.clone();
                    m.verts.iter_mut().for_each(|v| *v = place.of(*v));
                    Ok(m)
                }
                (None, None) => Err("nothing to turn".into()),
            }
        };
        // Every picture of the clip shows the same space.
        let room: Vec<Vec3> = if let Some(m) = &table {
            let bb = m.aabb();
            let r = m.verts.iter().map(|v| (v.x - middle.x).fhypot(v.y - middle.y)).fold(0.0, f64::fmax);
            (0..48).map(|i| { let (s, c) = (i as f64 * 15f64.to_radians()).fsin_cos(); Vec3::new(middle.x + r * c, middle.y + r * s, if i < 24 { bb.min.z } else { bb.max.z }) }).collect()
        } else {
            let (mut lo, mut hi) = (Vec3::splat(f64::INFINITY), Vec3::splat(f64::NEG_INFINITY));
            for i in 0..=8 {
                let bb = posed(end * i as f64 / 8.0)?.aabb();
                (lo, hi) = (lo.min(bb.min), hi.max(bb.max));
            }
            (0..8).map(|i| Vec3::new([lo.x, hi.x][i & 1], [lo.y, hi.y][i >> 1 & 1], [lo.z, hi.z][i >> 2])).collect()
        };
        let draw = |t: f64, size: usize| -> Result<(usize, Vec<u8>), String> {
            let mut m = posed(t)?;
            add_loose_points(&mut m, &room);
            crate::render::render_view_rgb_in(&m, size, view, self.unit)
        };
        if let Some(t) = time {
            let (side, rgb) = draw(t, size)?;
            return Ok(crate::render::encode_png_rgb_bytes(side as u32, side as u32, &rgb));
        }
        if film {
            // The last pose of a loop is its first; a clip that ends rests there for a second.
            let steps = if clip.is_none() { TURN_FRAMES } else { ((end * FILM_RATE).round() as usize).clamp(usize::from(end > 0.0), MAX_FRAMES) };
            let tick = |i: usize| (end * 100.0 * i as f64 / steps.max(1) as f64).round() as u32;
            let mut delays: Vec<u16> = (0..steps).map(|i| (tick(i + 1) - tick(i)).clamp(2, 60_000) as u16).collect();
            if !looped || steps == 0 {
                delays.push(100);
            }
            let size = size.clamp(128, 2048);
            return crate::render::gif::film(size, size, &delays, |i| Ok(draw(end * i as f64 / steps.max(1) as f64, size)?.1));
        }
        if matches!(view.to_ascii_lowercase().split('+').next(), Some("quad" | "all")) {
            return Err(format!("four moments of a clip need one view, as in iso@{name}; for one moment write {view}@{name}:0.5"));
        }
        let half = size.clamp(256, 2048) / 2;
        let mut rgb = vec![0u8; half * half * 12];
        for i in 0..4 {
            let (_, one) = draw(end * i as f64 / if looped { 4.0 } else { 3.0 }, half)?;
            for y in 0..half {
                let (from, to) = (y * half * 3, ((y + i / 2 * half) * half * 2 + i % 2 * half) * 3);
                rgb[to..to + half * 3].copy_from_slice(&one[from..from + half * 3]);
            }
        }
        Ok(crate::render::encode_png_rgb_bytes(2 * half as u32, 2 * half as u32, &rgb))
    }
}
