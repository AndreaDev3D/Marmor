//! Inspect a GLB before import, or report discarded streams during import.

use super::{decode_glb, glb_document, weld_scale, PolyMesh, Value};
use std::collections::HashSet;

/// File-wide declarations, including primitives outside the active scene.
/// This is a preflight check, not a complete list of conversion losses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlbImportReport {
    pub skinning: bool,
    pub morph_targets: bool,
    pub animations: bool,
    /// The reader does not import authored normal and tangent streams.
    pub normals: bool,
    pub tangents: bool,
    /// Extra UV sets may be lost, depending on which textures use them.
    pub multiple_uv_sets: bool,
}

impl GlbImportReport {
    pub(super) fn inspect(doc: &Value) -> Self {
        let mut report = Self {
            skinning: doc.get("skins").is_some(),
            animations: doc.get("animations").is_some(),
            ..Self::default()
        };
        for node in doc["nodes"].as_array().into_iter().flatten() {
            report.skinning |= node.get("skin").is_some();
            report.morph_targets |= node.get("weights").is_some();
        }
        for mesh in doc["meshes"].as_array().into_iter().flatten() {
            report.morph_targets |= mesh.get("weights").is_some();
            for prim in mesh["primitives"].as_array().into_iter().flatten() {
                report.morph_targets |= prim.get("targets").is_some();
                if let Some(attrs) = prim["attributes"].as_object() {
                    let mut has_uv = false;
                    for name in attrs.keys() {
                        if name.starts_with("JOINTS_") || name.starts_with("WEIGHTS_") {
                            report.skinning = true;
                        } else if name.starts_with("TEXCOORD_") {
                            report.multiple_uv_sets |= has_uv;
                            has_uv = true;
                        }
                        report.normals |= name == "NORMAL";
                        report.tangents |= name == "TANGENT";
                    }
                }
            }
        }
        report
    }

    /// Reject declarations even when the referenced arrays are empty.
    pub fn require_static(&self) -> Result<(), String> {
        let mut features = Vec::new();
        if self.skinning {
            features.push("skinning");
        }
        if self.morph_targets {
            features.push("morph targets");
        }
        if self.animations {
            features.push("animations");
        }
        if features.is_empty() {
            return Ok(());
        }
        Err(format!(
            "Static GLB import would discard {}",
            features.join(", ")
        ))
    }
}

/// Read the GLB declarations without decoding images or building geometry.
/// The importer still validates mesh data when it reads the file.
pub fn inspect_glb(bytes: &[u8]) -> Result<GlbImportReport, String> {
    let (doc, _) = glb_document(bytes, true)?;
    Ok(GlbImportReport::inspect(&doc))
}

/// One discarded source stream or group of morph targets. Both indices are zero-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlbPrimitiveLoss {
    pub mesh: usize,
    pub primitive: usize,
    pub reason: GlbLossReason,
}

/// What the static mesh reader omitted from an imported primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GlbLossReason {
    AuthoredNormals,
    AuthoredTangents,
    SkinJoints {
        set: usize,
    },
    SkinWeights {
        set: usize,
    },
    MorphTargets {
        count: usize,
    },
    /// Neither the primary material UVs nor a separate occlusion map used this set.
    UvNotSelected {
        set: usize,
    },
    /// The reader could not read one UV per position from a selected set.
    UvDecodeFailed {
        set: usize,
    },
    /// Only the dense values of a sparse UV accessor were read.
    UvSparseOverrides {
        set: usize,
    },
}

/// Import with the same options as [`super::read_glb_bytes_opts`] and report
/// lost normal, tangent, skin, morph and UV data once per source primitive
/// that contributed faces. This does not validate the accessors or report
/// scene-level data such as animations. Use [`inspect_glb`] for file-wide checks.
pub fn read_glb_bytes_with_losses(
    bytes: &[u8],
    yup_override: Option<bool>,
    weld_dist: Option<f64>,
) -> Result<(PolyMesh, Vec<GlbPrimitiveLoss>), String> {
    let scale = weld_scale(weld_dist)?;
    let (doc, bin) = glb_document(bytes, false)?;
    let mut losses = Losses::default();
    let mesh = decode_glb(doc, bin, yup_override, scale, Some(&mut losses))?;
    Ok((mesh, losses.records))
}

#[derive(Default)]
pub(super) struct Losses {
    seen: HashSet<(usize, usize)>,
    records: Vec<GlbPrimitiveLoss>,
}

impl Losses {
    pub(super) fn record(
        &mut self,
        mesh: usize,
        primitive: usize,
        prim: &Value,
        accessors: &[Value],
        (primary, primary_ok): (usize, bool),
        ao_ok: Option<bool>,
    ) {
        if !self.seen.insert((mesh, primitive)) {
            return;
        }
        let mut add = |reason| {
            self.records.push(GlbPrimitiveLoss {
                mesh,
                primitive,
                reason,
            })
        };
        if let Some(attrs) = prim["attributes"].as_object() {
            for (name, id) in attrs {
                let index = |prefix| name.strip_prefix(prefix)?.parse::<usize>().ok();
                if name == "NORMAL" {
                    add(GlbLossReason::AuthoredNormals);
                } else if name == "TANGENT" {
                    add(GlbLossReason::AuthoredTangents);
                } else if let Some(set) = index("JOINTS_") {
                    add(GlbLossReason::SkinJoints { set });
                } else if let Some(set) = index("WEIGHTS_") {
                    add(GlbLossReason::SkinWeights { set });
                } else if let Some(set) = index("TEXCOORD_") {
                    let decoded = if set == primary {
                        Some(primary_ok)
                    } else if set == 1 {
                        ao_ok
                    } else {
                        None
                    };
                    match decoded {
                        None => add(GlbLossReason::UvNotSelected { set }),
                        Some(false) => add(GlbLossReason::UvDecodeFailed { set }),
                        Some(true) => {
                            let acc = id.as_u64().and_then(|i| accessors.get(i as usize));
                            if acc.is_some_and(|a| a.get("sparse").is_some()) {
                                add(GlbLossReason::UvSparseOverrides { set });
                            }
                        }
                    }
                }
            }
        }
        if let Some(targets) = prim["targets"].as_array().filter(|a| !a.is_empty()) {
            add(GlbLossReason::MorphTargets {
                count: targets.len(),
            });
        }
    }
}
