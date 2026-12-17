//! Persistent semantic & geometric selectors for faces and edges.
//!
//! Solves the Topological Naming Problem for LLM modeling: agents address geometry by
//! semantic tags, creation lineage, surface normals, dihedral angles, or spatial predicates
//! instead of ephemeral integer indices.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FaceSelector {
    All,
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
    Sides,
    Normal { dir: Vec3, tol_deg: f64 },
    Tag(String),
    Op(u32),
    MaxZ,
    MinZ,
    MaxX,
    MinX,
    MaxY,
    MinY,
    CoordGt { axis: char, val: f64 },
    CoordLt { axis: char, val: f64 },
    And(Box<FaceSelector>, Box<FaceSelector>),
    Or(Box<FaceSelector>, Box<FaceSelector>),
    Not(Box<FaceSelector>),
    /// Extended / set-level atom (`grow(top)`, `in_sphere(c, r)`, `nsides=4`, ...); see `selection.rs`.
    Ext(Box<crate::selection::ExtSel>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum EdgeSelector {
    All,
    Vertical,
    Horizontal,
    TopRim,
    BottomRim,
    OuterRim,
    Sharp { min_deg: f64 },
    /// Sharp edges whose material angle is below 180 deg (outside corners).
    Convex { min_deg: f64 },
    /// Sharp edges whose material angle is above 180 deg (inside corners: weld/fillet seams).
    Concave { min_deg: f64 },
    Boundary,
    /// Edge midpoint coordinate above a value (`z>0.4`).
    CoordGt { axis: char, val: f64 },
    /// Edge midpoint coordinate below a value (`x<0`).
    CoordLt { axis: char, val: f64 },
    OnFaces(FaceSelector),
    Between(FaceSelector, FaceSelector),
    And(Box<EdgeSelector>, Box<EdgeSelector>),
    Or(Box<EdgeSelector>, Box<EdgeSelector>),
    Not(Box<EdgeSelector>),
    /// Extended / set-level atom (`loop((0,0,1))`, `ring(vertical)`, ...); see `selection.rs`.
    Ext(Box<crate::selection::ExtSel>),
}

/// One token of a combined selector expression such as `"sharp and not (vertical or z<0.1)"`.
#[derive(Debug, Clone, PartialEq)]
enum SelTok {
    LParen,
    RParen,
    And,
    Or,
    Not,
    Atom(String),
}

/// Split a selector string into parentheses, `and` / `or` / `not` and atoms. Spaces around
/// `<`, `>` and `=` are dropped first so `"z > 0.4"` reads as the atom `z>0.4`, and an atom ending
/// in `:` keeps a following `( ... )` group (`normal:(0,0,1):10`).
fn tokenize_selector(s: &str) -> Vec<SelTok> {
    let mut norm = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let prev_cmp = norm.ends_with(['<', '>', '=']);
            let next_cmp = j < chars.len() && matches!(chars[j], '<' | '>' | '=');
            if !prev_cmp && !next_cmp {
                norm.push(' ');
            }
            i = j;
            continue;
        }
        norm.push(c);
        i += 1;
    }
    let chars: Vec<char> = norm.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == ' ' {
            i += 1;
            continue;
        }
        if c == '(' {
            out.push(SelTok::LParen);
            i += 1;
            continue;
        }
        if c == ')' {
            out.push(SelTok::RParen);
            i += 1;
            continue;
        }
        let mut word = String::new();
        while i < chars.len() && chars[i] != ' ' && chars[i] != ')' {
            if chars[i] == '(' {
                // `grow(top, 1)`, `in_sphere((0,0,1), 0.5)`: a selector function keeps its
                // argument list (spaces included).
                let func = crate::selection::is_sel_fn(&word);
                if !word.ends_with(':') && !func {
                    break;
                }
                // `normal:( ... )` keeps its tuple.
                let mut depth = 0i32;
                while i < chars.len() {
                    let ch = chars[i];
                    if ch == '(' {
                        depth += 1;
                    } else if ch == ')' {
                        depth -= 1;
                    }
                    if ch != ' ' || func {
                        word.push(ch);
                    }
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
                continue;
            }
            word.push(chars[i]);
            i += 1;
        }
        match word.to_ascii_lowercase().as_str() {
            "and" | "&" | "&&" => out.push(SelTok::And),
            "or" | "|" | "||" => out.push(SelTok::Or),
            "not" | "!" => out.push(SelTok::Not),
            _ => out.push(SelTok::Atom(word)),
        }
    }
    out
}

/// Selector types that can be combined with `and`, `or`, `not` and parentheses.
pub(crate) trait Combinable: Sized {
    fn atom(s: &str) -> Result<Self, String>;
    fn and(a: Self, b: Self) -> Self;
    fn or(a: Self, b: Self) -> Self;
    fn not(a: Self) -> Self;
}

/// Parse a selector string. A single atom (no `and` / `or` / `not` / parentheses) parses exactly
/// as before; otherwise precedence is `not` > `and` > `or`.
pub(crate) fn parse_combined<T: Combinable>(s: &str) -> Result<T, String> {
    let s = s.trim();
    let toks = tokenize_selector(s);
    if let [SelTok::Atom(a)] = toks.as_slice() {
        return T::atom(a);
    }
    if toks.is_empty() {
        return T::atom(s);
    }
    let mut pos = 0;
    let out = parse_or::<T>(&toks, &mut pos, s)?;
    if pos != toks.len() {
        return Err(format!(
            "selector '{s}': unexpected {} (join selectors with and / or, negate with not)",
            describe_tok(&toks[pos])
        ));
    }
    Ok(out)
}

fn describe_tok(t: &SelTok) -> String {
    match t {
        SelTok::LParen => "'('".into(),
        SelTok::RParen => "')'".into(),
        SelTok::And => "'and'".into(),
        SelTok::Or => "'or'".into(),
        SelTok::Not => "'not'".into(),
        SelTok::Atom(a) => format!("'{a}'"),
    }
}

fn parse_or<T: Combinable>(toks: &[SelTok], pos: &mut usize, src: &str) -> Result<T, String> {
    let mut lhs = parse_and::<T>(toks, pos, src)?;
    while toks.get(*pos) == Some(&SelTok::Or) {
        *pos += 1;
        let rhs = parse_and::<T>(toks, pos, src)?;
        lhs = T::or(lhs, rhs);
    }
    Ok(lhs)
}

fn parse_and<T: Combinable>(toks: &[SelTok], pos: &mut usize, src: &str) -> Result<T, String> {
    let mut lhs = parse_unary::<T>(toks, pos, src)?;
    while toks.get(*pos) == Some(&SelTok::And) {
        *pos += 1;
        let rhs = parse_unary::<T>(toks, pos, src)?;
        lhs = T::and(lhs, rhs);
    }
    Ok(lhs)
}

fn parse_unary<T: Combinable>(toks: &[SelTok], pos: &mut usize, src: &str) -> Result<T, String> {
    match toks.get(*pos) {
        Some(SelTok::Not) => {
            *pos += 1;
            Ok(T::not(parse_unary::<T>(toks, pos, src)?))
        }
        Some(SelTok::LParen) => {
            *pos += 1;
            let inner = parse_or::<T>(toks, pos, src)?;
            if toks.get(*pos) != Some(&SelTok::RParen) {
                return Err(format!("selector '{src}': missing ')'"));
            }
            *pos += 1;
            Ok(inner)
        }
        Some(SelTok::Atom(a)) => {
            *pos += 1;
            T::atom(a)
        }
        Some(t) => Err(format!("selector '{src}': expected a selector, got {}", describe_tok(t))),
        None => Err(format!("selector '{src}': expected a selector after the last operator")),
    }
}

/// `x>1.5`, `z<0`, `y>=2` (inclusive forms read as strict): `(axis, greater, value)`.
fn parse_coord_test(s: &str) -> Option<Result<(char, bool, f64), String>> {
    let mut it = s.chars();
    let axis = it.next()?.to_ascii_lowercase();
    if !matches!(axis, 'x' | 'y' | 'z') {
        return None;
    }
    let rest = it.as_str();
    let (gt, num) = if let Some(r) = rest.strip_prefix(">=").or_else(|| rest.strip_prefix('>')) {
        (true, r)
    } else {
        let r = rest.strip_prefix("<=").or_else(|| rest.strip_prefix('<'))?;
        (false, r)
    };
    Some(
        num.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| (axis, gt, v))
            .ok_or_else(|| format!("selector '{s}': '{}' is not a number", num.trim())),
    )
}

pub(crate) fn parse_coord_test_pub(s: &str) -> Option<Result<(char, bool, f64), String>> {
    parse_coord_test(s)
}

/// `normal:(x,y,z)`, `normal:(x,y,z):tol_deg`, `normal:+x`, `normal:-z:20`.
fn parse_normal_selector(rest: &str) -> Result<FaceSelector, String> {
    let usage = "use normal:(x,y,z) or normal:(x,y,z):tol_deg (default tolerance 10 deg), or normal:+x / normal:-z:20";
    let (dir_s, tol_s) = if let Some(r) = rest.strip_prefix('(') {
        let close = r.find(')').ok_or_else(|| format!("normal selector: missing ')' ({usage})"))?;
        let inner = &r[..close];
        let after = &r[close + 1..];
        let tol = match after.strip_prefix(':') {
            Some(t) => Some(t),
            None if after.is_empty() => None,
            None => return Err(format!("normal selector: unexpected '{after}' ({usage})")),
        };
        let comps: Vec<&str> = inner.split(',').map(str::trim).collect();
        if comps.len() != 3 {
            return Err(format!("normal selector: expected 3 components, got {} ({usage})", comps.len()));
        }
        let mut v = [0.0f64; 3];
        for (k, c) in comps.iter().enumerate() {
            v[k] = c.parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(|| format!("normal selector: '{c}' is not a number ({usage})"))?;
        }
        (Vec3::new(v[0], v[1], v[2]), tol)
    } else {
        let (name, tol) = match rest.split_once(':') {
            Some((n, t)) => (n, Some(t)),
            None => (rest, None),
        };
        let d = match name.trim().to_ascii_lowercase().as_str() {
            "x" | "+x" => Vec3::X,
            "-x" => -Vec3::X,
            "y" | "+y" => Vec3::Y,
            "-y" => -Vec3::Y,
            "z" | "+z" => Vec3::Z,
            "-z" => -Vec3::Z,
            other => return Err(format!("normal selector: unknown direction '{other}' ({usage})")),
        };
        (d, tol)
    };
    if dir_s.len_sq() < 1e-18 {
        return Err(format!("normal selector: direction must not be zero ({usage})"));
    }
    let tol_deg = match tol_s {
        Some(t) => t
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && *x >= 0.0 && *x <= 180.0)
            .ok_or_else(|| format!("normal selector: tolerance '{t}' must be degrees in 0..=180 ({usage})"))?,
        None => 10.0,
    };
    Ok(FaceSelector::Normal { dir: dir_s.normalized(), tol_deg })
}

impl Combinable for FaceSelector {
    fn atom(s: &str) -> Result<Self, String> {
        FaceSelector::parse_atom(s)
    }
    fn and(a: Self, b: Self) -> Self {
        Self::And(Box::new(a), Box::new(b))
    }
    fn or(a: Self, b: Self) -> Self {
        Self::Or(Box::new(a), Box::new(b))
    }
    fn not(a: Self) -> Self {
        Self::Not(Box::new(a))
    }
}

impl Combinable for EdgeSelector {
    fn atom(s: &str) -> Result<Self, String> {
        EdgeSelector::parse_atom(s)
    }
    fn and(a: Self, b: Self) -> Self {
        Self::And(Box::new(a), Box::new(b))
    }
    fn or(a: Self, b: Self) -> Self {
        Self::Or(Box::new(a), Box::new(b))
    }
    fn not(a: Self) -> Self {
        Self::Not(Box::new(a))
    }
}

impl FaceSelector {
    /// Parse a face selector: one atom (`top`, `sides`, `max_z`, `tag:cap`, `z>0.4`,
    /// `normal:(0,0,1):10`, or a bare tag name) or a combination with `and`, `or`, `not` and
    /// parentheses: `"top and z>0.4"`, `"sides and not tag:cap"`.
    pub fn parse_simple(s: &str) -> Result<Self, String> {
        parse_combined::<Self>(s)
    }

    fn parse_atom(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if let Some(r) = crate::selection::parse_ext_atom(s, crate::selection::Kind::Face) {
            return r.map(|e| Self::Ext(Box::new(e)));
        }
        if let Some(rest) = s.strip_prefix("normal:").or_else(|| s.strip_prefix("Normal:")) {
            return parse_normal_selector(rest.trim());
        }
        if let Some(r) = parse_coord_test(s) {
            let (axis, gt, val) = r?;
            return Ok(if gt { Self::CoordGt { axis, val } } else { Self::CoordLt { axis, val } });
        }
        match s.to_lowercase().as_str() {
            "all" | "*" => Ok(Self::All),
            "top" | "+z" => Ok(Self::Top),
            "bottom" | "bot" | "-z" => Ok(Self::Bottom),
            "front" | "-y" => Ok(Self::Front),
            "back" | "+y" => Ok(Self::Back),
            "left" | "-x" => Ok(Self::Left),
            "right" | "+x" => Ok(Self::Right),
            "sides" | "side" => Ok(Self::Sides),
            "max_z" => Ok(Self::MaxZ),
            "min_z" => Ok(Self::MinZ),
            "max_x" => Ok(Self::MaxX),
            "min_x" => Ok(Self::MinX),
            "max_y" => Ok(Self::MaxY),
            "min_y" => Ok(Self::MinY),
            _ => {
                if let Some(t) = s.strip_prefix("tag:") {
                    Ok(Self::Tag(t.to_string()))
                } else {
                    // Fallback: treat bare identifier as a semantic tag
                    Ok(Self::Tag(s.to_string()))
                }
            }
        }
    }

    pub fn select(&self, mesh: &PolyMesh) -> Vec<usize> {
        if crate::selection::face_has_ext(self) {
            let t = crate::selection::Topo::new(mesh);
            let m = crate::selection::face_mask(self, &t);
            return (0..m.len()).filter(|&i| m[i]).collect();
        }
        let bb = mesh.aabb();
        let eps = 1e-4;
        (0..mesh.faces.len())
            .filter(|&fi| self.matches(mesh, fi, bb.min, bb.max, eps))
            .collect()
    }

    pub(crate) fn matches(&self, mesh: &PolyMesh, fi: usize, bmin: Vec3, bmax: Vec3, eps: f64) -> bool {
        match self {
            Self::All => true,
            Self::Top => mesh.face_normal(fi).z > 0.7,
            Self::Bottom => mesh.face_normal(fi).z < -0.7,
            Self::Front => mesh.face_normal(fi).y < -0.7,
            Self::Back => mesh.face_normal(fi).y > 0.7,
            Self::Left => mesh.face_normal(fi).x < -0.7,
            Self::Right => mesh.face_normal(fi).x > 0.7,
            Self::Sides => mesh.face_normal(fi).z.abs() < 0.3,
            Self::Normal { dir, tol_deg } => {
                let n = mesh.face_normal(fi);
                let d = dir.normalized();
                n.dot(d) >= tol_deg.to_radians().fcos()
            }
            Self::Tag(t) => mesh.faces[fi].has_tag(t),
            Self::Op(id) => mesh.faces[fi].op_id == *id,
            Self::MaxZ => (mesh.face_centroid(fi).z - bmax.z).abs() < eps + 1e-3,
            Self::MinZ => (mesh.face_centroid(fi).z - bmin.z).abs() < eps + 1e-3,
            Self::MaxX => (mesh.face_centroid(fi).x - bmax.x).abs() < eps + 1e-3,
            Self::MinX => (mesh.face_centroid(fi).x - bmin.x).abs() < eps + 1e-3,
            Self::MaxY => (mesh.face_centroid(fi).y - bmax.y).abs() < eps + 1e-3,
            Self::MinY => (mesh.face_centroid(fi).y - bmin.y).abs() < eps + 1e-3,
            Self::CoordGt { axis, val } => {
                let c = mesh.face_centroid(fi);
                match axis {
                    'x' => c.x > *val,
                    'y' => c.y > *val,
                    _ => c.z > *val,
                }
            }
            Self::CoordLt { axis, val } => {
                let c = mesh.face_centroid(fi);
                match axis {
                    'x' => c.x < *val,
                    'y' => c.y < *val,
                    _ => c.z < *val,
                }
            }
            Self::And(a, b) => a.matches(mesh, fi, bmin, bmax, eps) && b.matches(mesh, fi, bmin, bmax, eps),
            Self::Or(a, b) => a.matches(mesh, fi, bmin, bmax, eps) || b.matches(mesh, fi, bmin, bmax, eps),
            Self::Not(a) => !a.matches(mesh, fi, bmin, bmax, eps),
            // Set-level atoms are evaluated by `select()` through masks.
            Self::Ext(_) => false,
        }
    }
}

impl EdgeSelector {
    /// Parse an edge selector: one atom (`vertical`, `top_rim`, `sharp`, `convex:40`, `z>0.4` on
    /// the edge midpoint, ...) or a combination with `and`, `or`, `not` and parentheses:
    /// `"sharp and not vertical"`, `"convex and (z>0.4 or x<0)"`.
    pub fn parse_simple(s: &str) -> Result<Self, String> {
        parse_combined::<Self>(s)
    }

    fn parse_atom(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if let Some(r) = crate::selection::parse_ext_atom(s, crate::selection::Kind::Edge) {
            return r.map(|e| Self::Ext(Box::new(e)));
        }
        if let Some(r) = parse_coord_test(s) {
            let (axis, gt, val) = r?;
            return Ok(if gt { Self::CoordGt { axis, val } } else { Self::CoordLt { axis, val } });
        }
        match s.to_lowercase().as_str() {
            "all" | "*" => Ok(Self::All),
            "vertical" | "vert" => Ok(Self::Vertical),
            "horizontal" | "horiz" => Ok(Self::Horizontal),
            "top_rim" | "top" | "top_edges" => Ok(Self::TopRim),
            "bottom_rim" | "bottom" | "bot_rim" => Ok(Self::BottomRim),
            "outer_rim" | "rim" | "rims" | "top_and_bottom" => Ok(Self::OuterRim),
            "sharp" => Ok(Self::Sharp { min_deg: 35.0 }),
            "convex" => Ok(Self::Convex { min_deg: 35.0 }),
            "concave" => Ok(Self::Concave { min_deg: 35.0 }),
            "boundary" => Ok(Self::Boundary),
            _ => {
                if let Some(rest) = s.strip_prefix("sharp:") {
                    rest.parse::<f64>().map(|min_deg| Self::Sharp { min_deg }).map_err(|e| e.to_string())
                } else if let Some(rest) = s.strip_prefix("convex:") {
                    rest.parse::<f64>().map(|min_deg| Self::Convex { min_deg }).map_err(|e| e.to_string())
                } else if let Some(rest) = s.strip_prefix("concave:") {
                    rest.parse::<f64>().map(|min_deg| Self::Concave { min_deg }).map_err(|e| e.to_string())
                } else if let Some(rest) = s.strip_prefix("dihedral>") {
                    rest.parse::<f64>().map(|min_deg| Self::Sharp { min_deg }).map_err(|e| e.to_string())
                } else if matches!(s.to_lowercase().as_str(), "front" | "back" | "left" | "right" | "side" | "sides") {
                    Err(format!(
                        "'{s}' names faces, not edges: the edges around them are boundary({s}), and the edge two faces share is e.g. boundary(top) and boundary({s}) (or test the edge midpoint: top and y<-0.99)"
                    ))
                } else {
                    Err(format!("unknown edge selector '{s}' (valid: all, vertical, horizontal, top_rim, bottom_rim, outer_rim, sharp, sharp:<deg>, convex[:<deg>], concave[:<deg>], boundary, x|y|z>N, x|y|z<N on the edge midpoint, tag:<name>, loop((x,y,z)), ring(...), boundary(<faces>), in_box/in_sphere/in_cyl(...), grow/shrink(...), length>N, dir:(x,y,z); combine with and / or / not; see `marmor spec --topic select`)"))
                }
            }
        }
    }

    pub fn select(&self, mesh: &PolyMesh) -> Vec<(usize, usize)> {
        if crate::selection::edge_has_ext(self) {
            let t = crate::selection::Topo::new(mesh);
            let m = crate::selection::edge_mask(self, &t);
            return (0..m.len()).filter(|&i| m[i]).map(|i| t.edges[i]).collect();
        }
        let adj = mesh.build_adjacency();
        let bb = mesh.aabb();
        let eps = 1e-3;
        let mut out: Vec<(usize, usize)> = adj
            .edge_faces
            .keys()
            .copied()
            .filter(|&(u, v)| {
                let faces = &adj.edge_faces[&(u, v)];
                self.matches(mesh, u, v, faces, bb.min, bb.max, eps)
            })
            .collect();
        out.sort_unstable();
        out
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal edge-selector predicate receiving precomputed mesh bounds"
    )]
    pub(crate) fn matches(
        &self,
        mesh: &PolyMesh,
        u: usize,
        v: usize,
        faces: &[usize],
        bmin: Vec3,
        bmax: Vec3,
        eps: f64,
    ) -> bool {
        let pu = mesh.verts[u];
        let pv = mesh.verts[v];
        let d = pv - pu;
        let len = d.len();
        if len < 1e-12 {
            return false;
        }
        match self {
            Self::All => true,
            Self::Vertical => {
                if d.z.abs() <= 0.7 * len {
                    false
                } else if faces.len() == 2 {
                    mesh.dihedral_angle(faces[0], faces[1]).to_degrees() >= 20.0
                } else {
                    true
                }
            }
            Self::Horizontal => d.z.abs() < 0.2 * len,
            Self::TopRim => (pu.z - bmax.z).abs() < eps && (pv.z - bmax.z).abs() < eps,
            Self::BottomRim => (pu.z - bmin.z).abs() < eps && (pv.z - bmin.z).abs() < eps,
            Self::OuterRim => {
                ((pu.z - bmax.z).abs() < eps && (pv.z - bmax.z).abs() < eps)
                    || ((pu.z - bmin.z).abs() < eps && (pv.z - bmin.z).abs() < eps)
            }
            Self::Sharp { min_deg } => {
                if faces.len() == 2 {
                    mesh.dihedral_angle(faces[0], faces[1]).to_degrees() >= *min_deg
                } else {
                    false
                }
            }
            Self::Convex { min_deg } | Self::Concave { min_deg } => {
                if faces.len() != 2 || mesh.dihedral_angle(faces[0], faces[1]).to_degrees() < *min_deg {
                    return false;
                }
                edge_is_convex(mesh, faces[0], faces[1], u, v) == matches!(self, Self::Convex { .. })
            }
            Self::Boundary => faces.len() == 1,
            Self::CoordGt { axis, val } | Self::CoordLt { axis, val } => {
                let m = (pu + pv) * 0.5;
                let c = match axis {
                    'x' => m.x,
                    'y' => m.y,
                    _ => m.z,
                };
                if matches!(self, Self::CoordGt { .. }) { c > *val } else { c < *val }
            }
            Self::OnFaces(fs) => {
                faces.iter().any(|&fi| fs.matches(mesh, fi, bmin, bmax, 1e-4))
            }
            Self::Between(a, b) => {
                faces.iter().any(|&fi| a.matches(mesh, fi, bmin, bmax, 1e-4))
                    && faces.iter().any(|&fi| b.matches(mesh, fi, bmin, bmax, 1e-4))
            }
            Self::And(a, b) => {
                a.matches(mesh, u, v, faces, bmin, bmax, eps)
                    && b.matches(mesh, u, v, faces, bmin, bmax, eps)
            }
            Self::Or(a, b) => {
                a.matches(mesh, u, v, faces, bmin, bmax, eps)
                    || b.matches(mesh, u, v, faces, bmin, bmax, eps)
            }
            Self::Not(a) => !a.matches(mesh, u, v, faces, bmin, bmax, eps),
            // Set-level atoms are evaluated by `select()` through masks.
            Self::Ext(_) => false,
        }
    }
}

/// Exact convexity of the edge (u, v) shared by faces `f0` and `f1` of an outward-wound mesh:
/// with `e` the edge direction as `f0` traverses it, the edge is convex iff (n0 x n1) . e > 0.
/// (A face-centroid test is wrong when either face is itself concave.)
pub fn edge_is_convex(mesh: &PolyMesh, f0: usize, f1: usize, u: usize, v: usize) -> bool {
    let fv = &mesh.faces[f0].verts;
    let k = fv.len();
    let forward = (0..k).any(|i| fv[i] == u && fv[(i + 1) % k] == v);
    let e = if forward { mesh.verts[v] - mesh.verts[u] } else { mesh.verts[u] - mesh.verts[v] };
    mesh.face_normal(f0).cross(mesh.face_normal(f1)).dot(e) > 0.0
}
