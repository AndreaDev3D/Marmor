use super::{at, check_bones, PolyMesh};
use std::collections::HashMap;

/// What a four-weight GLB skin would lose, before any UV or normal splits.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct SkinInfluenceReport {
    /// Number of positive weights on each source point, in mesh order.
    pub positive_per_point: Vec<usize>,
    /// Points with more than four positive weights.
    pub truncated_points: usize,
    /// Total number of positive weights beyond the first four per point.
    pub omitted_influences: usize,
    /// Points assigned to joint zero because they have no positive weights.
    pub fallback_points: usize,
}

/// Inspect point weights without packing a GLB. A point with an authored weight
/// on joint zero is distinct from a point that needs a fallback. Returns
/// `None` if the mesh has no bones. This does not validate the whole export.
pub fn skin_influence_report(mesh: &PolyMesh) -> Result<Option<SkinInfluenceReport>, String> {
    let bones = at::bones(mesh);
    if bones.is_empty() {
        return Ok(None);
    }
    check_bones(bones)?;
    let layers = at::layers(mesh);
    if layers.is_empty() && !mesh.attrs.layers.is_empty() {
        return Err("Skin weights belong to a different topology".into());
    }
    // Mark duplicate names so the report never guesses which bone layer to use.
    let mut by_name = HashMap::new();
    for layer in layers {
        by_name
            .entry(layer.name.as_str())
            .and_modify(|l| *l = None)
            .or_insert(Some(layer));
    }
    let mut counts = vec![0usize; mesh.verts.len()];
    for bone in bones {
        let Some(layer) = by_name.get(bone.name.as_str()) else {
            continue;
        };
        let layer =
            layer.ok_or_else(|| format!("bone '{}': duplicate weight layers", bone.name))?;
        if layer.domain != at::Domain::Point
            || layer.ty != at::AttrType::Float
            || layer.data.len() != counts.len()
        {
            return Err(format!(
                "bone '{}': expected one float per point",
                bone.name
            ));
        }
        for (i, &weight) in layer.data.iter().enumerate() {
            if !(0.0..=1.0).contains(&weight) {
                return Err(format!("bone '{}': invalid weight at point {i}", bone.name));
            }
            counts[i] += usize::from(weight > 0.0);
        }
    }
    Ok(Some(SkinInfluenceReport {
        truncated_points: counts.iter().filter(|&&n| n > 4).count(),
        omitted_influences: counts.iter().map(|n| n.saturating_sub(4)).sum(),
        fallback_points: counts.iter().filter(|&&n| n == 0).count(),
        positive_per_point: counts,
    }))
}
