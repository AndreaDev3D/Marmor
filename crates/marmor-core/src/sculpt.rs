//! Scripted sculpting (parity backlog S2): Blender 5.1's sculpt brushes as an operation.
//!
//! The brushes follow Blender's own code (`editors/sculpt_paint/brushes/*.cc`, `sculpt.cc`,
//! `paint_stroke.cc`) and the defaults of Blender 5.1's Essentials brushes:
//!
//! - A stroke is a list of points; points snap to the surface and dabs are laid every
//!   `spacing * radius` along it (Blender: spacing % of the brush diameter). Brushes that follow
//!   the stroke direction (clay strips, flatten / fill / scrape, pinch, nudge, multiplane scrape)
//!   skip the first dab, as Blender does, because the direction is not known yet.
//! - `strength` is Blender's strength; the per-dab strength is Blender's `brush_strength()`:
//!   mostly `strength^2`, scaled per brush, and for brushes with Space Attenuation divided by the
//!   overlap of neighbouring dabs so that a stroke builds up the same height whatever the spacing.
//! - Falloff: the brush curve preset at `distance / radius`, after Blender's hardness remap.
//! - Area normal and centre: the falloff-weighted average of the vertex normals and positions
//!   under `normal_radius_factor * radius` (`area_radius_factor` for the plane brushes), from the
//!   stroke-start surface for brushes that do not accumulate, as in Blender.
//! - Grab, thumb, elastic deform and rotate restore the stroke-start mesh every step and apply the
//!   whole drag at once, measured on the stroke-start positions.
//! - Auto-smooth (clay 0.25, simplify 0.1) runs Blender's smooth after each dab.
//! - Symmetry mirrors every dab about the planes through the origin, reusing the main pass's
//!   area normal and centre mirrored.
//! - `dyntopo` (Dynamic Topology): before each dab the triangles under the brush are split where
//!   an edge is longer than the detail size and collapsed where it is shorter than 0.4 of it
//!   (Blender's thresholds); the work is local to the brush. Faces keep the tags and material of
//!   the face they came from.

use crate::fmath::Fmath;
use crate::attributes as at;
use crate::bvh::TriBvh;
use crate::math::Vec3;
use crate::shape_keys as sk;
use crate::mesh::{edge_key, Face, PolyMesh};
use smallvec::SmallVec;

/// Brushes, by Blender's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brush {
    Draw,
    DrawSharp,
    Clay,
    ClayStrips,
    ClayThumb,
    Layer,
    Inflate,
    Blob,
    Crease,
    Smooth,
    Flatten,
    Fill,
    Scrape,
    MultiplaneScrape,
    Pinch,
    Grab,
    ElasticDeform,
    SnakeHook,
    Thumb,
    Nudge,
    Rotate,
    SlideRelax,
    Simplify,
    DisplacementEraser,
    DisplacementSmear,
    Mask,
    DrawFaceSets,
    Paint,
    Smear,
    Pose,
    Boundary,
    Cloth,
}

pub const BRUSH_NAMES: &[&str] = &[
    "draw", "draw_sharp", "clay", "clay_strips", "clay_thumb", "layer", "inflate", "blob", "crease", "smooth", "flatten", "fill", "scrape",
    "multiplane_scrape", "pinch", "grab", "elastic_deform", "snake_hook", "thumb", "nudge", "rotate", "slide_relax", "simplify",
    "displacement_eraser", "displacement_smear", "mask", "draw_face_sets", "paint", "smear", "pose", "boundary", "cloth",
];

/// Blender 5.1 Essentials brush settings that the scripted brushes use.
#[derive(Debug, Clone, Copy)]
struct Def {
    strength: f64,
    /// Spacing in percent of the brush diameter.
    spacing_pct: f64,
    /// Space Attenuation (strength divided by the dab overlap).
    atten: bool,
    /// Area normal and centre sampled on the stroke-start surface (brushes that support
    /// Accumulate, with it off).
    orig_area: bool,
    /// Falloff distances measured on the stroke-start positions.
    orig_dist: bool,
    falloff: Falloff,
    hardness: f64,
    normal_rf: f64,
    area_rf: f64,
    autosmooth: f64,
    /// Blender's default direction is Subtract (draw sharp, crease).
    dir_in: bool,
    tip_round: f64,
    plane_offset: f64,
}

const BASE: Def = Def {
    strength: 0.5,
    spacing_pct: 10.0,
    atten: false,
    orig_area: false,
    orig_dist: false,
    falloff: Falloff::Smooth,
    hardness: 0.0,
    normal_rf: 0.5,
    area_rf: 0.5,
    autosmooth: 0.0,
    dir_in: false,
    tip_round: 1.0,
    plane_offset: 0.0,
};

impl Brush {
    pub fn parse(s: &str) -> Result<Brush, String> {
        use Brush::*;
        Ok(match s.to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "draw" => Draw,
            "draw_sharp" => DrawSharp,
            "clay" => Clay,
            "clay_strips" => ClayStrips,
            "clay_thumb" => ClayThumb,
            "layer" => Layer,
            "inflate" | "deflate" => Inflate,
            "blob" => Blob,
            "crease" => Crease,
            "smooth" => Smooth,
            "flatten" | "contrast" => Flatten,
            "fill" | "deepen" => Fill,
            "scrape" | "peaks" => Scrape,
            "multiplane_scrape" | "multi_plane_scrape" => MultiplaneScrape,
            "pinch" | "magnify" => Pinch,
            "grab" => Grab,
            "elastic_deform" | "elastic" => ElasticDeform,
            "snake_hook" => SnakeHook,
            "thumb" => Thumb,
            "nudge" => Nudge,
            "rotate" => Rotate,
            "slide_relax" | "relax" => SlideRelax,
            "simplify" | "density" => Simplify,
            "displacement_eraser" | "multires_displacement_eraser" => DisplacementEraser,
            "displacement_smear" | "multires_displacement_smear" => DisplacementSmear,
            "mask" => Mask,
            "draw_face_sets" | "face_sets" => DrawFaceSets,
            "paint" => Paint,
            "smear" => Smear,
            "pose" => Pose,
            "boundary" => Boundary,
            "cloth" => Cloth,
            other => {
                return Err(format!(
                    "unknown brush \"{other}\" (brushes: {})",
                    BRUSH_NAMES.join(", ")
                ))
            }
        })
    }

    /// Blender's name (snake case).
    pub fn name(self) -> &'static str {
        BRUSH_NAMES[self as usize]
    }

    /// Restore-type brushes: the stroke-start mesh plus the whole drag (Blender restores the
    /// mesh every step for these).
    fn drags(self) -> bool {
        matches!(self, Brush::Grab | Brush::ElasticDeform | Brush::Thumb | Brush::Rotate)
    }

    /// Brushes that need the stroke direction (skip the first dab).
    fn needs_direction(self) -> bool {
        matches!(
            self,
            Brush::ClayStrips | Brush::Flatten | Brush::Fill | Brush::Scrape | Brush::Pinch | Brush::Nudge | Brush::MultiplaneScrape | Brush::DisplacementSmear | Brush::Smear
        )
    }

    /// Brushes that write a data layer and leave the shape alone.
    pub fn writes_layer(self) -> bool {
        matches!(self, Brush::Mask | Brush::DrawFaceSets | Brush::Paint | Brush::Smear)
    }

    fn def(self) -> Def {
        use Brush::*;
        match self {
            Draw => Def { atten: true, orig_area: true, ..BASE },
            DrawSharp => Def { spacing_pct: 5.0, atten: true, orig_dist: true, falloff: Falloff::Pow4, dir_in: true, ..BASE },
            Clay => Def { strength: 0.3, spacing_pct: 3.0, atten: true, hardness: 0.65, normal_rf: 0.75, autosmooth: 0.25, plane_offset: 0.4, ..BASE },
            ClayStrips => Def { spacing_pct: 5.0, falloff: Falloff::Smoother, normal_rf: 1.2, tip_round: 0.15, plane_offset: 0.15, ..BASE },
            ClayThumb => Def { spacing_pct: 6.0, orig_area: true, hardness: 0.5, normal_rf: 1.0, ..BASE },
            Layer => Def { strength: 1.0, hardness: 0.35, orig_dist: true, ..BASE },
            Inflate | Blob | Pinch => Def { atten: true, orig_area: self != Pinch, ..BASE },
            Crease => Def { strength: 0.25, atten: true, orig_area: true, dir_in: true, ..BASE },
            Smooth => Def { strength: 0.7, spacing_pct: 5.0, ..BASE },
            Flatten => Def { atten: true, normal_rf: 0.75, area_rf: 1.0, ..BASE },
            Fill => Def { strength: 0.7, spacing_pct: 7.0, atten: true, normal_rf: 1.0, area_rf: 1.0, ..BASE },
            Scrape => Def { strength: 0.7, spacing_pct: 7.0, atten: true, ..BASE },
            MultiplaneScrape => Def { strength: 0.7, spacing_pct: 5.0, normal_rf: 0.7, ..BASE },
            Grab => Def { strength: 0.4, orig_dist: true, orig_area: true, ..BASE },
            ElasticDeform => Def { orig_dist: true, orig_area: true, ..BASE },
            SnakeHook => Def { strength: 1.0, atten: true, ..BASE },
            Thumb => Def { normal_rf: 0.3, orig_dist: true, orig_area: true, ..BASE },
            Nudge => Def { atten: true, normal_rf: 0.3, ..BASE },
            Rotate => Def { strength: 1.0, atten: true, orig_dist: true, orig_area: true, ..BASE },
            SlideRelax => Def { strength: 1.0, spacing_pct: 3.0, atten: true, orig_area: true, ..BASE },
            Simplify => Def { autosmooth: 0.1, ..BASE },
            DisplacementEraser => Def { strength: 1.0, falloff: Falloff::Smoother, ..BASE },
            DisplacementSmear => Def { strength: 0.5, falloff: Falloff::Smoother, ..BASE },
            Mask => Def { strength: 1.0, atten: true, ..BASE },
            DrawFaceSets => Def { strength: 0.5, ..BASE },
            Paint => Def { strength: 1.0, ..BASE },
            Smear => Def { strength: 1.0, ..BASE },
            Pose => Def { orig_dist: true, orig_area: true, ..BASE },
            Boundary => Def { orig_dist: true, orig_area: true, falloff: Falloff::Constant, ..BASE },
            // Per deform type (Blender's cloth Essentials brushes): see sculpt_cloth::essentials_strength.
            Cloth => Def { strength: 0.6, ..BASE },
        }
    }

    /// Blender's default strength.
    pub fn default_strength(self) -> f64 {
        self.def().strength
    }

    /// Blender's default spacing as a fraction of the radius.
    pub fn default_spacing(self) -> f64 {
        self.def().spacing_pct / 50.0
    }

    /// Blender's `brush_strength()` for one dab (`flip` = -1 when subtracting).
    fn dab_strength(self, s: f64, ov: f64, flip: f64) -> f64 {
        use Brush::*;
        let alpha = s * s;
        match self {
            Draw | DrawSharp | Layer | Crease | Blob => alpha * flip * ov,
            Clay => 0.25 * alpha * flip * (1.0 + ov) / 2.0,
            ClayStrips => alpha * flip * ov * 0.3,
            ClayThumb => alpha * flip * ov * 1.3,
            Inflate => (if flip > 0.0 { 0.25 } else { 0.125 }) * alpha * flip * ov,
            MultiplaneScrape => alpha * flip * (1.0 + ov) / 2.0,
            Flatten | Fill | Scrape => {
                if flip > 0.0 || self != Flatten {
                    alpha * (1.0 + ov) / 2.0
                } else {
                    0.5 * alpha * ov
                }
            }
            Smooth => flip * alpha,
            Pinch => alpha * flip * ov * if flip < 0.0 { 0.25 } else { 1.0 },
            Nudge => alpha * (1.0 + ov) / 2.0,
            Thumb | Rotate => alpha,
            SnakeHook | Grab | ElasticDeform | Pose | Boundary | Cloth => s,
            SlideRelax => alpha * ov * 2.0,
            DisplacementEraser => alpha * ov,
            Simplify | DisplacementSmear | DrawFaceSets | Smear => alpha,
            Mask => alpha * flip * ov,
            Paint => s,
        }
    }
}

/// Falloff curves (Blender's brush curve presets), as functions of `p = 1 - distance / radius`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Falloff {
    Smooth,
    Smoother,
    Sphere,
    Root,
    Sharp,
    Linear,
    Constant,
    Pow4,
    InvSquare,
}

impl Falloff {
    pub fn parse(s: &str) -> Result<Falloff, String> {
        Ok(match s {
            "smooth" => Falloff::Smooth,
            "smoother" => Falloff::Smoother,
            "sphere" => Falloff::Sphere,
            "root" => Falloff::Root,
            "sharp" | "sharper" => Falloff::Sharp,
            "linear" | "line" => Falloff::Linear,
            "constant" | "const" | "flat" => Falloff::Constant,
            "pow4" => Falloff::Pow4,
            "inverse_square" | "invsquare" => Falloff::InvSquare,
            o => return Err(format!("unknown falloff \"{o}\" (smooth, smoother, sphere, root, sharp, linear, constant, pow4, inverse_square)")),
        })
    }

    /// Weight at `t` = distance / radius (1 at the centre, 0 at the rim).
    pub fn weight(self, t: f64) -> f64 {
        if t >= 1.0 {
            return 0.0;
        }
        let p = 1.0 - t.fmax(0.0);
        match self {
            Falloff::Smooth => p * p * (3.0 - 2.0 * p),
            Falloff::Smoother => p * p * p * (p * (p * 6.0 - 15.0) + 10.0),
            Falloff::Sphere => (2.0 * p - p * p).fmax(0.0).sqrt(),
            Falloff::Root => p.sqrt(),
            Falloff::Sharp => p * p,
            Falloff::Linear => p,
            Falloff::Constant => 1.0,
            Falloff::Pow4 => p * p * p * p,
            Falloff::InvSquare => p * (2.0 - p),
        }
    }
}

/// Blender's `paint_stroke_integrate_overlap`: 1 / the largest sum of the falloff of the dabs
/// that overlap a point of a straight stroke (`spacing` as a fraction of the radius).
fn overlap(falloff: Falloff, spacing: f64) -> f64 {
    let sp = spacing * 50.0;
    if sp >= 100.0 {
        return 1.0;
    }
    let n = (100.0 / sp) as usize;
    let h = sp / 50.0;
    let mut max: f64 = 0.0;
    for i in 0..10 {
        let x0 = i as f64 / 10.0 - 1.0;
        let sum: f64 = (0..n).map(|j| (x0 + j as f64 * h).abs()).filter(|x| *x < 1.0).map(|x| falloff.weight(x)).sum();
        max = max.fmax(sum);
    }
    if max > 0.0 {
        1.0 / max
    } else {
        1.0
    }
}

/// Blender's `apply_hardness_to_distances` on `t = distance / radius`.
fn hardness(t: f64, h: f64) -> f64 {
    if h <= 0.0 {
        t
    } else if t < h {
        0.0
    } else if h >= 1.0 {
        1.0
    } else {
        (t - h) / (1.0 - h)
    }
}

/// Blender's square-tip distance (`calc_brush_cube_distances`) for local coordinates in radius
/// units.
fn cube_dist(x: f64, y: f64, roundness: f64) -> f64 {
    let (ax, ay) = (x.abs(), y.abs());
    if ax.fmax(ay) > 1.0 {
        return 1.0;
    }
    let hard = 1.0 - roundness;
    let rcp = if roundness > 0.0 { 1.0 / roundness } else { 0.0 };
    if ax.fmin(ay) > hard {
        return ((ax - hard).powi(2) + (ay - hard).powi(2)).sqrt() * rcp;
    }
    if ax.fmax(ay) > hard {
        return (ax.fmax(ay) - hard) * rcp;
    }
    0.0
}

/// Blender's smooth iterations for a strength: full passes plus a partial last one.
fn iteration_strengths(s: f64) -> Vec<f64> {
    let s = s.clamp(0.0, 1.0);
    let count = (s * 4.0) as usize;
    let last = 4.0 * (s - count as f64 / 4.0);
    let mut v = vec![1.0; count];
    v.push(last);
    v
}

/// How `dyntopo` is measured (Blender's Detailing modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DetailMode {
    /// An edge length in model units (Blender's Constant Detail).
    #[default]
    Constant,
    /// Percent of the brush radius (Blender's Brush Detail).
    Brush,
    /// Percent of the part's bounding-box diagonal (Blender's Relative Detail is in screen
    /// pixels; a script has no view, so the part's size stands in for it).
    Relative,
    /// Blender's Manual Detail: strokes leave the topology alone (only Detail Flood Fill
    /// refines).
    Manual,
}

/// Blender's Refine Method (`detail_refine_method`): which edits dynamic topology makes under the
/// brush.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Refine {
    /// Subdivide Collapse: split long edges and collapse short ones (Blender's default).
    #[default]
    SubdivideCollapse,
    /// Subdivide Edges: only split.
    Subdivide,
    /// Collapse Edges: only collapse.
    Collapse,
}

impl Refine {
    pub fn parse(s: &str) -> Result<Refine, String> {
        Ok(match s.to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "subdivide_collapse" => Refine::SubdivideCollapse,
            "subdivide" | "subdivide_edges" => Refine::Subdivide,
            "collapse" | "collapse_edges" => Refine::Collapse,
            o => return Err(format!("unknown refine method \"{o}\" (subdivide_collapse, subdivide or collapse)")),
        })
    }
    fn splits(self) -> bool {
        self != Refine::Collapse
    }
    fn collapses(self) -> bool {
        self != Refine::Subdivide
    }
}

impl DetailMode {
    pub fn parse(s: &str) -> Result<DetailMode, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "constant" | "const" => DetailMode::Constant,
            "brush" => DetailMode::Brush,
            "relative" | "view" => DetailMode::Relative,
            "manual" => DetailMode::Manual,
            o => return Err(format!("unknown detail mode \"{o}\" (constant: an edge length; brush: percent of the radius; relative: percent of the part size; manual: strokes keep the topology)")),
        })
    }
}

/// Auto-masking (Blender's sculpt Auto-Masking): limits every dab to part of the surface,
/// decided when each stroke starts.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Automask {
    /// Only the connected piece under the stroke start.
    pub topology: bool,
    /// Only the face set under the stroke start.
    pub face_sets: bool,
    /// Not the open boundary vertices (Mesh Boundary).
    pub boundary: bool,
    /// Not the vertices where face sets meet (Face Sets Boundary).
    pub face_sets_boundary: bool,
    /// Cavity factor (`Some(false)`: peaks are affected and cavities spared; `Some(true)`:
    /// inverted).
    pub cavity: Option<bool>,
    /// Cavity factor strength (Blender's Cavity Factor, 1 by default).
    pub cavity_factor: f64,
}

impl Automask {
    pub fn parse(names: &[&str]) -> Result<Automask, String> {
        let mut a = Automask { cavity_factor: 1.0, ..Automask::default() };
        for n in names {
            match n.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
                "topology" => a.topology = true,
                "face_sets" | "face_set" => a.face_sets = true,
                "boundary" | "mesh_boundary" => a.boundary = true,
                "face_sets_boundary" | "face_set_boundary" => a.face_sets_boundary = true,
                "cavity" => a.cavity = Some(false),
                "cavity_inverted" | "cavity_invert" => a.cavity = Some(true),
                "" => {}
                o => {
                    return Err(format!(
                        "unknown automask \"{o}\" (topology, face_sets, boundary, face_sets_boundary, cavity, cavity_inverted)"
                    ))
                }
            }
        }
        Ok(a)
    }

    fn any(&self) -> bool {
        self.topology || self.face_sets || self.boundary || self.face_sets_boundary || self.cavity.is_some()
    }
}

/// Sculpt options. `None` = Blender's default for the brush.
#[derive(Debug, Clone)]
pub struct SculptOpts {
    pub brush: Brush,
    pub radius: f64,
    pub strength: Option<f64>,
    pub falloff: Option<Falloff>,
    /// `false` = Blender's Subtract direction (Ctrl).
    pub add: bool,
    /// Mirror planes x, y, z through the origin.
    pub symmetry: [bool; 3],
    /// Dab spacing as a fraction of the radius.
    pub spacing: Option<f64>,
    /// Dynamic topology detail size (target edge length).
    pub dyntopo: Option<f64>,
    /// Per-vertex weights 0..1 (`None` = everywhere).
    pub mask: Option<Vec<f64>>,
    /// Rotate brush angle in degrees (`None` = `90 * strength`).
    pub angle: Option<f64>,
    /// Multiplane scrape: angle between the planes in degrees.
    pub plane_angle: f64,
    /// Layer brush height (Blender's `height`, 0.05 by default).
    pub height: Option<f64>,
    /// How `dyntopo` is measured.
    pub detail_mode: DetailMode,
    /// Which edits `dyntopo` makes.
    pub refine: Refine,
    pub automask: Automask,
    /// Paint brush colour (display sRGB 0..1, alpha last).
    pub color: [f64; 4],
    /// Colour layer for paint and smear (`None`: the active colour layer, else a new `Color`).
    pub layer: Option<String>,
    /// Face set the draw_face_sets brush writes (`None`: a new set per stroke).
    pub face_set: Option<i32>,
    /// Pose brush settings.
    pub pose: crate::sculpt_pose::PoseOpts,
    /// Boundary brush settings.
    pub boundary: crate::sculpt_boundary::BoundaryOpts,
    /// The cloth brush's options.
    pub cloth: crate::sculpt_cloth::ClothOpts,
    /// Pen pressure per stroke point and how the brush uses it.
    pub pressure: crate::sculpt_pressure::PressureOpts,
}

impl Default for SculptOpts {
    fn default() -> Self {
        SculptOpts {
            brush: Brush::Draw,
            radius: 0.25,
            strength: None,
            falloff: None,
            add: true,
            symmetry: [false; 3],
            spacing: None,
            dyntopo: None,
            mask: None,
            angle: None,
            plane_angle: 60.0,
            height: None,
            detail_mode: DetailMode::Constant,
            refine: Refine::SubdivideCollapse,
            automask: Automask { cavity_factor: 1.0, ..Automask::default() },
            color: [1.0, 1.0, 1.0, 1.0],
            layer: None,
            face_set: None,
            pose: crate::sculpt_pose::PoseOpts::default(),
            boundary: crate::sculpt_boundary::BoundaryOpts::default(),
            cloth: crate::sculpt_cloth::ClothOpts::default(),
            pressure: crate::sculpt_pressure::PressureOpts::default(),
        }
    }
}

/// What a sculpt call did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SculptReport {
    pub dabs: usize,
    pub moved: usize,
    pub max_move: f64,
    pub faces_before: usize,
    pub faces_after: usize,
    /// Elements a layer brush changed (vertices, faces or corners).
    pub painted: usize,
}

/// The editable surface: positions, stroke-start positions and normals, polygons with vertex to
/// face incidence (kept up to date by the local dynamic-topology edits).
struct Surf {
    v: Vec<Vec3>,
    orig: Vec<Vec3>,
    orig_n: Vec<Vec3>,
    mask: Vec<f64>,
    faces: Vec<SmallVec<[usize; 4]>>,
    alive: Vec<bool>,
    fsrc: Vec<usize>,
    vf: Vec<SmallVec<[usize; 8]>>,
    /// Blender's Mesh sculpt (no dynamic topology, no multires): vertex normals are not refreshed
    /// during a scripted stroke (the stroke-start normals serve), and the first pass of a stroke
    /// reads the stroke-start positions in all its smoothing iterations (see `smooth_dab`).
    mesh_mode: bool,
    /// Where the vertices are, for finding those near a dab without looking at them all.
    grid: Grid,
    /// Vertices moved since the last snapshot (each once), so the next stroke refreshes only them.
    touched: Vec<usize>,
    is_touched: Vec<bool>,
    /// The whole surface may have changed (a brush that rewrites it, or topology edits).
    all_touched: bool,
}

/// Vertices sorted into cubic cells. The cells hold where each vertex was when the grid was made;
/// `drift` bounds how far any has moved since, so a search looks that much farther out.
struct Grid {
    cell: f64,
    min: Vec3,
    dims: [usize; 3],
    start: Vec<u32>,
    items: Vec<u32>,
    at: Vec<Vec3>,
    drift: f64,
    /// The drift when the grid was made (stroke-start positions of a surface already moved).
    base: f64,
}

impl Grid {
    /// No grid: a search looks at every vertex.
    fn none() -> Grid {
        Grid { cell: 1.0, min: Vec3::ZERO, dims: [1; 3], start: Vec::new(), items: Vec::new(), at: Vec::new(), drift: 0.0, base: 0.0 }
    }

    fn new(v: &[Vec3], orig: &[Vec3], cell: f64) -> Grid {
        let (mut lo, mut hi) = (Vec3::splat(f64::INFINITY), Vec3::splat(f64::NEG_INFINITY));
        for p in v.iter().filter(|p| p.is_finite()) {
            (lo, hi) = (lo.min(*p), hi.max(*p));
        }
        if !lo.is_finite() || !hi.is_finite() {
            (lo, hi) = (Vec3::ZERO, Vec3::ZERO);
        }
        let ext = hi - lo;
        let mut cell = cell.fmax(ext.x.fmax(ext.y).fmax(ext.z) / 512.0).fmax(1e-12);
        let dims_at = |c: f64| [ext.x, ext.y, ext.z].map(|e| (e / c) as usize + 1);
        while dims_at(cell).iter().product::<usize>() > 4 * v.len() + 64 {
            cell *= 1.25;
        }
        let dims = dims_at(cell);
        let mut g = Grid { cell, min: lo, dims, start: vec![0; dims.iter().product::<usize>() + 1], items: vec![0; v.len()], at: v.to_vec(), drift: 0.0, base: 0.0 };
        let of: Vec<usize> = v.iter().map(|p| g.index([g.coord(p.x, 0), g.coord(p.y, 1), g.coord(p.z, 2)])).collect();
        for &c in &of {
            g.start[c + 1] += 1;
        }
        for c in 1..g.start.len() {
            g.start[c] += g.start[c - 1];
        }
        let mut next = g.start.clone();
        for (i, &c) in of.iter().enumerate() {
            g.items[next[c] as usize] = i as u32;
            next[c] += 1;
        }
        g.base = v.iter().zip(orig).map(|(a, b)| (*a - *b).len()).fold(0.0, f64::fmax);
        g.drift = g.base;
        g
    }

    /// The cell along one axis, clamped to the grid.
    fn coord(&self, x: f64, axis: usize) -> usize {
        let lo = [self.min.x, self.min.y, self.min.z][axis];
        (((x - lo) / self.cell).fmax(0.0) as usize).min(self.dims[axis] - 1)
    }

    fn index(&self, c: [usize; 3]) -> usize {
        (c[2] * self.dims[1] + c[1]) * self.dims[0] + c[0]
    }

    /// Too far out of date to be worth searching: vertices moved half a cell, or many were added.
    fn stale(&self, n: usize) -> bool {
        self.drift > self.base + 0.5 * self.cell || n > self.at.len() + self.at.len() / 8 + 64
    }
}

impl Surf {
    fn new(mesh: &PolyMesh, tri: bool, mask: Option<&[f64]>) -> Surf {
        let mut faces: Vec<SmallVec<[usize; 4]>> = Vec::with_capacity(mesh.faces.len() * if tri { 2 } else { 1 });
        let mut fsrc = Vec::with_capacity(faces.capacity());
        for (fi, f) in mesh.faces.iter().enumerate() {
            if tri && f.verts.len() > 3 {
                for t in mesh.triangulate_face(fi) {
                    faces.push(SmallVec::from_slice(&t));
                    fsrc.push(fi);
                }
            } else {
                faces.push(f.verts.clone());
                fsrc.push(fi);
            }
        }
        let n = mesh.verts.len();
        let mut vf: Vec<SmallVec<[usize; 8]>> = vec![SmallVec::new(); n];
        for (fi, f) in faces.iter().enumerate() {
            for &v in f {
                vf[v].push(fi);
            }
        }
        let alive = vec![true; faces.len()];
        let mut s = Surf {
            v: mesh.verts.clone(),
            orig: Vec::new(),
            orig_n: Vec::new(),
            mask: mask.map(|m| m.to_vec()).unwrap_or_else(|| vec![1.0; n]),
            faces,
            alive,
            fsrc,
            vf,
            mesh_mode: !tri,
            grid: Grid::none(),
            touched: Vec::new(),
            is_touched: vec![false; n],
            all_touched: true,
        };
        s.snapshot();
        s
    }

    /// Moves vertex `v` by `d`.
    fn shift(&mut self, v: usize, d: Vec3) {
        self.place(v, self.v[v] + d);
    }

    /// Puts vertex `v` at `p`; every single-vertex move goes through here.
    fn place(&mut self, v: usize, p: Vec3) {
        self.v[v] = p;
        if let Some(q) = self.grid.at.get(v) {
            self.grid.drift = self.grid.drift.fmax((p - *q).len());
        }
        if !self.is_touched[v] {
            self.is_touched[v] = true;
            self.touched.push(v);
        }
    }

    /// Replaces every position.
    fn replace(&mut self, v: Vec<Vec3>) {
        self.v = v;
        self.all_touched = true;
        self.grid = Grid::none();
    }

    /// Makes the search grid ready for dabs of radius `r`.
    fn ready(&mut self, r: f64) {
        if self.grid.at.is_empty() || self.grid.stale(self.v.len()) {
            self.grid = Grid::new(&self.v, &self.orig, r);
        }
    }

    /// The current surface as a mesh (positions and live faces; for snapping stroke points).
    fn current(&self) -> PolyMesh {
        let mut m = PolyMesh::new();
        m.verts = self.v.clone();
        for (f, alive) in self.faces.iter().zip(&self.alive) {
            if *alive {
                m.add_face(f.clone(), 0, None);
            }
        }
        m
    }

    /// Starts a stroke: the positions and normals of now become the stroke-start ones.
    fn snapshot(&mut self) {
        if !self.all_touched {
            for &v in &self.touched {
                self.orig[v] = self.v[v];
            }
            // Only the corners of a face with a moved vertex have a new normal.
            let mut round: Vec<usize> = self.touched.iter().flat_map(|&v| self.vf[v].iter()).flat_map(|&f| self.faces[f].iter().copied()).collect();
            round.sort_unstable();
            round.dedup();
            for v in round {
                self.orig_n[v] = if self.mesh_mode { crate::sculpt_boundary::blender_vertex_normal(&self.v, &self.faces, &self.vf[v], v) } else { self.vnormal(v) };
            }
            for v in self.touched.drain(..) {
                self.is_touched[v] = false;
            }
            return;
        }
        self.all_touched = false;
        self.touched.clear();
        self.is_touched = vec![false; self.v.len()];
        self.grid = Grid::none();
        self.orig = self.v.clone();
        self.orig_n = if self.mesh_mode {
            // Blender's vertex normals (corner-angle weighted).
            crate::sculpt_boundary::blender_vertex_normals(&self.v, &self.faces)
        } else {
            (0..self.v.len()).map(|i| self.vnormal(i)).collect()
        };
    }

    /// The vertex normal a brush reads: on a mesh the stroke-start one (Blender does not refresh
    /// normals within a scripted stroke), with dynamic topology the current one.
    fn normal(&self, v: usize) -> Vec3 {
        if self.mesh_mode {
            self.orig_n[v]
        } else {
            self.vnormal(v)
        }
    }

    fn live(&self, v: usize) -> bool {
        !self.vf[v].is_empty()
    }

    fn fnormal_with(&self, f: usize, p: &[Vec3]) -> Vec3 {
        let f = &self.faces[f];
        let k = f.len();
        let mut s = Vec3::ZERO;
        for i in 0..k {
            s += p[f[i]].cross(p[f[(i + 1) % k]]);
        }
        s
    }

    fn vnormal(&self, v: usize) -> Vec3 {
        self.vf[v].iter().fold(Vec3::ZERO, |a, &f| a + self.fnormal_with(f, &self.v)).normalized()
    }

    /// Edge neighbours; on an open boundary only the boundary neighbours (Blender's smoothing).
    fn nbrs(&self, v: usize) -> SmallVec<[usize; 8]> {
        let mut all: SmallVec<[(usize, u8); 8]> = SmallVec::new();
        for &f in &self.vf[v] {
            let q = &self.faces[f];
            let k = q.len();
            let Some(i) = q.iter().position(|&w| w == v) else { continue };
            for u in [q[(i + 1) % k], q[(i + k - 1) % k]] {
                match all.iter_mut().find(|(w, _)| *w == u) {
                    Some(e) => e.1 += 1,
                    None => all.push((u, 1)),
                }
            }
        }
        if all.iter().any(|(_, c)| *c == 1) {
            all.iter().filter(|(_, c)| *c == 1).map(|(u, _)| *u).collect()
        } else {
            all.iter().map(|(u, _)| *u).collect()
        }
    }

    /// On an open boundary: one of its edges has a single face.
    fn on_boundary(&self, v: usize) -> bool {
        let mut all: SmallVec<[(usize, u8); 8]> = SmallVec::new();
        for &f in &self.vf[v] {
            let q = &self.faces[f];
            let k = q.len();
            let Some(i) = q.iter().position(|&w| w == v) else { continue };
            for u in [q[(i + 1) % k], q[(i + k - 1) % k]] {
                match all.iter_mut().find(|(w, _)| *w == u) {
                    Some(e) => e.1 += 1,
                    None => all.push((u, 1)),
                }
            }
        }
        all.iter().any(|(_, c)| *c == 1)
    }

    /// Live vertices within `rad` of `c` (on the stroke-start or current positions), with their
    /// distance.
    fn near(&self, c: Vec3, rad: f64, orig: bool) -> Vec<(usize, f64)> {
        let p = if orig { &self.orig } else { &self.v };
        let r2 = rad * rad;
        let mut out = Vec::new();
        let mut test = |i: usize| {
            let d2 = (p[i] - c).len_sq();
            if d2 < r2 && self.live(i) {
                out.push((i, d2.sqrt()));
            }
        };
        let g = &self.grid;
        if g.at.is_empty() {
            (0..p.len()).for_each(test);
            return out;
        }
        let reach = (rad + g.drift) * (1.0 + 1e-9);
        let lo = [g.coord(c.x - reach, 0), g.coord(c.y - reach, 1), g.coord(c.z - reach, 2)];
        let hi = [g.coord(c.x + reach, 0), g.coord(c.y + reach, 1), g.coord(c.z + reach, 2)];
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                let (a, b) = (g.index([lo[0], y, z]), g.index([hi[0], y, z]));
                for &i in &g.items[g.start[a] as usize..g.start[b + 1] as usize] {
                    test(i as usize);
                }
            }
        }
        // Vertices that topology edits added since.
        (g.at.len()..p.len()).for_each(test);
        out.sort_unstable_by_key(|x| x.0);
        out
    }

    // ---- dynamic topology (triangles only) ----

    fn edge_faces(&self, a: usize, b: usize) -> SmallVec<[usize; 2]> {
        self.vf[a].iter().copied().filter(|&f| self.faces[f].contains(&b)).collect()
    }

    fn add_vert(&mut self, p: Vec3, o: Vec3, on: Vec3, m: f64) -> usize {
        self.v.push(p);
        self.orig.push(o);
        self.orig_n.push(on);
        self.mask.push(m);
        self.vf.push(SmallVec::new());
        self.is_touched.push(true);
        self.all_touched = true;
        self.v.len() - 1
    }

    fn add_face(&mut self, t: [usize; 3], src: usize) -> usize {
        let fi = self.faces.len();
        self.faces.push(SmallVec::from_slice(&t));
        self.alive.push(true);
        self.fsrc.push(src);
        for v in t {
            self.vf[v].push(fi);
        }
        fi
    }

    /// Splits edge (a, b) at its midpoint; returns the new vertex.
    fn split(&mut self, a: usize, b: usize) -> Option<usize> {
        let fs = self.edge_faces(a, b);
        if fs.is_empty() || fs.len() > 2 {
            return None;
        }
        let m = self.add_vert(
            (self.v[a] + self.v[b]) * 0.5,
            (self.orig[a] + self.orig[b]) * 0.5,
            (self.orig_n[a] + self.orig_n[b]).normalized(),
            0.5 * (self.mask[a] + self.mask[b]),
        );
        for f in fs {
            let t = self.faces[f].clone();
            // Rotate so the face reads (x, y, c) with {x, y} = {a, b}.
            let k = (0..3).find(|&k| (t[k] == a && t[(k + 1) % 3] == b) || (t[k] == b && t[(k + 1) % 3] == a))?;
            let (x, y, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            // (x, y, c) -> (x, m, c) + (m, y, c)
            self.faces[f] = SmallVec::from_slice(&[x, m, c]);
            self.vf[y].retain(|g| *g != f);
            self.vf[m].push(f);
            let src = self.fsrc[f];
            self.add_face([m, y, c], src);
        }
        Some(m)
    }

    fn nbr_set(&self, v: usize) -> SmallVec<[usize; 8]> {
        let mut out: SmallVec<[usize; 8]> = SmallVec::new();
        for &f in &self.vf[v] {
            for &u in &self.faces[f] {
                if u != v && !out.contains(&u) {
                    out.push(u);
                }
            }
        }
        out
    }

    /// Collapses edge (a, b) to its midpoint if that keeps the mesh manifold and unfolded.
    fn collapse(&mut self, a: usize, b: usize) -> bool {
        let fs = self.edge_faces(a, b);
        if fs.len() != 2 {
            return false;
        }
        let opp = |f: usize| self.faces[f].iter().copied().find(|&w| w != a && w != b);
        let (Some(c), Some(d)) = (opp(fs[0]), opp(fs[1])) else { return false };
        if c == d {
            return false;
        }
        let (na, nb) = (self.nbr_set(a), self.nbr_set(b));
        let common = na.iter().filter(|u| nb.contains(u)).count();
        if common != 2 || na.len() + nb.len() < 7 || self.nbr_set(c).len() < 4 || self.nbr_set(d).len() < 4 {
            return false;
        }
        // Boundary vertices stay.
        for &v in [a, b].iter() {
            if self.nbrs(v).len() < self.nbr_set(v).len() {
                return false;
            }
        }
        let m = (self.v[a] + self.v[b]) * 0.5;
        for &f in self.vf[a].iter().chain(self.vf[b].iter()) {
            if fs.contains(&f) {
                continue;
            }
            let t = &self.faces[f];
            let old = self.fnormal_with(f, &self.v);
            let q: Vec<Vec3> = t.iter().map(|&w| if w == a || w == b { m } else { self.v[w] }).collect();
            let new = (q[0]).cross(q[1]) + q[1].cross(q[2]) + q[2].cross(q[0]);
            if new.len() <= 1e-12 * old.len().fmax(1e-300) || new.dot(old) <= 0.2 * new.len() * old.len() {
                return false;
            }
        }
        for &f in &fs {
            self.alive[f] = false;
            for &w in self.faces[f].clone().iter() {
                self.vf[w].retain(|g| *g != f);
            }
        }
        let moved: SmallVec<[usize; 8]> = self.vf[b].clone();
        for f in moved {
            for w in self.faces[f].iter_mut() {
                if *w == b {
                    *w = a;
                }
            }
            self.vf[a].push(f);
        }
        self.vf[b].clear();
        self.place(a, m);
        self.orig[a] = (self.orig[a] + self.orig[b]) * 0.5;
        if let Some(q) = self.grid.at.get(a) {
            self.grid.drift = self.grid.drift.fmax((self.orig[a] - *q).len());
        }
        self.orig_n[a] = (self.orig_n[a] + self.orig_n[b]).normalized();
        self.mask[a] = 0.5 * (self.mask[a] + self.mask[b]);
        true
    }

    /// Edges of the live faces around the vertices `verts`, each once.
    fn edges_around(&self, verts: &[usize]) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = Vec::new();
        for &v in verts {
            for &f in &self.vf[v] {
                let t = &self.faces[f];
                let k = t.len();
                for i in 0..k {
                    out.push(edge_key(t[i], t[(i + 1) % k]));
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Live edges that pass within `reach` of `c` (Blender tests the triangles against the brush
    /// sphere, so a long edge through the brush counts even when its ends are far away).
    fn edges_through(&self, c: Vec3, reach: f64) -> Vec<(usize, usize)> {
        let r2 = reach * reach;
        let mut out: Vec<(usize, usize)> = Vec::new();
        for (f, t) in self.faces.iter().enumerate() {
            if !self.alive[f] {
                continue;
            }
            let k = t.len();
            for i in 0..k {
                let e = edge_key(t[i], t[(i + 1) % k]);
                if seg_dist2(c, self.v[e.0], self.v[e.1]) <= r2 {
                    out.push(e);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Dynamic topology around `c`: split edges longer than `detail`, collapse those shorter
    /// than `0.4 * detail` (Blender's thresholds), on edges that pass within `reach`. Returns the
    /// number of splits and collapses. `refine` says which of the two run.
    fn dyntopo(&mut self, c: Vec3, reach: f64, detail: f64, refine: Refine) -> usize {
        // Faces come and go: the next stroke looks at the whole surface again.
        self.all_touched = true;
        let mut edits = 0usize;
        let r2 = reach * reach;
        let inside = |s: &Surf, e: (usize, usize)| seg_dist2(c, s.v[e.0], s.v[e.1]) <= r2;
        let len2 = |s: &Surf, e: (usize, usize)| (s.v[e.0] - s.v[e.1]).len_sq();
        // Split, longest first.
        let hi2 = detail * detail;
        let mut queue: Vec<(f64, (usize, usize))> = if refine.splits() {
            self.edges_through(c, reach).into_iter().map(|e| (len2(self, e), e)).filter(|(l, _)| *l > hi2).collect()
        } else {
            Vec::new()
        };
        let mut budget = 200_000usize;
        while !queue.is_empty() && budget > 0 {
            queue.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut next = Vec::new();
            while let Some((_, (a, b))) = queue.pop() {
                budget = budget.saturating_sub(1);
                if len2(self, (a, b)) <= hi2 || self.edge_faces(a, b).is_empty() {
                    continue;
                }
                if let Some(m) = self.split(a, b) {
                    edits += 1;
                    for e in self.edges_around(&[m]) {
                        if inside(self, e) && len2(self, e) > hi2 {
                            next.push((len2(self, e), e));
                        }
                    }
                }
            }
            queue = next;
        }
        // Collapse, shortest first.
        let lo2 = (0.4 * detail).powi(2);
        let mut short: Vec<(f64, (usize, usize))> = if refine.collapses() {
            self.edges_through(c, reach).into_iter().map(|e| (len2(self, e), e)).filter(|(l, _)| *l < lo2).collect()
        } else {
            Vec::new()
        };
        short.sort_by(|x, y| x.0.total_cmp(&y.0));
        for (_, (a, b)) in short {
            if !self.live(a) || !self.live(b) || len2(self, (a, b)) >= lo2 {
                continue;
            }
            if self.collapse(a, b) {
                edits += 1;
            }
        }
        let mut region: Vec<usize> = self.edges_through(c, reach + detail).into_iter().flat_map(|(a, b)| [a, b]).collect();
        region.sort_unstable();
        region.dedup();
        self.flip_edges(&region);
        edits
    }

    /// Delaunay edge flips among the triangles around `verts`: an edge whose two opposite angles
    /// sum to more than 180 degrees is replaced by the other diagonal, unless the two triangles
    /// meet at a crease (more than 20 degrees), come from different faces, or the flip would fold.
    /// Removes the slivers that splitting next to unsplit triangles leaves.
    fn flip_edges(&mut self, verts: &[usize]) {
        let crease = 20f64.to_radians().fcos();
        for _ in 0..3 {
            let mut flipped = 0;
            for (a, b) in self.edges_around(verts) {
                let fs = self.edge_faces(a, b);
                if fs.len() != 2 || self.faces[fs[0]].len() != 3 || self.faces[fs[1]].len() != 3 || self.fsrc[fs[0]] != self.fsrc[fs[1]] {
                    continue;
                }
                let has = |s: &Surf, f: usize, u: usize, w: usize| {
                    let t = &s.faces[f];
                    (0..3).any(|k| t[k] == u && t[(k + 1) % 3] == w)
                };
                let (f1, f2) = if has(self, fs[0], a, b) { (fs[0], fs[1]) } else { (fs[1], fs[0]) };
                if !has(self, f1, a, b) || !has(self, f2, b, a) {
                    continue;
                }
                let third = |s: &Surf, f: usize| s.faces[f].iter().copied().find(|&w| w != a && w != b);
                let (Some(c), Some(d)) = (third(self, f1), third(self, f2)) else { continue };
                let p = &self.v;
                // Opposite angles summing past 180 degrees <=> cot(c) + cot(d) < 0.
                let cot = |o: usize, u: usize, w: usize| {
                    let (x, y) = (p[u] - p[o], p[w] - p[o]);
                    x.dot(y) / x.cross(y).len().fmax(1e-300)
                };
                if cot(c, a, b) + cot(d, a, b) >= -1e-9 {
                    continue;
                }
                if c == d || self.vf[a].len() <= 3 || self.vf[b].len() <= 3 || self.nbr_set(c).contains(&d) {
                    continue;
                }
                let p = &self.v;
                let tn = |i: usize, j: usize, k: usize| (p[j] - p[i]).cross(p[k] - p[i]);
                let (n1, n2) = (tn(a, b, c), tn(b, a, d));
                if n1.normalized().dot(n2.normalized()) < crease {
                    continue;
                }
                let (m1, m2) = (tn(a, d, c), tn(d, b, c));
                let navg = (n1.normalized() + n2.normalized()).normalized();
                if m1.dot(navg) <= 0.5 * m1.len() || m2.dot(navg) <= 0.5 * m2.len() {
                    continue;
                }
                self.faces[f1] = SmallVec::from_slice(&[a, d, c]);
                self.faces[f2] = SmallVec::from_slice(&[d, b, c]);
                self.vf[b].retain(|g| *g != f1);
                self.vf[d].push(f1);
                self.vf[a].retain(|g| *g != f2);
                self.vf[c].push(f2);
                flipped += 1;
            }
            if flipped == 0 {
                break;
            }
        }
    }
}

/// Squared distance from `p` to the segment `a`-`b`.
fn seg_dist2(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let l2 = ab.len_sq();
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t - p).len_sq()
}

fn mirror(p: Vec3, m: [bool; 3]) -> Vec3 {
    Vec3::new(if m[0] { -p.x } else { p.x }, if m[1] { -p.y } else { p.y }, if m[2] { -p.z } else { p.z })
}

/// Mirror combinations for the symmetry flags (identity first).
fn mirrors(sym: [bool; 3]) -> Vec<[bool; 3]> {
    let mut out = vec![[false; 3]];
    for ax in 0..3 {
        if sym[ax] {
            let mut more = out.clone();
            for m in more.iter_mut() {
                m[ax] = true;
            }
            out.extend(more);
        }
    }
    out
}

/// Resamples a stroke into dab positions `step` apart (keeps the first point; the last when it
/// is not too close to the previous dab), each with its pressure (linear between the points, as
/// Blender's spaced stroke interpolates it).
fn resample(points: &[Vec3], press: &[f64], step: f64) -> Vec<(Vec3, f64)> {
    if points.len() < 2 {
        return points.iter().copied().zip(press.iter().copied()).collect();
    }
    let mut out = vec![(points[0], press[0])];
    let mut carry = 0.0;
    for (w, pw) in points.windows(2).zip(press.windows(2)) {
        let (a, b) = (w[0], w[1]);
        let len = (b - a).len();
        if len <= 0.0 {
            continue;
        }
        let mut s = step - carry;
        while s <= len {
            let t = s / len;
            out.push((a + (b - a) * t, pw[0] + (pw[1] - pw[0]) * t));
            s += step;
        }
        carry = len - (s - step);
    }
    let last = *points.last().expect("a stroke has at least one point");
    if (out.last().expect("a stroke has at least one point").0 - last).len() > 0.5 * step {
        out.push((last, *press.last().expect("a pressure per point")));
    }
    out
}

fn rotate_about(v: Vec3, axis: Vec3, ang: f64) -> Vec3 {
    let (s, c) = ang.fsin_cos();
    v * c + axis.cross(v) * s + axis * (axis.dot(v) * (1.0 - c))
}

/// Blender's area normal and centre around `c` (`calc_area_normal_and_center`): vertices facing
/// the view (`vn`) first, else the others.
fn area(sf: &Surf, c: Vec3, vn: Vec3, nrad: f64, prad: f64, orig: bool) -> (Vec3, Vec3) {
    let mut nos = [Vec3::ZERO; 2];
    let mut cos = [Vec3::ZERO; 2];
    let mut cnt = [0usize; 2];
    for (v, d) in sf.near(c, nrad.fmax(prad), orig) {
        let (p, n) = if orig { (sf.orig[v], sf.orig_n[v]) } else { (sf.v[v], sf.normal(v)) };
        let k = usize::from(vn.dot(n) <= 0.0);
        if d <= prad {
            let q = 1.0 - d / prad;
            let a = (3.0 * q * q - 2.0 * q * q * q).clamp(0.0, 1.0);
            cos[k] += c + (p - c) * (1.0 - a);
            cnt[k] += 1;
        }
        if d <= nrad {
            let q = 1.0 - d / nrad;
            nos[k] += n * (3.0 * q * q - 2.0 * q * q * q).clamp(0.0, 1.0);
        }
    }
    let co = if cnt[0] > 0 {
        cos[0] / cnt[0] as f64
    } else if cnt[1] > 0 {
        cos[1] / cnt[1] as f64
    } else {
        c
    };
    let no = if nos[0].len() > 1e-12 {
        nos[0].normalized()
    } else if nos[1].len() > 1e-12 {
        nos[1].normalized()
    } else {
        vn
    };
    (no, co)
}

/// What a smoothing pass moves the vertices toward and which positions it reads.
#[derive(Clone, Copy)]
enum SmoothFrom<'a> {
    /// The neighbours' average of the current positions, each iteration reading the last.
    Live,
    /// The neighbours' average, every iteration reading the positions the pass started from and
    /// adding its moves. Blender does this in the first pass of a stroke's first step on a mesh:
    /// the mesh shares its positions with the evaluated mesh until that pass's first write copies
    /// them, so the pass keeps reading the old copy; later passes and steps read the current ones.
    Frozen,
    /// Given target positions (the displacement eraser: the multires level's smooth shape).
    Toward(&'a [Vec3]),
}

/// One application of a smoothing pass (Blender's `do_smooth_brush`): every vertex within the
/// radius moves `strength * factor` of the way to the average of its neighbours (or its target),
/// repeated per `iteration_strengths`.
fn smooth_dab(sf: &mut Surf, c: Vec3, r: f64, strength: f64, falloff: Falloff, hard: f64, from: SmoothFrom) {
    let toward = if let SmoothFrom::Toward(t) = from { Some(t) } else { None };
    let start = if matches!(from, SmoothFrom::Frozen) { Some(sf.v.clone()) } else { None };
    for it in iteration_strengths(strength.abs()) {
        if it <= 0.0 {
            continue;
        }
        let live = start.as_ref().map(|s| std::mem::replace(&mut sf.v, s.clone()));
        let near = sf.near(c, r, false);
        let moves: Vec<(usize, Vec3)> = near
            .iter()
            .filter_map(|&(v, d)| {
                let f = sf.mask[v] * falloff.weight(hardness(d / r, hard)) * it;
                if f <= 0.0 {
                    return None;
                }
                let target = match toward {
                    Some(t) => t[v],
                    None => {
                        let nb = sf.nbrs(v);
                        if nb.is_empty() {
                            return None;
                        }
                        nb.iter().fold(Vec3::ZERO, |a, &u| a + sf.v[u]) / nb.len() as f64
                    }
                };
                let d = target - sf.v[v];
                Some((v, if strength < 0.0 { -d * f } else { d * f }))
            })
            .collect();
        if let Some(l) = live {
            sf.v = l;
        }
        for (v, m) in moves {
            sf.shift(v, m);
        }
    }
}

/// A quad's two triangles as Blender splits it.
fn quad_triangles(at: &[Vec3], v: &[usize]) -> [[usize; 3]; 2] {
    let p = |i: usize| at[v[i]];
    let flip = (p(1) - p(0)).cross(p(2) - p(0)).dot((p(3) - p(0)).cross(p(2) - p(0))) > 0.0;
    if flip { [[v[0], v[1], v[3]], [v[1], v[2], v[3]]] } else { [[v[0], v[1], v[2]], [v[0], v[2], v[3]]] }
}

/// The surface that stroke points snap to. It is kept from one stroke to the next: only the
/// triangles round the vertices a stroke moved are put in their new place.
struct Snap {
    bvh: crate::bvh::MovingBvh,
    /// The first triangle of each face; `None` when the tree cannot be kept (a polygon with more
    /// than four sides may be cut up differently once it moves, a triangle without area is left
    /// out of the tree).
    first: Option<Vec<u32>>,
}

impl Snap {
    fn new(m: &PolyMesh) -> Snap {
        let tris = blender_triangles(m);
        let bvh = TriBvh::build(&tris);
        let whole = bvh.len() == tris.faces.len() && m.faces.iter().all(|f| f.verts.len() <= 4);
        let first = whole.then(|| {
            let mut n = 0;
            m.faces
                .iter()
                .map(|f| {
                    let at = n;
                    n += f.verts.len() as u32 - 2;
                    at
                })
                .collect()
        });
        Snap { bvh: crate::bvh::MovingBvh::new(bvh), first }
    }

    /// The same surface after the moves in `sf.touched`, or `None` if it must be made anew.
    fn moved(mut self, sf: &Surf) -> Option<Snap> {
        let first = self.first.as_ref()?;
        // Moving most of a surface costs more than sorting it again.
        if first.len() != sf.faces.len() || sf.touched.len() * 4 > sf.v.len() {
            return None;
        }
        let mut faces: Vec<usize> = sf.touched.iter().flat_map(|&v| sf.vf[v].iter().copied()).collect();
        faces.sort_unstable();
        faces.dedup();
        for f in faces {
            let (v, t0) = (&sf.faces[f], first[f] as usize);
            let q = if v.len() == 4 { quad_triangles(&sf.v, v) } else { [[v[0], v[1], v[2]]; 2] };
            for (k, t) in q.iter().take(v.len() - 2).enumerate() {
                if !self.bvh.set_tri(t0 + k, t.map(|i| sf.v[i])) {
                    return None;
                }
            }
        }
        Some(self)
    }
}

/// The part as Blender's triangles (`corner_tris`): a quad is split along its 0-2 diagonal
/// unless that folds it (`is_quad_flip_v3_first_third_fast`), then along 1-3; other polygons as
/// Marmor triangulates them.
fn blender_triangles(m: &PolyMesh) -> PolyMesh {
    let mut out = PolyMesh::new();
    out.verts = m.verts.clone();
    for (fi, f) in m.faces.iter().enumerate() {
        let v = &f.verts;
        if v.len() == 4 {
            for t in quad_triangles(&m.verts, v) {
                out.add_face(t.to_vec(), 0, None);
            }
        } else {
            for t in m.triangulate_face(fi) {
                out.add_face(t.to_vec(), 0, None);
            }
        }
    }
    out
}

/// Blender's active vertex: of the hit triangle's corners, the one nearest the hit point.
fn active_vert(sf: &Surf, bvh: &TriBvh, hit: Option<&crate::bvh::ClosestPointHit>, p: Vec3) -> usize {
    let Some(h) = hit else {
        return (0..sf.v.len()).min_by(|&a, &b| (sf.v[a] - p).len_sq().total_cmp(&(sf.v[b] - p).len_sq())).unwrap_or(0);
    };
    let tri = &bvh.tris()[h.tri_idx];
    let corners = [tri.v0, tri.v1, tri.v2];
    let face = &sf.faces[h.face_idx];
    let on_tri: SmallVec<[usize; 4]> = face.iter().copied().filter(|&v| corners.contains(&sf.v[v])).collect();
    let cands: &[usize] = if on_tri.is_empty() { face } else { &on_tri };
    cands.iter().copied().min_by(|&a, &b| (sf.v[a] - h.point).len_sq().total_cmp(&(sf.v[b] - h.point).len_sq())).unwrap_or(0)
}

/// One pose-brush stroke (Blender's pose brush is a drag: the chain is built at the stroke
/// start, each stroke point is a step of the drag, and the result is applied to the stroke-start
/// positions; all mirrors in one pass).
#[expect(clippy::too_many_arguments, reason = "one step of a Blender brush port, threading the stroke state as Blender does")]
fn pose_stroke(sf: &mut Surf, o: &SculptOpts, stroke: &[Vec3], p0: Vec3, face: usize, active: usize, face_sets: Option<&[i32]>, s: f64, falloff: Falloff) -> Result<(), String> {
    use crate::sculpt_pose as sp;
    let mut po = o.pose;
    if !o.add {
        po.deform = po.deform.inverted();
    }
    if !(1..=20).contains(&po.segments) {
        return Err(format!("ik_segments must be 1..20 (got {})", po.segments));
    }
    if !(po.offset.is_finite() && (0.0..=2.0).contains(&po.offset)) {
        return Err(format!("offset must be 0..2 brush radii (got {})", po.offset));
    }
    if po.smooth_iterations > 100 {
        return Err(format!("smooth_iterations must be 0..100 (got {})", po.smooth_iterations));
    }
    let roll = if po.deform == sp::PoseDeform::Twist {
        match o.angle {
            Some(a) if a.is_finite() => a.to_radians(),
            _ => {
                return Err("the pose brush's twist needs angle= (degrees; Blender takes it from the horizontal mouse travel, 0.02 rad per pixel times the strength)".into())
            }
        }
    } else {
        0.0
    };
    let adj = sp::Adj::new(sf.v.len(), &sf.faces);
    let zeros: Vec<i32>;
    let fs = match face_sets {
        Some(f) => f,
        None => {
            zeros = vec![0; sf.faces.len()];
            &zeros
        }
    };
    let symm = u8::from(o.symmetry[0]) | (u8::from(o.symmetry[1]) << 1) | (u8::from(o.symmetry[2]) << 2);
    let inp = sp::Input { pos: &sf.orig, adj: &adj, face_sets: fs, location: p0, active_vert: active, active_face: face, radius: o.radius, symm };
    // Every stroke point is one step of Blender's stroke: the drag so far is measured from the
    // stroke start, and the IK chain is re-solved from where the previous step left it.
    let deltas: Vec<Vec3> = stroke.iter().map(|p| *p - stroke[0]).collect();
    // Blender's brush strength includes the symmetry feather at the (anchored) stroke start from
    // the second step on; the first step's drag is zero, so only the later ones use it.
    let s = s * sp::symmetry_feather(stroke[0], o.radius, symm);
    let (out, _) = sp::pose(&inp, &po, &sf.mask, &deltas, s, roll, &|t| falloff.weight(t))?;
    sf.replace(out);
    Ok(())
}

/// One boundary-brush stroke: every stroke point is a step of Blender's drag (the drag measured
/// from the stroke start); the deformation applies to the stroke-start positions.
fn boundary_stroke(sf: &mut Surf, o: &SculptOpts, stroke: &[Vec3], p0: Vec3, active: usize, s: f64, falloff: Falloff) -> Result<(), String> {
    use crate::sculpt_boundary as sb;
    let bo = o.boundary;
    if !(bo.offset.is_finite() && (0.0..=30.0).contains(&bo.offset)) {
        return Err(format!("offset must be 0..30 brush radii (got {})", bo.offset));
    }
    let adj = crate::sculpt_pose::Adj::new(sf.v.len(), &sf.faces);
    let symm = u8::from(o.symmetry[0]) | (u8::from(o.symmetry[1]) << 1) | (u8::from(o.symmetry[2]) << 2);
    let inp = sb::Input { orig: &sf.orig, faces: &sf.faces, adj: &adj, location: p0, active_vert: active, radius: o.radius, symm, mask: &sf.mask, invert: !o.add };
    let deltas: Vec<Vec3> = stroke.iter().map(|p| *p - stroke[0]).collect();
    // Blender's brush strength includes the symmetry feather at the (anchored) stroke start from
    // the second step on (`cache.symmetry` is still 0 when the first step computes it).
    let feathered = s * crate::sculpt_pose::symmetry_feather(stroke[0], o.radius, symm);
    let (out, found) = sb::boundary(&inp, &bo, &deltas, s, feathered, &|t| falloff.weight(t));
    if found == 0 {
        return Err(format!(
            "the boundary brush found no open boundary within the radius {} of the stroke start (it edits the edge of an open surface; a vertex where two boundaries meet is a corner and does not count)",
            o.radius
        ));
    }
    sf.replace(out);
    Ok(())
}

/// One cloth-brush stroke: every stroke point is a step of Blender's cloth simulation (the first
/// only starts it); strength and falloff default to Blender's Essentials brush for the deform type.
fn cloth_stroke(sf: &mut Surf, o: &SculptOpts, stroke: &[Vec3], pressure: &[f64], press: &crate::sculpt_pressure::Pressure, p0: Vec3, n0: Vec3) -> Result<(), String> {
    use crate::sculpt_cloth as scl;
    let co = o.cloth.resolve();
    let num = |name: &str, x: f64, lo: f64, hi: f64| -> Result<(), String> {
        if x.is_finite() && (lo..=hi).contains(&x) {
            Ok(())
        } else {
            Err(format!("{name} must be {lo}..{hi} (got {x})"))
        }
    };
    num("sim_limit", co.sim_limit, 0.1, 10.0)?;
    num("sim_falloff", co.sim_falloff, 0.0, 1.0)?;
    num("mass", co.mass, 0.01, 2.0)?;
    num("damping", co.damping, 0.01, 1.0)?;
    num("softbody", co.softbody, 0.0, 1.0)?;
    let (def_s, sharp) = scl::essentials_strength(co.deform);
    let s = o.strength.unwrap_or(def_s);
    let falloff = o.falloff.unwrap_or(if sharp { Falloff::Sharp } else { Falloff::Smooth });
    let adj = crate::sculpt_pose::Adj::new(sf.v.len(), &sf.faces);
    let symm = u8::from(o.symmetry[0]) | (u8::from(o.symmetry[1]) << 1) | (u8::from(o.symmetry[2]) << 2);
    let inp = scl::Input { orig: &sf.orig, faces: &sf.faces, adj: &adj, radius: o.radius, symm, mask: &sf.mask, invert: !o.add, view: n0 };
    // Per step: the pressure term of the strength and the radius (Blender's cache.radius; the
    // stroke-start radius stays the initial one).
    let steps: Vec<(f64, f64)> = pressure.iter().map(|&p| (press.strength(p), press.radius(o.radius, p, 1.0))).collect();
    let out = scl::cloth(&inp, &co, stroke, &steps, p0, s, &|t| falloff.weight(t));
    sf.replace(out);
    Ok(())
}

/// Applies `strokes` to `mesh`. `smooth_shown` is the multires stack's smooth subdivision at the
/// shown level (for the displacement eraser).
pub fn sculpt(mesh: &PolyMesh, strokes: &[Vec<Vec3>], o: &SculptOpts, smooth_shown: Option<&[Vec3]>, op_id: u32) -> Result<(PolyMesh, SculptReport), String> {
    let brush = o.brush;
    let def = brush.def();
    let r = o.radius;
    if !(r.is_finite() && r > 0.0) {
        return Err(format!("radius must be > 0 (got {r})"));
    }
    let s = o.strength.unwrap_or(def.strength);
    if !(s.is_finite() && (0.0..=1.0).contains(&s)) {
        return Err(format!("strength must be 0..1 (got {s})"));
    }
    let spacing = o.spacing.unwrap_or(def.spacing_pct / 50.0);
    // spacing 0: a dab on every stroke point (Blender's scripted stroke, overlap factor 1).
    if !(spacing == 0.0 || (spacing.is_finite() && (0.01..=4.0).contains(&spacing))) {
        return Err(format!("spacing must be 0.01..4 (a fraction of the radius) or 0 (a dab per stroke point; got {spacing})"));
    }
    let height = o.height.unwrap_or(0.05);
    if !height.is_finite() {
        return Err("height must be a number".into());
    }
    if strokes.is_empty() || strokes.iter().any(|s| s.is_empty()) {
        return Err("needs at least one stroke with at least one point".into());
    }
    let diag = mesh.aabb().size().len();
    let mut dyntopo = match o.dyntopo {
        Some(d) if !(d.is_finite() && d > 0.0) => return Err(format!("dyntopo detail size must be > 0 (got {d})")),
        Some(d) => Some(match o.detail_mode {
            DetailMode::Constant => d,
            DetailMode::Brush => d / 100.0 * r,
            DetailMode::Relative => d / 100.0 * diag,
            DetailMode::Manual => d,
        }),
        None => None,
    };
    if brush == Brush::Simplify && dyntopo.is_none() {
        dyntopo = Some(r / 4.0);
    }
    // Blender: Manual Detail makes no topology edits in strokes, the Simplify brush included;
    // otherwise the Simplify brush always collapses.
    let refine = match (o.detail_mode, brush) {
        (DetailMode::Manual, _) => None,
        (_, Brush::Simplify) => Some(if o.refine == Refine::Subdivide { Refine::SubdivideCollapse } else { o.refine }),
        _ => Some(o.refine),
    };
    if refine.is_none() {
        dyntopo = None;
    }
    let refine = refine.unwrap_or_default();
    if let Some(d) = dyntopo {
        if brush.writes_layer() {
            return Err(format!("dyntopo does not apply to the {} brush (it paints a data layer and leaves the shape alone)", brush.name()));
        }
        if matches!(brush, Brush::ElasticDeform | Brush::Rotate | Brush::Layer | Brush::DisplacementEraser | Brush::DisplacementSmear | Brush::Pose | Brush::Boundary | Brush::Cloth) {
            return Err(format!("dyntopo does not apply to the {} brush (it keeps per-vertex state for the stroke; Blender skips it too)", brush.name()));
        }
        if d < diag / 2000.0 {
            return Err(format!("dyntopo detail size {d} is too small for a part of size {diag:.3} (at least {:.2e})", diag / 2000.0));
        }
        if o.mask.is_some() {
            return Err("dyntopo with sel= is not supported (the mask cannot follow new vertices)".into());
        }
    }
    if brush == Brush::DisplacementEraser && smooth_shown.is_none() {
        return Err("the displacement_eraser brush needs a multires part (it moves toward the smooth subdivision)".into());
    }
    if brush == Brush::DisplacementSmear && smooth_shown.is_none() {
        return Err("the displacement_smear brush needs a multires part (it smears the displacement from the smooth subdivision)".into());
    }
    if let Some(c) = o.color.iter().find(|c| !(c.is_finite() && (0.0..=1.0).contains(*c))) {
        return Err(format!("color components must be 0..1 (got {c})"));
    }
    let am = o.automask;
    if !(am.cavity_factor.is_finite() && am.cavity_factor >= 0.0) {
        return Err(format!("cavity_factor must be >= 0 (got {})", am.cavity_factor));
    }
    // Face sets of the part (for the face-set auto-masks and the draw_face_sets brush).
    let face_sets: Option<Vec<i32>> = at::layer(mesh, sk::FACE_SET).map(|l| at::adapt(mesh, l, at::Domain::Face).iter().map(|x| x.round() as i32).collect());
    if (am.face_sets || am.face_sets_boundary) && face_sets.is_none() {
        return Err("automask face_sets / face_sets_boundary need face sets: add them first with face_set(...) or brush=\"draw_face_sets\"".into());
    }
    let mut paint = LayerPaint::new(mesh, o)?;
    if let Some(m) = &o.mask {
        if m.len() != mesh.verts.len() {
            return Err("mask size does not match the part".into());
        }
    }
    let pv = &o.pressure.values;
    if !pv.is_empty() {
        if pv.len() != strokes.len() || pv.iter().zip(strokes).any(|(p, s)| p.len() != s.len()) {
            return Err("pressure: give one value per stroke point".into());
        }
        if let Some(x) = pv.iter().flatten().find(|x| !(x.is_finite() && (0.0..=1.0).contains(*x))) {
            return Err(format!("pressure must be 0..1 (got {x})"));
        }
    }
    let press = crate::sculpt_pressure::Pressure::new(brush, o.cloth.deform == crate::sculpt_cloth::ClothDeform::Grab, &o.pressure);
    let falloff = o.falloff.unwrap_or(def.falloff);
    let flip = (if o.add { 1.0 } else { -1.0 }) * if def.dir_in { -1.0 } else { 1.0 };
    let ov = if def.atten && spacing > 0.0 { overlap(falloff, spacing) } else { 1.0 };
    let bs = brush.dab_strength(s, ov, flip);
    let hard = def.hardness;
    let weight = |t: f64| falloff.weight(hardness(t, hard));

    let mut sf = Surf::new(mesh, dyntopo.is_some(), o.mask.as_deref());
    if smooth_shown.is_some() {
        // A multires level: Blender sculpts its grids, where normals and positions are live.
        sf.mesh_mode = false;
        sf.snapshot();
    }
    // Longest drag along the surface (for the fold hint): per dab for snake hook.
    let mut max_drag: (f64, f64) = (0.0, 0.0);
    let start = sf.v.clone();
    let base_mask = sf.mask.clone();
    let passes = mirrors(o.symmetry);
    let symm = u8::from(o.symmetry[0]) | (u8::from(o.symmetry[1]) << 1) | (u8::from(o.symmetry[2]) << 2);
    // Blender's Symmetry Feather (on by default): from a stroke's second step on, the strength is
    // divided by how much the mirrored dabs overlap at the brush location (`cache.symmetry` is
    // still 0 when the first step computes it, so the first step is not feathered).
    let feather = |loc: Vec3| crate::sculpt_pose::symmetry_feather(loc, r, symm);
    let mut dabs = 0usize;
    let cavity = am.cavity.map(|inv| cavity_factors(&sf, am.cavity_factor, inv));
    let mut snap: Option<Snap> = None;

    for (si, stroke) in strokes.iter().enumerate() {
        // Stroke points snap to the surface as it is when the stroke starts (Blender raycasts
        // the current surface). They land on Blender's triangles of it (a non-planar quad is split
        // as Blender splits it), where Blender's ray hits them.
        let kept = if sf.all_touched { None } else { snap.take().and_then(|s| s.moved(&sf)) };
        sf.snapshot();
        sf.ready(r);
        let whole = matches!(brush, Brush::Boundary | Brush::Pose);
        let cur = if kept.is_some() && !whole { None } else { Some(if si == 0 { mesh.clone() } else { sf.current() }) };
        let snap = &*snap.insert(match (kept, &cur) {
            (Some(s), _) => s,
            (None, Some(m)) => Snap::new(m),
            (None, None) => unreachable!("a surface is made when none was kept"),
        });
        let bvh = if let (true, Some(m)) = (whole, &cur) { TriBvh::build(m) } else { TriBvh::build(&PolyMesh::new()) };
        let hit = |p: Vec3| snap.bvh.closest_point(p).map(|h| (h.point, h.normal.normalized())).unwrap_or((p, Vec3::Z));
        let (p0, n0) = hit(stroke[0]);
        if am.any() {
            let starts: Vec<Vec3> = passes.iter().map(|m| mirror(p0, *m)).collect();
            let f = automask_factors(&sf, &am, &starts, face_sets.as_deref(), cavity.as_deref());
            for (v, x) in sf.mask.iter_mut().enumerate() {
                *x = base_mask.get(v).copied().unwrap_or(1.0) * f[v];
            }
        }
        if let Some(id) = paint.next_set.as_mut() {
            // Each stroke draws a new face set unless one is given.
            if o.face_set.is_none() && si > 0 {
                *id += 1;
            }
        }
        // Pen pressure per stroke point; the grab tools keep the first step's.
        let sp = press.of_stroke(si, stroke.len());
        if brush == Brush::Cloth {
            cloth_stroke(&mut sf, o, stroke, &sp, &press, p0, n0)?;
            dabs += 1;
            continue;
        }
        if brush == Brush::Boundary {
            let hit0 = bvh.closest_point(stroke[0]);
            let active = active_vert(&sf, &bvh, hit0.as_ref(), p0);
            boundary_stroke(&mut sf, o, stroke, p0, active, s, falloff)?;
            dabs += 1;
            continue;
        }
        if brush == Brush::Pose {
            let hit0 = bvh.closest_point(stroke[0]);
            let face = hit0.as_ref().map(|h| h.face_idx).unwrap_or(0);
            let active = active_vert(&sf, &bvh, hit0.as_ref(), p0);
            pose_stroke(&mut sf, o, stroke, p0, face, active, face_sets.as_deref(), s, falloff)?;
            dabs += 1;
            continue;
        }
        if let (true, Some(dt)) = (brush.drags(), dyntopo) {
            // Grab and thumb with dynamic topology: the drag in steps of half the detail size,
            // refining the stretched surface before each step.
            let delta = *stroke.last().expect("a stroke has at least one point") - stroke[0];
            let (an0, _) = area(&sf, p0, n0, r * def.normal_rf, r * def.normal_rf, true);
            let bs = if stroke.len() > 1 { bs * feather(stroke[0]) } else { bs } * press.strength(sp[0]);
            let mut moves: Vec<(Vec3, Vec3)> = Vec::new();
            for m in &passes {
                let (c, d, an) = (mirror(p0, *m), mirror(delta, *m), mirror(an0, *m));
                let d = if brush == Brush::Thumb { d - an * d.dot(an) } else { d };
                moves.push((c, d));
            }
            let reach = moves.iter().map(|(_, d)| d.len() * bs).fold(0.0, f64::fmax);
            let along = ((delta - an0 * delta.dot(an0)).len() * bs, -delta.dot(an0) * bs);
            max_drag = (max_drag.0.fmax(along.0), max_drag.1.fmax(along.1));
            let n = ((reach / (0.5 * dt)).ceil() as usize).clamp(1, 400);
            for k in 0..=n {
                for &(c, d) in &moves {
                    let done = d * (bs * k as f64 / n as f64);
                    let _ = sf.dyntopo(c + done * 0.5, r + done.len() * 0.5, dt, refine);
                    if k == n {
                        continue;
                    }
                    for (v, dist) in sf.near(c, r, true) {
                        let f = sf.mask[v] * weight(dist / r);
                        sf.shift(v, d * (bs * f / n as f64));
                    }
                }
            }
            if let Some(e) = fold_error(&sf, brush, r, dyntopo, along, max_slope(&weight)) {
                return Err(e);
            }
            dabs += 1;
            continue;
        }
        if brush.drags() {
            // Restore-type brushes: the whole drag at once, from the stroke-start mesh.
            let delta = *stroke.last().expect("a stroke has at least one point") - stroke[0];
            // Every mirrored pass applies (Blender's), with the feather at the anchored start.
            let fe = if stroke.len() > 1 { feather(stroke[0]) } else { 1.0 };
            let pf = press.strength(sp[0]);
            let bs = bs * fe * pf;
            let (an0, _) = area(&sf, p0, n0, r * def.normal_rf, r * def.normal_rf, true);
            for m in &passes {
                let (c, d, an) = (mirror(p0, *m), mirror(delta, *m), mirror(an0, *m));
                match brush {
                    Brush::Grab | Brush::Thumb => {
                        let d = if brush == Brush::Thumb { d - an * d.dot(an) } else { d };
                        for (v, dist) in sf.near(c, r, true) {
                            let f = sf.mask[v] * weight(dist / r);
                            sf.shift(v, d * (bs * f));
                        }
                    }
                    Brush::ElasticDeform => {
                        // Kelvinlet grab, tri-scale (Blender's default), Poisson ratio 0.4.
                        let nu = 0.4;
                        let a = 1.0 / (4.0 * std::f64::consts::PI);
                        let b = a / (4.0 * (1.0 - nu));
                        let cc = 2.0 * (3.0 * a - 2.0 * b);
                        let rs = [r, 2.0 * r, 4.0 * r];
                        let w = [1.0, -((rs[2] * rs[2] - rs[0] * rs[0]) / (rs[2] * rs[2] - rs[1] * rs[1])), (rs[1] * rs[1] - rs[0] * rs[0]) / (rs[2] * rs[2] - rs[1] * rs[1])];
                        let den: f64 = (0..3).map(|i| w[i] / rs[i]).sum();
                        for v in 0..sf.v.len() {
                            if !sf.live(v) {
                                continue;
                            }
                            let rad = (sf.orig[v] - c).len();
                            let mut u = 0.0;
                            for i in 0..3 {
                                let re = (rad * rad + rs[i] * rs[i]).sqrt();
                                let k = (a - b) / re + b * rad * rad / (re * re * re) + a * rs[i] * rs[i] / (2.0 * re * re * re);
                                u += w[i] * k;
                            }
                            let fade = u * cc / den;
                            sf.shift(v, d * (fade * bs * 20.0 * sf.mask[v]));
                        }
                    }
                    Brush::Rotate => {
                        let ang = o.angle.unwrap_or(90.0 * s).to_radians() * fe * pf * if o.add { 1.0 } else { -1.0 };
                        let ang = if m.iter().filter(|x| **x).count() % 2 == 1 { -ang } else { ang };
                        for (v, dist) in sf.near(c, r, true) {
                            let f = sf.mask[v] * weight(dist / r);
                            let base = sf.v[v] - sf.orig[v];
                            sf.place(v, c + rotate_about(sf.orig[v] - c, an, ang * f) + base);
                        }
                    }
                    _ => unreachable!(),
                }
            }
            if matches!(brush, Brush::Grab | Brush::Thumb) {
                let along = ((delta - an0 * delta.dot(an0)).len() * bs, -delta.dot(an0) * bs);
                max_drag = (max_drag.0.fmax(along.0), max_drag.1.fmax(along.1));
                if let Some(e) = fold_error(&sf, brush, r, dyntopo, along, max_slope(&weight)) {
                    return Err(e);
                }
            }
            dabs += 1;
            continue;
        }

        // Dab centres along the stroke (snake hook follows the raw points after the first).
        let pts: Vec<Vec3> = if brush == Brush::SnakeHook {
            let mut p = stroke.clone();
            p[0] = p0;
            p
        } else {
            stroke.iter().map(|p| hit(*p).0).collect()
        };
        let centres = if spacing == 0.0 { pts.iter().copied().zip(sp.iter().copied()).collect() } else { resample(&pts, &sp, spacing * r) };
        if (brush.needs_direction() || brush == Brush::SnakeHook) && centres.len() < 2 {
            return Err(format!(
                "the {} brush follows the stroke direction, so it needs a stroke of at least two points at least spacing * radius ({:.4}) apart",
                brush.name(),
                spacing * r
            ));
        }
        // Every mirror pass applies, as in Blender (a dab on the mirror plane twice; from the
        // second dab on the feather halves each).
        let stroke_passes = &passes;
        let mut layer: Vec<f64> = vec![0.0; sf.v.len()];
        let mut stab = crate::sculpt_pressure::Stabilizer::default();
        for (i, &(c0, p)) in centres.iter().enumerate() {
            let gd0 = if i == 0 { Vec3::ZERO } else { c0 - centres[i - 1].0 };
            // Pressure: Clay Thumb's stabilized pressure, the dab's radius, strength, hardness,
            // plane offset, area radius and auto-smooth.
            let stabilized = if brush == Brush::ClayThumb { stab.step(i == 0, p) } else { 1.0 };
            let r = press.radius(r, p, stabilized);
            if r <= 0.0 {
                dabs += 1;
                continue;
            }
            let bs = bs * press.strength(p) * stabilized;
            let bs = if i == 0 { bs } else { bs * crate::sculpt_pose::symmetry_feather(c0, r, symm) };
            let hard = press.hardness(hard, p);
            let weight = |t: f64| falloff.weight(hardness(t, hard));
            let def = Def { plane_offset: press.plane_offset(def.plane_offset, p), ..def };
            let autosmooth = press.autosmooth(def.autosmooth, p);
            let detail = match (dyntopo, o.detail_mode) {
                (Some(d), DetailMode::Brush) => Some(d * r / o.radius),
                (d, _) => d,
            };
            if brush == Brush::SnakeHook {
                max_drag.0 = max_drag.0.fmax(gd0.len() * bs);
            }
            let vn0 = if brush == Brush::SnakeHook { n0 } else { hit(c0).1 };
            let mut main: Option<(Vec3, Vec3)> = None;
            sf.ready(r);
            for m in stroke_passes {
                let (c, gd, vn) = (mirror(c0, *m), mirror(gd0, *m), mirror(vn0, *m));
                if let Some(d) = detail {
                    let _ = sf.dyntopo(c, r, d, refine);
                    if sf.v.len() > layer.len() {
                        layer.resize(sf.v.len(), 0.0);
                    }
                }
                if brush == Brush::Simplify {
                    smooth_dab(&mut sf, c, r, def.autosmooth, falloff, hard, SmoothFrom::Live);
                    continue;
                }
                let skip = brush.needs_direction() && gd.len() <= 1e-12;
                let prad = r * if matches!(brush, Brush::Flatten | Brush::Fill | Brush::Scrape) { press.area_radius(def.area_rf, p) } else { def.normal_rf };
                let (an, ac) = match main {
                    Some((n, co)) => (mirror(n, *m), mirror(co, *m)),
                    None => {
                        let x = area(&sf, c, vn, r * def.normal_rf, prad, def.orig_area);
                        main = Some(x);
                        x
                    }
                };
                if skip {
                    continue;
                }
                if brush.writes_layer() {
                    paint.dab(&sf, brush, c, gd, r, bs, &weight);
                    continue;
                }
                if brush == Brush::DisplacementSmear {
                    if let Some(limit) = smooth_shown {
                        smear_displacement(&mut sf, limit, c, gd, r, bs, &weight);
                    }
                    continue;
                }
                // Blender's first pass of a stroke's first step on a mesh reads the stroke-start
                // positions in all its smoothing iterations (see `smooth_dab`).
                let frozen = i == 0 && sf.mesh_mode && std::ptr::eq(m, &stroke_passes[0]);
                dab(&mut sf, brush, &DabCtx { c, gd, an, ac, r, bs, flip, s, falloff, hard, def, height, plane_angle: o.plane_angle, frozen }, &mut layer, smooth_shown);
                if autosmooth > 0.0 {
                    smooth_dab(&mut sf, c, r, autosmooth, falloff, hard, SmoothFrom::Live);
                }
            }
            dabs += 1;
        }
    }

    // Result.
    let tri = dyntopo.is_some();
    let mut out = if tri {
        tri_mesh(mesh, &sf, op_id)
    } else {
        let mut m = mesh.clone();
        m.verts = sf.v.clone();
        m
    };
    if !out.surface {
        out.ensure_outward_winding();
    }
    let (moved, max_move) = if tri {
        (out.verts.len(), 0.0)
    } else {
        let d: Vec<f64> = out.verts.iter().zip(&start).map(|(a, b)| (*a - *b).len()).collect();
        (d.iter().filter(|x| **x > 0.0).count(), d.iter().cloned().fold(0.0, f64::fmax))
    };
    let painted = paint.write(&mut out)?;
    crate::element_ops::check_valid("sculpt", &out).map_err(|e| format!("{e} ({})", fold_hint(brush, r, dyntopo, max_drag, max_slope(&weight))))?;
    let rep = SculptReport { dabs, moved, max_move, faces_before: mesh.faces.len(), faces_after: out.faces.len(), painted };
    Ok((out, rep))
}

/// The live triangles of a dynamic-topology surface as a mesh; each keeps the tags and material
/// of the face it came from.
fn tri_mesh(mesh: &PolyMesh, sf: &Surf, op_id: u32) -> PolyMesh {
    let mut m = PolyMesh::new();
    m.materials = mesh.materials.clone();
    m.surface = mesh.surface;
    m.smooth_angle_deg = mesh.smooth_angle_deg;
    m.weighted_normals = mesh.weighted_normals;
    let mut map = vec![usize::MAX; sf.v.len()];
    for (fi, f) in sf.faces.iter().enumerate() {
        if !sf.alive[fi] {
            continue;
        }
        let mut vs: SmallVec<[usize; 4]> = SmallVec::new();
        for &v in f {
            if map[v] == usize::MAX {
                map[v] = m.verts.len();
                m.verts.push(sf.v[v]);
            }
            vs.push(map[v]);
        }
        let src = &mesh.faces[sf.fsrc[fi]];
        m.faces.push(Face { verts: vs, lineage: src.lineage, tags: src.tags.clone(), op_id, mat_id: src.mat_id, uvs: Vec::new() });
    }
    m
}

/// What [`detail_flood_fill`] did.
#[derive(Debug, Clone, Default)]
pub struct FloodReport {
    pub passes: usize,
    pub faces_before: usize,
    pub faces_after: usize,
    /// Splits and collapses over all passes.
    pub edits: usize,
}

/// Blender's Detail Flood Fill (`SCULPT_OT_detail_flood_fill`, `sculpt_detail.cc`): dynamic
/// topology over the whole part at once. Every edge longer than `detail` is split and every edge
/// shorter than 0.4 of it collapsed (Blender's `EDGE_LENGTH_MIN_FACTOR`), pass after pass until a
/// pass changes nothing, as Blender repeats `bmesh_update_topology` with Collapse | Subdivide and
/// the brush sphere around the whole part. `detail` is Blender's `1 / constant_detail_resolution`
/// (a part has no object scale). The result is triangles; faces keep their tags and material.
pub fn detail_flood_fill(mesh: &PolyMesh, detail: f64, op_id: u32) -> Result<(PolyMesh, FloodReport), String> {
    if !(detail.is_finite() && detail > 0.0) {
        return Err(format!("detail size must be > 0 (got {detail})"));
    }
    let bb = mesh.aabb();
    let diag = bb.size().len();
    if detail < diag / 2000.0 {
        return Err(format!("detail size {detail} is too small for a part of size {diag:.3} (at least {:.2e})", diag / 2000.0));
    }
    // About 0.14 detail^2 of surface per triangle (Blender's result on a cube).
    let area: f64 = (0..mesh.faces.len()).map(|f| mesh.face_area(f)).sum();
    let est = area / (0.14 * detail * detail);
    if est > 4.0e6 {
        return Err(format!("detail size {detail} would make about {:.1} million triangles on this part (limit 4 million); use a larger detail size", est / 1e6));
    }
    let mut sf = Surf::new(mesh, true, None);
    let c = (bb.min + bb.max) * 0.5;
    let reach = diag.fmax(detail);
    let mut rep = FloodReport { faces_before: mesh.faces.len(), ..Default::default() };
    while rep.passes < 64 {
        rep.passes += 1;
        // Blender's flood fill always subdivides and collapses, whatever the refine method.
        let n = sf.dyntopo(c, reach, detail, Refine::SubdivideCollapse);
        rep.edits += n;
        if n == 0 {
            break;
        }
    }
    let mut out = tri_mesh(mesh, &sf, op_id);
    if !out.surface {
        out.ensure_outward_winding();
    }
    crate::element_ops::check_valid("detail_flood_fill", &out)?;
    rep.faces_after = out.faces.len();
    Ok((out, rep))
}

struct DabCtx {
    c: Vec3,
    gd: Vec3,
    an: Vec3,
    ac: Vec3,
    r: f64,
    bs: f64,
    flip: f64,
    s: f64,
    falloff: Falloff,
    hard: f64,
    def: Def,
    height: f64,
    plane_angle: f64,
    /// First pass of a stroke's first step on a mesh (see `smooth_dab`).
    frozen: bool,
}

/// One dab of a per-dab brush.
fn dab(sf: &mut Surf, brush: Brush, x: &DabCtx, layer: &mut [f64], smooth_shown: Option<&[Vec3]>) {
    let DabCtx { c, gd, an, ac, r, bs, flip, s, falloff, hard, def, height, plane_angle, frozen } = *x;
    let w = |t: f64| falloff.weight(hardness(t, hard));
    match brush {
        Brush::Smooth => smooth_dab(sf, c, r, bs, falloff, hard, if frozen { SmoothFrom::Frozen } else { SmoothFrom::Live }),
        Brush::DisplacementEraser => smooth_dab(sf, c, r, bs, falloff, hard, smooth_shown.map_or(SmoothFrom::Live, SmoothFrom::Toward)),
        Brush::ClayStrips => {
            // Square-tip strip below a plane just above the surface (Blender's clay strips).
            let pc = ac + an * (r * def.plane_offset * flip.signum());
            let xa = an.cross(gd).normalized();
            let ya = an.cross(xa).normalized();
            let za = if flip > 0.0 { -an } else { an };
            let offset = an * (bs * r);
            for (v, _) in sf.near(c, r * 3f64.sqrt() * 1.5, false) {
                let q = (sf.v[v] - pc) / r;
                let (lx, ly, lz) = (q.dot(xa), q.dot(ya), q.dot(za));
                let zf = (lz * (1.0 - lz)).fmax(0.0);
                if zf <= 0.0 {
                    continue;
                }
                let d = cube_dist(lx, ly, def.tip_round);
                if d >= 1.0 {
                    continue;
                }
                let f = sf.mask[v] * zf * w(d);
                sf.shift(v, offset * f);
            }
        }
        Brush::Flatten | Brush::Fill | Brush::Scrape => {
            let (mut h, mut dp) = match brush {
                Brush::Flatten => (1.0, 1.0),
                Brush::Fill => (0.0, 1.0),
                _ => (1.0, 0.0),
            };
            let mut strength = bs;
            if flip < 0.0 {
                if brush == Brush::Flatten {
                    strength = -strength;
                } else {
                    std::mem::swap(&mut h, &mut dp);
                }
            }
            let center = ac + an * (r * def.plane_offset * flip.signum());
            let xa = an.cross(gd).normalized();
            let ya = an.cross(xa).normalized();
            let span = r * (1.0f64).fmax(h).fmax(dp) * 1.5;
            for (v, _) in sf.near(center, span, false) {
                let q = (sf.v[v] - center) / r;
                let (lx, ly, lz) = (q.dot(xa), q.dot(ya), q.dot(an));
                let dist = if lz >= 0.0 {
                    if h != 0.0 {
                        (lx * lx + ly * ly + (lz / h).powi(2)).sqrt()
                    } else {
                        1.0
                    }
                } else if dp != 0.0 {
                    (lx * lx + ly * ly + (lz / dp).powi(2)).sqrt()
                } else {
                    1.0
                };
                if dist >= 1.0 {
                    continue;
                }
                let mut f = sf.mask[v] * w(dist);
                if lz > 0.0 && h != 0.0 && h != 1.0 {
                    f *= h;
                }
                if lz < 0.0 && dp != 0.0 && dp != 1.0 {
                    f *= dp;
                }
                sf.shift(v, an * (-r * strength * f * lz));
            }
        }
        Brush::Pinch => {
            let xa = an.cross(gd).normalized();
            for (v, d) in sf.near(c, r, false) {
                let f = sf.mask[v] * w(d / r) * bs;
                let to = c - sf.v[v];
                sf.shift(v, (xa * to.dot(xa) + an * to.dot(an)) * f);
            }
        }
        Brush::Nudge => {
            let offset = an.cross(gd).cross(an) * bs;
            for (v, d) in sf.near(c, r, false) {
                sf.shift(v, offset * (sf.mask[v] * w(d / r)));
            }
        }
        Brush::SnakeHook => {
            for (v, d) in sf.near(c - gd, r, false) {
                sf.shift(v, gd * (bs * sf.mask[v] * w(d / r)));
            }
        }
        Brush::Layer => {
            for (v, d) in sf.near(c, r, true) {
                let f = sf.mask[v] * w(d / r);
                if f <= 0.0 {
                    continue;
                }
                let l = &mut layer[v];
                *l = (*l + f * bs * (1.05 - l.abs())).clamp(-1.0, 1.0);
                let target = sf.orig[v] + sf.orig_n[v] * (height * *l);
                let step = (target - sf.v[v]) * f;
                sf.shift(v, step);
            }
        }
        _ => {
            let orig = def.orig_dist;
            let offset = an * (r * bs);
            let pinch = if matches!(brush, Brush::Crease | Brush::Blob) {
                let cp = 0.5f64;
                let k = if s > 0.0 { bs.abs() * cp * cp / (s * s) } else { 0.0 };
                if brush == Brush::Blob {
                    -k
                } else {
                    k
                }
            } else {
                0.0
            };
            let near = sf.near(c, r, orig);
            let normals: Vec<Vec3> = if matches!(brush, Brush::Inflate | Brush::SlideRelax) { near.iter().map(|&(v, _)| sf.normal(v)).collect() } else { Vec::new() };
            let avgs: Vec<Vec3> = if brush == Brush::SlideRelax {
                near.iter().map(|&(v, _)| {
                    let nb = sf.nbrs(v);
                    if nb.is_empty() {
                        sf.v[v]
                    } else {
                        nb.iter().fold(Vec3::ZERO, |a, &u| a + sf.v[u]) / nb.len() as f64
                    }
                }).collect()
            } else {
                Vec::new()
            };
            for (k, &(v, d)) in near.iter().enumerate() {
                let f = sf.mask[v] * w(d / r);
                if f <= 0.0 {
                    continue;
                }
                let p = sf.v[v];
                let t = match brush {
                    Brush::Draw | Brush::DrawSharp => offset * f,
                    Brush::Inflate => normals[k] * (r * bs * f),
                    Brush::Crease | Brush::Blob => {
                        let to = (c - p) * (f * pinch);
                        to - an * to.dot(an) + offset * f
                    }
                    Brush::Clay => {
                        let plane = c + an * (r * def.plane_offset * flip.signum());
                        let side = (p - plane).dot(an);
                        an * (-side * bs.abs() * f)
                    }
                    Brush::ClayThumb => {
                        // The plane leans 15 degrees into the stroke, pushing clay ahead.
                        let t = if gd.len() > 1e-12 { (gd - an * gd.dot(an)).normalized() } else { Vec3::ZERO };
                        let lean = 15f64.to_radians();
                        let pn = (an * lean.fcos() - t * lean.fsin()).normalized();
                        let pc = ac + an * (r * 0.25 * flip);
                        let h = (p - pc).dot(pn) * flip;
                        if h < 0.0 {
                            pn * (-(p - pc).dot(pn) * (bs.abs() * f).fmin(1.0))
                        } else {
                            Vec3::ZERO
                        }
                    }
                    Brush::MultiplaneScrape => {
                        let tt = if gd.len() > 1e-12 { (gd - an * gd.dot(an)).normalized() } else { Vec3::ZERO };
                        let b = an.cross(tt);
                        let half = (plane_angle * 0.5).to_radians();
                        let side = if (p - ac).dot(b) >= 0.0 { 1.0 } else { -1.0 };
                        let sg = flip.signum();
                        let pn = (an * half.fcos() + b * (side * sg * half.fsin())).normalized();
                        let h = (p - ac).dot(pn) * sg;
                        if h > 0.0 {
                            pn * (-(p - ac).dot(pn) * (bs.abs() * f).fmin(1.0))
                        } else {
                            Vec3::ZERO
                        }
                    }
                    Brush::SlideRelax => {
                        let d = avgs[k] - p;
                        let n = normals[k];
                        (d - n * d.dot(n)) * (bs * f).fmin(1.0)
                    }
                    _ => Vec3::ZERO,
                };
                sf.shift(v, t);
            }
        }
    }
}

/// The data layer a layer brush (mask, draw_face_sets, paint, smear) writes, held per element
/// during the strokes.
struct LayerPaint {
    brush: Brush,
    /// Mask per vertex (mask brush).
    mask: Vec<f64>,
    /// Face set per face (draw_face_sets brush).
    sets: Vec<i32>,
    /// The face set the current stroke draws.
    next_set: Option<i32>,
    /// Colour layer name, its domain, and the colour per element (paint and smear).
    color_name: String,
    corner: bool,
    colors: Vec<[f64; 4]>,
    /// Corners of each vertex (corner-domain colour layers).
    vcorners: Vec<SmallVec<[usize; 6]>>,
    color: [f64; 4],
    changed: Vec<bool>,
}

/// Name of the colour layer the paint and smear brushes write: `layer=`, else the active colour
/// layer, else a new layer `Color` (Blender's default name).
pub fn paint_layer_name(mesh: &PolyMesh, layer: Option<&str>) -> String {
    match layer {
        Some(n) => n.to_string(),
        None => sk::active_color(mesh).map(|l| l.name.clone()).unwrap_or_else(|| "Color".to_string()),
    }
}

impl LayerPaint {
    fn new(mesh: &PolyMesh, o: &SculptOpts) -> Result<LayerPaint, String> {
        let mut lp = LayerPaint {
            brush: o.brush,
            mask: Vec::new(),
            sets: Vec::new(),
            next_set: None,
            color_name: String::new(),
            corner: false,
            colors: Vec::new(),
            vcorners: Vec::new(),
            color: o.color,
            changed: Vec::new(),
        };
        match o.brush {
            Brush::Mask => {
                lp.mask = at::point_weights(mesh, sk::SCULPT_MASK).unwrap_or_else(|| vec![0.0; mesh.verts.len()]);
                lp.changed = vec![false; mesh.verts.len()];
            }
            Brush::DrawFaceSets => {
                lp.sets = match at::layer(mesh, sk::FACE_SET) {
                    Some(l) => at::adapt(mesh, l, at::Domain::Face).iter().map(|x| x.round() as i32).collect(),
                    None => vec![0; mesh.faces.len()],
                };
                if let Some(id) = o.face_set {
                    if id < 0 {
                        return Err(format!("face_set must be a whole number >= 0 (got {id})"));
                    }
                }
                lp.next_set = Some(o.face_set.unwrap_or_else(|| lp.sets.iter().copied().max().unwrap_or(0).max(0) + 1));
                lp.changed = vec![false; mesh.faces.len()];
            }
            Brush::Paint | Brush::Smear => {
                lp.color_name = paint_layer_name(mesh, o.layer.as_deref());
                at::check_name(&lp.color_name)?;
                match at::layer(mesh, &lp.color_name) {
                    Some(l) if l.ty != at::AttrType::Color => {
                        return Err(format!("attribute '{}' is a {} {} layer, not a colour layer", l.name, l.domain.name(), l.ty.name()));
                    }
                    Some(l) => {
                        lp.corner = l.domain == at::Domain::Corner;
                        if !matches!(l.domain, at::Domain::Point | at::Domain::Corner) {
                            return Err(format!("colour layer '{}' is on the {} domain; paint needs point or corner colours", l.name, l.domain.name()));
                        }
                        lp.colors = (0..l.len()).map(|i| {
                            let c = l.get(i);
                            [c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64]
                        }).collect();
                    }
                    // A new colour layer starts white, as vcolor's.
                    None => lp.colors = vec![[1.0; 4]; mesh.verts.len()],
                }
                if lp.corner {
                    if o.brush == Brush::Smear {
                        return Err(format!("the smear brush works on point colours; '{}' is a corner layer", lp.color_name));
                    }
                    lp.vcorners = vec![SmallVec::new(); mesh.verts.len()];
                    let mut k = 0;
                    for f in &mesh.faces {
                        for &v in &f.verts {
                            lp.vcorners[v].push(k);
                            k += 1;
                        }
                    }
                }
                lp.changed = vec![false; lp.colors.len()];
            }
            _ => {}
        }
        Ok(lp)
    }

    /// One dab of a layer brush at `c` (stroke step `gd`, per-dab strength `bs`).
    #[expect(clippy::too_many_arguments, reason = "the dab context of the sculpt loop")]
    fn dab(&mut self, sf: &Surf, brush: Brush, c: Vec3, gd: Vec3, r: f64, bs: f64, weight: &impl Fn(f64) -> f64) {
        match brush {
            Brush::Mask => {
                // Blender: mask += fade * strength, clamped to 0..1 (Subtract lowers it).
                for (v, d) in sf.near(c, r, false) {
                    let f = sf.mask[v] * weight(d / r);
                    if f > 0.0 {
                        self.mask[v] = (self.mask[v] + f * bs).clamp(0.0, 1.0);
                        self.changed[v] = true;
                    }
                }
            }
            Brush::DrawFaceSets => {
                // Blender: faces whose centre gets a fade (falloff times strength) above 0.05 take
                // the stroke's set.
                let id = self.next_set.unwrap_or(1);
                for (fi, f) in sf.faces.iter().enumerate() {
                    if !sf.alive[fi] || f.is_empty() {
                        continue;
                    }
                    let centre = f.iter().fold(Vec3::ZERO, |a, &v| a + sf.v[v]) / f.len() as f64;
                    let d = (centre - c).len();
                    if d >= r {
                        continue;
                    }
                    let m = f.iter().map(|&v| sf.mask[v]).sum::<f64>() / f.len() as f64;
                    if m * weight(d / r) * bs > 0.05 {
                        let src = sf.fsrc[fi];
                        if self.sets[src] != id {
                            self.sets[src] = id;
                            self.changed[src] = true;
                        }
                    }
                }
            }
            Brush::Paint => {
                let col = self.color;
                for (v, d) in sf.near(c, r, false) {
                    let f = (sf.mask[v] * weight(d / r) * bs).fmin(1.0);
                    if f <= 0.0 {
                        continue;
                    }
                    let elems: SmallVec<[usize; 6]> = if self.corner { self.vcorners[v].clone() } else { SmallVec::from_slice(&[v]) };
                    for e in elems {
                        let x = &mut self.colors[e];
                        for k in 0..4 {
                            x[k] += (col[k] - x[k]) * f;
                        }
                        self.changed[e] = true;
                    }
                }
            }
            Brush::Smear => {
                // Each vertex blends toward the colours of the neighbours behind it along the
                // stroke (Blender's smear: colour dragged along the stroke).
                let dir = gd.normalized();
                let near = sf.near(c, r, false);
                let prev: Vec<[f64; 4]> = near.iter().map(|&(v, _)| self.colors[v]).collect();
                let mut new: Vec<(usize, [f64; 4])> = Vec::with_capacity(near.len());
                for (k, &(v, d)) in near.iter().enumerate() {
                    let f = (sf.mask[v] * weight(d / r) * bs).fmin(1.0);
                    if f <= 0.0 {
                        continue;
                    }
                    let mut acc = [0.0; 4];
                    let mut ws = 0.0;
                    for u in sf.nbr_set(v) {
                        let e = (sf.v[u] - sf.v[v]).normalized();
                        let w = -e.dot(dir);
                        if w > 0.0 {
                            for (a, x) in acc.iter_mut().zip(self.colors[u]) {
                                *a += x * w;
                            }
                            ws += w;
                        }
                    }
                    if ws <= 0.0 {
                        continue;
                    }
                    let p = prev[k];
                    new.push((v, std::array::from_fn(|i| p[i] + (acc[i] / ws - p[i]) * f)));
                }
                for (v, x) in new {
                    self.colors[v] = x;
                    self.changed[v] = true;
                }
            }
            _ => {}
        }
    }

    /// Writes the layer into `out`; returns how many elements changed.
    fn write(&self, out: &mut PolyMesh) -> Result<usize, String> {
        let all = |n: usize| (0..n).collect::<Vec<usize>>();
        match self.brush {
            Brush::Mask => {
                let li = sk::ensure_mask(out)?;
                at::write(out, li, &all(self.mask.len()), |v| [self.mask[v] as f32, 0.0, 0.0, 0.0]);
            }
            Brush::DrawFaceSets => {
                let li = at::ensure_layer(out, sk::FACE_SET, at::Domain::Face, at::AttrType::Int, at::Role::Generic)?;
                at::write(out, li, &all(self.sets.len()), |f| [self.sets[f] as f32, 0.0, 0.0, 0.0]);
            }
            Brush::Paint | Brush::Smear => {
                let dom = if self.corner { at::Domain::Corner } else { at::Domain::Point };
                let li = at::ensure_layer(out, &self.color_name, dom, at::AttrType::Color, at::Role::Generic)?;
                at::write(out, li, &all(self.colors.len()), |e| self.colors[e].map(|x| x as f32));
            }
            _ => return Ok(0),
        }
        Ok(self.changed.iter().filter(|x| **x).count())
    }
}

/// Multires displacement smear: within the brush, each vertex's displacement from the smooth
/// subdivision blends toward the displacements of its neighbours behind it along the stroke.
fn smear_displacement(sf: &mut Surf, limit: &[Vec3], c: Vec3, gd: Vec3, r: f64, bs: f64, weight: &impl Fn(f64) -> f64) {
    let dir = gd.normalized();
    let near = sf.near(c, r, false);
    let disp = |sf: &Surf, v: usize| sf.v[v] - limit[v];
    let mut moves: Vec<(usize, Vec3)> = Vec::with_capacity(near.len());
    for &(v, d) in &near {
        if v >= limit.len() {
            continue;
        }
        let f = (sf.mask[v] * weight(d / r) * bs).fmin(1.0);
        if f <= 0.0 {
            continue;
        }
        let mut acc = Vec3::ZERO;
        let mut ws = 0.0;
        for u in sf.nbr_set(v) {
            if u >= limit.len() {
                continue;
            }
            let w = -(limit[u] - limit[v]).normalized().dot(dir);
            if w > 0.0 {
                acc += disp(sf, u) * w;
                ws += w;
            }
        }
        if ws <= 0.0 {
            continue;
        }
        let dv = disp(sf, v);
        moves.push((v, limit[v] + dv + (acc / ws - dv) * f));
    }
    for (v, p) in moves {
        sf.place(v, p);
    }
}

/// Per-vertex cavity factor (auto-masking Cavity): `0.5 + 5 * factor * h / l`, where `h` is the
/// height of the vertex above the average of its neighbours along its normal and `l` the mean
/// length of its edges, clamped to 0..1 and blurred twice over the neighbours; peaks get 1,
/// cavities 0 (`inverted`: the opposite).
fn cavity_factors(sf: &Surf, factor: f64, inverted: bool) -> Vec<f64> {
    let n = sf.v.len();
    let mut f = vec![1.0; n];
    for (v, x) in f.iter_mut().enumerate() {
        if !sf.live(v) {
            continue;
        }
        let nb = sf.nbr_set(v);
        if nb.is_empty() {
            continue;
        }
        let avg = nb.iter().fold(Vec3::ZERO, |a, &u| a + sf.v[u]) / nb.len() as f64;
        let l = nb.iter().map(|&u| (sf.v[u] - sf.v[v]).len()).sum::<f64>() / nb.len() as f64;
        if l <= 0.0 {
            continue;
        }
        let h = sf.vnormal(v).dot(sf.v[v] - avg);
        *x = (0.5 + 5.0 * factor * h / l).clamp(0.0, 1.0);
    }
    for _ in 0..2 {
        let prev = f.clone();
        for (v, x) in f.iter_mut().enumerate() {
            let nb = sf.nbr_set(v);
            if nb.is_empty() {
                continue;
            }
            *x = 0.5 * prev[v] + 0.5 * nb.iter().map(|&u| prev[u]).sum::<f64>() / nb.len() as f64;
        }
    }
    if inverted {
        for x in &mut f {
            *x = 1.0 - *x;
        }
    }
    f
}

/// Auto-masking factors for a stroke starting at `starts` (one per symmetry pass).
fn automask_factors(sf: &Surf, am: &Automask, starts: &[Vec3], sets: Option<&[i32]>, cavity: Option<&[f64]>) -> Vec<f64> {
    let n = sf.v.len();
    let mut f = vec![1.0; n];
    let nearest = |p: Vec3| (0..n).filter(|&v| sf.live(v)).min_by(|&a, &b| (sf.v[a] - p).len_sq().total_cmp(&(sf.v[b] - p).len_sq()));
    if am.topology {
        // Connected pieces of the live faces.
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        for (fi, face) in sf.faces.iter().enumerate() {
            if !sf.alive[fi] {
                continue;
            }
            for w in face.windows(2) {
                let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
        let seeds: Vec<usize> = starts.iter().filter_map(|p| nearest(*p)).map(|v| find(&mut parent, v)).collect();
        for (v, x) in f.iter_mut().enumerate() {
            if !seeds.contains(&find(&mut parent, v)) {
                *x = 0.0;
            }
        }
    }
    let set_of = |fi: usize| sets.map(|s| s.get(sf.fsrc[fi]).copied().unwrap_or(0)).unwrap_or(0);
    if am.face_sets && sets.is_some() {
        // The set of the face nearest each stroke start; a vertex is in when one of its faces is.
        let mut want: Vec<i32> = Vec::new();
        for p in starts {
            let Some(v) = nearest(*p) else { continue };
            let best = sf.vf[v].iter().copied().min_by(|&a, &b| {
                let ca = sf.faces[a].iter().fold(Vec3::ZERO, |s, &w| s + sf.v[w]) / sf.faces[a].len() as f64;
                let cb = sf.faces[b].iter().fold(Vec3::ZERO, |s, &w| s + sf.v[w]) / sf.faces[b].len() as f64;
                (ca - *p).len_sq().total_cmp(&(cb - *p).len_sq())
            });
            if let Some(fi) = best {
                want.push(set_of(fi));
            }
        }
        for (v, x) in f.iter_mut().enumerate() {
            if !sf.vf[v].iter().any(|&fi| want.contains(&set_of(fi))) {
                *x = 0.0;
            }
        }
    }
    if am.face_sets_boundary && sets.is_some() {
        for (v, x) in f.iter_mut().enumerate() {
            let mut ids = sf.vf[v].iter().map(|&fi| set_of(fi));
            if let Some(first) = ids.next() {
                if ids.any(|i| i != first) {
                    *x = 0.0;
                }
            }
        }
    }
    if am.boundary {
        for (v, x) in f.iter_mut().enumerate() {
            if sf.live(v) && sf.on_boundary(v) {
                *x = 0.0;
            }
        }
    }
    if let Some(cv) = cavity {
        for (v, x) in f.iter_mut().enumerate() {
            *x *= cv.get(v).copied().unwrap_or(1.0);
        }
    }
    f
}

/// Edges where a drag folded the surface back onto itself: the two faces now meet at more than
/// 135 degrees and did not at the stroke start. (A face only turning far from its start
/// orientation, as on the walls of a deep dent, is not a fold.)
fn folded_edges(sf: &Surf) -> usize {
    let lim = -(135f64.to_radians().fcos().abs());
    let unit = |n: Vec3| if n.len() > 0.0 { n.normalized() } else { n };
    let mut seen: Vec<(usize, usize)> = Vec::new();
    for (f, t) in sf.faces.iter().enumerate() {
        if !sf.alive[f] {
            continue;
        }
        let k = t.len();
        for i in 0..k {
            let e = edge_key(t[i], t[(i + 1) % k]);
            let fs = sf.edge_faces(e.0, e.1);
            if fs.len() != 2 || fs[0] != f {
                continue;
            }
            let now = unit(sf.fnormal_with(fs[0], &sf.v)).dot(unit(sf.fnormal_with(fs[1], &sf.v)));
            let before = unit(sf.fnormal_with(fs[0], &sf.orig)).dot(unit(sf.fnormal_with(fs[1], &sf.orig)));
            if now < lim && before >= lim {
                seen.push(e);
            }
        }
    }
    seen.len()
}

/// Steepest slope of the falloff curve (per unit of `distance / radius`).
fn max_slope(weight: &impl Fn(f64) -> f64) -> f64 {
    let n = 400;
    (0..n).map(|i| (weight(i as f64 / n as f64) - weight((i + 1) as f64 / n as f64)).abs() * n as f64).fold(0.0, f64::fmax)
}

/// What to do when a stroke folds the surface. `along` is the drag along the surface (model
/// units, after strength) and `slope` the steepest slope of the falloff.
fn fold_hint(brush: Brush, r: f64, dyntopo: Option<f64>, (along, into): (f64, f64), slope: f64) -> String {
    if !matches!(brush, Brush::Grab | Brush::Thumb | Brush::SnakeHook) {
        return "the stroke folds the surface: lower the strength or use a larger radius".to_string();
    }
    if into > along && into > 0.5 * r {
        return format!("the drag pushes the surface {into:.3} into the part until it meets itself; use a shorter drag or a lower strength");
    }
    if along * slope > r {
        // The middle of the brush moves further than the distance to the rim ahead of it.
        return format!(
            "a drag of {along:.3} along the surface folds it for radius {r}: the middle of the brush overtakes the surface ahead of it beyond about {:.3}; use a radius of at least {:.3}, or several shorter strokes",
            r / slope,
            along * slope * 1.05
        );
    }
    match dyntopo {
        None => format!(
            "the mesh is too coarse under the brush to follow the {} drag; add dyntopo= (for example dyntopo={:.3}) so the surface gains vertices as it stretches, subdivide first, or use a larger radius",
            brush.name(),
            r / 4.0
        ),
        Some(d) => format!("the {} drag folds the surface even with dyntopo={d:.3}; use a smaller detail size or a larger radius", brush.name()),
    }
}

/// A refusal when a drag turned faces over.
fn fold_error(sf: &Surf, brush: Brush, r: f64, dyntopo: Option<f64>, along: (f64, f64), slope: f64) -> Option<String> {
    let n = folded_edges(sf);
    (n > 0).then(|| format!("sculpt: the drag folds the surface back on itself at {n} edge(s) ({})", fold_hint(brush, r, dyntopo, along, slope)))
}
