//! Inspect standard GLB fields before importing a static mesh.

use super::{glb_document, Value};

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
