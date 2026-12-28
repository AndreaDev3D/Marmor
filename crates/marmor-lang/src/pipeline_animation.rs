//! Marmor-Pipe binding for animation clips: `animate`. Engine code lives in `marmor_core::animation`.

use super::paint_ops::Kw;
use super::{check_allowed_kwargs, check_positional_count, Parser, Val};
use marmor_core::animation::{Clip, Ease, Motion, Track, MAX_ANGLE, MAX_SECONDS, MIN_STEP};
use marmor_core::fmath::Fmath;
use marmor_core::render::fmt_num;
use marmor_core::rig::JointKind;

pub(super) const CALLS: &[&str] = &["animate"];

const KWARGS: &[&str] = &["clip", "target", "keys", "turn", "move", "scale", "shape", "ease", "loop", "length", "part"];

pub(super) fn usage(op: &str) -> Option<&'static str> {
    (op == "animate").then_some(
        "animate(\"clip\", \"part\", [(seconds, degrees or distance), ...]) moves a part on its joint; animate(\"clip\", \"bone\", turn=[(s, (rx, ry, rz)), ...], move=[(s, (x, y, z)), ...], scale=[(s, 1.2), ...], part=) a bone; animate(\"clip\", \"key\", shape=[(s, 0..1), ...], part=) a shape key; ease=\"smooth\"|\"linear\"|\"step\", loop=true, length=seconds",
    )
}

pub(super) fn call(p: &mut Parser, name: &str, pos: &[Val], kw: &Kw, ctx: &str) -> Option<Result<Val, String>> {
    if name != "animate" {
        return None;
    }
    let usage = usage(name).unwrap_or("");
    Some(animate(p, pos, kw, ctx).map(Val::Str).map_err(|e| format!("{e} (usage: {usage})")))
}

/// Drop the notes and warnings about a clip, so that its last state is told once.
fn forget_notes(p: &mut Parser, clip: &str) {
    let head = format!("animate '{clip}': ");
    p.scene.query_notes.retain(|n| !n.starts_with(&head));
}

fn animate(p: &mut Parser, pos: &[Val], kw: &Kw, ctx: &str) -> Result<String, String> {
    check_allowed_kwargs(kw, KWARGS, ctx)?;
    check_positional_count(pos.len(), Some(3), Some(KWARGS), ctx)?;
    let word = |i: usize, key: &str, what: &str| -> Result<String, String> {
        let v = pos.get(i).or_else(|| kw.get(key)).ok_or_else(|| format!("{ctx}: name {what}"))?;
        let s = v.as_str(ctx).map_err(|_| format!("{ctx}: {what} must be a name in quotes"))?.trim().to_string();
        if s.is_empty() || s.contains(['@', ':', '"', '\n']) {
            return Err(format!("{ctx}: '{s}' is not a name for {what} (no @, : or quotes)"));
        }
        Ok(s)
    };
    let clip_name = word(0, "clip", "the clip")?;
    let target = word(1, "target", "the part, bone or shape key to move")?;
    let part = kw.get("part").map(|_| word(9, "part", "the part with the bone or shape key")).transpose()?;
    let ease = kw.get("ease").map(|v| v.as_str(ctx)).transpose()?.map_or(Ok(Ease::Smooth), Ease::parse).map_err(|e| format!("{ctx}: {e}"))?;
    let mut clip = p.scene.clips.iter().find(|c| c.name == clip_name).cloned().unwrap_or_else(|| Clip::new(&clip_name));
    if let Some(v) = kw.get("loop") {
        clip.looped = v.as_bool(ctx)?;
    }
    if let Some(v) = kw.get("length") {
        let s = v.as_num(ctx)?;
        if !(MIN_STEP..=MAX_SECONDS).contains(&s) {
            return Err(format!("{ctx}: length= is in seconds, {MIN_STEP} to {MAX_SECONDS} (got {s})"));
        }
        clip.length = Some(s);
    }

    let on_joint = pos.get(2).or_else(|| kw.get("keys"));
    let on_bone: Vec<(&Val, Motion)> = [("turn", Motion::Turn), ("move", Motion::Move), ("scale", Motion::Scale), ("shape", Motion::Shape)].into_iter().filter_map(|(k, m)| Some((kw.get(k)?, m))).collect();
    match (on_joint, on_bone.is_empty()) {
        (Some(_), false) => return Err(format!("{ctx}: a list of keys moves a part on its joint, turn=, move= and scale= move a bone, shape= a shape key: write two animate() lines")),
        (None, true) => return Err(format!("{ctx}: '{target}' has no keys")),
        (Some(v), true) => {
            let joint = joint_of(p, &target, ctx)?;
            let mut keys = keys(v, Motion::Joint, ctx)?;
            let slides = joint.kind == JointKind::Prismatic;
            let unit = if slides { p.scene.unit.symbol() } else { "degrees" };
            if let Some((lo, hi)) = joint.limits {
                // A curve that a script works out may pass the end of the travel by a hair.
                let hair = (0.01 * (hi - lo)).fmax(if slides { 0.0 } else { 0.1 }) + 1e-9;
                let does = if slides { "slides" } else { "turns" };
                if let Some(k) = keys.iter().find(|k| k.1[0] < lo - hair || k.1[0] > hi + hair) {
                    return Err(format!("{ctx}: '{target}' {does} from {} to {} {unit} (the limits of its joint), but the key at {} s asks for {}", fmt_num(lo), fmt_num(hi), fmt_num(k.0), fmt_num(k.1[0])));
                }
                let over = keys.iter().fold(0.0f64, |o, k| o.fmax(lo - k.1[0]).fmax(k.1[0] - hi));
                if over > 1e-9 {
                    keys.iter_mut().for_each(|k| k.1[0] = k.1[0].fmax(lo).fmin(hi));
                    p.scene.push_warning(format!("animate '{clip_name}': '{target}' {does} from {} to {} {unit} (the limits of its joint); keys up to {} beyond were set to the limit", fmt_num(lo), fmt_num(hi), fmt_num(over.fmax(1e-4))));
                }
            }
            clip.put(Track { target, part: None, motion: Motion::Joint, ease, round: !slides && joint.limits.is_none(), keys });
        }
        (None, false) => {
            if on_bone.iter().any(|x| x.1 != Motion::Shape) {
                check_bone(p, &target, part.as_deref(), ctx)?;
            }
            for (v, motion) in on_bone {
                let keys = keys(v, motion, ctx)?;
                if motion == Motion::Shape {
                    check_shape(p, &target, part.as_deref(), &keys, ctx)?;
                }
                clip.put(Track { target: target.clone(), part: part.clone(), motion, ease, round: motion == Motion::Turn, keys });
            }
        }
    }
    let turning = |t: &&Track| t.motion == Motion::Turn || (t.motion == Motion::Joint && joint_of(p, &t.target, ctx).is_ok_and(|j| j.kind == JointKind::Revolute));
    if clip.tracks.iter().filter(turning).any(|t| t.keys.iter().any(|k| k.1.iter().any(|x| x.abs() > MAX_ANGLE))) {
        return Err(format!("{ctx}: a key turns by at most {} degrees; for a wheel that goes on turning write one turn with loop=true", fmt_num(MAX_ANGLE)));
    }
    clip.check().map_err(|e| format!("{ctx}: {e}"))?;
    if clip.seconds() > MAX_SECONDS {
        return Err(format!("{ctx}: a clip lasts at most {MAX_SECONDS} s"));
    }
    forget_notes(p, &clip_name);
    p.scene.push_note(summary(p, &clip));
    p.scene.put_clip(clip);
    Ok(clip_name)
}

/// `animate 'open': 1.2 s, door 0..-80 deg, arm turn (3 keys)`.
fn summary(p: &Parser, clip: &Clip) -> String {
    let moves: Vec<String> = clip
        .tracks
        .iter()
        .map(|t| {
            if !t.motion.is_single() {
                return format!("{} {} ({} keys)", t.target, t.motion.as_str(), t.keys.len());
            }
            let slides = p.scene.part_rig(&t.target).and_then(|r| r.joint).is_some_and(|j| j.kind == JointKind::Prismatic);
            let (lo, hi) = t.keys.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), k| (if k.1[0] < a { k.1[0] } else { a }, if k.1[0] > b { k.1[0] } else { b }));
            let unit = if t.motion == Motion::Shape { "of its shape" } else if slides { p.scene.unit.symbol() } else { "deg" };
            format!("{} {}..{} {unit}", t.target, fmt_num(lo), fmt_num(hi))
        })
        .collect();
    let still = if clip.seconds() == 0.0 { ", a single pose" } else { "" };
    format!("animate '{}': {} s{}{still}, {}; look at it with view=\"iso@{}\"", clip.name, fmt_num(clip.seconds()), if clip.looped { " loop" } else { "" }, moves.join(", "), clip.name)
}

/// Every bone of the scene with the first part that has it.
pub(super) fn bones(p: &Parser, part: Option<&str>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for n in p.scene.part_names().into_iter().filter(|n| part.is_none_or(|q| q == n)) {
        let Ok(m) = p.scene.get_part(&n) else { continue };
        for b in marmor_core::attributes::bones(m) {
            if !out.iter().any(|(x, _)| *x == b.name) {
                out.push((b.name.clone(), n.clone()));
            }
        }
    }
    out
}

fn joint_of(p: &Parser, target: &str, ctx: &str) -> Result<marmor_core::rig::Joint, String> {
    if p.scene.get_part(target).is_err() {
        if bones(p, None).iter().any(|b| b.0 == target) {
            return Err(format!("{ctx}: '{target}' is a bone, which has no axis of its own: write turn=[(0, (0, 0, 0)), (0.5, (0, 40, 0))]"));
        }
        let mut have: Vec<&str> = p.scene.part_rigs().iter().filter(|(_, r)| r.joint.is_some_and(|j| j.kind != JointKind::Fixed)).map(|r| r.0.as_str()).collect();
        have.sort_unstable();
        let have = if have.is_empty() { "no part has a joint yet".to_string() } else { format!("parts on a joint: {}", have.join(", ")) };
        return Err(format!("{ctx}: there is no part '{target}' ({have})"));
    }
    match p.scene.part_rig(target).and_then(|r| r.joint) {
        Some(j) if j.kind != JointKind::Fixed => Ok(j),
        Some(_) => Err(format!("{ctx}: the joint of '{target}' is fixed: make it \"revolute\" to turn or \"prismatic\" to slide")),
        None => Err(format!("{ctx}: '{target}' has no joint: give it one first, e.g. joint(\"{target}\", \"parent\", \"revolute\", axis=\"z\", pivot=(x, y, z))")),
    }
}

fn check_bone(p: &Parser, target: &str, part: Option<&str>, ctx: &str) -> Result<(), String> {
    if let Some(q) = part {
        p.scene.get_part(q).map_err(|e| format!("{ctx}: {e}"))?;
    }
    let have = bones(p, part);
    if have.iter().any(|b| b.0 == target) {
        return Ok(());
    }
    if p.scene.part_rig(target).is_some_and(|r| r.joint.is_some()) {
        return Err(format!("{ctx}: '{target}' is a part and moves on its joint: write animate(\"clip\", \"{target}\", [(0, 0), (1, 90)])"));
    }
    let names: Vec<&str> = have.iter().map(|b| b.0.as_str()).collect();
    let names = if names.is_empty() { "there are none yet: armature(bones=[...])".to_string() } else { format!("bones: {}", names.join(", ")) };
    Err(format!("{ctx}: there is no bone '{target}' ({names})"))
}

/// The shape key is there, and every value within its range.
fn check_shape(p: &Parser, target: &str, part: Option<&str>, keys: &[(f64, [f64; 3])], ctx: &str) -> Result<(), String> {
    use marmor_core::shape_keys as sk;
    if let Some(q) = part {
        p.scene.get_part(q).map_err(|e| format!("{ctx}: {e}"))?;
    }
    let (mut found, mut have) = (false, Vec::new());
    for n in p.scene.part_names().into_iter().filter(|n| part.is_none_or(|q| q == n)) {
        let Ok(m) = p.scene.get_part(&n) else { continue };
        for k in sk::live_keys(m) {
            if k == target {
                found = true;
                let (lo, hi) = sk::range(&sk::meta(m, &k));
                if let Some(x) = keys.iter().find(|x| x.1[0] < lo - 1e-9 || x.1[0] > hi + 1e-9) {
                    return Err(format!("{ctx}: the shape key '{target}' of '{n}' goes from {} to {} (slider_min=, slider_max= of shape_key widen it), but the key at {} s asks for {}", fmt_num(lo), fmt_num(hi), fmt_num(x.0), fmt_num(x.1[0])));
                }
            }
            if !have.contains(&k) {
                have.push(k);
            }
        }
    }
    if found {
        return Ok(());
    }
    let have = if have.is_empty() { "there are none yet: shape_key(\"blink\", offset=\"(0, 0, -0.01)\", sel=...)".to_string() } else { format!("shape keys: {}", have.join(", ")) };
    Err(format!("{ctx}: there is no shape key '{target}' ({have})"))
}

fn keys(v: &Val, motion: Motion, ctx: &str) -> Result<Vec<(f64, [f64; 3])>, String> {
    let shape = match motion {
        Motion::Joint => "[(0, 0), (1.5, 80)]",
        Motion::Turn => "turn=[(0, (0, 0, 0)), (0.5, (0, 40, 0))]",
        Motion::Move => "move=[(0, (0, 0, 0)), (0.5, (0, 0, 0.1))]",
        Motion::Scale => "scale=[(0, 1), (0.5, 1.2)]",
        Motion::Shape => "shape=[(0, 0), (0.1, 1), (0.3, 0)]",
    };
    let wrong = || format!("{ctx}: keys are (seconds, value) pairs, as in {shape}");
    let Val::List(list) = v else { return Err(wrong()) };
    let mut out: Vec<(f64, [f64; 3])> = Vec::with_capacity(list.len());
    for k in list {
        let Val::List(k) = k else { return Err(wrong()) };
        let [t, value] = k.as_slice() else { return Err(wrong()) };
        let t = t.as_num(ctx).map_err(|_| wrong())?;
        let value = match (motion, value) {
            (Motion::Joint | Motion::Shape, Val::Num(x)) => [*x, 0.0, 0.0],
            (Motion::Scale, Val::Num(x)) => [*x; 3],
            (Motion::Turn | Motion::Move | Motion::Scale, Val::List(_)) => value.as_vec3(ctx).map_err(|_| wrong())?.to_array(),
            _ => return Err(wrong()),
        };
        if !(0.0..=MAX_SECONDS).contains(&t) || !value.iter().all(|x| x.is_finite() && x.abs() < 1e9) {
            return Err(format!("{ctx}: times go from 0 to {MAX_SECONDS} s and values must be finite (key at {t} s)"));
        }
        if motion == Motion::Scale && value.iter().any(|x| *x <= 0.0) {
            return Err(format!("{ctx}: a bone's scale must be above 0 (key at {t} s)"));
        }
        if let Some(last) = out.last().filter(|l| t < l.0 + MIN_STEP) {
            return Err(format!("{ctx}: the keys' times must go up, by {MIN_STEP} s or more: {t} s comes after {} s", last.0));
        }
        out.push((t, value));
    }
    if out.is_empty() { Err(wrong()) } else { Ok(out) }
}

/// Clips that move something the script has removed since.
pub(super) fn note_lost(p: &mut Parser) {
    for w in p.scene.lost_tracks() {
        p.scene.push_warning(w);
    }
}
