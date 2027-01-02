//! Transactional multi-part modeling scene with O(1) copy-on-write snapshots,
//! automatic topological invariant checks, and a compact (~100-token) LLM observation channel.

use crate::fmath::Fmath;
use crate::boolean::{boolean_op, BoolOp, OverlapCheck};
use crate::export::export_mesh_with_unit;
use crate::features::{extract_features, MeshFeatures};
use crate::instancing::{GlbSceneOptions, SceneExportNode, Trs};
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::ops;
use crate::primitives;
use crate::selector::{EdgeSelector, FaceSelector};
use crate::units::Unit;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use thiserror::Error;

/// Z-fight lint: faces within this fraction of the pair's bbox diagonal count as coplanar
/// (≈1 mm on a 4 m vehicle, well inside typical depth-buffer precision).
const ZFIGHT_PLANE_RATIO: f64 = 2.5e-4;
/// Z-fight lint: report only overlaps larger than a square of this fraction of the diagonal.
const ZFIGHT_MIN_SIDE_RATIO: f64 = 1e-3;
/// Most placed solids (parts plus instance copies) the lint contact graph pairs up; pairs whose
/// boxes are apart cost a box test, so this only guards against pathological scenes.
const MAX_LINT_ITEMS: usize = 1024;

#[derive(Debug, Error)]
pub enum SceneError {
    #[error("unknown part '{0}' (existing parts: {1})")]
    UnknownPart(String, String),
    #[error("unknown checkpoint '{0}'{1}")]
    UnknownCheckpoint(String, String),
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("scene has no parts to export")]
    EmptyScene,
    #[error("operation failed: {0}")]
    OpFailed(String),
    #[error("invariant violation on '{part}': {reason} (auto-rolled back)")]
    InvariantViolation { part: String, reason: String },
}

/// The faces of `after` that `before` does not have with the same corners in the same places.
fn changed_faces(before: &PolyMesh, after: &PolyMesh) -> Vec<bool> {
    use std::hash::{BuildHasher, Hasher};
    let key = |m: &PolyMesh, f: &crate::mesh::Face| {
        let mut h = crate::hash::Build::default().build_hasher();
        for &v in &f.verts {
            let p = m.verts[v];
            [p.x, p.y, p.z].iter().for_each(|x| h.write_u64(x.to_bits()));
        }
        h.finish()
    };
    let known: crate::hash::HashSet<u64> = before.faces.iter().map(|f| key(before, f)).collect();
    after.faces.iter().map(|f| !known.contains(&key(after, f))).collect()
}

#[derive(Debug)]
struct CachedPart {
    mesh: Arc<PolyMesh>,
    inv: MeshInvariants,
    overlap: OnceLock<OverlapCheck>,
    self_ix: OnceLock<OverlapCheck>,
    features: OnceLock<MeshFeatures>,
}

impl CachedPart {
    fn new(
        mesh: Arc<PolyMesh>,
        inv: MeshInvariants,
        overlap: Option<OverlapCheck>,
        self_ix: Option<OverlapCheck>,
    ) -> Self {
        let overlap_cell = OnceLock::new();
        if let Some(ov) = overlap {
            let _ = overlap_cell.set(ov);
        }
        let self_ix_cell = OnceLock::new();
        if let Some(si) = self_ix {
            let _ = self_ix_cell.set(si);
        }
        Self {
            mesh,
            inv,
            overlap: overlap_cell,
            self_ix: self_ix_cell,
            features: OnceLock::new(),
        }
    }

    fn features(&self) -> &MeshFeatures {
        self.features.get_or_init(|| extract_features(&self.mesh))
    }

    fn overlap_check(&self) -> OverlapCheck {
        *self.overlap.get_or_init(|| {
            // Open-surface pieces have no inside to overlap (crossings show up as self-intersection).
            if self.inv.components > 1 && !self.mesh.surface {
                match crate::boolean::check_overlapping_components(&self.mesh) {
                    // Shells touching only along edges or at points share nothing to z-fight.
                    OverlapCheck::Overlap if crate::shell_contact::classify(&self.mesh).contact >= crate::shell_contact::Contact::Touch => OverlapCheck::Clear,
                    c => c,
                }
            } else {
                OverlapCheck::Clear
            }
        })
    }

    fn self_ix_check(&self) -> OverlapCheck {
        *self.self_ix.get_or_init(|| {
            if leaves_on_cards(&self.mesh) {
                return OverlapCheck::Clear;
            }
            crate::boolean::check_self_intersections(
                &self.mesh,
                crate::boolean::self_intersection_budget(&self.mesh),
            )
        })
    }
}

/// Sheets with a cut-out picture are meant to cross: that is how a bush gets its body.
fn leaves_on_cards(mesh: &PolyMesh) -> bool {
    mesh.surface && mesh.materials.iter().any(|m| m.maps.as_ref().is_some_and(|x| matches!(x.alpha, crate::texture::AlphaMode::Mask(_))))
}

/// Strict checks for an open-surface part (see [`crate::surface`]): manifold edges, consistent
/// winding, no degenerate faces, finite coordinates and no self-intersection. Open boundary
/// edges and zero volume are allowed.
fn strict_surface_check(name: &str, mesh: &PolyMesh, inv: &MeshInvariants, what: &str) -> Result<(), SceneError> {
    let fail = |reason: String| SceneError::InvariantViolation { part: name.to_string(), reason };
    if mesh.faces.is_empty() {
        return Err(fail(format!("empty {what}surface: no faces are left")));
    }
    if !inv.is_valid_surface() {
        let diag = crate::boolean::diagnose_bad_edges(mesh).map(|d| format!("; {d}")).unwrap_or_default();
        return Err(fail(format!(
            "invalid {what}surface (CW={}, NM={}, degenerate={}, NaN={}){diag}",
            inv.consistent_winding, inv.non_manifold_edges, inv.degenerate_faces, inv.nan_verts
        )));
    }
    if leaves_on_cards(mesh) {
        return Ok(());
    }
    match crate::boolean::check_self_intersections_with_witness(mesh, crate::boolean::self_intersection_budget(mesh)) {
        (OverlapCheck::Clear, _) => Ok(()),
        (OverlapCheck::Overlap, _) if mesh.attrs.touching => Ok(()),
        (OverlapCheck::Overlap, witness) => {
            let loc = witness
                .filter(|p| p.is_finite())
                .map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z))
                .unwrap_or_default();
            Err(fail(format!("self-intersecting {what}surface (faces pass through each other){loc}")))
        }
        (OverlapCheck::Unverified, _) => Err(fail(
            "self-intersection check exceeded its work budget (surface too dense to verify; simplify or run without --strict)".into(),
        )),
    }
}

/// Lightweight scene-graph instance sharing an immutable `Arc<PolyMesh>` prototype with a TRS transform.
#[derive(Debug, Clone)]
pub struct SceneInstance {
    pub name: String,
    pub mesh: Arc<PolyMesh>,
    pub trs: Trs,
    pub group: Option<String>,
}

#[derive(Debug, Clone)]
struct SceneSnapshot {
    parts: BTreeMap<String, Arc<CachedPart>>,
    part_groups: BTreeMap<String, String>,
    part_rigs: BTreeMap<String, crate::rig::PartRig>,
    instances: BTreeMap<String, Vec<SceneInstance>>,
    scalars: BTreeMap<String, f64>,
    last_modified: Option<String>,
    op_counter: u32,
    unit: Unit,
    sheets: BTreeMap<String, Arc<crate::sheet::Sheet>>,
    clips: Vec<crate::animation::Clip>,
    sockets: Vec<crate::socket::Socket>,
    touching: Vec<Touching>,
}

/// Full transactional savepoint for `eval_script`, isolated from `undo_stack` and `snapshots`
/// so in-script `undo()`, `rollback()`, and `checkpoint()` cannot corrupt error recovery.
#[derive(Debug, Clone)]
pub struct SceneTransaction {
    pre_snapshot: SceneSnapshot,
    pre_revision: u64,
    snapshots: BTreeMap<String, SceneSnapshot>,
    undo_stack: Vec<SceneSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Observation {
    pub ok: bool,
    pub elapsed_ms: f64,
    pub parts: BTreeMap<String, MeshInvariants>,
    pub diff: String,
    pub warnings: Vec<String>,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Scene {
    parts: BTreeMap<String, Arc<CachedPart>>,
    part_groups: BTreeMap<String, String>,
    /// Pivots, parent links and joints (export-time only; geometry stays in world space).
    pub(crate) part_rigs: BTreeMap<String, crate::rig::PartRig>,
    pub(crate) instances: BTreeMap<String, Vec<SceneInstance>>,
    scalars: BTreeMap<String, f64>,
    last_modified: Option<String>,
    snapshots: BTreeMap<String, SceneSnapshot>,
    undo_stack: Vec<SceneSnapshot>,
    op_counter: u32,
    revision: u64,
    last_rendered_rev: Option<u64>,
    last_exported_rev: Option<u64>,
    /// Length unit of model coordinates (default metre); declared/converted by unit-aware exporters.
    pub unit: Unit,
    pub strict_manifold: bool,
    /// Trial builds: every bake at 512 px or less, one sample per texel and few occlusion rays.
    pub draft: bool,
    pub allow_fs_import: bool,
    pub fs_import_root: Option<std::path::PathBuf>,
    pub max_faces_per_part: usize,
    pub max_statements: usize,
    pub assets: BTreeMap<String, Vec<u8>>,
    pub query_notes: Vec<String>,
    pub eval_warnings: Vec<String>,
    pub textures: crate::texture::TextureCache,
    /// The files that were read for this scene, which an export leaves alone.
    pub(crate) files_read: crate::gltf_files::FilesRead,
    pub bake_masks: crate::bake::MaskCache,
    /// Tiles and trim sheets by name.
    pub sheets: BTreeMap<String, Arc<crate::sheet::Sheet>>,
    /// Named movements of joints and bones, in the order they were made.
    pub clips: Vec<crate::animation::Clip>,
    /// Named places where an engine attaches something, in the order they were made.
    pub sockets: Vec<crate::socket::Socket>,
    /// Pairs of parts that are meant to sink into each other.
    pub touching: Vec<Touching>,
}

/// Parts that are meant to sink into each other, such as brackets in a hull: the lint does not report
/// their overlap.
#[derive(Debug, Clone, PartialEq)]
pub struct Touching {
    /// Names of parts or of instance sets; `*` stands for any letters.
    pub a: String,
    pub b: String,
    /// Overlaps deeper than this are reported all the same.
    pub depth: Option<f64>,
}

impl Touching {
    fn allows(&self, a: [&str; 2], b: [&str; 2], depth: f64) -> bool {
        let fits = |pattern: &str, names: [&str; 2]| names.iter().any(|n| crate::game_ready::fits(pattern, n));
        self.depth.is_none_or(|most| depth <= most) && (fits(&self.a, a) && fits(&self.b, b) || fits(&self.a, b) && fits(&self.b, a))
    }
}

/// A report of more parts than this leaves out the line of face tags under each sound part.
const PARTS_WITH_TAGS: usize = 12;

/// Formats that hold animation clips and sockets.
fn animated(ext: &str) -> bool {
    matches!(ext, "glb" | "gltf" | "blend") || crate::usd::is_usd(ext)
}

fn write_picture(path: &Path, bytes: &[u8]) -> Result<(), SceneError> {
    std::fs::write(path, bytes).map_err(|e| SceneError::OpFailed(format!("cannot write '{}': {e}", path.display())))
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    pub fn new() -> Self {
        Self {
            parts: BTreeMap::new(),
            part_groups: BTreeMap::new(),
            part_rigs: BTreeMap::new(),
            instances: BTreeMap::new(),
            scalars: BTreeMap::new(),
            last_modified: None,
            snapshots: BTreeMap::new(),
            undo_stack: Vec::new(),
            op_counter: 0,
            revision: 0,
            last_rendered_rev: None,
            last_exported_rev: None,
            unit: Unit::default(),
            strict_manifold: false,
            draft: false,
            allow_fs_import: true,
            fs_import_root: None,
            // A sculpted animal is baked from more than half a million faces.
            max_faces_per_part: if cfg!(target_arch = "wasm32") { 200_000 } else { 1_000_000 },
            max_statements: 4_096,
            assets: BTreeMap::new(),
            query_notes: Vec::new(),
            eval_warnings: Vec::new(),
            textures: Default::default(),
            files_read: Default::default(),
            bake_masks: Default::default(),
            sheets: BTreeMap::new(),
            clips: Vec::new(),
            sockets: Vec::new(),
            touching: Vec::new(),
        }
    }

    /// The scene has changed.
    pub(crate) fn touch(&mut self) {
        self.revision += 1;
    }

    /// Monotonic revision counter bumped whenever scene geometry, units, or rollback/undo state mutates.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Record that the current scene revision has been visually rendered (e.g. PNG preview).
    pub fn mark_rendered(&mut self) {
        self.last_rendered_rev = Some(self.revision);
    }

    /// Record that the current scene revision has been exported (e.g. GLB/STEP/3MF/STL/OBJ/SVG/BLEND).
    pub fn mark_exported(&mut self) {
        self.last_exported_rev = Some(self.revision);
    }

    /// Revision number of the most recent recorded render, if any.
    pub fn last_rendered_revision(&self) -> Option<u64> {
        self.last_rendered_rev
    }

    /// Revision number of the most recent recorded export, if any.
    pub fn last_exported_revision(&self) -> Option<u64> {
        self.last_exported_rev
    }

    /// True if a render was previously recorded and the scene has mutated since then.
    pub fn is_stale_since_render(&self) -> bool {
        self.last_rendered_rev.is_some_and(|r| r < self.revision)
    }

    /// True if an export was previously recorded and the scene has mutated since then.
    pub fn is_stale_since_export(&self) -> bool {
        self.last_exported_rev.is_some_and(|r| r < self.revision)
    }

    /// Compact verification/export freshness summary for agents and supervising Watchers.
    /// When `only_if_stale` is true, returns `None` unless the scene mutated after a prior render or export.
    pub fn sync_status(&self, only_if_stale: bool) -> Option<String> {
        let stale_r = self.is_stale_since_render();
        let stale_e = self.is_stale_since_export();
        if only_if_stale && !stale_r && !stale_e {
            return None;
        }
        let fmt_slot = |label: &str, rev: Option<u64>| match rev {
            None => format!("{label}=none"),
            Some(r) if r == self.revision => format!("{label}=r{r}(ok)"),
            Some(r) => format!("{label}=r{r}(stale)"),
        };
        Some(format!(
            "sync: rev=r{} {} {}",
            self.revision,
            fmt_slot("render", self.last_rendered_rev),
            fmt_slot("export", self.last_exported_rev),
        ))
    }

    /// Persist a scalar variable on the scene (participates in transactional checkpoints, rollbacks, and undo).
    pub fn set_scalar(&mut self, name: impl Into<String>, val: f64) {
        self.scalars.insert(name.into(), val);
    }

    /// Look up a persisted scalar variable on the scene.
    pub fn get_scalar(&self, name: &str) -> Option<f64> {
        self.scalars.get(name).copied()
    }

    /// Borrow all persisted scalar variables on the scene.
    pub fn scalars(&self) -> &BTreeMap<String, f64> {
        &self.scalars
    }

    /// Remove all persisted scalar variables from the scene.
    pub fn clear_scalars(&mut self) {
        self.scalars.clear();
    }

    /// Attach an in-memory binary asset (e.g. `.glb`, `.obj`, `.stl`) for zero-disk `load("name")` in servers/WASM.
    pub fn insert_asset(&mut self, name: impl Into<String>, bytes: Vec<u8>) {
        let key = name.into();
        if !self.assets.contains_key(&key) && self.assets.len() >= 32 {
            if let Some(first) = self.assets.keys().next().cloned() {
                self.assets.remove(&first);
            }
        }
        self.assets.insert(key, bytes);
    }

    /// Bytes of a `what` file (font, texture) the way `load()` finds meshes: an attached asset
    /// first, else the file system when the scene allows it (inside `fs_import_root` when set).
    pub fn read_asset_bytes(&self, path_or_key: &str, what: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
        if let Some(bytes) = self.assets.get(path_or_key) {
            return Ok(bytes.clone());
        }
        if !self.allow_fs_import {
            return Err(format!(
                "filesystem import disabled (--no-fs, sandboxed server or WASM); attach the {what} file as an asset named '{path_or_key}' (request assets, or session.insertAsset(name, bytes) in JavaScript)"
            ));
        }
        let target = Path::new(path_or_key);
        let file = if let Some(root) = &self.fs_import_root {
            let canon_root = std::fs::canonicalize(root).map_err(|e| format!("invalid filesystem import root '{}': {e}", root.display()))?;
            let canon = std::fs::canonicalize(target).map_err(|e| format!("cannot resolve {what} path '{path_or_key}': {e}"))?;
            if !canon.starts_with(&canon_root) {
                return Err(format!("{what} path '{path_or_key}' escapes allowed directory '{}'", root.display()));
            }
            canon
        } else {
            target.to_path_buf()
        };
        let len = std::fs::metadata(&file).map_err(|e| format!("cannot read {what} '{path_or_key}': {e}"))?.len();
        if len > max_bytes {
            return Err(format!("{what} '{path_or_key}' is larger than {} MB", max_bytes >> 20));
        }
        self.files_read.note(&file);
        std::fs::read(&file).map_err(|e| format!("cannot read {what} '{path_or_key}': {e}"))
    }

    /// Read and decode an image for a material (PNG or baseline JPEG).
    pub fn load_texture(&mut self, path_or_key: &str) -> Result<Arc<crate::texture::Texture>, String> {
        let bytes = self.read_asset_bytes(path_or_key, "texture", crate::texture::MAX_TEXTURE_BYTES)?;
        let sandboxed = !self.allow_fs_import;
        self.textures.load(path_or_key, bytes, sandboxed)
    }

    /// Load a mesh from attached in-memory assets or (if `allow_fs_import`) from disk,
    /// with an optional explicit `yup` override for `.glb` imports.
    pub fn load_asset_mesh_with_opts(&self, path_or_key: &str, yup: Option<bool>) -> Result<PolyMesh, String> {
        self.load_asset_mesh_opts(path_or_key, &crate::import::ImportOptions { yup, ..Default::default() })
    }

    /// [`Self::load_asset_mesh_with_opts`] with [`crate::import::ImportOptions`]: a weld distance
    /// in scene units (`None`: every point of the file stays its own vertex).
    pub fn load_asset_mesh_opts(&self, path_or_key: &str, opts: &crate::import::ImportOptions) -> Result<PolyMesh, String> {
        let ext = Path::new(path_or_key).extension().and_then(|s| s.to_str());
        let is_glb = ext.map_or(self.assets.contains_key(path_or_key), |e| e.eq_ignore_ascii_case("glb") || e.eq_ignore_ascii_case("gltf"));
        let k = self.unit.meters_per_unit();
        // A `.glb` is read in metres: a weld distance given in scene units is converted (the
        // default weld stays the file-unit grid it always was).
        let mut opts = opts.clone();
        if is_glb && k != 1.0 {
            if let Some(d) = opts.weld.filter(|&d| d != crate::import::WELD_DISTANCE) {
                opts.weld = Some(d * k);
            }
        }
        opts.pixels = self.most_pixels();
        let opts = &opts;
        let mut mesh = if let Some(bytes) = self.assets.get(path_or_key) {
            crate::import::import_mesh_bytes_opts(bytes, ext.unwrap_or("glb"), opts, &|_: &str| None)?
        } else if !self.allow_fs_import {
            return Err(format!(
                "filesystem import disabled (--no-fs, sandboxed server or WASM); attach the file as an asset named '{path_or_key}' (request assets, or session.insertAsset(name, bytes) in JavaScript)"
            ));
        } else {
            let target_path = Path::new(path_or_key);
            self.files_read.note(target_path);
            let read = |file: &Path| {
                if !ext.is_some_and(|e| e.eq_ignore_ascii_case("gltf")) {
                    return crate::import::import_mesh_opts(file, opts);
                }
                crate::import::import_mesh_bytes_opts(&self.read_gltf(file)?, "glb", opts, &|_: &str| None)
            };
            if let Some(ref root) = self.fs_import_root {
                let canon_root = std::fs::canonicalize(root).map_err(|e| {
                    format!(
                        "invalid filesystem import root '{}': {e}",
                        root.display()
                    )
                })?;
                let canon_file = std::fs::canonicalize(target_path)
                    .map_err(|e| format!("cannot resolve import path '{path_or_key}': {e}"))?;
                if !canon_file.starts_with(&canon_root) {
                    return Err(format!(
                        "filesystem import path '{path_or_key}' escapes allowed directory '{}'",
                        root.display()
                    ));
                }
                read(&canon_file)?
            } else {
                read(target_path)?
            }
        };
        self.settle_loaded(&mut mesh, is_glb);
        Ok(mesh)
    }

    /// [`Self::load_asset_mesh_opts`] for a part of this scene: an image the scene has already is
    /// shared, and the limit is that of all images together.
    pub fn load_model_mesh(&mut self, path_or_key: &str, opts: &crate::import::ImportOptions) -> Result<PolyMesh, String> {
        let known = self.textures.known(self.most_pixels());
        let mesh = self.load_asset_mesh_opts(path_or_key, &crate::import::ImportOptions { known, ..opts.clone() });
        self.textures.adopt(crate::import::images_read());
        mesh
    }

    /// A `.gltf` with its files as a `.glb`. The files count as read: no export writes over them.
    fn read_gltf(&self, file: &Path) -> Result<Vec<u8>, String> {
        let (glb, files) = crate::gltf_files::as_glb(file)?;
        files.iter().for_each(|f| self.files_read.note(f));
        Ok(glb)
    }

    /// Pixels of the images of a scene that may be decoded.
    fn most_pixels(&self) -> usize {
        if self.allow_fs_import { crate::texture::MAX_LIVE_PIXELS } else { crate::texture::MAX_LIVE_PIXELS_SANDBOX }
    }

    /// glTF positions are always metres (and `.glb` export scales to metres), so convert them back
    /// to the scene unit. `.obj`/`.stl` carry no unit and are read as model units, matching their
    /// export.
    fn settle_loaded(&self, mesh: &mut PolyMesh, is_glb: bool) {
        let k = self.unit.meters_per_unit();
        if is_glb && k != 1.0 {
            let s = 1.0 / k;
            mesh.scale(Vec3::new(s, s, s));
            crate::attributes::move_bones(mesh, |p| p * s);
        }
        mesh.own_uvs = mesh.faces.iter().all(|f| f.uvs.len() == f.verts.len());
    }

    /// The clips of the last file read, in the units of the scene, and what to say about the rest.
    pub fn loaded_moves(&self) -> crate::import::Moves {
        let mut m = crate::import::moves_read();
        let s = 1.0 / self.unit.meters_per_unit();
        let places = m.clips.iter_mut().flat_map(|c| &mut c.tracks).filter(|t| t.motion == crate::animation::Motion::Move);
        places.flat_map(|t| &mut t.keys).for_each(|k| k.1 = k.1.map(|x| x * s));
        m
    }

    /// Open a finished model: every mesh of a `.glb` or `.gltf` becomes a part under its own name, an `.obj` or
    /// `.stl` the one part `model`. Lower levels and collision shapes stay out, as in `load()`.
    pub fn open_model(&mut self, path_or_key: &str) -> Result<(), String> {
        let opts = crate::import::ImportOptions { pixels: self.most_pixels(), known: self.textures.known(self.most_pixels()), ..Default::default() };
        let is = |ext: &str| Path::new(path_or_key).extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
        let parts = if is("glb") || is("gltf") {
            // For a .gltf this checks that the file may be read; its own files lie in its folder.
            let mut bytes = self.read_asset_bytes(path_or_key, "model", crate::import::MAX_GLB_BYTES as u64)?;
            if is("gltf") && !self.assets.contains_key(path_or_key) {
                bytes = self.read_gltf(Path::new(path_or_key))?;
            }
            let mut parts = crate::import::read_glb_parts(&bytes, &opts)?;
            self.textures.adopt(crate::import::images_read());
            parts.iter_mut().for_each(|(_, m)| self.settle_loaded(m, true));
            parts
        } else {
            vec![("model".to_string(), self.load_asset_mesh_opts(path_or_key, &opts)?)]
        };
        let n = crate::import::left_out();
        for (name, mesh) in parts {
            self.set_part(name, mesh).map_err(|e| e.to_string())?;
        }
        if n > 0 {
            self.push_note(format!("{n} lower level(s) and collision shape(s) of the model are left out"));
        }
        if let Some(w) = crate::import::unseen_images() {
            self.push_warning(w);
        }
        let moves = self.loaded_moves();
        if !moves.clips.is_empty() {
            let names: Vec<&str> = moves.clips.iter().map(|c| c.name.as_str()).collect();
            self.push_note(format!("clips: {}", names.join(", ")));
        }
        moves.clips.into_iter().for_each(|c| self.put_clip(c));
        if moves.lost > 0 {
            self.push_note(format!("{} movement(s) of shapes or of nodes that are no bones are left out", moves.lost));
        }
        if let Some(w) = moves.warning {
            self.push_warning(w);
        }
        Ok(())
    }

    /// Load a mesh from attached in-memory assets or (if `allow_fs_import`) from disk.
    pub fn load_asset_mesh(&self, path_or_key: &str) -> Result<PolyMesh, String> {
        self.load_asset_mesh_with_opts(path_or_key, None)
    }

    pub fn push_note(&mut self, note: impl Into<String>) {
        self.query_notes.push(note.into());
    }

    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.query_notes)
    }

    pub fn push_warning(&mut self, warn: impl Into<String>) {
        self.eval_warnings.push(warn.into());
    }

    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.eval_warnings)
    }

    pub fn clearance(&self, a: &str, b: &str) -> Result<crate::spatial::ClearanceReport, SceneError> {
        let ma = self.get_part(a)?;
        let mb = self.get_part(b)?;
        Ok(crate::spatial::clearance(ma, mb))
    }

    pub fn section_z(&self, part: &str, z: f64) -> Result<crate::spatial::SectionReport, SceneError> {
        let m = self.get_part(part)?;
        Ok(crate::spatial::section_z(m, z))
    }

    /// Return lazily compiled, cached geometric features for a named part (or the latest part if `None`).
    pub fn features(&self, part: Option<&str>) -> Result<(&str, &MeshFeatures), SceneError> {
        let target = match part {
            Some(name) if !name.is_empty() => name,
            _ => self
                .last_part_name()
                .ok_or(SceneError::EmptyScene)?,
        };
        let (key, entry) = self
            .parts
            .get_key_value(target)
            .ok_or_else(|| SceneError::UnknownPart(target.to_string(), self.part_list_str()))?;
        if entry.mesh.surface {
            return Err(SceneError::OpFailed(crate::surface::needs_solid_msg(&format!(
                "features('{key}') (planes, bores, wall thickness)"
            ))));
        }
        Ok((key.as_str(), entry.features()))
    }

    pub fn render_preview(&self, path: &Path, part_opt: Option<&str>, size: usize) -> Result<(), SceneError> {
        let mesh = self.merged_mesh(part_opt)?;
        crate::render::render_quad_png(&mesh, path, size).map_err(SceneError::OpFailed)
    }

    pub fn render_preview_view(
        &self,
        path: &Path,
        part_opt: Option<&str>,
        size: usize,
        view: &str,
    ) -> Result<(), SceneError> {
        let view = &crate::render::view_for(path.extension().and_then(|e| e.to_str()).unwrap_or(""), view);
        if view.contains('@') || crate::render::takes_film(view).is_some() || crate::render::wants_marks(view) {
            return write_picture(path, &self.render_preview_view_bytes(part_opt, size, view)?);
        }
        let mesh = self.merged_mesh(part_opt)?;
        crate::render::render_view_png_in(&mesh, path, size, view, self.unit).map_err(SceneError::OpFailed)
    }

    /// Render a 2x2 studio quad preview PNG of ALL named parts in the scene combined.
    pub fn render_preview_scene(&self, path: &Path, size: usize) -> Result<(), SceneError> {
        let mesh = self.merged_scene_mesh()?;
        crate::render::render_quad_png(&mesh, path, size).map_err(SceneError::OpFailed)
    }

    /// Render a named view (`quad|front|back|right|left|top|iso`) of ALL named parts in the scene combined.
    pub fn render_preview_scene_view(&self, path: &Path, size: usize, view: &str) -> Result<(), SceneError> {
        let view = &crate::render::view_for(path.extension().and_then(|e| e.to_str()).unwrap_or(""), view);
        if view.contains('@') || crate::render::takes_film(view).is_some() || crate::render::wants_marks(view) {
            return write_picture(path, &self.render_preview_scene_view_bytes(size, view)?);
        }
        let mesh = self.merged_scene_mesh()?;
        crate::render::render_view_png_in(&mesh, path, size, view, self.unit).map_err(SceneError::OpFailed)
    }

    /// Render a named view (`quad|front|back|right|left|top|iso`) of a single part (or last modified part) to PNG bytes.
    pub fn render_preview_view_bytes(
        &self,
        part_opt: Option<&str>,
        size: usize,
        view: &str,
    ) -> Result<Vec<u8>, SceneError> {
        if let Some(picture) = self.clip_picture(part_opt, false, size, view) {
            return picture;
        }
        let mesh = self.merged_mesh(part_opt)?;
        let marks = self.marks_for(part_opt, false, view);
        crate::render::render_view_png_marked(&mesh, size, view, self.unit, &marks).map_err(SceneError::OpFailed)
    }

    /// Render a 2x2 studio quad preview PNG of ALL named parts in the scene directly to in-memory bytes.
    pub fn render_preview_scene_bytes(&self, size: usize) -> Result<Vec<u8>, SceneError> {
        let mesh = self.merged_scene_mesh()?;
        crate::render::render_quad_png_bytes(&mesh, size).map_err(SceneError::OpFailed)
    }

    /// Render a named view (`quad|front|back|right|left|top|iso`) of ALL named parts in the scene to PNG bytes.
    /// Mesh to measure: the listed parts merged, or every part and instance when `parts` is `None` or empty.
    pub fn measure_mesh(&self, parts: Option<&[String]>) -> Result<PolyMesh, SceneError> {
        let Some(list) = parts.filter(|l| !l.is_empty()) else {
            return self.merged_scene_mesh();
        };
        let mut out: Option<PolyMesh> = None;
        for p in list {
            let m = self.get_part(p)?;
            match &mut out {
                None => out = Some((**m).clone()),
                Some(acc) => acc.append_mesh(m),
            }
        }
        out.ok_or(SceneError::EmptyScene)
    }

    /// Render with a measured, pixel-registered orthographic camera (see [`crate::render::MeasuredCamera`]).
    /// `scene = true` renders every part; otherwise `part_opt` or the last modified part.
    pub fn render_measured_bytes(
        &self,
        part_opt: Option<&str>,
        scene: bool,
        spec: &crate::render::MeasuredSpec,
    ) -> Result<Vec<u8>, SceneError> {
        if spec.film || spec.pose.is_some() {
            return self.clip_shot(part_opt, scene, spec).map_err(SceneError::OpFailed);
        }
        let mesh = if scene { self.merged_scene_mesh()? } else { self.merged_mesh(part_opt)? };
        let marks = if spec.style.rig { self.marks(if scene { None } else { part_opt.or_else(|| self.last_part_name()) }) } else { Default::default() };
        crate::render::render_spec_png_bytes(&mesh, spec, self.unit, &marks).map_err(SceneError::OpFailed)
    }

    /// What to say when the free camera counts in another unit than the model: it stands far away from
    /// all of it, or closer to its target than any lens looks.
    pub fn camera_note(&self, spec: &crate::render::MeasuredSpec) -> Option<String> {
        let cam = spec.eye.as_ref()?;
        let mut all = crate::math::Aabb::empty();
        self.parts.values().map(|p| p.mesh.aabb()).filter(|b| b.is_valid()).for_each(|b| {
            all.include(b.min);
            all.include(b.max);
        });
        let size = all.is_valid().then(|| all.size().len())?;
        let (away, u) = ((cam.look - cam.eye).len(), self.unit);
        let off = cam.look.max(all.min).min(all.max) - cam.look;
        let far = away > 12.0 * size && off.len() > size;
        (far || away < 0.01 * size).then(|| {
            let n = crate::render::fmt_num;
            format!("the camera stands {} {u} from its target, and the model is {} {u} across: --eye and --look count in the script's unit; a loaded .glb is in metres unless the script begins with units(\"cm\"), or --unit cm is given", n(away), n(size))
        })
    }

    /// Measure the scene against calibrated reference drawings (see [`crate::fit`]).
    /// `load` resolves image paths named in the calibration; the scene unit labels the report.
    pub fn fit_reference(
        &self,
        cal: &crate::fit::RefCalibration,
        load: &dyn Fn(&str) -> Result<Vec<u8>, String>,
        opts: &crate::fit::FitOptions,
    ) -> Result<crate::fit::FitOutput, SceneError> {
        let mut opts = opts.clone();
        opts.unit = self.unit.symbol().to_string();
        let mesh_for = |parts: Option<&[String]>| self.measure_mesh(parts).map_err(|e| e.to_string());
        crate::fit::fit_reference(cal, &mesh_for, load, &opts).map_err(SceneError::OpFailed)
    }

    pub fn render_preview_scene_view_bytes(&self, size: usize, view: &str) -> Result<Vec<u8>, SceneError> {
        if let Some(picture) = self.clip_picture(None, true, size, view) {
            return picture;
        }
        let mesh = self.merged_scene_mesh()?;
        let marks = self.marks_for(None, true, view);
        crate::render::render_view_png_marked(&mesh, size, view, self.unit, &marks).map_err(SceneError::OpFailed)
    }

    /// What `+rig` draws over a view of all parts or of one, when the view asks for it.
    pub(crate) fn marks_for(&self, part: Option<&str>, all: bool, view: &str) -> crate::render::Marks {
        if !crate::render::wants_marks(view) {
            return Default::default();
        }
        self.marks(if all { None } else { part.or_else(|| self.last_part_name()) })
    }

    pub fn export_blueprint_svg(&self, path: &Path, part_opt: Option<&str>) -> Result<(), SceneError> {
        let mesh = self.merged_mesh(part_opt)?;
        let title = part_opt.or_else(|| self.last_part_name()).unwrap_or("marmor_part");
        crate::render::write_blueprint_svg_with_unit(&mesh, title, path, self.unit)
            .map_err(SceneError::OpFailed)
    }

    /// Export a 1200x900 engineering SVG blueprint of ALL named parts in the scene combined.
    pub fn export_blueprint_svg_scene(&self, path: &Path) -> Result<(), SceneError> {
        let mesh = self.merged_scene_mesh()?;
        crate::render::write_blueprint_svg_with_unit(&mesh, "marmor_scene", path, self.unit)
            .map_err(SceneError::OpFailed)
    }

    /// Render a 1200x900 engineering SVG blueprint of ALL named parts in the scene as a String.
    pub fn export_blueprint_svg_scene_string(&self) -> Result<String, SceneError> {
        let mesh = self.merged_scene_mesh()?;
        crate::render::render_blueprint_svg_string_with_unit(&mesh, "marmor_scene", self.unit)
            .map_err(SceneError::OpFailed)
    }

    /// Export `mesh` (typically from [`Scene::merged_mesh`]) to in-memory bytes by extension,
    /// using this scene's model unit.
    pub fn export_mesh_bytes(&self, mesh: &PolyMesh, ext: &str) -> Result<Vec<u8>, String> {
        if let Some(s) = animated(ext).then(|| self.animated_part(self.last_part_name().unwrap_or("part"), mesh)).flatten() {
            return s.export_scene_bytes(ext).map_err(|e| e.to_string());
        }
        crate::export::export_mesh_bytes_with_unit(mesh, ext, self.unit)
    }

    /// Export ALL named scene parts and lightweight instances as a hierarchical glTF 2.0 `.glb`
    /// with automatic O(V) structural/geometric deduplication.
    pub fn export_scene_glb_bytes(&self, yup: bool) -> Result<Vec<u8>, SceneError> {
        let opts = GlbSceneOptions { yup, ..Default::default() };
        self.export_scene_glb_bytes_with_options(opts)
    }

    /// Export ALL named scene parts and lightweight instances with explicit `GlbSceneOptions`
    /// (including opt-in `EXT_mesh_gpu_instancing` via the quantized `int4` packaging policy).
    pub fn export_scene_glb_bytes_with_options(&self, opts: GlbSceneOptions) -> Result<Vec<u8>, SceneError> {
        self.with_export_nodes(|nodes, rig| crate::export::write_scene_glb_bytes_moving(nodes, self.unit, opts, rig, &self.clips, &self.sockets))
            .map_err(SceneError::OpFailed)
    }

    /// Hand every part and instance to a scene exporter, each with its place, parent and joint.
    pub(crate) fn with_export_nodes<T>(&self, write: impl FnOnce(&[SceneExportNode<'_>], &BTreeMap<&str, crate::export::NodeRig<'_>>) -> T) -> T {
        let mut nodes: Vec<SceneExportNode<'_>> = Vec::with_capacity(
            self.parts.len() + self.instances.values().map(Vec::len).sum::<usize>(),
        );
        // Pivoted parts export pivot-local vertices with the pivot in the node transform.
        let local: BTreeMap<&str, (Arc<PolyMesh>, Vec3)> = self
            .part_rigs
            .iter()
            .filter_map(|(name, rig)| {
                let p = rig.pivot?;
                let entry = self.parts.get(name)?;
                let mut m = (*entry.mesh).clone();
                m.translate(-p);
                let bones: Vec<_> = crate::attributes::bones(&m).iter().map(|b| crate::attributes::Bone { head: b.head - p, tail: b.tail - p, ..b.clone() }).collect();
                if !bones.is_empty() {
                    crate::attributes::set_bones(&mut m, bones);
                }
                Some((name.as_str(), (Arc::new(m), p)))
            })
            .collect();
        for (name, entry) in &self.parts {
            let (mesh, trs) = match local.get(name.as_str()) {
                Some((m, p)) => (m, Trs::from_translation(*p)),
                None => (&entry.mesh, Trs::IDENTITY),
            };
            nodes.push(SceneExportNode {
                name: name.as_str(),
                group: self.part_groups.get(name).map(String::as_str),
                mesh,
                trs,
            });
        }
        for inst_list in self.instances.values() {
            for inst in inst_list {
                nodes.push(SceneExportNode {
                    name: inst.name.as_str(),
                    group: inst.group.as_deref(),
                    mesh: &inst.mesh,
                    trs: inst.trs,
                });
            }
        }
        let rig: BTreeMap<&str, crate::export::NodeRig<'_>> = self
            .part_rigs
            .iter()
            .filter(|(name, _)| self.parts.contains_key(*name))
            .map(|(name, r)| {
                (
                    name.as_str(),
                    crate::export::NodeRig {
                        parent: r.parent.as_deref().filter(|p| self.parts.contains_key(*p)),
                        joint: r.joint,
                    },
                )
            })
            .collect();
        write(&nodes, &rig)
    }

    /// Collect every named scene part and transformed lightweight instance for multi-object export.
    fn collect_scene_meshes(&self) -> Result<Vec<(String, std::borrow::Cow<'_, PolyMesh>)>, SceneError> {
        if self.parts.is_empty() && self.instances.is_empty() {
            return Err(SceneError::EmptyScene);
        }
        let mut out = Vec::with_capacity(self.parts.len() + self.total_instance_count());
        for (name, entry) in &self.parts {
            out.push((name.clone(), std::borrow::Cow::Borrowed(entry.mesh.as_ref())));
        }
        for inst_list in self.instances.values() {
            for inst in inst_list {
                let transformed = inst.trs.transform_mesh(&inst.mesh);
                out.push((inst.name.clone(), std::borrow::Cow::Owned(transformed)));
            }
        }
        Ok(out)
    }

    /// Export ALL named scene parts and lightweight instances to in-memory bytes by extension
    /// (`glb`, `obj`, `stl`, `3mf`, `step`, `stp`, `png`, `svg`).
    pub fn export_scene_bytes(&self, ext: &str) -> Result<Vec<u8>, SceneError> {
        match ext.trim_start_matches('.').to_lowercase().as_str() {
            "glb" => self.export_scene_glb_bytes(true),
            "gltf" => Err(SceneError::OpFailed(crate::gltf_files::NEEDS_FILES.into())),
            e if crate::usd::is_usd(e) => self.export_usd_bytes(e),
            "obj" => {
                let meshes = self.collect_scene_meshes()?;
                let refs: Vec<(&str, &PolyMesh)> = meshes
                    .iter()
                    .map(|(n, m)| (n.as_str(), m.as_ref()))
                    .collect();
                crate::export::write_scene_obj_bytes(&refs).map_err(SceneError::OpFailed)
            }
            "3mf" => {
                let meshes = self.collect_scene_meshes()?;
                let refs: Vec<(&str, &PolyMesh)> = meshes
                    .iter()
                    .map(|(n, m)| (n.as_str(), m.as_ref()))
                    .collect();
                crate::export::write_scene_3mf_bytes_with_unit(&refs, self.unit)
                    .map_err(SceneError::OpFailed)
            }
            "stl" => {
                let merged = self.merged_scene_mesh()?;
                crate::export::write_stl_binary_bytes(&merged).map_err(SceneError::OpFailed)
            }
            "step" | "stp" => {
                let meshes = self.collect_scene_meshes()?;
                let refs: Vec<(&str, &PolyMesh)> = meshes
                    .iter()
                    .map(|(n, m)| (n.as_str(), m.as_ref()))
                    .collect();
                crate::export::write_scene_step_bytes_with_unit(&refs, self.unit)
                    .map_err(SceneError::OpFailed)
            }
            "png" => self.render_preview_scene_bytes(512),
            "gif" => self.render_preview_scene_view_bytes(512, "iso+gif"),
            "svg" => self
                .export_blueprint_svg_scene_string()
                .map(String::into_bytes),
            other => Err(SceneError::OpFailed(format!(
                "unsupported scene export extension '.{other}' (supported: .glb, .usdz, .usda, .obj, .stl, .3mf, .step, .blend, .png, .gif, .svg)"
            ))),
        }
    }

    /// Export all named scene parts as a multi-part scene file
    /// (`.glb`, `.gltf`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.stp`, `.png`, `.svg`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn export_scene_path(&self, path: &Path) -> Result<usize, SceneError> {
        if crate::texture::is_folder_path(path) {
            return self.write_texture_folder(path).map(|w| w.1);
        }
        if crate::uv_layout::is_layout_path(path) {
            return crate::uv_layout::write_scene_layout(self, path, None, true).map_err(SceneError::OpFailed);
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "blend" => {
                let bytes = self.export_scene_glb_bytes(true)?;
                crate::export::write_blend_from_glb_bytes(&bytes, path)
                    .map_err(SceneError::OpFailed)?;
                let len = std::fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0);
                Ok(len)
            }
            "gltf" => crate::gltf_files::save(path, &self.files_read, |a| {
                let opts = GlbSceneOptions { yup: true, ..Default::default() };
                self.with_export_nodes(|nodes, rig| crate::export::scene_gltf(nodes, self.unit, opts, rig, &self.clips, &self.sockets, Some(a)))
            })
            .map_err(SceneError::OpFailed),
            e if crate::usd::is_usd(e) => crate::usd::save(path, |f| self.usd_files(f)).map_err(SceneError::OpFailed),
            "obj" => {
                // With a material library next to it (`.mtl`, same name) when parts have materials.
                let meshes = self.collect_scene_meshes()?;
                let refs: Vec<(&str, &PolyMesh)> = meshes.iter().map(|(n, m)| (n.as_str(), m.as_ref())).collect();
                let mtl_path = path.with_extension("mtl");
                let mtl_file = mtl_path.file_name().and_then(|s| s.to_str()).unwrap_or("materials.mtl").to_string();
                let (bytes, mtl) = crate::export::write_scene_obj_with_mtl_bytes(&refs, &mtl_file).map_err(SceneError::OpFailed)?;
                if let Some(m) = mtl {
                    std::fs::write(&mtl_path, m).map_err(|e| SceneError::OpFailed(e.to_string()))?;
                }
                std::fs::write(path, &bytes).map_err(|e| SceneError::OpFailed(e.to_string()))?;
                Ok(bytes.len())
            }
            "glb" | "3mf" | "stl" | "step" | "stp" | "png" | "gif" | "svg" => {
                let bytes = self.export_scene_bytes(&ext)?;
                std::fs::write(path, &bytes).map_err(|e| SceneError::OpFailed(e.to_string()))?;
                Ok(bytes.len())
            }
            _ => Err(SceneError::OpFailed(format!(
                "unsupported scene export extension '.{ext}' (supported: .glb, .gltf, .usdz, .usda, .blend, .obj, .3mf, .stl, .step, .png, .gif, .svg)"
            ))),
        }
    }

    pub fn part_names(&self) -> Vec<String> {
        self.parts.keys().cloned().collect()
    }

    fn part_list_str(&self) -> String {
        if self.parts.is_empty() {
            "none".into()
        } else {
            self.part_names().join(", ")
        }
    }

    pub fn get_part(&self, name: &str) -> Result<&Arc<PolyMesh>, SceneError> {
        self.parts
            .get(name)
            .map(|entry| &entry.mesh)
            .ok_or_else(|| SceneError::UnknownPart(name.to_string(), self.part_list_str()))
    }

    /// Return cached `MeshInvariants` for a named part without recomputing.
    pub fn get_invariants(&self, name: &str) -> Result<&MeshInvariants, SceneError> {
        self.parts
            .get(name)
            .map(|entry| &entry.inv)
            .ok_or_else(|| SceneError::UnknownPart(name.to_string(), self.part_list_str()))
    }

    /// Snapshot cached `MeshInvariants` for all named parts without recomputing.
    pub fn invariants_map(&self) -> BTreeMap<String, MeshInvariants> {
        self.parts
            .iter()
            .map(|(name, entry)| (name.clone(), entry.inv.clone()))
            .collect()
    }

    fn capture_snapshot(&self) -> SceneSnapshot {
        SceneSnapshot {
            parts: self.parts.clone(),
            part_groups: self.part_groups.clone(),
            part_rigs: self.part_rigs.clone(),
            instances: self.instances.clone(),
            scalars: self.scalars.clone(),
            last_modified: self.last_modified.clone(),
            op_counter: self.op_counter,
            unit: self.unit,
            sheets: self.sheets.clone(),
            clips: self.clips.clone(),
            sockets: self.sockets.clone(),
            touching: self.touching.clone(),
        }
    }

    pub fn begin_transaction(&self) -> SceneTransaction {
        SceneTransaction {
            pre_snapshot: self.capture_snapshot(),
            pre_revision: self.revision,
            snapshots: self.snapshots.clone(),
            undo_stack: self.undo_stack.clone(),
        }
    }

    pub fn commit_transaction(&mut self, tx: SceneTransaction) {
        if self.revision > tx.pre_revision || self.unit != tx.pre_snapshot.unit {
            self.revision = tx.pre_revision + 1;
        }
        // Push the pre-eval snapshot onto undo_stack unless the script already shrank undo_stack
        // (e.g. standalone `eval("undo()")`), in which case preserve the user's explicit undo.
        if self.undo_stack.len() >= tx.undo_stack.len() {
            self.undo_stack.push(tx.pre_snapshot);
            if self.undo_stack.len() > 64 {
                self.undo_stack.remove(0);
            }
        }
    }

    pub fn abort_transaction(&mut self, tx: SceneTransaction) {
        self.parts = tx.pre_snapshot.parts;
        self.part_groups = tx.pre_snapshot.part_groups;
        self.part_rigs = tx.pre_snapshot.part_rigs;
        self.instances = tx.pre_snapshot.instances;
        self.scalars = tx.pre_snapshot.scalars;
        self.last_modified = tx.pre_snapshot.last_modified;
        self.op_counter = tx.pre_snapshot.op_counter;
        self.revision = tx.pre_revision;
        self.unit = tx.pre_snapshot.unit;
        self.sheets = tx.pre_snapshot.sheets;
        self.clips = tx.pre_snapshot.clips;
        self.sockets = tx.pre_snapshot.sockets;
        self.touching = tx.pre_snapshot.touching;
        self.snapshots = tx.snapshots;
        self.undo_stack = tx.undo_stack;
        self.query_notes.clear();
        self.eval_warnings.clear();
    }

    pub fn push_undo(&mut self) {
        let snap = self.capture_snapshot();
        self.undo_stack.push(snap);
        if self.undo_stack.len() > 64 {
            self.undo_stack.remove(0);
        }
    }

    pub fn checkpoint(&mut self, name: &str) {
        if !self.snapshots.contains_key(name) && self.snapshots.len() >= 64 {
            if let Some(oldest) = self.snapshots.keys().next().cloned() {
                self.snapshots.remove(&oldest);
            }
        }
        let snap = self.capture_snapshot();
        self.snapshots.insert(name.to_string(), snap);
    }

    pub fn rollback(&mut self, name: &str) -> Result<(), SceneError> {
        let snap = self.snapshots.get(name).cloned().ok_or_else(|| {
            let avail = if self.snapshots.is_empty() {
                String::new()
            } else {
                let names: Vec<&str> = self.snapshots.keys().map(String::as_str).collect();
                format!(" (existing checkpoints: {})", names.join(", "))
            };
            SceneError::UnknownCheckpoint(name.to_string(), avail)
        })?;
        self.push_undo();
        self.parts = snap.parts;
        self.part_groups = snap.part_groups;
        self.part_rigs = snap.part_rigs;
        self.instances = snap.instances;
        self.scalars = snap.scalars;
        self.last_modified = snap.last_modified;
        self.op_counter = snap.op_counter;
        self.revision += 1;
        self.unit = snap.unit;
        self.sheets = snap.sheets;
        self.clips = snap.clips;
        self.sockets = snap.sockets;
        self.touching = snap.touching;
        self.query_notes.clear();
        self.eval_warnings.clear();
        Ok(())
    }

    pub fn undo(&mut self) -> Result<(), SceneError> {
        let snap = self.undo_stack.pop().ok_or(SceneError::NothingToUndo)?;
        self.parts = snap.parts;
        self.part_groups = snap.part_groups;
        self.part_rigs = snap.part_rigs;
        self.instances = snap.instances;
        self.scalars = snap.scalars;
        self.last_modified = snap.last_modified;
        self.op_counter = snap.op_counter;
        self.revision += 1;
        self.unit = snap.unit;
        self.sheets = snap.sheets;
        self.clips = snap.clips;
        self.sockets = snap.sockets;
        self.touching = snap.touching;
        self.query_notes.clear();
        self.eval_warnings.clear();
        Ok(())
    }

    pub fn next_op(&mut self) -> u32 {
        self.op_counter += 1;
        self.op_counter
    }

    pub fn set_part(&mut self, name: impl Into<String>, mut mesh: PolyMesh) -> Result<MeshInvariants, SceneError> {
        let name = name.into();
        if self.max_faces_per_part > 0 && mesh.faces.len() > self.max_faces_per_part {
            return Err(SceneError::OpFailed(format!(
                "part '{name}' has {} faces, exceeding safety budget ({})",
                mesh.faces.len(),
                self.max_faces_per_part
            )));
        }
        let mut at = crate::timing::stage("check: count and measure");
        let mut inv = MeshInvariants::compute(&mesh);
        at.next("check: shells apart");
        if !mesh.surface && inv.boundary_edges == 0 && inv.signed_volume < 0.0 {
            mesh.flip_winding();
            inv = MeshInvariants::compute(&mesh);
        }
        let mut cached_overlap = if inv.components <= 1 {
            Some(OverlapCheck::Clear)
        } else {
            None
        };
        let mut cached_self_ix = None;
        if self.strict_manifold && mesh.surface {
            strict_surface_check(&name, &mesh, &inv, "")?;
            cached_overlap = Some(OverlapCheck::Clear);
            cached_self_ix = Some(OverlapCheck::Clear);
        } else if self.strict_manifold {
            if mesh.faces.is_empty() {
                return Err(SceneError::InvariantViolation {
                    part: name,
                    reason: "empty result: no geometry is left (for cut/intersect the tool contains the part, the operands do not overlap, or what remains is thinner than the boolean tolerance; clearance(a, b) gives the depth of an overlap)".into(),
                });
            }
            if !inv.watertight || !inv.consistent_winding || inv.non_manifold_edges > 0 || inv.nan_verts > 0 {
                let diag = crate::boolean::diagnose_bad_edges(&mesh)
                    .or_else(|| (inv.non_manifold_verts > 0).then(|| crate::boolean::diagnose_pinched_vertices(&mesh)).flatten())
                    .map(|d| format!("; {d}"))
                    .unwrap_or_default();
                return Err(SceneError::InvariantViolation {
                    part: name,
                    reason: format!(
                        "non-manifold result (WT={}, CW={}, NM={}, B={}, NaN={}){diag}",
                        inv.watertight,
                        inv.consistent_winding,
                        inv.non_manifold_edges,
                        inv.boundary_edges,
                        inv.nan_verts
                    ),
                });
            }
            if inv.has_negligible_volume() {
                return Err(SceneError::InvariantViolation {
                    part: name,
                    reason: format!(
                        "zero or negligible volume solid (vol={:.3e}, vol/area^1.5={:.1e}, minimum {:.0e})",
                        inv.signed_volume,
                        inv.compactness(),
                        crate::invariants::MIN_COMPACTNESS
                    ),
                });
            }
            let mut overlap = if inv.components > 1 {
                crate::boolean::check_overlapping_components(&mesh)
            } else {
                OverlapCheck::Clear
            };
            // Shells that only touch along edges or at points are kept (nothing shared to
            // z-fight); shells that share a wall or overlap in volume are refused.
            let mut touching_shells = false;
            if overlap == OverlapCheck::Overlap && !mesh.attrs.touching {
                let r = crate::shell_contact::classify(&mesh);
                let at = r.at.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
                let what = match r.contact {
                    crate::shell_contact::Contact::Overlap => "overlap in volume",
                    crate::shell_contact::Contact::SharedWall => "share a wall (faces back to back)",
                    _ => "",
                };
                if what.is_empty() {
                    overlap = OverlapCheck::Clear;
                    touching_shells = true;
                } else {
                    return Err(SceneError::InvariantViolation {
                        part: name,
                        reason: format!(
                            "multi-shell part: {} of its shells {what}{at}; separate shells are kept only when they do not touch over an area. Ways out: union them (add, union=true, the default weld), leave a gap, or keep them as separate named parts or instances (inst)",
                            if inv.components == 2 { "the two".to_string() } else { format!("two of the {}", inv.components) }
                        ),
                    });
                }
            }
            if overlap == OverlapCheck::Unverified {
                return Err(SceneError::InvariantViolation {
                    part: name,
                    reason: format!(
                        "shell overlap check exceeded its work budget ({} shells too densely interleaved to verify; union or split the part, or run without --strict)",
                        inv.components
                    ),
                });
            }
            cached_overlap = Some(overlap);
            at.next("check: folds");
            let self_ix = if touching_shells {
                crate::shell_contact::self_intersections_per_shell(&mesh)
            } else {
                // Faces the part had when it passed before do not cross each other now.
                let before = self.parts.get(&name).filter(|p| p.self_ix.get() == Some(&OverlapCheck::Clear));
                match before.map(|p| changed_faces(&p.mesh, &mesh)) {
                    Some(changed) => crate::boolean::check_self_intersections_near(&mesh, &changed, crate::boolean::self_intersection_budget(&mesh)),
                    None => crate::boolean::check_self_intersections_with_witness(&mesh, crate::boolean::self_intersection_budget(&mesh)),
                }
            };
            match self_ix {
                (OverlapCheck::Clear, _) => {
                    cached_self_ix = Some(OverlapCheck::Clear);
                }
                (OverlapCheck::Overlap, _) if mesh.attrs.touching => cached_self_ix = Some(OverlapCheck::Overlap),
                (OverlapCheck::Overlap, witness) => {
                    let loc = witness
                        .filter(|p| p.is_finite())
                        .map(|p| {
                            format!(
                                " near ({:.3}, {:.3}, {:.3}); reduce bevel/shell/solidify thickness or widen overlap/clearance",
                                p.x, p.y, p.z
                            )
                        })
                        .unwrap_or_default();
                    return Err(SceneError::InvariantViolation {
                        part: name,
                        reason: format!("self-intersecting surface (faces of one shell pass through each other){loc}"),
                    });
                }
                (OverlapCheck::Unverified, _) => {
                    return Err(SceneError::InvariantViolation {
                        part: name,
                        reason: "self-intersection check exceeded its work budget (mesh too dense to verify; simplify or run without --strict)".into(),
                    });
                }
            }
        }
        self.last_modified = Some(name.clone());
        self.scalars.remove(&name);
        let entry = Arc::new(CachedPart::new(
            Arc::new(mesh),
            inv.clone(),
            cached_overlap,
            cached_self_ix,
        ));
        self.parts.insert(name, entry);
        self.revision += 1;
        Ok(inv)
    }

    /// Give a part new materials and UVs. The shape must be unchanged: its checks are kept.
    pub(crate) fn redress_part(&mut self, name: &str, mesh: PolyMesh) -> Result<(), SceneError> {
        let old = self.parts.get(name).ok_or_else(|| SceneError::UnknownPart(name.to_string(), self.part_list_str()))?;
        let inv = MeshInvariants::compute(&mesh);
        let part = CachedPart::new(Arc::new(mesh), inv, old.overlap.get().copied(), old.self_ix.get().copied());
        self.parts.insert(name.to_string(), Arc::new(part));
        self.revision += 1;
        Ok(())
    }

    /// Bake parts (all when `names` is empty, instances included) into one texture set.
    pub fn bake(&mut self, names: &[String], o: &crate::bake::BakeOptions) -> Result<crate::bake::BakeReport, String> {
        let all = names.is_empty();
        let names: Vec<String> = if all { self.parts.keys().cloned().collect() } else { names.to_vec() };
        let mut meshes: Vec<Arc<PolyMesh>> = Vec::new();
        for n in &names {
            let m = self.get_part(n).map_err(|e| e.to_string())?;
            meshes.push(Arc::clone(m));
        }
        let parts = meshes.len();
        // Each instanced prototype is baked once and shared by its copies.
        if all {
            for i in self.instances.values().flatten() {
                if !meshes.iter().any(|m| Arc::ptr_eq(m, &i.mesh)) {
                    meshes.push(Arc::clone(&i.mesh));
                }
            }
        }
        if meshes.is_empty() {
            return Err("there is no part to bake".into());
        }
        // Parts left out still cast occlusion.
        let context: Vec<Arc<PolyMesh>> = self.parts.iter().filter(|(k, _)| !names.contains(k)).map(|(_, p)| Arc::clone(&p.mesh)).collect();
        // The same parts in the same order as they stand in the pose; copies stay as they are.
        let poses = self.in_poses(&o.ao_pose)?;
        let poses: Vec<Vec<&PolyMesh>> = poses.iter().map(|s| s.as_ref().map_or_else(Vec::new, |s| {
            let part = |k: &String| &*s.parts[k].mesh;
            let rest = self.parts.keys().filter(|k| !names.contains(k)).map(part);
            names.iter().map(part).chain(meshes[parts..].iter().map(|m| &**m)).chain(rest).collect()
        })).collect();
        let targets: Vec<&PolyMesh> = meshes.iter().map(|m| &**m).collect();
        let context: Vec<&PolyMesh> = context.iter().map(|m| &**m).collect();
        let mut o = o.clone();
        o.focus_on(&names.iter().map(String::as_str).collect::<Vec<_>>())?;
        if !o.ao_alone.is_empty() {
            o.check_alone(&self.parts.keys().map(String::as_str).collect::<Vec<_>>())?;
            let rest = self.parts.keys().filter(|k| !names.contains(k));
            o.circles = names.iter().map(|n| o.circle(n)).chain(meshes[parts..].iter().map(|_| 0)).chain(rest.map(|n| o.circle(n))).collect();
        }
        let out = crate::bake::bake_painted(&targets, &context, &poses, &o, &mut self.bake_masks)?;
        for (k, m) in out.meshes.into_iter().enumerate() {
            if k < parts {
                let ptr = Arc::clone(&meshes[k]);
                self.redress_part(&names[k], m).map_err(|e| e.to_string())?;
                let new = Arc::clone(self.get_part(&names[k]).map_err(|e| e.to_string())?);
                self.swap_instances(&ptr, &new);
            } else {
                self.swap_instances(&meshes[k], &Arc::new(m));
            }
        }
        Ok(out.report)
    }

    /// Store a part of a finished game asset. Its shells were checked one by one: joined parts may
    /// touch or overlap, which the checks for a single solid would refuse.
    pub(crate) fn insert_asset_part(&mut self, name: &str, mesh: PolyMesh) {
        let inv = MeshInvariants::compute(&mesh);
        self.scalars.remove(name);
        self.parts.insert(name.to_string(), Arc::new(CachedPart::new(Arc::new(mesh), inv, Some(OverlapCheck::Clear), Some(OverlapCheck::Clear))));
        self.last_modified = Some(name.to_string());
        self.revision += 1;
    }

    /// Put `names` under one node called `root`. Parts that hung on a part in `gone` hang on the
    /// root instead; pivots and joints stay, and parts with another parent stay with it.
    pub(crate) fn gather_under<'a>(&mut self, root: &str, names: impl Iterator<Item = &'a String>, gone: &[&str]) -> Result<(), String> {
        for rig in self.part_rigs.values_mut() {
            if rig.parent.as_deref().is_some_and(|p| gone.contains(&p)) {
                rig.parent = None;
            }
        }
        for n in names {
            if self.part_rigs.get(n).is_some_and(|r| r.parent.is_some()) {
                continue;
            }
            let path = self.part_groups.get(n).map_or_else(|| root.to_string(), |g| format!("{root}/{g}"));
            self.set_part_group(n, path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// What hung on the part `from` hangs on `to` from now on.
    pub(crate) fn hand_over(&mut self, from: &str, to: &str) {
        for rig in self.part_rigs.values_mut().filter(|r| r.parent.as_deref() == Some(from)) {
            rig.parent = Some(to.to_string());
        }
    }

    /// Give each copy (second name) the pivot and joint of its original (first name). A copy hangs
    /// on the copy of its original's parent, or on nothing when the parent was not copied.
    pub(crate) fn copy_rigs(&mut self, copies: &[(&str, String)]) {
        for (from, to) in copies {
            let Some(mut rig) = self.part_rigs.get(*from).cloned() else { continue };
            rig.parent = rig.parent.and_then(|p| copies.iter().find(|c| c.0 == p).map(|c| c.1.clone()));
            self.part_rigs.insert(to.clone(), rig);
        }
    }

    /// Hang each lower level of detail (first name) on the moving part it belongs to (second
    /// name), with the same origin, so that it goes wherever the part goes.
    pub(crate) fn follow(&mut self, levels: &[(String, String)]) {
        for (level, part) in levels {
            let pivot = self.part_rigs.get(part).and_then(|r| r.pivot);
            self.part_groups.remove(level);
            self.part_rigs.insert(level.clone(), crate::rig::PartRig { pivot, parent: Some(part.clone()), joint: None });
        }
    }

    /// Is this a lower level of detail that hangs on the moving part it belongs to?
    pub fn is_level_of_moving_part(&self, name: &str) -> bool {
        crate::rig::lower_level(name).is_some_and(|s| self.parts.contains_key(s) && self.part_rigs.get(name).is_some_and(|r| r.parent.as_deref() == Some(s)))
    }

    /// Lower levels of detail and the collision shape of a game asset: left out of previews and
    /// single-mesh exports, where they would sit on top of LOD0.
    pub fn is_secondary(&self, name: &str) -> bool {
        let full = |s: &str| self.parts.contains_key(&format!("{s}_LOD0"));
        crate::rig::collision_of(name).is_some_and(|s| crate::rig::has_full_level(s, self.parts.keys().map(|n| (n.as_str(), self.part_groups.get(n).map(String::as_str))))) || crate::rig::lower_level(name).is_some_and(full) || self.is_level_of_moving_part(name)
    }

    /// Every part by name but lower levels and collision shapes ([`Scene::is_secondary`]).
    pub(crate) fn full_parts(&self) -> impl Iterator<Item = (&str, &PolyMesh)> {
        self.parts.iter().filter(|(n, _)| !self.is_secondary(n)).map(|(n, p)| (n.as_str(), p.mesh.as_ref()))
    }

    /// The images of every textured material as files for an engine (see
    /// [`crate::texture::profile_files`]); a material used by several parts is written once.
    pub fn texture_files(&self, profile: crate::texture::Profile) -> Vec<(String, Vec<u8>)> {
        let mut seen: Vec<(String, String)> = Vec::new();
        let mut out = Vec::new();
        let meshes = self.parts.values().map(|p| &p.mesh).chain(self.instances.values().flatten().map(|i| &i.mesh));
        for m in meshes.flat_map(|m| &m.materials) {
            let Some(maps) = m.maps.as_ref().filter(|x| x.has_textures() || !x.extra.is_empty()) else { continue };
            let key = maps.key();
            if seen.iter().any(|s| s.0 == key) {
                continue;
            }
            // Two different materials of one name keep both sets of files.
            let same = seen.iter().filter(|s| s.1 == m.name).count();
            let name = if same == 0 { m.name.clone() } else { format!("{}_{}", m.name, same + 1) };
            seen.push((key, m.name.clone()));
            out.extend(crate::texture::profile_files(&name, maps, profile));
        }
        out
    }

    /// Write [`Self::texture_files`] into the folder `path` names (see
    /// [`crate::texture::is_folder_path`]). Returns the files' names and their size in bytes.
    pub fn write_texture_folder(&self, path: &Path) -> Result<(Vec<String>, usize), SceneError> {
        let fail = |e: std::io::Error| SceneError::OpFailed(format!("cannot write '{}': {e}", path.display()));
        let files = self.texture_files(crate::texture::folder_profile(path).map_err(SceneError::OpFailed)?);
        if files.is_empty() {
            return Err(SceneError::OpFailed("no part has textures to write; paint and bake() first".into()));
        }
        std::fs::create_dir_all(path).map_err(fail)?;
        for (name, bytes) in &files {
            std::fs::write(path.join(name), bytes).map_err(fail)?;
        }
        let size = files.iter().map(|f| f.1.len()).sum();
        Ok((files.into_iter().map(|f| f.0).collect(), size))
    }

    fn swap_instances(&mut self, old: &Arc<PolyMesh>, new: &Arc<PolyMesh>) {
        for i in self.instances.values_mut().flatten() {
            if Arc::ptr_eq(&i.mesh, old) {
                i.mesh = Arc::clone(new);
            }
        }
    }

    pub fn last_part_name(&self) -> Option<&str> {
        self.last_modified.as_deref().filter(|n| self.parts.contains_key(*n))
    }

    pub fn remove_part(&mut self, name: &str) -> Result<(), SceneError> {
        let removed_part = self.parts.remove(name).is_some();
        let removed_inst = self.instances.remove(name).is_some();
        self.part_groups.remove(name);
        self.part_rigs.remove(name);
        if removed_part || removed_inst {
            if self.last_modified.as_deref() == Some(name) {
                self.last_modified = self.parts.keys().next_back().cloned();
            }
            self.revision += 1;
            Ok(())
        } else if let Some(i) = self.clips.iter().position(|c| c.name == name) {
            self.clips.remove(i);
            self.revision += 1;
            Ok(())
        } else if let Some(i) = self.sockets.iter().position(|s| s.name == name) {
            self.sockets.remove(i);
            self.revision += 1;
            Ok(())
        } else {
            Err(SceneError::UnknownPart(name.to_string(), self.part_list_str()))
        }
    }

    /// Add an animation clip, in place of the one with its name.
    pub fn put_clip(&mut self, clip: crate::animation::Clip) {
        match self.clips.iter_mut().find(|c| c.name == clip.name) {
            Some(c) => *c = clip,
            None => self.clips.push(clip),
        }
        self.revision += 1;
    }

    /// A copy to look at, with some meshes replaced. It has no history, assets or checks.
    pub(crate) fn with_meshes(&self, change: impl Fn(&str, &PolyMesh) -> Option<PolyMesh>) -> Scene {
        let parts = self.parts.iter().map(|(n, p)| {
            let changed = change(n, &p.mesh).map(|m| Arc::new(CachedPart::new(Arc::new(m), p.inv.clone(), None, None)));
            (n.clone(), changed.unwrap_or_else(|| Arc::clone(p)))
        });
        Scene {
            parts: parts.collect(),
            part_rigs: self.part_rigs.clone(),
            instances: self.instances.clone(),
            sockets: self.sockets.clone(),
            last_modified: self.last_modified.clone(),
            unit: self.unit,
            ..Scene::new()
        }
    }

    /// Assign a hierarchical slash-separated group path (e.g. `"pavilion/drum"`) to an existing part
    /// or instance set. Used by glTF scene export to build clean parent/child node hierarchies.
    pub fn set_part_group(&mut self, name: &str, group: impl AsRef<str>) -> Result<(), SceneError> {
        let clean: String = group
            .as_ref()
            .split('/')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        let mut found = false;
        if self.parts.contains_key(name) {
            if clean.is_empty() {
                self.part_groups.remove(name);
            } else {
                self.part_groups.insert(name.to_string(), clean.clone());
            }
            found = true;
        }
        if let Some(list) = self.instances.get_mut(name) {
            let grp_opt = if clean.is_empty() { None } else { Some(clean) };
            for inst in list.iter_mut() {
                inst.group = grp_opt.clone();
            }
            found = true;
        }
        if !found {
            return Err(SceneError::UnknownPart(name.to_string(), self.part_list_str()));
        }
        self.revision += 1;
        Ok(())
    }

    /// Look up the hierarchical group path assigned to a named part, if any.
    pub fn part_group(&self, name: &str) -> Option<&str> {
        self.part_groups.get(name).map(String::as_str)
    }

    /// Set (or with `PivotSpec::Origin`, clear) the local origin a part is exported with.
    pub fn set_part_pivot(&mut self, name: &str, spec: crate::rig::PivotSpec) -> Result<Option<Vec3>, SceneError> {
        let entry = self
            .parts
            .get(name)
            .ok_or_else(|| SceneError::UnknownPart(name.to_string(), self.part_list_str()))?;
        let pivot = spec.resolve(&entry.mesh);
        if let Some(p) = pivot {
            if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                return Err(SceneError::OpFailed(format!("pivot for '{name}' is not finite")));
            }
        }
        let rig = self.part_rigs.entry(name.to_string()).or_default();
        rig.pivot = pivot;
        if rig.is_empty() {
            self.part_rigs.remove(name);
        }
        self.revision += 1;
        Ok(pivot)
    }

    /// Attach `child` to `parent` (or detach with `None`) with an optional joint. The parent may
    /// be defined later in the script; links to parts that never appear are reported by lint and
    /// exported at the scene root.
    pub fn set_part_joint(
        &mut self,
        child: &str,
        parent: Option<&str>,
        joint: Option<crate::rig::Joint>,
    ) -> Result<(), SceneError> {
        if !self.parts.contains_key(child) {
            return Err(SceneError::UnknownPart(child.to_string(), self.part_list_str()));
        }
        if let Some(j) = &joint {
            if j.kind != crate::rig::JointKind::Fixed && j.axis.len() < 1e-12 {
                return Err(SceneError::OpFailed(format!("joint on '{child}': axis must be non-zero")));
            }
            if let Some((lo, hi)) = j.limits {
                if !(lo.is_finite() && hi.is_finite()) || lo > hi {
                    return Err(SceneError::OpFailed(format!(
                        "joint on '{child}': limits must be finite with lo <= hi"
                    )));
                }
            }
        }
        if let Some(p) = parent {
            // Walk up from the new parent: reaching `child` would close a loop.
            let mut cur = Some(p.to_string());
            let mut steps = 0usize;
            while let Some(c) = cur {
                if c == child {
                    return Err(SceneError::OpFailed(format!(
                        "joint: making '{p}' the parent of '{child}' would create a loop"
                    )));
                }
                steps += 1;
                if steps > self.part_rigs.len() + 1 {
                    break;
                }
                cur = self.part_rigs.get(&c).and_then(|r| r.parent.clone());
            }
        }
        let rig = self.part_rigs.entry(child.to_string()).or_default();
        rig.parent = parent.map(str::to_string);
        rig.joint = joint.map(|mut j| {
            if j.axis.len() > 1e-12 {
                j.axis = j.axis.normalized();
            }
            j
        });
        if rig.is_empty() {
            self.part_rigs.remove(child);
        }
        self.revision += 1;
        Ok(())
    }

    /// Rig (pivot / parent / joint) of a named part, if any.
    pub fn part_rig(&self, name: &str) -> Option<&crate::rig::PartRig> {
        self.part_rigs.get(name)
    }

    /// All rigs, by part name.
    pub fn part_rigs(&self) -> &BTreeMap<String, crate::rig::PartRig> {
        &self.part_rigs
    }

    /// Register a lightweight instanced set sharing ONE `Arc<PolyMesh>` prototype across `transforms`.
    /// Under `strict_manifold`, validates the prototype ONCE (O(1) per instance!).
    pub fn add_instances(
        &mut self,
        name: impl Into<String>,
        mut proto: PolyMesh,
        transforms: Vec<Trs>,
        group: Option<String>,
    ) -> Result<usize, SceneError> {
        let name = name.into();
        if transforms.is_empty() {
            return Err(SceneError::OpFailed(format!("inst '{name}' requires at least 1 transform")));
        }
        if self.max_faces_per_part > 0 && proto.faces.len() > self.max_faces_per_part {
            return Err(SceneError::OpFailed(format!(
                "instance prototype '{name}' has {} faces, exceeding safety budget ({})",
                proto.faces.len(),
                self.max_faces_per_part
            )));
        }
        let mut inv = MeshInvariants::compute(&proto);
        if !proto.surface && inv.boundary_edges == 0 && inv.signed_volume < 0.0 {
            proto.flip_winding();
            inv = MeshInvariants::compute(&proto);
        }
        if self.strict_manifold && proto.surface {
            strict_surface_check(&name, &proto, &inv, "instance prototype ")?;
        } else if self.strict_manifold {
            if proto.faces.is_empty() {
                return Err(SceneError::InvariantViolation {
                    part: name,
                    reason: "empty instance prototype".into(),
                });
            }
            if !inv.watertight || !inv.consistent_winding || inv.non_manifold_edges > 0 || inv.nan_verts > 0 {
                return Err(SceneError::InvariantViolation {
                    part: name,
                    reason: format!(
                        "non-manifold instance prototype (WT={}, CW={}, NM={}, B={}, NaN={})",
                        inv.watertight,
                        inv.consistent_winding,
                        inv.non_manifold_edges,
                        inv.boundary_edges,
                        inv.nan_verts
                    ),
                });
            }
            if inv.has_negligible_volume() {
                return Err(SceneError::InvariantViolation {
                    part: name,
                    reason: format!("zero or negligible volume instance prototype (vol={:.3e})", inv.signed_volume),
                });
            }
            if let OverlapCheck::Overlap =
                crate::boolean::check_self_intersections(&proto, crate::boolean::self_intersection_budget(&proto))
            {
                return Err(SceneError::InvariantViolation {
                    part: name,
                    reason: "self-intersecting instance prototype".into(),
                });
            }
        }
        let clean_group = group.and_then(|g| {
            let s: String = g
                .split('/')
                .map(str::trim)
                .filter(|seg| !seg.is_empty())
                .collect::<Vec<_>>()
                .join("/");
            if s.is_empty() { None } else { Some(s) }
        });
        let arc_proto = Arc::new(proto);
        let count = transforms.len();
        let entries: Vec<SceneInstance> = transforms
            .into_iter()
            .enumerate()
            .map(|(i, trs)| SceneInstance {
                name: if count == 1 {
                    name.clone()
                } else {
                    format!("{name}_{i}")
                },
                mesh: Arc::clone(&arc_proto),
                trs,
                group: clean_group.clone(),
            })
            .collect();
        self.instances.insert(name, entries);
        self.revision += 1;
        Ok(count)
    }

    /// The part, the places and the group of one instance set, as [`Scene::add_instances`] takes them.
    pub fn instance_set(&self, name: &str) -> Option<(PolyMesh, Vec<Trs>, Option<String>)> {
        let set = self.instances.get(name)?;
        let first = set.first()?;
        Some(((*first.mesh).clone(), set.iter().map(|i| i.trs).collect(), first.group.clone()))
    }

    /// Triangles an engine draws for the whole scene, every copy counted, without lower levels of
    /// detail (`_LOD1` and up) and collision shapes.
    pub fn triangles_drawn(&self) -> usize {
        let tris = |m: &PolyMesh| m.faces.iter().map(|f| f.verts.len().saturating_sub(2)).sum::<usize>();
        let parts: usize = self.full_parts().map(|(_, m)| tris(m)).sum();
        let copies: usize = self.instances.values().filter_map(|set| set.first().map(|i| tris(&i.mesh) * set.len())).sum();
        parts + copies
    }

    /// Total number of lightweight scene instances currently registered across all instance sets.
    pub fn total_instance_count(&self) -> usize {
        self.instances.values().map(Vec::len).sum()
    }

    // --- High-level modeling commands ---

    pub fn add_box(&mut self, name: &str, sx: f64, sy: f64, sz: f64, at: Vec3) -> Result<MeshInvariants, SceneError> {
        if !sx.is_finite() || !sy.is_finite() || !sz.is_finite() || sx <= 1e-9 || sy <= 1e-9 || sz <= 1e-9 {
            return Err(SceneError::OpFailed(format!(
                "box requires positive dimensions (sx={sx}, sy={sy}, sz={sz})"
            )));
        }
        let op = self.next_op();
        let mut m = primitives::make_box(sx, sy, sz, op);
        m.translate(at);
        self.set_part(name, m)
    }

    pub fn add_cyl(&mut self, name: &str, r: f64, h: f64, segs: usize, at: Vec3, axis: char) -> Result<MeshInvariants, SceneError> {
        if !r.is_finite() || !h.is_finite() || r <= 1e-9 || h <= 1e-9 {
            return Err(SceneError::OpFailed(format!(
                "cyl requires positive radius and height (r={r}, h={h})"
            )));
        }
        let op = self.next_op();
        let mut m = primitives::make_cylinder(r, h, segs, op);
        match axis.to_ascii_lowercase() {
            'x' => m.rotate_deg(0.0, 90.0, 0.0),
            'y' => m.rotate_deg(90.0, 0.0, 0.0),
            _ => {}
        }
        m.translate(at);
        self.set_part(name, m)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "public Scene primitive constructor API"
    )]
    pub fn add_cone(&mut self, name: &str, r_bot: f64, r_top: f64, h: f64, segs: usize, at: Vec3, axis: char) -> Result<MeshInvariants, SceneError> {
        if !h.is_finite() || h <= 1e-9 || !r_bot.is_finite() || !r_top.is_finite() || r_bot < 0.0 || r_top < 0.0 || r_bot.fmax(r_top) <= 1e-9 {
            return Err(SceneError::OpFailed(format!(
                "cone requires positive height and at least one positive radius (r0={r_bot}, r1={r_top}, h={h})"
            )));
        }
        let op = self.next_op();
        let mut m = primitives::make_cone(r_bot, r_top, h, segs, op);
        match axis.to_ascii_lowercase() {
            'x' => m.rotate_deg(0.0, 90.0, 0.0),
            'y' => m.rotate_deg(90.0, 0.0, 0.0),
            _ => {}
        }
        m.translate(at);
        self.set_part(name, m)
    }

    pub fn add_sphere(&mut self, name: &str, r: f64, u: usize, v: usize, at: Vec3) -> Result<MeshInvariants, SceneError> {
        if !r.is_finite() || r <= 1e-9 {
            return Err(SceneError::OpFailed(format!("sphere requires positive radius (r={r})")));
        }
        let op = self.next_op();
        let mut m = primitives::make_sphere(r, u, v, op);
        m.translate(at);
        self.set_part(name, m)
    }

    pub fn add_torus(&mut self, name: &str, major: f64, minor: f64, maj_s: usize, min_s: usize, at: Vec3) -> Result<MeshInvariants, SceneError> {
        if !major.is_finite() || !minor.is_finite() || major <= 1e-9 || minor <= 1e-9 {
            return Err(SceneError::OpFailed(format!(
                "torus requires positive major and minor radii (R={major}, r={minor})"
            )));
        }
        let op = self.next_op();
        let mut m = primitives::make_torus(major, minor, maj_s, min_s, op);
        m.translate(at);
        self.set_part(name, m)
    }

    pub fn add_revolve(&mut self, name: &str, profile: &[(f64, f64)], segs: usize, at: Vec3) -> Result<MeshInvariants, SceneError> {
        let op = self.next_op();
        let mut m = primitives::make_revolve(profile, segs, op).map_err(SceneError::OpFailed)?;
        m.translate(at);
        self.set_part(name, m)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "public Scene primitive constructor API"
    )]
    pub fn add_arc_tube(
        &mut self,
        name: &str,
        center: Vec3,
        rx: f64,
        rz: f64,
        start_deg: f64,
        end_deg: f64,
        tube_r: f64,
        arc_segs: usize,
        ring_segs: usize,
    ) -> Result<MeshInvariants, SceneError> {
        let op = self.next_op();
        let m = primitives::make_arc_tube(center, rx, rz, start_deg, end_deg, tube_r, arc_segs, ring_segs, op)
            .map_err(SceneError::OpFailed)?;
        self.set_part(name, m)
    }

    pub fn add_tube(&mut self, name: &str, pts: &[Vec3], r: f64, ring_segs: usize, closed: bool) -> Result<MeshInvariants, SceneError> {
        let op = self.next_op();
        let m = primitives::make_tube(pts, r, ring_segs, closed, op).map_err(SceneError::OpFailed)?;
        self.set_part(name, m)
    }

    pub fn add_extrude_2d(&mut self, name: &str, pts: &[(f64, f64)], z0: f64, z1: f64) -> Result<MeshInvariants, SceneError> {
        let op = self.next_op();
        let m = primitives::make_extrude_2d(pts, z0, z1, op).map_err(SceneError::OpFailed)?;
        self.set_part(name, m)
    }

    pub fn boolean_parts(&mut self, target: &str, other: &str, op_kind: BoolOp, keep_other: bool) -> Result<MeshInvariants, SceneError> {
        let a = Arc::clone(self.get_part(target)?);
        let b = Arc::clone(self.get_part(other)?);
        let op = self.next_op();
        let mut res = boolean_op(&a, &b, op_kind, Some(other), op).map_err(SceneError::OpFailed)?;
        res.origin = a.origin;
        let inv = self.set_part(target, res)?;
        if !keep_other && target != other {
            self.parts.remove(other);
        }
        Ok(inv)
    }

    pub fn extrude(&mut self, target: &str, sel: &FaceSelector, dist: f64, dir: Option<Vec3>) -> Result<MeshInvariants, SceneError> {
        let m = Arc::clone(self.get_part(target)?);
        let op = self.next_op();
        let mut res = ops::extrude_faces(&m, sel, dist, dir, op).map_err(SceneError::OpFailed)?;
        res.origin = m.origin;
        self.set_part(target, res)
    }

    /// Region inset (Blender Inset Faces, as Marmor-Pipe `inset`): one border `amount` wide around
    /// the whole selection. [`Scene::inset_opts`] with `individual = true` insets each face alone.
    pub fn inset(&mut self, target: &str, sel: &FaceSelector, amount: f64, depth: f64) -> Result<MeshInvariants, SceneError> {
        self.inset_opts(target, sel, amount, depth, false)
    }

    /// [`Scene::inset`] with Blender's Individual switch (`individual = true`: every face on its own).
    pub fn inset_opts(&mut self, target: &str, sel: &FaceSelector, amount: f64, depth: f64, individual: bool) -> Result<MeshInvariants, SceneError> {
        let m = Arc::clone(self.get_part(target)?);
        let op = self.next_op();
        let mut res = ops::inset_faces_opts(&m, sel, amount, depth, individual, false, op).map_err(SceneError::OpFailed)?;
        res.origin = m.origin;
        self.set_part(target, res)
    }

    pub fn bevel(&mut self, target: &str, sel: &EdgeSelector, width: f64, segments: usize) -> Result<MeshInvariants, SceneError> {
        let m = Arc::clone(self.get_part(target)?);
        let op = self.next_op();
        let (mut res, warn) = ops::bevel_edges_with_warning(&m, sel, width, segments, op).map_err(SceneError::OpFailed)?;
        res.origin = m.origin;
        if let Some(msg) = warn {
            self.push_warning(msg);
        }
        self.set_part(target, res)
    }

    /// Catmull-Clark subdivision with Blender's default Subdivision Surface positions (every
    /// vertex on the limit surface). For the cage positions use [`crate::subsurf_limit::subsurf_ex`]
    /// with `limit: false`.
    pub fn subsurf(&mut self, target: &str, levels: usize) -> Result<MeshInvariants, SceneError> {
        let m = Arc::clone(self.get_part(target)?);
        let op = self.next_op();
        if levels > 4 {
            self.push_warning(format!(
                "subsurf: levels={levels} clamped to 4 (supported range 0..=4)"
            ));
        }
        // Blender's Subdivision Surface default: vertices on the limit surface.
        let mut res = crate::subsurf_limit::subsurf_limit(&m, levels.min(4), None, op).map_err(SceneError::OpFailed)?;
        res.origin = m.origin;
        self.set_part(target, res)
    }

    pub fn shell(&mut self, target: &str, thickness: f64, open_top: bool) -> Result<MeshInvariants, SceneError> {
        let m = Arc::clone(self.get_part(target)?);
        let op = self.next_op();
        let mut res = ops::shell_solid(&m, thickness, open_top, op).map_err(SceneError::OpFailed)?;
        res.origin = m.origin;
        self.set_part(target, res)
    }

    pub fn transform(&mut self, target: &str, translate: Vec3, rotate_deg: Vec3, scale: Vec3) -> Result<MeshInvariants, SceneError> {
        if !scale.x.is_finite() || !scale.y.is_finite() || !scale.z.is_finite()
            || scale.x.abs() <= 1e-9 || scale.y.abs() <= 1e-9 || scale.z.abs() <= 1e-9
        {
            return Err(SceneError::OpFailed(format!(
                "scale requires non-zero finite axes (sx={}, sy={}, sz={})",
                scale.x, scale.y, scale.z
            )));
        }
        let mut m = (**self.get_part(target)?).clone();
        if (scale.x - 1.0).abs() > 1e-12 || (scale.y - 1.0).abs() > 1e-12 || (scale.z - 1.0).abs() > 1e-12 {
            m.scale_object(scale);
        }
        if rotate_deg.len_sq() > 1e-12 {
            m.rotate_object_deg(rotate_deg.x, rotate_deg.y, rotate_deg.z);
        }
        if translate.len_sq() > 1e-12 {
            m.translate_object(translate);
        }
        self.set_part(target, m)
    }

    /// Relational placement: place `target` resting on `z = z_val` (min_z aligned).
    pub fn align_bottom_z(&mut self, target: &str, z_val: f64) -> Result<MeshInvariants, SceneError> {
        let mut m = (**self.get_part(target)?).clone();
        let bb = m.aabb();
        if bb.is_valid() {
            m.translate_object(Vec3::new(0.0, 0.0, z_val - bb.min.z));
        }
        self.set_part(target, m)
    }

    /// Relational placement: place `target` directly on top of `base` (flush in Z).
    pub fn place_on(&mut self, target: &str, base: &str) -> Result<MeshInvariants, SceneError> {
        let base_bb = self.get_part(base)?.aabb();
        self.align_bottom_z(target, base_bb.max.z)
    }

    pub fn mirror(&mut self, target: &str, axis: char, union_with_orig: bool) -> Result<MeshInvariants, SceneError> {
        let m = Arc::clone(self.get_part(target)?);
        let op = self.next_op();
        let mut res = ops::mirror_mesh(&m, axis, union_with_orig, op).map_err(SceneError::OpFailed)?;
        res.origin = m.origin;
        self.set_part(target, res)
    }

    pub fn array_linear(&mut self, target: &str, count: usize, step: Vec3, union_all: bool) -> Result<MeshInvariants, SceneError> {
        let m = Arc::clone(self.get_part(target)?);
        let op = self.next_op();
        let mut res = ops::array_linear_bounded(&m, count, step, union_all, self.max_faces_per_part, op)
            .map_err(SceneError::OpFailed)?;
        res.origin = m.origin;
        self.set_part(target, res)
    }

    pub fn array_radial(&mut self, target: &str, count: usize, union_all: bool) -> Result<MeshInvariants, SceneError> {
        let m = Arc::clone(self.get_part(target)?);
        let op = self.next_op();
        let mut res = ops::array_radial_ex_bounded(&m, count, 0.0, 'z', union_all, self.max_faces_per_part, op)
            .map_err(SceneError::OpFailed)?;
        res.origin = m.origin;
        self.set_part(target, res)
    }

    /// Combine ALL named scene parts into a single `PolyMesh`, preserving every part's materials and colors.
    pub fn merged_scene_mesh(&self) -> Result<PolyMesh, SceneError> {
        if self.parts.is_empty() && self.instances.is_empty() {
            return Err(SceneError::EmptyScene);
        }
        let mut out: Option<PolyMesh> = None;
        let mut joined: Vec<&PolyMesh> = Vec::new();
        // One mesh has one smoothing angle: parts that shade each in their own way (flat beside
        // smooth, weighted, edited normals, sharp marks) hand over the normals they have.
        let own = |m: &PolyMesh| (m.smooth_angle_deg.map(f64::to_bits), m.weighted_normals);
        let meshes = || self.parts.iter().filter(|(n, _)| !self.is_secondary(n)).map(|(_, p)| &*p.mesh).chain(self.instances.values().flatten().map(|i| &*i.mesh));
        let first = meshes().next().map(own);
        let mixed = meshes().any(|m| Some(own(m)) != first || crate::normals::marked_corner_normals(m).is_some());
        let mut normals: Vec<Vec<Vec3>> = Vec::new();
        let coloured = meshes().any(|m| crate::shape_keys::active_color(m).is_some());
        let mut colours: Vec<f32> = Vec::new();
        let mut paint = |m: &PolyMesh| match crate::shape_keys::corner_colors(m) {
            _ if !coloured => {}
            Some(c) => colours.extend(c.as_flattened()),
            None => colours.resize(colours.len() + 4 * m.faces.iter().map(|f| f.verts.len()).sum::<usize>(), 1.0),
        };
        for (_, p) in self.parts.iter().filter(|(n, _)| !self.is_secondary(n)) {
            joined.push(&p.mesh);
            paint(&p.mesh);
            if mixed {
                normals.extend(p.mesh.compute_corner_normals());
            }
            match &mut out {
                None => out = Some((*p.mesh).clone()),
                Some(acc) => acc.append_mesh(&p.mesh),
            }
        }
        for inst_list in self.instances.values() {
            for inst in inst_list {
                joined.push(&inst.mesh);
                paint(&inst.mesh);
                let transformed = inst.trs.transform_mesh(&inst.mesh);
                if mixed {
                    normals.extend(transformed.compute_corner_normals());
                }
                match &mut out {
                    None => out = Some(transformed),
                    Some(acc) => acc.append_mesh(&transformed),
                }
            }
        }
        let mut out = out.ok_or(SceneError::EmptyScene)?;
        crate::bake::ao::carry_second_set(&mut out, &joined);
        if mixed {
            crate::marks::set_custom_normals(&mut out, &normals);
        }
        if coloured {
            use crate::attributes as at;
            out.attrs = Default::default();
            let k = at::ensure_layer(&mut out, "active", at::Domain::Corner, at::AttrType::Color, at::Role::default()).map_err(SceneError::OpFailed)?;
            out.attrs.layers[k].data = colours;
        }
        Ok(out)
    }

    /// Return the requested part, or the last modified part (avoiding exporting leaked temp operands).
    pub fn merged_mesh(&self, part_opt: Option<&str>) -> Result<PolyMesh, SceneError> {
        if let Some(p) = part_opt {
            return Ok((**self.get_part(p)?).clone());
        }
        if let Some(entry) = self.last_part_name().and_then(|last| self.parts.get(last)) {
            return Ok((*entry.mesh).clone());
        }
        self.merged_scene_mesh()
    }

    fn export_part(&self, name: &str, mesh: &PolyMesh, path: &Path) -> Result<(), SceneError> {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if let Some(s) = animated(&ext).then(|| self.animated_part(name, mesh)).flatten() {
            #[cfg(not(target_arch = "wasm32"))]
            return s.export_scene_path(path).map(|_| ());
            #[cfg(target_arch = "wasm32")]
            return std::fs::write(path, s.export_scene_bytes(&ext)?).map_err(|e| SceneError::OpFailed(e.to_string()));
        }
        self.write_mesh(mesh, path)
    }

    fn write_mesh(&self, mesh: &PolyMesh, path: &Path) -> Result<(), SceneError> {
        #[cfg(not(target_arch = "wasm32"))]
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gltf")) {
            return crate::gltf_files::save(path, &self.files_read, |a| crate::export::mesh_gltf(mesh, true, self.unit, Some(a))).map(|_| ()).map_err(SceneError::OpFailed);
        }
        export_mesh_with_unit(mesh, path, self.unit).map_err(SceneError::OpFailed)
    }

    pub fn export(&self, path: &Path, part_opt: Option<&str>) -> Result<MeshInvariants, SceneError> {
        if crate::texture::is_folder_path(path) {
            self.write_texture_folder(path)?;
            return Ok(MeshInvariants::compute(&self.merged_mesh(part_opt)?));
        }
        if crate::uv_layout::is_layout_path(path) {
            let mesh = self.merged_mesh(part_opt)?;
            crate::uv_layout::write_layout(&[(part_opt.unwrap_or("part"), &mesh)], path).map_err(SceneError::OpFailed)?;
            return Ok(MeshInvariants::compute(&mesh));
        }
        if let Some(p) = part_opt {
            let entry = self
                .parts
                .get(p)
                .ok_or_else(|| SceneError::UnknownPart(p.to_string(), self.part_list_str()))?;
            self.export_part(p, &entry.mesh, path)?;
            return Ok(entry.inv.clone());
        }
        if let Some((last, entry)) = self.last_part_name().and_then(|last| self.parts.get_key_value(last)) {
            self.export_part(last, &entry.mesh, path)?;
            return Ok(entry.inv.clone());
        }
        let mesh = self.merged_scene_mesh()?;
        self.write_mesh(&mesh, path)?;
        Ok(MeshInvariants::compute(&mesh))
    }

    /// Build a compact (~80-150 token) spatial & topological observation of the scene.
    pub fn observe(&self, elapsed_ms: f64, prev: Option<&BTreeMap<String, MeshInvariants>>) -> Observation {
        let mut invs = BTreeMap::new();
        let mut warnings = self.eval_warnings.clone();
        let mut lines = vec![String::new()];

        let mut all_manifold = true;
        let collapse_unchanged = prev.is_some() && self.parts.len() > 2;
        let mut unchanged_names: Vec<&str> = Vec::new();
        let mut lower_levels = 0;
        let brief = self.parts.len() > PARTS_WITH_TAGS;
        for (name, entry) in &self.parts {
            let inv = &entry.inv;
            let mut part_has_issue = false;
            if inv.surface {
                if !inv.is_valid_surface() {
                    all_manifold = false;
                    part_has_issue = true;
                    warnings.push(format!(
                        "part '{name}' invalid surface (CW={} NM={} degenerate={} NaN={})",
                        inv.consistent_winding, inv.non_manifold_edges, inv.degenerate_faces, inv.nan_verts
                    ));
                }
            } else if !inv.watertight || !inv.consistent_winding || inv.non_manifold_edges > 0 || inv.nan_verts > 0 || inv.has_negligible_volume() {
                all_manifold = false;
                part_has_issue = true;
                warnings.push(format!(
                    "part '{name}' invalid solid (WT={} CW={} NM={} B={} vol={:.3e})",
                    inv.watertight, inv.consistent_winding, inv.non_manifold_edges, inv.boundary_edges, inv.volume
                ));
            }
            let overlap = entry.overlap_check();
            if overlap == OverlapCheck::Overlap && !entry.mesh.attrs.touching {
                all_manifold = false;
                part_has_issue = true;
                warnings.push(format!(
                    "part '{name}' has shells that overlap or share a wall ({} components; union them, leave a gap, or use separate parts)",
                    inv.components
                ));
            }
            if overlap == OverlapCheck::Unverified {
                part_has_issue = true;
                warnings.push(format!(
                    "part '{name}': shell overlap check unverified (work budget exceeded; {} shells too densely interleaved to verify)",
                    inv.components
                ));
            }
            if overlap != OverlapCheck::Overlap {
                match entry.self_ix_check() {
                    OverlapCheck::Clear => {}
                    OverlapCheck::Overlap if entry.mesh.attrs.touching => {}
                    OverlapCheck::Overlap => {
                        all_manifold = false;
                        part_has_issue = true;
                        warnings.push(format!("part '{name}' has a self-intersecting surface (faces pass through each other)"));
                    }
                    OverlapCheck::Unverified => {
                        part_has_issue = true;
                        warnings.push(format!("part '{name}': self-intersection check unverified (work budget exceeded)"));
                    }
                }
            }
            if inv.degenerate_faces > 0 {
                part_has_issue = true;
                warnings.push(format!("part '{name}' has {} micro-sliver faces", inv.degenerate_faces));
            }
            let part_changed = match prev.and_then(|pm| pm.get(name)) {
                None => true,
                Some(old) => {
                    (inv.volume - old.volume).abs() > 1e-4
                        || inv.faces != old.faces
                        || inv.verts != old.verts
                        || inv.components != old.components
                        || (0..3).any(|k| {
                            (inv.bbox_min[k] - old.bbox_min[k]).abs() > 1e-5
                                || (inv.bbox_max[k] - old.bbox_max[k]).abs() > 1e-5
                        })
                }
            };
            if collapse_unchanged && !part_changed && !part_has_issue {
                unchanged_names.push(name.as_str());
            } else if !part_has_issue && self.is_level_of_moving_part(name) {
                lower_levels += 1;
            } else if brief && !part_has_issue {
                lines.push(inv.short_line(name));
            } else {
                lines.push(inv.summary_line(name));
            }
            invs.insert(name.clone(), inv.clone());
        }
        if !unchanged_names.is_empty() {
            const MAX_LISTED: usize = 12;
            let preview = if unchanged_names.len() <= MAX_LISTED {
                unchanged_names.join(", ")
            } else {
                format!(
                    "{}, +{} more",
                    unchanged_names[..MAX_LISTED].join(", "),
                    unchanged_names.len() - MAX_LISTED
                )
            };
            lines.push(format!("unchanged({}): {} (all WT=ok)", unchanged_names.len(), preview));
        }

        if lower_levels > 0 {
            lines.push(format!("lower levels of moving parts: {lower_levels} (all WT=ok)"));
        }

        if !self.instances.is_empty() {
            let total_inst = self.total_instance_count();
            let summary: Vec<String> = self
                .instances
                .iter()
                .map(|(k, v)| {
                    if let Some(g) = v.first().and_then(|e| e.group.as_deref()) {
                        format!("{k} x{} [{g}]", v.len())
                    } else {
                        format!("{k} x{}", v.len())
                    }
                })
                .collect();
            lines.push(format!(
                "instances: {} ({} proto{}: {})",
                total_inst,
                self.instances.len(),
                if self.instances.len() == 1 { "" } else { "s" },
                summary.join(", ")
            ));
        }

        let status = if all_manifold { "OK" } else { "ERR" };
        let inst_suffix = if self.instances.is_empty() {
            String::new()
        } else {
            format!(" insts={}", self.total_instance_count())
        };
        let tris = self.triangles_drawn();
        lines[0] = if self.unit == Unit::default() {
            format!("{status} [{elapsed_ms:.2}ms] parts={}{inst_suffix} tris={tris}", self.parts.len())
        } else {
            format!(
                "{status} [{elapsed_ms:.2}ms] parts={}{inst_suffix} unit={} tris={tris}",
                self.parts.len(),
                self.unit
            )
        };

        let mut diff_parts = Vec::new();
        if let Some(prev_map) = prev {
            for (name, cur) in &invs {
                if let Some(old) = prev_map.get(name) {
                    let dv = cur.volume - old.volume;
                    let df = cur.faces as i64 - old.faces as i64;
                    if dv.abs() > 1e-4 || df != 0 {
                        diff_parts.push(format!("{name}: vol {dv:+.3} -> {:.3} | F {df:+}", cur.volume));
                    }
                } else if cur.surface {
                    diff_parts.push(format!("+{name} (surface area={:.3})", cur.surface_area));
                } else {
                    diff_parts.push(format!("+{name} (vol={:.3})", cur.volume));
                }
            }
            for old_name in prev_map.keys() {
                if !invs.contains_key(old_name) {
                    diff_parts.push(format!("-{old_name}"));
                }
            }
        }
        let diff = diff_parts.join("; ");
        // On a first build of many parts the lines above say all of it.
        if !diff.is_empty() && !(brief && prev.is_some_and(BTreeMap::is_empty)) {
            lines.push(format!("diff: {diff}"));
        }
        if !warnings.is_empty() {
            lines.push(format!("WARN: {}", told_once(&warnings).join(" | ")));
        }
        lines.extend(told_once(&self.query_notes).iter().map(|note| format!("query: {note}")));
        if let Some(sync) = self.sync_status(true) {
            lines.push(sync);
        }

        Observation {
            ok: all_manifold,
            elapsed_ms,
            parts: invs,
            diff,
            warnings,
            text: lines.join("\n"),
        }
    }

    /// Return a compact invariant & tag report for a single named part (on-demand drill-down).
    pub fn observe_part(&self, name: &str) -> Result<String, SceneError> {
        let entry = self
            .parts
            .get(name)
            .ok_or_else(|| SceneError::UnknownPart(name.to_string(), self.part_list_str()))?;
        let mut lines = vec![entry.inv.summary_line(name)];
        if entry.mesh.surface {
            lines.push(format!(
                "surface: {} open boundary loop(s); booleans, shell, features and .step/.3mf need a solid: solidify(t) or fill()",
                entry.inv.boundary_loops
            ));
        }
        if let Some(rig) = self.part_rigs.get(name) {
            lines.push(format!("rig: {}", rig.summary()));
        }
        let sockets: Vec<&str> = self.sockets.iter().filter(|s| s.part.as_deref() == Some(name)).map(|s| s.name.as_str()).collect();
        if !sockets.is_empty() {
            lines.push(format!("sockets: {}", sockets.join(", ")));
        }
        if self.unit != Unit::default() {
            lines.push(format!("unit={}", self.unit));
        }
        if let Some(sync) = self.sync_status(false) {
            lines.push(sync);
        }
        Ok(lines.join("\n"))
    }

    /// Run deterministic Layer A geometric craftsmanship lint & pairwise assembly contact graph.
    pub fn lint(&self, opts: crate::invariants::LintOptions) -> crate::invariants::LintReport {
        use crate::invariants::{lint_part_invariants, LintFinding, LintReport, LintSeverity};
        use crate::spatial::{apart, classify_prepared, coplanar_overlap_prepared, overlap_depth, ContactKind, PartContact, Prepared};

        let mut findings: Vec<LintFinding> = Vec::new();
        // Every placed solid: the parts (lower levels of detail and collision shapes lie on top of
        // the full model on purpose, so they are left out), then each copy of each `inst()` set, transformed to where
        // it is drawn (copies are tested like parts: a bolt placed through a rib is an
        // interpenetration whether it is a part or an instance). The second field is the copy's
        // set name, which groups the findings of many copies.
        let mut items: Vec<(String, Option<&str>, std::borrow::Cow<'_, PolyMesh>)> =
            self.parts.iter().filter(|(n, _)| !self.is_secondary(n)).map(|(n, e)| (n.clone(), None, std::borrow::Cow::Borrowed(e.mesh.as_ref()))).collect();
        for (set, list) in &self.instances {
            for inst in list {
                items.push((inst.name.clone(), Some(set.as_str()), std::borrow::Cow::Owned(inst.trs.transform_mesh(&inst.mesh))));
            }
        }
        let total_parts = self.parts.len() + self.instances.len();
        for (name, entry) in &self.parts {
            lint_part_invariants(name, &entry.inv, total_parts, opts, &mut findings);
        }
        // An instance set's shape checks run once, on its first copy as placed, under the set name.
        for set in self.instances.keys() {
            if let Some(first) = items.iter().find(|it| it.1 == Some(set.as_str())) {
                lint_part_invariants(set, &MeshInvariants::compute(&first.2), total_parts, opts, &mut findings);
            }
        }

        // Pairwise assembly contact graph. Pairs whose bounding boxes are apart are rejected
        // before any triangle work, so a vehicle-sized assembly (~100 parts, ~5k pairs) still
        // lints in well under a second; the bound only guards against pathological scenes.
        let mut contacts: Vec<PartContact> = Vec::new();
        let mut allowed = 0;
        // Pair findings, grouped by (code, side a, side b) where a copy's side is its set name:
        // (code, part label, message, pair names, depth of the overlap).
        let mut pair_findings: Vec<(&'static str, String, String, Vec<String>, f64)> = Vec::new();
        let mut push_pair = |code: &'static str, la: &str, lb: &str, pair: String, message: String, depth: f64| {
            let label = format!("{la}<->{lb}");
            if let Some(g) = pair_findings.iter_mut().find(|g| g.0 == code && g.1 == label) {
                g.3.push(pair);
                if depth > g.4 {
                    (g.2, g.4) = (message, depth);
                }
            } else {
                pair_findings.push((code, label, message, vec![pair], depth));
            }
        };
        if (2..=MAX_LINT_ITEMS).contains(&items.len()) {
            let boxes: Vec<_> = items.iter().map(|it| it.2.aabb()).collect();
            // The pairs near each other, then what those parts need, then the comparisons; the
            // findings are written down afterwards in the order of the parts.
            let near: Vec<(usize, usize)> = (0..items.len())
                .flat_map(|i| ((i + 1)..items.len()).map(move |j| (i, j)))
                .filter(|&(i, j)| apart(&boxes[i], &boxes[j], opts.grazing_ratio).is_none())
                .collect();
            let mut used = vec![false; items.len()];
            for &(i, j) in &near {
                (used[i], used[j]) = (true, true);
            }
            let ready: Vec<Option<Prepared>> = crate::par::each(items.len(), |i| used[i].then(|| Prepared::new(items[i].2.as_ref())));
            // Coincident same-facing faces of two parts flicker in any renderer.
            let pair_scale = |i: usize, j: usize| {
                let mut bb = boxes[i];
                bb.include(boxes[j].min);
                bb.include(boxes[j].max);
                bb.size().len().fmax(1e-9)
            };
            let compared = crate::par::each(near.len(), |k| {
                let (i, j) = near[k];
                let (Some(a), Some(b)) = (&ready[i], &ready[j]) else { return (ContactKind::Disjoint, f64::INFINITY, None, 0.0, 0.0) };
                let (kind, dist, sliver) = if a.mesh.surface || b.mesh.surface {
                    let (k, d) = crate::surface::classify_contact_open(a.mesh, b.mesh, opts.grazing_ratio);
                    (k, d, None)
                } else {
                    classify_prepared(a, b, opts.grazing_ratio)
                };
                let same = if kind == ContactKind::Disjoint { 0.0 } else { coplanar_overlap_prepared(a, b, ZFIGHT_PLANE_RATIO * pair_scale(i, j)).0 };
                let depth = if kind == ContactKind::Intersecting { overlap_depth(a, b) } else { 0.0 };
                (kind, dist, sliver, same, depth)
            });
            {
                for (&(i, j), (kind, dist, sliver, same, depth)) in near.iter().zip(compared) {
                    let (na, sa) = (&items[i].0, items[i].1);
                    let (nb, sb) = (&items[j].0, items[j].1);
                    if kind != ContactKind::Disjoint {
                        contacts.push(PartContact {
                            a: na.clone(),
                            b: nb.clone(),
                            kind,
                            min_distance: dist,
                            depth,
                        });
                    }
                    let (la, lb) = (sa.unwrap_or(na), sb.unwrap_or(nb));
                    let pair = format!("{na}<->{nb}");
                    match kind {
                        ContactKind::Intersecting if self.touching.iter().any(|t| t.allows([na, la], [nb, lb], depth)) => allowed += 1,
                        ContactKind::Intersecting => push_pair(
                            "PART_INTERSECTION",
                            la,
                            lb,
                            pair.clone(),
                            format!("parts volumetrically interpenetrate, depth={depth:.4} (add clearance or boolean-union; touching(\"a\", \"b\") when it is meant)"),
                            depth,
                        ),
                        ContactKind::NearGap => push_pair(
                            "GRAZING_GAP",
                            la,
                            lb,
                            pair.clone(),
                            format!("unintended micro-gap (min_dist={dist:.5}); seat flush with on()/align() or widen clearance"),
                            0.0,
                        ),
                        ContactKind::FlushContact | ContactKind::Disjoint => {}
                    }
                    if let Some(sl) = sliver {
                        // Not an overlap, but a wall of one part thinner than the probe step where
                        // it lies against the other (a cut leaving a wedge against a tooth).
                        let (thin, other) = if sl.in_a { (na, nb) } else { (nb, na) };
                        push_pair(
                            "THIN_WALL",
                            la,
                            lb,
                            pair.clone(),
                            format!(
                                "a sliver of {thin} thinner than {:.4} lies against {other} near ({:.3}, {:.3}, {:.3}); widen the gap or cut the sliver away",
                                sl.depth, sl.at.x, sl.at.y, sl.at.z
                            ),
                            0.0,
                        );
                    }
                    if kind != ContactKind::Disjoint {
                        let min_area = (ZFIGHT_MIN_SIDE_RATIO * pair_scale(i, j)).powi(2);
                        if same > min_area {
                            push_pair(
                                "Z_FIGHT",
                                la,
                                lb,
                                pair,
                                format!(
                                    "coincident same-facing surfaces (area={same:.4}) will flicker; inset/offset one part or cut it from the other"
                                ),
                                0.0,
                            );
                        }
                    }
                }
            }
        }
        // The overlaps first, the deepest on top.
        pair_findings.sort_by(|a, b| b.4.total_cmp(&a.4));
        for (code, label, message, pairs, _) in pair_findings {
            let (part, message) = if pairs.len() == 1 {
                (pairs[0].clone(), message)
            } else {
                // Several copies of an instance set: one finding naming how many and which.
                let shown: Vec<&str> = pairs.iter().take(4).map(String::as_str).collect();
                let more = if pairs.len() > 4 { format!(" +{} more", pairs.len() - 4) } else { String::new() };
                (label, format!("{message} ({} pairs: {}{more})", pairs.len(), shown.join(", ")))
            };
            findings.push(LintFinding { severity: LintSeverity::Warn, code: code.into(), part, message });
        }

        findings.extend(self.floating_parts(opts.grazing_ratio));

        // Rig links to parts that do not exist are exported at the scene root.
        for (name, rig) in &self.part_rigs {
            if let Some(p) = &rig.parent {
                if !self.parts.contains_key(p) {
                    findings.push(LintFinding {
                        severity: LintSeverity::Warn,
                        code: "RIG_MISSING_PARENT".into(),
                        part: name.clone(),
                        message: format!("joint parent '{p}' is not a part; '{name}' exports at the scene root"),
                    });
                }
            }
        }

        LintReport {
            clean: findings.is_empty(),
            findings,
            contacts,
            allowed,
        }
    }
}

/// Every note once, in the order they came: equal ones are counted, and a hint where to look that an
/// earlier note gave is left out.
fn told_once(notes: &[String]) -> Vec<String> {
    let mut at: std::collections::HashMap<&str, usize> = Default::default();
    let mut out: Vec<(&str, usize)> = Vec::new();
    for n in notes {
        match at.get(n.as_str()) {
            Some(&i) => out[i].1 += 1,
            None => {
                at.insert(n, out.len());
                out.push((n, 1));
            }
        }
    }
    let mut hints: std::collections::HashSet<&str> = Default::default();
    out.into_iter()
        .map(|(n, times)| {
            let cut = n.find("; look at it with view=").filter(|&i| !hints.insert(&n[i..]));
            let n = &n[..cut.unwrap_or(n.len())];
            if times > 1 { format!("{n} ({times} times)") } else { n.to_string() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_part_persists_across_snapshots_and_unverified_still_checks_self_ix() {
        let mut s = Scene::new();
        s.strict_manifold = true;
        s.add_box("a", 2.0, 2.0, 2.0, Vec3::ZERO).unwrap();
        let entry_ptr = Arc::clone(s.parts.get("a").unwrap());
        assert_eq!(entry_ptr.overlap.get(), Some(&OverlapCheck::Clear));
        assert_eq!(entry_ptr.self_ix.get(), Some(&OverlapCheck::Clear));

        s.checkpoint("v1");
        s.add_box("a", 4.0, 4.0, 4.0, Vec3::ZERO).unwrap();
        assert!(!Arc::ptr_eq(&entry_ptr, s.parts.get("a").unwrap()));
        s.rollback("v1").unwrap();
        assert!(Arc::ptr_eq(&entry_ptr, s.parts.get("a").unwrap()));

        // Simulate an Unverified multi-shell overlap alongside a self-intersecting single shell:
        // observe() must NOT skip self_ix_check() when overlap is Unverified.
        let mut m = primitives::make_box(2.0, 2.0, 2.0, 1);
        let corner = m
            .verts
            .iter()
            .position(|v| v.x > 0.0 && v.y > 0.0 && v.z > 0.0)
            .unwrap();
        m.verts[corner] = Vec3::new(-3.0, -3.0, -0.2);
        let inv = MeshInvariants::compute(&m);
        let entry = Arc::new(CachedPart::new(
            Arc::new(m),
            inv,
            Some(OverlapCheck::Unverified),
            None,
        ));
        let mut s2 = Scene::new();
        s2.parts.insert("bad".into(), entry);
        let obs = s2.observe(1.0, None);
        assert!(!obs.ok, "self-intersection must mark ok=false even when overlap is Unverified");
        assert!(obs.text.starts_with("ERR [1.00ms]"), "obs.text={}", obs.text);
        assert!(obs.warnings.iter().any(|w| w.contains("unverified")), "{:?}", obs.warnings);
        assert!(obs.warnings.iter().any(|w| w.contains("self-intersecting")), "{:?}", obs.warnings);
        assert_eq!(
            s2.parts.get("bad").unwrap().self_ix.get(),
            Some(&OverlapCheck::Overlap),
            "self_ix result should be cached after observe()"
        );
    }
}
