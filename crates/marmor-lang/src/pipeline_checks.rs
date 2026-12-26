//! Measurements for Marmor-Pipe contracts. Queries share the existing spatial
//! kernels and use scene units. No pose is applied to an authored part.
use super::{check_finite, whole_count, Parser, Tok, Val, MAX_BATCH_POINTS, MAX_TOTAL_COMP_STEPS};
use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::spatial::{self, ContactKind};
use marmor_core::{LintOptions, MeshInvariants, PolyMesh};
use std::collections::HashMap;

// Inline imports can have open edges without being marked as surfaces. Check
// the actual mesh once per input, before iterating over heights or rigid poses.
fn valid_solid(mesh: &PolyMesh) -> bool {
    !mesh.surface && !mesh.faces.is_empty() && MeshInvariants::compute(mesh).is_valid_solid()
}

impl Parser<'_> {
    /// Return the same invariant error as a failed solid check. eval_script
    /// owns the transaction, including scalars, units, checkpoints and undo.
    pub(super) fn parse_assertion(&mut self) -> Result<(), String> {
        let line = self.line();
        let ctx = format!("line {line}: assert");
        self.bump();
        let first_note = self.scene.query_notes.len();
        let lhs = self.parse_pipe()?;
        let failed = if let Tok::Compare(op) = *self.peek() {
            self.bump();
            let a = check_finite(lhs.as_num(&ctx)?, &ctx)?;
            let b = check_finite(self.parse_pipe()?.as_num(&ctx)?, &ctx)?;
            let passed = match op {
                "<" => a < b,
                "<=" => a <= b,
                "==" => a == b,
                "!=" => a != b,
                ">=" => a >= b,
                ">" => a > b,
                _ => return Err(format!("{ctx}: unsupported comparison {op}")),
            };
            (!passed).then(|| format!("expected {a} {op} {b} (left minus right = {})", a - b))
        } else if let Val::Bool(passed) = lhs {
            (!passed).then(|| "condition was false".to_string())
        } else {
            return Err(format!("{ctx}: use a numeric comparison or a boolean"));
        };
        let label = if matches!(self.peek(), Tok::Comma) {
            self.bump();
            match self.bump() {
                Tok::Str(s) => format!("{s}: "),
                _ => return Err(format!("{ctx}: quote the failure message")),
            }
        } else {
            String::new()
        };
        if !matches!(self.peek(), Tok::Newline | Tok::Eof) {
            return Err(format!(
                "{ctx}: unexpected {} after the condition",
                self.peek().describe()
            ));
        }
        if let Some(reason) = failed {
            let detail = self
                .scene
                .query_notes
                .get(first_note..)
                .and_then(|notes| notes.last())
                .map(|n| format!("\n{n}"))
                .unwrap_or_default();
            return Err(format!(
                "line {line}: invariant violation on 'assert': {label}{reason}{detail}"
            ));
        }
        Ok(())
    }

    fn reserve_samples(&mut self, count: usize, ctx: &str) -> Result<(), String> {
        if count > MAX_TOTAL_COMP_STEPS - self.spatial_samples {
            return Err(format!(
                "{ctx}: more than {MAX_TOTAL_COMP_STEPS} batch or motion samples in one script"
            ));
        }
        self.spatial_samples += count;
        Ok(())
    }

    pub(super) fn measure_sections(
        &mut self,
        part: &PolyMesh,
        name: &str,
        heights: Option<&Val>,
        loops: bool,
        ctx: &str,
    ) -> Result<Val, String> {
        // An open cut can produce chains. Keep the legacy scalar section
        // query, but do not pass chains off as closed loops or area batches.
        if (loops || matches!(heights, Some(Val::List(_)))) && !valid_solid(part) {
            return Err(format!("{ctx}: expected a non-empty closed solid"));
        }
        let measure = |z| {
            let report = spatial::section_z(part, check_finite(z, ctx)?);
            let value = if loops { report.loops as f64 } else { report.area };
            Ok::<_, String>((report, Val::Num(check_finite(value, ctx)?)))
        };
        if let Some(Val::List(items)) = heights {
            if items.is_empty() || items.len() > MAX_BATCH_POINTS {
                return Err(format!("{ctx}: expected 1..={MAX_BATCH_POINTS} section heights"));
            }
            self.reserve_samples(items.len(), ctx)?;
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                let (report, value) = measure(item.as_num(ctx)?)?;
                self.scene.push_note(report.summary(name));
                values.push(value);
            }
            return Ok(Val::List(values));
        }
        let z = heights.map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
        let (report, value) = measure(z)?;
        self.scene.push_note(report.summary(name));
        Ok(value)
    }

    pub(super) fn check_motion(
        &mut self,
        name: &str,
        pos: &[Val],
        kw: &HashMap<String, Val>,
        ctx: &str,
    ) -> Result<Val, String> {
        let [Val::Mesh(moving), Val::Mesh(obstacle)] = pos else {
            return Err(format!("{ctx}: give a moving solid and an obstacle"));
        };
        let required = |key| kw.get(key).ok_or_else(|| format!("{ctx}: missing {key}="));
        let vector = |key| {
            let v = required(key)?.as_vec3(ctx)?;
            if v.is_finite() {
                Ok(v)
            } else {
                Err(format!("{ctx}: {key} must be finite"))
            }
        };
        let step_count = kw.get("steps").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(24.0);
        let steps = whole_count(step_count, ctx)?;
        if !(1..=256).contains(&steps) {
            return Err(format!("{ctx}: steps must be in 1..=256"));
        }
        let tol = kw.get("tol").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
        if !tol.is_finite() || tol < 0.0 {
            return Err(format!("{ctx}: tol must be finite and non-negative"));
        }
        let swing = name == "swing_clear";
        let (along, travel) = if swing { ("axis", "deg") } else { ("dir", "dist") };
        let direction = vector(along)?;
        let length = direction.len();
        if !length.is_finite() || length <= 1e-15 {
            return Err(format!("{ctx}: give a non-zero {along} with finite length"));
        }
        let unit = direction / length;
        let pivot = if swing { vector("origin")? } else { Vec3::ZERO };
        let end = check_finite(required(travel)?.as_num(ctx)?, ctx)?;
        let extra = tol.copysign(end);
        let overtravel = (tol > 0.0).then_some([-extra, check_finite(end + extra, ctx)?]);
        let count = steps + 1 + if overtravel.is_some() { 2 } else { 0 };
        self.reserve_samples(count, ctx)?;
        if !valid_solid(moving) || !valid_solid(obstacle) {
            return Err(format!("{ctx}: expected two non-empty closed solids"));
        }

        // Generate each pose from the original mesh, including both endpoints
        // and any tolerance extremes. At zero gap, prefer a sampled overlap
        // to an earlier touch. Otherwise keep the first pose tied for minimum.
        let mut posed = moving.clone();
        let obstacle_bounds = obstacle.aabb();
        let grazing = LintOptions::default().grazing_ratio;
        let mut kind = ContactKind::Disjoint;
        let mut minimum = f64::INFINITY;
        let mut at = 0.0;
        let mut closest = [0.0; 3];
        let nominal = (0..=steps).map(|i| end * (i as f64 / steps as f64));
        for t in nominal.chain(overtravel.into_iter().flatten()) {
            let (sin, cos) = if swing { t.to_radians().fsin_cos() } else { (0.0, 1.0) };
            for (p, &original) in posed.verts.iter_mut().zip(&moving.verts) {
                *p = if t == 0.0 {
                    original
                } else if swing {
                    let r = original - pivot;
                    pivot + r * cos + unit.cross(r) * sin + unit * (unit.dot(r) * (1.0 - cos))
                } else {
                    original + unit * t
                };
                if !p.is_finite() {
                    return Err(format!("{ctx}: non-finite position at {travel}={t}"));
                }
            }
            let report = spatial::clearance(&posed, obstacle);
            let distance = check_finite(report.min_distance, ctx)?;
            let can_improve_class = distance == 0.0 && kind == ContactKind::FlushContact;
            if distance >= minimum && !can_improve_class {
                continue;
            }
            let candidate = if distance == 0.0 {
                spatial::classify_contact(&posed, obstacle, grazing).0
            } else {
                // Use the lint threshold with the measured surface gap. No
                // second triangle search is needed for separated solids.
                let mut bounds = posed.aabb();
                bounds.include(obstacle_bounds.min);
                bounds.include(obstacle_bounds.max);
                if distance < grazing * bounds.size().len().fmax(1e-9) {
                    ContactKind::NearGap
                } else {
                    ContactKind::Disjoint
                }
            };
            if distance == minimum && candidate != ContactKind::Intersecting {
                continue;
            }
            minimum = distance;
            kind = candidate;
            at = t + 0.0; // Print the initial pose as 0 even for negative travel.
            closest = report.closest_a;
        }
        self.scene.push_note(format!(
            "{name}: minimum gap {minimum} at {travel}={at}, class={}, closest point {closest:?} ({count} samples)",
            kind.as_str()
        ));
        Ok(Val::Num(minimum))
    }
}
