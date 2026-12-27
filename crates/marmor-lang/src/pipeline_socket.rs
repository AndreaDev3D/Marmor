//! Marmor-Pipe binding for sockets: `socket` and `| attach`. Engine code lives in `marmor_core::socket`.

use super::paint_ops::Kw;
use super::{anim_ops, check_allowed_kwargs, check_positional_count, Parser, Val};
use marmor_core::instancing::Trs;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::render::fmt_num;
use marmor_core::rig::{Joint, JointKind};
use marmor_core::socket::{facing, Socket};

pub(super) const CALLS: &[&str] = &["socket"];
pub(super) const OPS: &[&str] = &["attach"];

const KWARGS: &[&str] = &["name", "at", "facing", "rot", "part", "bone"];

pub(super) fn usage(op: &str) -> Option<&'static str> {
    Some(match op {
        "socket" => "socket(\"muzzle\", at=(x, y, z), facing=\"front\"|\"back\"|\"left\"|\"right\"|\"up\"|\"down\"|(x, y, z), part=\"barrel\") or socket(\"grip\", bone=\"hand\", part=\"body\"); rot=(rx, ry, rz) instead of facing=",
        "attach" => "attach(\"socket\"): puts a part made around the origin and facing front (-Y) on the socket and hangs it on the socket's part; hang=false only places it",
        _ => return None,
    })
}

pub(super) fn allowed_kwargs(op: &str) -> Option<&'static [&'static str]> {
    (op == "attach").then_some(&["socket", "hang"])
}

pub(super) fn max_positional(op: &str) -> Option<usize> {
    (op == "attach").then_some(1)
}

pub(super) fn call(p: &mut Parser, name: &str, pos: &[Val], kw: &Kw, ctx: &str) -> Option<Result<Val, String>> {
    if name != "socket" {
        return None;
    }
    let usage = usage(name).unwrap_or("");
    Some(socket(p, pos, kw, ctx).map(Val::Str).map_err(|e| format!("{e} (usage: {usage})")))
}

pub(super) fn dispatch(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &Kw, ctx: &str) -> Option<Result<PolyMesh, String>> {
    (op == "attach").then(|| attach(p, mesh, pos, kw, ctx))
}

fn direction(v: &Val, ctx: &str) -> Result<Vec3, String> {
    let Val::Str(s) = v else { return v.as_vec3(ctx) };
    Ok(match s.trim().to_ascii_lowercase().as_str() {
        "front" | "-y" => -Vec3::Y,
        "back" | "y" | "+y" => Vec3::Y,
        "right" | "x" | "+x" => Vec3::X,
        "left" | "-x" => -Vec3::X,
        "up" | "top" | "z" | "+z" => Vec3::Z,
        "down" | "bottom" | "-z" => -Vec3::Z,
        o => return Err(format!("{ctx}: facing=\"{o}\" is not a direction")),
    })
}

fn socket(p: &mut Parser, pos: &[Val], kw: &Kw, ctx: &str) -> Result<String, String> {
    check_allowed_kwargs(kw, KWARGS, ctx)?;
    check_positional_count(pos.len(), Some(2), Some(KWARGS), ctx)?;
    let word = |v: &Val, what: &str| -> Result<String, String> {
        let s = v.as_str(ctx).map_err(|_| format!("{ctx}: {what} must be a name in quotes"))?.trim().to_string();
        if s.is_empty() || s.contains(['"', '\n', '/']) { Err(format!("{ctx}: '{s}' is not a name for {what}")) } else { Ok(s) }
    };
    let name = word(kw.get("name").or_else(|| pos.first()).ok_or_else(|| format!("{ctx}: name the socket"))?, "the socket")?;
    if p.scene.get_part(&name).is_ok() {
        return Err(format!("{ctx}: there is a part '{name}' already; give the socket a name of its own"));
    }
    let mut part = kw.get("part").map(|v| word(v, "the part")).transpose()?;
    let bone = kw.get("bone").map(|v| word(v, "the bone")).transpose()?;
    if let Some(n) = &part {
        p.scene.get_part(n).map_err(|e| format!("{ctx}: {e}; write the socket after its part"))?;
    }
    let mut head = None;
    if let Some(b) = &bone {
        let have = anim_ops::bones(p, part.as_deref());
        let Some((_, owner)) = have.iter().find(|x| x.0 == *b) else {
            let names: Vec<&str> = have.iter().map(|x| x.0.as_str()).collect();
            let names = if names.is_empty() { "there are none yet: armature(bones=[...])".to_string() } else { format!("bones: {}", names.join(", ")) };
            return Err(format!("{ctx}: there is no bone '{b}' ({names})"));
        };
        let m = p.scene.get_part(owner).map_err(|e| format!("{ctx}: {e}"))?;
        head = marmor_core::attributes::bones(m).iter().find(|x| x.name == *b).map(|x| x.head);
        part = Some(owner.clone());
    } else if part.is_none() {
        // The only part there is needs no naming.
        let mut all = p.scene.part_names();
        part = if all.len() == 1 { all.pop() } else { None };
    }
    let at = match (kw.get("at").or_else(|| pos.get(1)), head) {
        (Some(v), _) => v.as_vec3(ctx)?,
        (None, Some(h)) => h,
        (None, None) => return Err(format!("{ctx}: say where '{name}' is: at=(x, y, z)")),
    };
    if !at.to_array().iter().all(|x| x.is_finite()) {
        return Err(format!("{ctx}: at= must be finite"));
    }
    let rotation = match (kw.get("facing"), kw.get("rot")) {
        (Some(_), Some(_)) => return Err(format!("{ctx}: facing= and rot= both turn the socket; use one of them")),
        (Some(v), None) => facing(direction(v, ctx)?).ok_or_else(|| format!("{ctx}: facing= needs a direction that is not zero"))?,
        (None, Some(v)) => Trs::from_translation_rot_deg_scale(Vec3::ZERO, v.as_vec3(ctx)?, Vec3::splat(1.0)).rotation,
        (None, None) => Trs::IDENTITY.rotation,
    };
    let s = Socket { name: name.clone(), part, bone, group: None, place: Trs { rotation, ..Trs::from_translation(at) } };
    let on = match (&s.part, &s.bone) {
        (Some(q), Some(b)) => format!("bone '{b}' of '{q}'"),
        (Some(q), None) => format!("'{q}'"),
        _ => "the model as a whole (part= hangs it on a part that moves)".to_string(),
    };
    let head = format!("socket '{name}': ");
    p.scene.query_notes.retain(|n| !n.starts_with(&head));
    let v = |v: Vec3| [v.x, v.y, v.z].map(fmt_num).join(", ");
    p.scene.push_note(format!("{head}on {on} at ({}), front ({}); look at it with view=\"iso+rig\"", v(at), v(s.front())));
    // A slip of the decimal point is easy to miss: the file only holds an empty node.
    if let Some(m) = s.part.as_deref().and_then(|q| p.scene.get_part(q).ok()) {
        let bb = m.aabb();
        let gap = Vec3::new(at.x.clamp(bb.min.x, bb.max.x), at.y.clamp(bb.min.y, bb.max.y), at.z.clamp(bb.min.z, bb.max.z)) - at;
        if gap.len() > bb.size().len() {
            p.scene.push_warning(format!("socket '{name}' is {} {} away from {on}, more than the part is long: check at=", fmt_num(gap.len()), p.scene.unit.symbol()));
        }
    }
    p.scene.put_socket(s);
    Ok(name)
}

fn attach(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &Kw, ctx: &str) -> Result<PolyMesh, String> {
    let name = kw.get("socket").or_else(|| pos.first()).ok_or_else(|| format!("{ctx}: name the socket, e.g. | attach(\"muzzle\")"))?.as_str(ctx)?.trim().to_string();
    let s = p.scene.socket(&name).map_err(|e| format!("{ctx}: {e}"))?.clone();
    let hang = kw.get("hang").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    if let Some(part) = s.part.clone().filter(|_| hang) {
        p.pending_pivot = Some(marmor_core::rig::PivotSpec::Point(s.at()));
        p.pending_joint = Some((Some(part), Some(Joint { kind: JointKind::Fixed, axis: Vec3::Z, limits: None })));
    }
    Ok(s.attach(mesh))
}

/// Sockets on something the script has removed since.
pub(super) fn note_lost(p: &mut Parser) {
    for w in p.scene.lost_sockets() {
        p.scene.push_warning(w);
    }
}
