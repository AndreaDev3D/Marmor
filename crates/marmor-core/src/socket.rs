//! Sockets: named places on a model where a game attaches something, such as the muzzle flash of a
//! gun, the sword in a hand or the crate on a truck: `socket("muzzle", at=(0.6, 0, 0), facing="right",
//! part="barrel")`.
//!
//! A socket is stored where it stands in the scene, like a part. Exports write it as an empty node
//! under the part or bone it sits on, so it moves with it.

use crate::attributes::bones;
use crate::instancing::{mat3_to_quat, SceneExportNode, Trs};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::scene::Scene;

/// A named place on a model. It looks the way a model faces: its front is -Y, its up is +Z, which
/// become +Z and +Y in a `.glb`.
#[derive(Debug, Clone, PartialEq)]
pub struct Socket {
    pub name: String,
    /// The part it moves with; `None` for the model as a whole.
    pub part: Option<String>,
    /// The bone of that part it moves with.
    pub bone: Option<String>,
    /// The group it stands in when it is on no part.
    pub group: Option<String>,
    /// Place in the scene, the model at rest.
    pub place: Trs,
}

impl Socket {
    pub fn at(&self) -> Vec3 {
        Vec3::from_array(self.place.translation)
    }

    /// The direction it looks in.
    pub fn front(&self) -> Vec3 {
        (-Vec3::Y).mul_mat3(&self.place.rotation_mat3())
    }

    pub fn up(&self) -> Vec3 {
        Vec3::Z.mul_mat3(&self.place.rotation_mat3())
    }

    /// A model made around the origin and facing front, put on the socket as an engine does.
    pub fn attach(&self, mesh: &PolyMesh) -> PolyMesh {
        let mut out = self.place.transform_mesh(mesh);
        out.origin = self.place.apply_point(mesh.origin);
        out
    }

    /// Place relative to the node of its part (at `world`) or to its bone.
    pub(crate) fn local(&self, world: Option<Trs>, bone: Option<Vec3>) -> Trs {
        let holder = bone.map(Trs::from_translation).or(world).unwrap_or(Trs::IDENTITY);
        holder.inverse().and_then(|i| i.compose(&self.place)).unwrap_or(self.place)
    }

    /// The index and the head, in the scene, of the bone it sits on, when `nodes` have it.
    pub(crate) fn bone_in(&self, nodes: &[SceneExportNode<'_>]) -> Option<(usize, Vec3)> {
        let (part, bone) = (self.part.as_deref()?, self.bone.as_deref()?);
        let n = nodes.iter().find(|n| n.name == part)?;
        let (i, b) = bones(n.mesh).iter().enumerate().find(|(_, b)| b.name == bone)?;
        Some((i, n.trs.apply_point(b.head)))
    }
}

/// The turn that makes the front of a model look along `dir`, as upright as it can be.
pub fn facing(dir: Vec3) -> Option<[f64; 4]> {
    if !(dir.len().is_finite() && dir.len() > 1e-9) {
        return None;
    }
    let front = dir.normalized();
    // Looking straight up or down, the top of the model leans to its back or front.
    let up = if front.cross(Vec3::Z).len() > 1e-6 { Vec3::Z } else { Vec3::Y * front.z.signum() };
    let up = (up - front * up.dot(front)).normalized();
    let (back, side) = (-front, up.cross(front));
    Some(mat3_to_quat(&[[side.x, back.x, up.x], [side.y, back.y, up.y], [side.z, back.z, up.z]]))
}

impl Scene {
    /// Add a socket, in place of the one with its name.
    pub fn put_socket(&mut self, socket: Socket) {
        match self.sockets.iter_mut().find(|s| s.name == socket.name) {
            Some(s) => *s = socket,
            None => self.sockets.push(socket),
        }
        self.touch();
    }

    pub fn socket(&self, name: &str) -> Result<&Socket, String> {
        self.sockets.iter().find(|s| s.name == name).ok_or_else(|| {
            if self.sockets.is_empty() {
                return format!("no socket '{name}': the scene has none yet (socket(\"{name}\", at=(x, y, z), facing=\"front\", part=\"body\"))");
            }
            let have: Vec<&str> = self.sockets.iter().map(|s| s.name.as_str()).collect();
            format!("no socket '{name}' (sockets: {})", have.join(", "))
        })
    }

    /// Sockets whose part or bone is no longer in the scene, one line each.
    pub fn lost_sockets(&self) -> Vec<String> {
        self.sockets.iter().filter_map(|s| {
            let part = s.part.as_deref()?;
            let gone = match (self.get_part(part), &s.bone) {
                (Err(_), _) => format!("part '{part}'"),
                (Ok(m), Some(b)) if !bones(m).iter().any(|x| x.name == *b) => format!("bone '{b}' of '{part}'"),
                _ => return None,
            };
            Some(format!("socket '{}' sits on {gone}, which the scene no longer has: it stays with the model as a whole (del(\"{0}\") removes it)", s.name))
        }).collect()
    }

    /// Let the sockets of merged parts go on with the asset they became: on the full level that each
    /// part is in (`merged`) when `on_level`, or where a bone holds them, else on the asset's own
    /// node. Those on a part in `renamed` go on with its new name. `asset`: its name and a full
    /// level for the sockets of the model as a whole. `prefix` leads the names an engine looks for.
    pub(crate) fn carry_sockets(&mut self, merged: &[(&str, Option<String>)], renamed: &[(String, String)], (asset, first): (&str, Option<String>), on_level: bool, prefix: &str) {
        for s in &mut self.sockets {
            if let Some((_, new)) = renamed.iter().find(|r| Some(&r.0) == s.part.as_ref()) {
                s.part = Some(new.clone());
                continue;
            }
            let whole = s.part.is_none() && s.group.is_none();
            let into = merged.iter().find(|m| Some(m.0) == s.part.as_deref());
            if !whole && into.is_none() {
                continue;
            }
            let level = into.map_or(&first, |m| &m.1);
            if level.is_some() && (on_level || s.bone.is_some()) {
                s.part.clone_from(level);
            } else {
                (s.part, s.bone, s.group) = (None, None, Some(asset.to_string()));
            }
        }
        for s in self.sockets.iter_mut().filter(|s| !s.name.starts_with(prefix)) {
            s.name.insert_str(0, prefix);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_socket_looks_where_it_is_told_and_stays_upright() {
        for d in [(0.0, -1.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (-1.0, 0.0, 0.0), (0.0, 0.0, 1.0), (0.0, 0.0, -1.0), (1.0, -2.0, 0.5)] {
            let d = Vec3::new(d.0, d.1, d.2);
            let place = Trs { rotation: facing(d).expect("a direction"), ..Trs::IDENTITY };
            let s = Socket { name: "a".into(), part: None, bone: None, group: None, place };
            assert!((s.front() - d.normalized()).len() < 1e-9, "{d:?}: {:?}", s.front());
            assert!(s.up().dot(s.front()).abs() < 1e-9 && s.up().z > -1e-9, "{d:?}: {:?}", s.up());
        }
        assert!(Trs { rotation: facing(-Vec3::Y).expect("a direction"), ..Trs::IDENTITY }.is_identity());
        assert!(facing(Vec3::ZERO).is_none());
    }
}
