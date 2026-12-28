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
    /// A shape key: its value (the first number).
    Shape,
}

impl Motion {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Joint => "joint",
            Self::Turn => "turn",
            Self::Move => "move",
            Self::Scale => "scale",
            Self::Shape => "shape",
        }
    }

    /// One number moves it.
    pub fn is_single(self) -> bool {
        matches!(self, Self::Joint | Self::Shape)
    }

    fn of_bone(self) -> bool {
        !self.is_single()
    }
}

/// One movement of one part, bone or shape key.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub target: String,
    /// Only the skeleton or the shape keys of this part (`None` = every part with such a bone or key).
    pub part: Option<String>,
    pub motion: Motion,
    pub ease: Ease,
    /// The value is an angle that may go round: 360 degrees more is the same pose.
    pub round: bool,
    /// (seconds, value), in order.
    pub keys: Vec<(f64, [f64; 3])>,
}

impl Track {
    /// True unless the track is for another part than this one; all levels of detail count as one.
    pub(crate) fn on_levels_of(&self, part: &str) -> bool {
        self.part.as_deref().is_none_or(|p| crate::rig::without_level(p) == crate::rig::without_level(part))
    }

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
                let show = |v: [f64; 3]| if t.motion.is_single() { format!("{}", v[0]) } else { format!("({}, {}, {})", v[0], v[1], v[2]) };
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
    /// Parts with shape keys: name, the node with the mesh, the keys in the order of the file.
    pub shapes: Vec<(&'a str, usize, Vec<String>)>,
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
    // The times a file can tell apart, and their place in it.
    let mut clock = |all: Vec<f64>, out: &mut GltfData<'_>| -> (Vec<f64>, usize) {
        let mut times: Vec<f64> = Vec::new();
        for x in all {
            if times.last().is_none_or(|l| x as f32 > *l as f32) {
                times.push(x);
            }
        }
        let list: Vec<f32> = times.iter().map(|t| *t as f32).collect();
        let at = *clocks.entry(list.iter().map(|t| t.to_bits()).collect()).or_insert_with(|| out.floats(&list, 1, json!({"min": [list[0]], "max": [list[list.len() - 1]]})));
        (times, at)
    };
    let mut list = Vec::new();
    for clip in clips {
        let (mut channels, mut samplers) = (Vec::new(), Vec::new());
        for t in &clip.tracks {
            let joint = rig.get(t.target.as_str()).and_then(|r| r.joint);
            let at: Vec<usize> = match t.motion {
                Motion::Joint => to.parts.get(t.target.as_str()).cloned().unwrap_or_default(),
                Motion::Shape => continue,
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
                (Motion::Scale | Motion::Shape, _) => ("scale", Vec3::Z),
            };
            if at.is_empty() {
                continue;
            }
            let curve = Curve::new(clip, t);
            let (times, input) = clock(curve.times(path == "rotation"), out);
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
        // One channel holds the values of all shape keys of a mesh.
        for (part, node, names) in &to.shapes {
            let curves: Vec<Option<Curve>> = names.iter().map(|n| clip.tracks.iter().find(|t| t.motion == Motion::Shape && t.target == *n && t.on_levels_of(part)).map(|t| Curve::new(clip, t))).collect();
            if curves.iter().all(Option::is_none) {
                continue;
            }
            let jumps = curves.iter().flatten().all(Curve::steps_only);
            let mut all: Vec<f64> = Vec::new();
            for c in curves.iter().flatten() {
                let own = c.times(false);
                if c.steps_only() && !jumps {
                    // Between straight steps a jump takes half a millisecond.
                    all.extend(own.iter().skip(1).map(|t| t - MIN_STEP / 2.0));
                }
                all.extend(own);
            }
            all.sort_by(f64::total_cmp);
            let (times, input) = clock(all, out);
            let data: Vec<f32> = times.iter().flat_map(|&x| curves.iter().map(move |c| c.as_ref().map_or(0.0, |c| c.at(x)[0] as f32))).collect();
            samplers.push(json!({"input": input, "output": out.floats(&data, 1, json!({})), "interpolation": if jumps { "STEP" } else { "LINEAR" }}));
            channels.push(json!({"sampler": samplers.len() - 1, "target": {"node": node, "path": "weights"}}));
        }
        if !channels.is_empty() {
            list.push(json!({"name": clip.name, "channels": channels, "samplers": samplers, "extras": {"marmor_loop": clip.looped}}));
        }
    }
    list
}

/// True when the track moves a shape key of this part.
fn shapes(t: &Track, part: &str, mesh: &PolyMesh) -> bool {
    t.motion == Motion::Shape && t.on_levels_of(part) && crate::attributes::layer(mesh, &t.target).is_some_and(|l| l.role == crate::attributes::Role::ShapeKey)
}

/// Points without faces, which only widen the frame of a picture. The part keeps its layers.
fn add_loose_points(m: &mut PolyMesh, points: &[Vec3]) {
    let (valid, marked) = (crate::attributes::valid(m), crate::marks::marks_valid(m));
    m.verts.extend_from_slice(points);
    if marked {
        // Hard edges and normals of its own sit on edges and corners, which are still the same.
        m.marks.topo = crate::marks::topo_hash(m);
    }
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
        self.part_names().iter().any(|n| self.track_reaches(t, n) || self.get_part(n).is_ok_and(|m| shapes(t, n, m)))
    }

    /// True when a bone track moves the skeleton of this part. Parts with the same bones share one.
    fn track_reaches(&self, t: &Track, part: &str) -> bool {
        let bones = |n: &str| self.get_part(n).map(|m| crate::attributes::bones(m)).unwrap_or(&[]);
        let own = bones(part);
        t.motion.of_bone() && own.iter().any(|b| b.name == t.target) && t.part.as_deref().is_none_or(|p| p == part || bones(p) == own)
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
        let part_place = |name: &str| -> Place {
            let mut place = own(name);
            let (mut at, mut left) = (name, 64);
            while let Some(p) = self.part_rig(at).and_then(|r| r.parent.as_deref()).filter(|_| left > 0) {
                place = own(p).after(&place);
                (at, left) = (p, left - 1);
            }
            place
        };
        // Where each bone of a part is, when the clip moves one of them.
        let bone_places = |name: &str, bones: &[crate::attributes::Bone]| -> Option<Vec<Place>> {
            let tracks: Vec<&Track> = clip.tracks.iter().filter(|k| self.track_reaches(k, name)).collect();
            if tracks.is_empty() {
                return None;
            }
            let place = part_place(name);
            let mut places: Vec<Place> = Vec::with_capacity(bones.len());
            for b in bones {
                let get = |m: Motion, rest: [f64; 3]| tracks.iter().find(|k| k.motion == m && k.target == b.name).map_or(rest, |k| value(k));
                let s = get(Motion::Scale, [1.0; 3]);
                let r = quat_to_mat3(euler_quat(get(Motion::Turn, [0.0; 3])));
                let m = std::array::from_fn(|i| std::array::from_fn(|j| r[i][j] * s[j]));
                let k = Place::about(m, b.head, Vec3::from_array(get(Motion::Move, [0.0; 3])));
                places.push(b.parent.map_or(place, |p| places[p]).after(&k));
            }
            Some(places)
        };
        let mut out = self.with_meshes(|name, mesh| {
            let values: Vec<(String, f64)> = clip.tracks.iter().filter(|k| shapes(k, name, mesh)).map(|k| (k.target.clone(), value(k)[0])).collect();
            let shaped = if values.is_empty() { None } else { crate::shape_keys::mix(mesh, &values).ok() };
            let mesh = shaped.as_ref().unwrap_or(mesh);
            let bones = crate::attributes::bones(mesh);
            let put = |m: &mut PolyMesh, at: &dyn Fn(usize) -> Place| {
                if !bones.is_empty() {
                    let moved = bones.iter().enumerate().map(|(i, b)| crate::attributes::Bone { head: at(i).of(b.head), tail: at(i).of(b.tail), ..b.clone() }).collect();
                    crate::attributes::set_bones(m, moved);
                }
            };
            let Some(places) = bone_places(name, bones) else {
                let place = part_place(name);
                let moved = place.t != Vec3::ZERO || place.m != Place::REST.m;
                let turned = moved.then(|| {
                    let mut m = mesh.clone();
                    m.verts.iter_mut().for_each(|v| *v = place.of(*v));
                    put(&mut m, &|_| place);
                    m
                });
                return turned.or(shaped);
            };
            let (joints, weights) = crate::armature::joints_weights(mesh)?;
            let mut m = mesh.clone();
            for (i, v) in m.verts.iter_mut().enumerate() {
                let p = *v;
                *v = (0..4).filter(|&k| weights[i][k] > 0.0).fold(Vec3::ZERO, |sum, k| sum + places[joints[i][k] as usize].of(p) * weights[i][k] as f64);
            }
            put(&mut m, &|i| places[i]);
            Some(m)
        });
        for (name, r) in &mut out.part_rigs {
            let place = part_place(name);
            r.pivot = Some(place.of(r.pivot.unwrap_or(Vec3::ZERO)));
            if let Some(j) = &mut r.joint {
                // The limits count from the pose at rest.
                (j.axis, j.limits) = (j.axis.mul_mat3(&place.m).normalized(), None);
            }
        }
        for s in &mut out.sockets {
            let Some(part) = s.part.as_deref() else { continue };
            let bones = self.get_part(part).map(|m| crate::attributes::bones(m)).unwrap_or(&[]);
            let on = s.bone.as_ref().and_then(|b| bones.iter().position(|x| x.name == *b)).and_then(|i| Some(bone_places(part, bones)?[i]));
            let place = on.unwrap_or_else(|| part_place(part));
            s.place = crate::render::moved(&s.place, &place.m, place.of(s.at()));
        }
        out
    }

    /// A scene of this mesh alone with the clips that move its bones or shape keys and the sockets on it, if there
    /// are any, so that a file of one part keeps them too.
    pub(crate) fn animated_part(&self, name: &str, mesh: &PolyMesh) -> Option<Scene> {
        let bones = crate::attributes::bones(mesh);
        let mut clips = self.clips.clone();
        for c in &mut clips {
            c.length = Some(c.seconds());
            c.tracks.retain(|t| {
                let same = t.part.as_deref().is_none_or(|p| self.get_part(p).is_ok_and(|m| crate::attributes::bones(m) == bones));
                shapes(t, name, mesh) || (t.motion.of_bone() && same && bones.iter().any(|b| b.name == t.target))
            });
            c.tracks.iter_mut().for_each(|t| t.part = None);
        }
        clips.retain(|c| !c.tracks.is_empty());
        let sockets: Vec<crate::socket::Socket> = self.sockets.iter().filter(|s| s.part.as_deref() == Some(name)).cloned().collect();
        if clips.is_empty() && sockets.is_empty() {
            return None;
        }
        let mut s = Scene::new();
        (s.unit, s.clips, s.sockets) = (self.unit, clips, sockets);
        s.files_read = self.files_read.clone();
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
        let (name, time) = moment(what).map_err(|e| format!("view '{view}@{what}': {e}"))?;
        let take = Take::new(self, part, all, name, time)?;
        if film && time.is_some() {
            return Err(format!("a film shows the whole clip: write {view}@{name} without a time"));
        }
        // Four sides that turn at once say little: the turntable shows one.
        let view = match (take.clip, view.split_once('+').map_or((view, ""), |(a, _)| (a, &view[a.len()..]))) {
            (None, (name, rest)) if film && matches!(name.trim().to_ascii_lowercase().as_str(), "quad" | "all" | "") => &format!("iso{rest}"),
            _ => view,
        };
        let draw = |t: f64, size: usize| -> Result<(usize, Vec<u8>), String> {
            let marks = if crate::render::wants_marks(view) { take.marks(t) } else { Default::default() };
            crate::render::render_view_rgb_in(&take.mesh(t)?, size, view, self.unit, &marks)
        };
        if let Some(t) = time {
            let (side, rgb) = draw(t, size)?;
            return Ok(crate::render::encode_png_rgb_bytes(side as u32, side as u32, &rgb));
        }
        if film {
            let size = size.clamp(128, 2048);
            return take.film(size, size, |t| Ok(draw(t, size)?.1));
        }
        if matches!(view.to_ascii_lowercase().split('+').next(), Some("quad" | "all")) {
            return Err(format!("four moments of a clip need one view, as in iso@{name}; for one moment write {view}@{name}:0.5"));
        }
        let half = size.clamp(256, 2048) / 2;
        let mut rgb = vec![0u8; half * half * 12];
        for i in 0..4 {
            let (_, one) = draw(take.end * i as f64 / if take.looped { 4.0 } else { 3.0 }, half)?;
            for y in 0..half {
                let (from, to) = (y * half * 3, ((y + i / 2 * half) * half * 2 + i % 2 * half) * 3);
                rgb[to..to + half * 3].copy_from_slice(&one[from..from + half * 3]);
            }
        }
        Ok(crate::render::encode_png_rgb_bytes(2 * half as u32, 2 * half as u32, &rgb))
    }

    /// The scene in each pose of `ao_pose=`; `None` for `rest`, the model as it is.
    pub(crate) fn in_poses(&self, list: &[String]) -> Result<Vec<Option<Scene>>, String> {
        let own_key = |n: &str| self.part_names().iter().filter_map(|p| self.get_part(p).ok()).any(|m| crate::shape_keys::live_keys(m).iter().any(|k| k == n));
        list.iter().map(|w| if w == crate::shape_keys::REST && !own_key(w) { Ok(None) } else { self.in_pose(w).map(Some) }).collect::<Result<_, _>>().map_err(|e| format!("ao_pose: {e}"))
    }

    /// The scene in a pose: a moment of a clip (`talk:0.5`), or a shape key at full (`jawOpen`) or
    /// at a value (`jawOpen:0.6`) on every part that has it.
    pub(crate) fn in_pose(&self, what: &str) -> Result<Scene, String> {
        let (name, at) = moment(what)?;
        if let Ok(clip) = self.clip(name) {
            let t = at.ok_or_else(|| format!("say when in the clip, in seconds: \"{name}:0.5\""))?;
            in_time(name, (clip.seconds(), clip.looped), t)?;
            return Ok(self.posed(clip, t));
        }
        let mut keys: Vec<String> = self.part_names().iter().filter_map(|n| self.get_part(n).ok()).flat_map(|m| crate::shape_keys::live_keys(m)).collect();
        if keys.iter().any(|k| k == name) {
            return Ok(self.with_meshes(|_, m| crate::shape_keys::at_value(m, name, at).ok()));
        }
        keys.sort();
        keys.dedup();
        let clips: Vec<&str> = self.clips.iter().map(|c| c.name.as_str()).collect();
        let list = |what: &str, l: String| if l.is_empty() { format!("no {what}") } else { format!("{what}: {l}") };
        Err(format!("no clip or shape key is called '{name}' ({}; {})", list("clips", clips.join(", ")), list("shape keys", keys.join(", "))))
    }

    /// A moment of a clip, or all of it as a film, through a measured or an eye camera.
    pub(crate) fn clip_shot(&self, part: Option<&str>, all: bool, spec: &crate::render::MeasuredSpec) -> Result<Vec<u8>, String> {
        let what = spec.pose.as_deref().unwrap_or(TURNTABLE);
        let (name, time) = moment(what).map_err(|e| format!("camera pose '{what}': {e}"))?;
        let take = Take::new(self, part, all, name, time)?;
        let draw = |t: f64| {
            let marks = if spec.style.rig { take.marks(t) } else { Default::default() };
            crate::render::render_spec_rgba(&take.mesh(t)?, spec, self.unit, &marks)
        };
        match (spec.film, time) {
            (true, Some(_)) => Err(format!("a film shows the whole clip: write '{name}' without a time")),
            (true, None) if spec.transparent => Err("a film has no transparent background".into()),
            (true, None) => {
                let (w, h) = spec.eye.as_ref().map_or((spec.camera.width, spec.camera.height), |e| (e.width, e.height));
                take.film(w, h, |t| Ok(draw(t)?.2.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()))
            }
            (false, None) => Err(format!("a camera shows one moment of a clip: write '{name}:0.5', or save the picture as .gif for all of it")),
            (false, Some(t)) => draw(t).map(|(w, h, rgba)| crate::render::encode_spec_png(w, h, &rgba, spec.transparent)),
        }
    }
}

/// `open:0.5` is the clip `open` at 0.5 s, `open` all of it.
fn moment(what: &str) -> Result<(&str, Option<f64>), String> {
    let Some((name, t)) = what.rsplit_once(':') else { return Ok((what, None)) };
    match t.trim().trim_end_matches('s').parse::<f64>() {
        Ok(x) if x.is_finite() && x >= 0.0 => Ok((name, Some(x))),
        _ => Err(format!("write the time in seconds, as in {name}:0.5")),
    }
}

/// Is there a pose at `t`? A looped clip has one at any time. An end of 1.6666 s may be called 1.67.
fn in_time(name: &str, (end, looped): (f64, bool), t: f64) -> Result<(), String> {
    if t > end + 0.01 && !looped {
        return Err(format!("clip '{name}' is {end} s long, so it has no pose at {t} s"));
    }
    Ok(())
}

/// A clip, or the turntable, ready to be looked at: every picture of it shows the same space.
struct Take<'a> {
    scene: &'a Scene,
    /// The part shown; `None` is all of them.
    part: Option<&'a str>,
    clip: Option<&'a Clip>,
    /// On the turntable: the model at rest.
    table: Option<PolyMesh>,
    middle: Vec3,
    room: Vec<Vec3>,
    /// Seconds.
    end: f64,
    looped: bool,
}

impl<'a> Take<'a> {
    fn new(scene: &'a Scene, part: Option<&'a str>, all: bool, name: &str, time: Option<f64>) -> Result<Self, String> {
        let clip = match scene.clip(name) {
            Err(_) if name == TURNTABLE => None,
            c => Some(c?),
        };
        let (end, looped) = clip.map_or((TURN, true), |c| (c.seconds(), c.looped));
        time.map_or(Ok(()), |t| in_time(name, (end, looped), t))?;
        let part = if all { None } else { part.or_else(|| scene.last_part_name()) };
        let mut take = Self { scene, part, clip, table: None, middle: Vec3::ZERO, room: Vec::new(), end, looped };
        if clip.is_none() {
            let m = take.merged(scene)?;
            let bb = m.aabb();
            let c = bb.center();
            let r = m.verts.iter().map(|v| (v.x - c.x).fhypot(v.y - c.y)).fold(0.0, f64::fmax);
            take.room = (0..48).map(|i| { let (s, co) = (i as f64 * 15f64.to_radians()).fsin_cos(); Vec3::new(c.x + r * co, c.y + r * s, if i < 24 { bb.min.z } else { bb.max.z }) }).collect();
            (take.table, take.middle) = (Some(m), c);
        } else {
            let (mut lo, mut hi) = (Vec3::splat(f64::INFINITY), Vec3::splat(f64::NEG_INFINITY));
            for i in 0..=8 {
                let bb = take.mesh(end * i as f64 / 8.0)?.aabb();
                (lo, hi) = (lo.min(bb.min), hi.max(bb.max));
            }
            take.room = (0..8).map(|i| Vec3::new([lo.x, hi.x][i & 1], [lo.y, hi.y][i >> 1 & 1], [lo.z, hi.z][i >> 2])).collect();
        }
        Ok(take)
    }

    fn merged(&self, s: &Scene) -> Result<PolyMesh, String> {
        (if self.part.is_none() { s.merged_scene_mesh() } else { s.merged_mesh(self.part) }).map_err(|e| e.to_string())
    }

    fn turned(&self, t: f64) -> Place {
        Place::about(quat_to_mat3(axis_quat(Vec3::Z, 360.0 * t / TURN)), self.middle, Vec3::ZERO)
    }

    /// The model `t` seconds in, with loose points round the space of the whole clip.
    fn mesh(&self, t: f64) -> Result<PolyMesh, String> {
        let mut m = match (self.clip, &self.table) {
            (Some(c), _) => self.merged(&self.scene.posed(c, t))?,
            (None, Some(m)) => {
                let place = self.turned(t);
                let mut m = m.clone();
                m.verts.iter_mut().for_each(|v| *v = place.of(*v));
                m
            }
            (None, None) => return Err("nothing to turn".into()),
        };
        add_loose_points(&mut m, &self.room);
        Ok(m)
    }

    /// Bones, joints and sockets `t` seconds in.
    fn marks(&self, t: f64) -> crate::render::Marks {
        match self.clip {
            Some(c) => self.scene.posed(c, t).marks(self.part),
            None => self.scene.marks(self.part).mapped(|p| self.turned(t).of(p)),
        }
    }

    /// The whole of it as a GIF of `w` x `h` pixels; `draw(t)` gives the RGB picture at `t` seconds.
    fn film(&self, w: usize, h: usize, draw: impl Fn(f64) -> Result<Vec<u8>, String> + Sync) -> Result<Vec<u8>, String> {
        // The last pose of a loop is its first; a clip that ends rests there for a second.
        let steps = if self.clip.is_none() { TURN_FRAMES } else { ((self.end * FILM_RATE).round() as usize).clamp(usize::from(self.end > 0.0), MAX_FRAMES) };
        let tick = |i: usize| (self.end * 100.0 * i as f64 / steps.max(1) as f64).round() as u32;
        let mut delays: Vec<u16> = (0..steps).map(|i| (tick(i + 1) - tick(i)).clamp(2, 60_000) as u16).collect();
        if !self.looped || steps == 0 {
            delays.push(100);
        }
        crate::render::gif::film(w, h, &delays, |i| draw(self.end * i as f64 / steps.max(1) as f64))
    }
}
