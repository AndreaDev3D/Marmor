//! Marmor-Pipe: Declarative pipeline modeling dialect (`name = prim(...) | op(...)`).
//!
//! Grammar overview:
//!   stmt  := ID '=' expr | expr
//!   expr  := pipe_item ('|' pipe_item)*
//!   item  := call | ID | scalar_expr | tuple | list
//!   call  := ID '(' [arg (',' arg)*] ')'
//!   arg   := [ID '='] expr

use marmor_core::fmath::Fmath;
use marmor_core::boolean::BoolOp;
use marmor_core::math::{Aabb, Vec3};
use marmor_core::selector::{EdgeSelector, FaceSelector};
use marmor_core::{timing, PolyMesh, Scene};
use marmor_core::hash::HashMap;
use std::f64::consts::PI;

#[path = "pipeline_surface.rs"]
mod surface_ops;
#[path = "pipeline_mods.rs"]
mod mods_ops;
#[path = "pipeline_dissolve.rs"]
mod dissolve_ops;
#[path = "pipeline_expr.rs"]
mod expr_ops;
#[path = "pipeline_deform.rs"]
mod deform_ops;
#[path = "pipeline_topo.rs"]
mod topo_ops;
#[path = "pipeline_uv.rs"]
mod uv_ops;
#[path = "pipeline_attr.rs"]
mod attr_ops;
#[path = "pipeline_tex.rs"]
mod tex_ops;
#[path = "pipeline_paint.rs"]
mod paint_ops;
#[path = "pipeline_sheet.rs"]
mod sheet_ops;
#[path = "pipeline_animation.rs"]
mod anim_ops;
#[path = "pipeline_socket.rs"]
mod socket_ops;

/// Usage line of a painting or baking op, for error hints.
pub(crate) fn paint_usage(op: &str) -> Option<&'static str> {
    paint_ops::usage(op).or_else(|| sheet_ops::usage(op)).or_else(|| anim_ops::usage(op)).or_else(|| socket_ops::usage(op))
}

#[path = "pipeline_curves.rs"]
mod curve_ops;
#[path = "pipeline_proc.rs"]
mod proc_ops;

#[derive(Default)]
struct ArgNames {
    pos: Vec<Option<String>>,
    kw: HashMap<String, String>,
}

type ParsedCallArgs = (Vec<Val>, HashMap<String, Val>, ArgNames);

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Num(f64),
    Str(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    /// `:` inside brackets, of a slice `[1:-1]`.
    Colon,
    Eq,
    Pipe,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    /// `//`: division rounded down.
    Floor,
    /// `**`
    Power,
    /// A comparison of an `if`.
    Cmp(&'static str),
    Newline,
    Eof,
}

impl Tok {
    fn describe(&self) -> String {
        match self {
            Tok::Ident(s) => format!("identifier '{s}'"),
            Tok::Num(v) => format!("number '{v}'"),
            Tok::Str(s) => format!("string \"{s}\""),
            Tok::LParen => "'('".into(),
            Tok::RParen => "')'".into(),
            Tok::LBracket => "'['".into(),
            Tok::RBracket => "']'".into(),
            Tok::Comma => "','".into(),
            Tok::Colon => "':'".into(),
            Tok::Eq => "'='".into(),
            Tok::Pipe => "'|'".into(),
            Tok::Plus => "'+'".into(),
            Tok::Minus => "'-'".into(),
            Tok::Star => "'*'".into(),
            Tok::Slash => "'/'".into(),
            Tok::Percent => "'%'".into(),
            Tok::Floor => "'//'".into(),
            Tok::Power => "'**'".into(),
            Tok::Cmp(c) => format!("'{c}'"),
            Tok::Newline => "end of line".into(),
            Tok::Eof => "end of input".into(),
        }
    }
}

/// `delete(z > 5)`: comparisons exist only inside selector strings, so show the quoted form of
/// the argument (and of the call or keyword it belongs to) instead of a bare "unexpected '>'".
fn unquoted_comparison_error(chars: &[char], i: usize, line: usize) -> String {
    let c = chars[i];
    let stop_back = |ch: char| matches!(ch, '(' | ',' | '\n' | '=' | '[');
    let mut s = i;
    while s > 0 && !stop_back(chars[s - 1]) {
        s -= 1;
    }
    let mut e = i;
    let mut depth = 0i32;
    while e < chars.len() {
        match chars[e] {
            '(' | '[' => depth += 1,
            ')' | ']' if depth == 0 => break,
            ')' | ']' => depth -= 1,
            ',' | '\n' if depth == 0 => break,
            _ => {}
        }
        e += 1;
    }
    let arg: String = chars[s..e].iter().collect::<String>().trim().replace('"', "'");
    let word_before = |mut end: usize| {
        while end > 0 && chars[end - 1] == ' ' {
            end -= 1;
        }
        let mut k = end;
        while k > 0 && (chars[k - 1].is_ascii_alphanumeric() || chars[k - 1] == '_') {
            k -= 1;
        }
        chars[k..end].iter().collect::<String>()
    };
    let example = match s.checked_sub(1).map(|k| chars[k]) {
        Some('(') => {
            let name = word_before(s - 1);
            let more = if chars.get(e) == Some(&',') { ", ..." } else { "" };
            if name.is_empty() { format!("\"{arg}\"") } else { format!("{name}(\"{arg}\"{more})") }
        }
        Some('=') => format!("{}=\"{arg}\"", word_before(s - 1)),
        _ => format!("\"{arg}\""),
    };
    let combined = [" and ", " or ", "not "].iter().any(|w| arg.contains(w));
    let combine = if combined { String::new() } else { format!(" (combine selectors inside one string: \"top and {arg}\")") };
    format!("line {line}: unexpected character '{c}': coordinate selectors are strings, write {example}{combine}")
}

/// `// words`, the comment of most other languages: `//` where no division can stand, that is
/// anywhere but after a value.
fn slash_comment(chars: &[char], i: usize, before: Option<&Tok>) -> bool {
    chars[i] == '/'
        && chars.get(i + 1) == Some(&'/')
        && !matches!(before, Some(Tok::Ident(_) | Tok::Num(_) | Tok::Str(_) | Tok::RParen | Tok::RBracket))
}

fn tokenize(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    let mut out: Vec<(Tok, usize)> = Vec::new();
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut line = 1usize;
    let mut depth = 0i32;

    while i < chars.len() {
        let c = chars[i];
        if c == ' ' || c == '\t' || c == '\r' {
            i += 1;
            continue;
        }
        if c == '\\' && i + 1 < chars.len() && chars[i + 1] == '\n' {
            i += 2;
            line += 1;
            continue;
        }
        if c == '#' || slash_comment(&chars, i, out.last().map(|t| &t.0)) {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '\n' {
            line += 1;
            i += 1;
            if depth == 0 {
                // Consume the entire contiguous run of whitespace/newlines/comments in O(N) total
                // time; if the next real character is '|', suppress the newline (multi-line pipe).
                while i < chars.len() {
                    if chars[i] == '\n' {
                        line += 1;
                        i += 1;
                    } else if chars[i] == ' ' || chars[i] == '\t' || chars[i] == '\r' {
                        i += 1;
                    } else if chars[i] == '#' || chars[i] == '/' && chars.get(i + 1) == Some(&'/') {
                        while i < chars.len() && chars[i] != '\n' {
                            i += 1;
                        }
                    } else {
                        break;
                    }
                }
                if i < chars.len() && chars[i] == '|' {
                    continue;
                }
                out.push((Tok::Newline, line));
            }
            continue;
        }
        let doubled = chars.get(i + 1) == Some(&c);
        if matches!(c, '<' | '>' | '=' | '!') {
            let two = chars.get(i + 1) == Some(&'=');
            let op = match (c, two) {
                ('<', false) => "<",
                ('<', true) => "<=",
                ('>', false) => ">",
                ('>', true) => ">=",
                ('=', true) => "==",
                ('!', true) => "!=",
                _ => "",
            };
            if !op.is_empty() && expr_ops::in_condition(&out) {
                out.push((Tok::Cmp(op), line));
                i += op.len();
                continue;
            }
        }
        match c {
            '(' => { depth += 1; out.push((Tok::LParen, line)); i += 1; }
            ')' => { depth -= 1; out.push((Tok::RParen, line)); i += 1; }
            '[' => { depth += 1; out.push((Tok::LBracket, line)); i += 1; }
            ']' => { depth -= 1; out.push((Tok::RBracket, line)); i += 1; }
            ',' => { out.push((Tok::Comma, line)); i += 1; }
            ':' if depth > 0 => { out.push((Tok::Colon, line)); i += 1; }
            '=' => { out.push((Tok::Eq, line)); i += 1; }
            '|' => { out.push((Tok::Pipe, line)); i += 1; }
            '+' => { out.push((Tok::Plus, line)); i += 1; }
            '-' => { out.push((Tok::Minus, line)); i += 1; }
            '*' if doubled => { out.push((Tok::Power, line)); i += 2; }
            '/' if doubled => { out.push((Tok::Floor, line)); i += 2; }
            '*' => { out.push((Tok::Star, line)); i += 1; }
            '/' => { out.push((Tok::Slash, line)); i += 1; }
            '%' => { out.push((Tok::Percent, line)); i += 1; }
            ';' => { out.push((Tok::Newline, line)); i += 1; }
            '"' | '\'' => {
                let q = c;
                i += 1;
                let mut s = String::new();
                while i < chars.len() && chars[i] != q {
                    s.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(format!("line {line}: unterminated string literal"));
                }
                i += 1;
                out.push((Tok::Str(s), line));
            }
            c if c.is_ascii_digit() || (c == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()) => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_digit()
                        || chars[i] == '.'
                        || chars[i] == 'e'
                        || chars[i] == 'E'
                        || ((chars[i] == '+' || chars[i] == '-')
                            && i > start
                            && (chars[i - 1] == 'e' || chars[i - 1] == 'E')))
                {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                let v: f64 = s.parse().map_err(|_| format!("line {line}: invalid number '{s}'"))?;
                out.push((Tok::Num(v), line));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                out.push((Tok::Ident(s), line));
            }
            '<' | '>' => return Err(unquoted_comparison_error(&chars, i, line)),
            _ => return Err(format!("line {line}: unexpected character '{c}'")),
        }
    }
    out.push((Tok::Eof, line));
    Ok(out)
}

#[derive(Debug, Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "Val::Mesh is the evaluator's main value and is matched by value in every op module; boxing it would touch every op for no measured gain"
)]
enum Val {
    Num(f64),
    Bool(bool),
    Str(String),
    List(Vec<Val>),
    Mesh(PolyMesh),
    /// A signed distance field (`sdf(part)`, parity N3); meshed by `to_mesh`.
    Sdf(std::sync::Arc<marmor_core::sdf::Sdf>),
}

impl Val {
    fn as_num(&self, ctx: &str) -> Result<f64, String> {
        match self {
            Val::Num(n) => Ok(*n),
            _ => Err(format!("{ctx}: expected number")),
        }
    }
    fn as_bool(&self, ctx: &str) -> Result<bool, String> {
        match self {
            Val::Bool(b) => Ok(*b),
            Val::Num(n) => Ok(*n != 0.0),
            _ => Err(format!("{ctx}: expected bool")),
        }
    }
    fn as_str(&self, ctx: &str) -> Result<&str, String> {
        match self {
            Val::Str(s) => Ok(s.as_str()),
            _ => Err(format!("{ctx}: expected string")),
        }
    }
    fn as_vec3(&self, ctx: &str) -> Result<Vec3, String> {
        match self {
            Val::List(v) if v.len() == 3 => Ok(Vec3::new(
                v[0].as_num(ctx)?,
                v[1].as_num(ctx)?,
                v[2].as_num(ctx)?,
            )),
            _ => Err(format!("{ctx}: expected 3-tuple (x, y, z)")),
        }
    }
    fn as_rgba(&self, ctx: &str) -> Result<[f32; 4], String> {
        match self {
            Val::List(v) if v.len() == 3 => Ok([
                v[0].as_num(ctx)? as f32,
                v[1].as_num(ctx)? as f32,
                v[2].as_num(ctx)? as f32,
                1.0,
            ]),
            Val::List(v) if v.len() == 4 => Ok([
                v[0].as_num(ctx)? as f32,
                v[1].as_num(ctx)? as f32,
                v[2].as_num(ctx)? as f32,
                v[3].as_num(ctx)? as f32,
            ]),
            Val::Str(s) if s.starts_with('#') => {
                let hex = &s[1..];
                let v = u32::from_str_radix(hex, 16).ok().filter(|_| matches!(hex.len(), 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()));
                let v = v.ok_or_else(|| format!("{ctx}: '{s}' is not a colour (write \"#RRGGBB\" or \"#RRGGBBAA\")"))?;
                let v = if hex.len() == 6 { (v << 8) | 0xFF } else { v };
                Ok([24, 16, 8, 0].map(|k| ((v >> k) & 0xFF) as f32 / 255.0))
            }
            _ => Err(format!("{ctx}: expected RGB (r, g, b), RGBA (r, g, b, a) or \"#RRGGBB\"")),
        }
    }
    fn as_vec3_list(&self, ctx: &str) -> Result<Vec<Vec3>, String> {
        match self {
            Val::List(v) if v.len() == 3 && matches!(v[0], Val::Num(_)) => {
                Ok(vec![self.as_vec3(ctx)?])
            }
            Val::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(it.as_vec3(ctx)?);
                }
                Ok(out)
            }
            _ => Err(format!("{ctx}: expected (x,y,z) or [(x,y,z), ...]")),
        }
    }
    fn as_vec2_list(&self, ctx: &str) -> Result<Vec<(f64, f64)>, String> {
        match self {
            Val::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    match it {
                        Val::List(p) if p.len() == 2 => {
                            out.push((p[0].as_num(ctx)?, p[1].as_num(ctx)?));
                        }
                        _ => return Err(format!("{ctx}: expected list of (a, b) pairs")),
                    }
                }
                Ok(out)
            }
            _ => Err(format!("{ctx}: expected list of (a, b) pairs")),
        }
    }
    fn as_mesh(&self, ctx: &str) -> Result<PolyMesh, String> {
        match self {
            Val::Mesh(m) => Ok(m.clone()),
            _ => Err(format!("{ctx}: expected mesh")),
        }
    }
}

const MAX_PARSE_DEPTH: usize = 128;
/// Blend-band segments per weld radius when `segs=` is not given.
const DEFAULT_WELD_SEGS: usize = 4;
const MAX_BATCH_POINTS: usize = 512;
/// Pairs of parts one `clearance` measures.
const MAX_CLEARANCE_PAIRS: usize = 20_000;

/// A part that `clearance` measures. `named`: by its own name, not by its place in the call.
struct Measured {
    name: String,
    named: bool,
    mesh: PolyMesh,
}

/// Where the parts of a boolean's operand stood in the script: `add([a, b, c])` gives b and c to a,
/// and a list `at=` places that close different gaps holds each part once for each place.
#[derive(Clone, Copy)]
struct ListedFrom {
    /// The number of the first one in the list that was written.
    first: usize,
    /// How many of them in a row are one part of that list.
    each: usize,
}

impl Default for ListedFrom {
    fn default() -> Self {
        Self { first: 1, each: 1 }
    }
}
const MAX_COMP_ITERS: usize = 512;
const MAX_TOTAL_COMP_STEPS: usize = 8192;
const MAX_MACRO_DEPTH: usize = 16;
/// Stops a script that runs away (macros of macros multiply at every level); a generated character
/// uses some thousands.
const MAX_MACRO_CALLS: usize = 65_536;

/// Count-like arguments (segs, levels, n, degree) must be whole non-negative integers.
fn whole_count(v: f64, ctx: &str) -> Result<usize, String> {
    if v.is_finite() && v >= 0.0 && v.fract() == 0.0 && v <= 1.0e9 {
        Ok(v as usize)
    } else {
        Err(format!("{ctx}: count arguments (segs, levels, n, degree) must be whole numbers >= 0 (got {v})"))
    }
}

/// Whole signed integer helper for `range(start, stop, step)` bounds.
fn whole_int(v: f64, ctx: &str) -> Result<i64, String> {
    if v.is_finite() && v.fract() == 0.0 && v.abs() <= 1.0e9 {
        Ok(v as i64)
    } else {
        Err(format!("{ctx}: range bounds/step must be finite whole integers (got {v})"))
    }
}

/// `axis="x"|"y"|"z"`.
fn axis_arg(v: Option<&Val>, usual: char, ctx: &str) -> Result<char, String> {
    let Some(v) = v else { return Ok(usual) };
    match v {
        Val::Str(s) if matches!(s.trim().to_ascii_lowercase().as_str(), "x" | "y" | "z") => Ok(s.trim().to_ascii_lowercase().chars().next().unwrap_or(usual)),
        Val::Str(s) => Err(format!("{ctx}: axis must be \"x\", \"y\" or \"z\", not \"{s}\"")),
        _ => Err(format!("{ctx}: axis must be \"x\", \"y\" or \"z\" in quotes")),
    }
}

/// Turn a solid standing on Z to lie along `axis=`.
fn turn_to_axis(m: &mut PolyMesh, v: Option<&Val>, ctx: &str) -> Result<(), String> {
    match axis_arg(v, 'z', ctx)? {
        'x' => m.rotate_deg(0.0, 90.0, 0.0),
        'y' => m.rotate_deg(90.0, 0.0, 0.0),
        _ => {}
    }
    Ok(())
}

fn check_finite(v: f64, ctx: &str) -> Result<f64, String> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(format!("{ctx}: non-finite numeric result ({v})"))
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let ab: Vec<char> = a.chars().collect();
    let bb: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=bb.len()).collect();
    let mut curr = vec![0usize; bb.len() + 1];
    for (i, &ca) in ab.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in bb.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[bb.len()]
}

fn check_allowed_kwargs(kw: &HashMap<String, Val>, allowed: &[&str], ctx: &str) -> Result<(), String> {
    if kw.is_empty() {
        return Ok(());
    }
    let mut unknown: Vec<&str> = kw
        .keys()
        .map(|k| k.as_str())
        .filter(|k| !allowed.contains(k))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    unknown.sort_unstable();
    let first = unknown[0];
    let suggestion = allowed
        .iter()
        .map(|&cand| (edit_distance(first, cand), cand))
        .filter(|&(d, _)| d <= 2)
        .min_by_key(|&(d, _)| d)
        .map(|(_, cand)| format!(" — did you mean '{cand}'?"))
        .unwrap_or_default();
    if allowed.is_empty() {
        Err(format!("{ctx}: unknown keyword argument '{first}' (accepts positional arguments only)"))
    } else {
        Err(format!(
            "{ctx}: unknown keyword argument '{first}'{suggestion} (valid: {})",
            allowed.join(", ")
        ))
    }
}

fn warn_if_clamped(scene: &mut Scene, op: &str, param: &str, requested: usize, lo: usize, hi: usize) {
    if requested < lo || requested > hi {
        let clamped = requested.clamp(lo, hi);
        scene.push_warning(format!(
            "{op}: {param}={requested} clamped to {clamped} (supported range {lo}..={hi})"
        ));
    }
}

/// Maximum number of positional arguments each function accepts.
fn max_call_positional(name: &str) -> Option<usize> {
    Some(match name {
        "sqrt" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "abs" | "deg" | "rad" => 1,
        "atan2" => 2,
        "bezier" => 2,
        "nurbs" | "bspline" => 3,
        "nurbs_surface" | "nurbs_surf" => 3,
        "clearance" | "section" => 2,
        "touching" | "clearance_sweep" => 3,
        "features" | "facts" => 1,
        "checkpoint" | "rollback" | "del" | "remove" | "units" | "unit" => 1,
        "separate" => 1,
        "pivot" => 4,
        "joint" => 5,
        "undo" => 0,
        "box" => 3,
        "cyl" | "cylinder" | "prism" => 4,
        "cone" | "frustum" => 4,
        "sphere" => 2,
        "icosphere" | "ico_sphere" => 2,
        "torus" => 3,
        "revolve" => 3,
        "arc_tube" => 7,
        "tube" => 3,
        "extrude2d" => 3,
        "pipe" | "hollow_cyl" => 5,
        "loft" => 3,
        "sheet" => 3,
        "thread" | "helix" => 5,
        "sweep" => 2,
        "text3d" | "text" => 3,
        "gear" => 5,
        "load" | "import" => 2,
        "plane" => 2,
        "circle" => 3,
        "grid" => 4,
        "screw" => 1,
        "skin" => 3,
        "polyhedron" => 2,
        _ => return curve_ops::max_positional(name),
    })
}

/// Most positional arguments each pipeline op reads (not counting the piped mesh).
fn max_pipe_positional(op_name: &str) -> Option<usize> {
    if let Some(n) = uv_ops::max_positional(op_name) {
        return Some(n);
    }
    if let Some(n) = attr_ops::max_positional(op_name) {
        return Some(n);
    }
    if let Some(n) = paint_ops::max_positional(op_name).or_else(|| sheet_ops::max_positional(op_name)).or_else(|| socket_ops::max_positional(op_name)) {
        return Some(n);
    }
    Some(match op_name {
        "add" | "union" | "cut" | "sub" | "diff" | "intersect" => 1,
        "bevel" | "fillet" => 3,
        "shell" | "extrude" | "subsurf" | "subdiv" => 2,
        "inset" => 3,
        "move" | "translate" | "rot" | "rotate" | "scale" => 3,
        "color" => 4,
        "align_z0" => 1,
        "align" => 3,
        "on" | "place_on" => 2,
        "shrinkwrap" | "conform" | "weld" => 2,
        "mat" | "material" => 5,
        "mirror" => 4,
        "merge" | "merge_by_distance" | "symmetrize" => 2,
        "wireframe" => 3,
        "poke" => 2,
        "build" => 1,
        "vertex_random" | "randomize" => 1,
        "tris_to_quads" => 2,
        "beautify" => 1,
        "edge_split" => 1,
        "pattern_linear" | "array" | "pattern_radial" | "radial" => 3,
        "decimate" | "lod" | "remesh" | "group" => 1,
        "pivot" => 3,
        "joint" => 4,
        "flat" => 0,
        "smooth" | "unwrap" | "uv" => 2,
        "solidify" | "thicken" | "deform" | "bisect" => 3,
        "delete" | "bridge" | "extrude_edges" => 1,
        "fill" => 2,
        "triangulate" => 1,
        "smooth_verts" => 2,
        "cast" => 2,
        "convex_hull" => 0,
        "subdivide" => 1,
        "transform" => 1,
        "to_sphere" => 2,
        "snap" => 2,
        "hook" => 2,
        "shrink_fatten" => 2,
        "push_pull" => 2,
        "shear" => 2,
        "tag" => 2,
        "imprint" | "knife" => 2,
        "limited_dissolve" | "dissolve" | "split_nonplanar" | "dissolve_degenerate" => 1,
        "make_planar" => 2,
        "split_concave" | "delete_loose" => 0,
        _ => return None,
    })
}

fn check_positional_count(n: usize, max: Option<usize>, allowed_kw: Option<&[&str]>, ctx: &str) -> Result<(), String> {
    let Some(max) = max else { return Ok(()) };
    if n <= max {
        return Ok(());
    }
    let kws = match allowed_kw {
        Some(k) if !k.is_empty() => format!("; keywords: {}", k.join(", ")),
        _ => String::new(),
    };
    Err(format!("{ctx}: takes at most {max} positional argument(s), got {n}{kws}"))
}

const CALL_NAMES: &[&str] = &[
    "box", "cyl", "cylinder", "prism", "cone", "frustum", "sphere", "icosphere", "ico_sphere", "torus", "revolve", "arc_tube", "tube", "extrude2d",
    "pipe", "hollow_cyl", "loft", "sheet", "thread", "helix", "sweep", "text3d", "text", "gear", "load", "import", "bezier", "nurbs",
    "bspline", "nurbs_surface", "nurbs_surf", "clearance", "clearance_sweep", "touching", "section", "features", "facts", "checkpoint", "rollback", "undo", "units", "unit", "del", "remove", "separate", "group", "pivot", "joint", "inst", "instance", "sqrt", "sin",
    "cos", "tan", "asin", "acos", "atan", "atan2", "abs", "deg", "rad",
    "plane", "circle", "grid", "screw", "skin", "polyhedron",
];

const PIPE_OP_NAMES: &[&str] = &[
    "add", "union", "cut", "sub", "diff", "intersect", "bevel", "fillet", "shell", "extrude", "inset", "subsurf",
    "subdiv", "move", "translate", "rot", "rotate", "scale", "align_z0", "align", "on", "place_on", "shrinkwrap", "conform", "weld",
    "mat", "material", "color", "mirror", "pattern_linear", "array", "pattern_radial", "radial", "decimate", "lod", "smooth", "flat",
    "solidify", "deform", "unwrap", "uv", "remesh", "bisect", "group", "pivot", "joint", "triangulate", "smooth_verts", "cast", "convex_hull", "subdivide",
    "transform", "tag", "shear", "push_pull", "shrink_fatten", "hook", "snap", "to_sphere",
    "thicken", "delete", "fill", "extrude_edges", "bridge",
    "imprint", "knife",
    "merge", "merge_by_distance", "symmetrize", "wireframe",
    "poke", "build", "vertex_random", "randomize", "tris_to_quads", "beautify", "edge_split",
    "limited_dissolve", "dissolve", "make_planar", "split_nonplanar", "split_concave", "delete_loose", "dissolve_degenerate",
];

/// " — did you mean 'x'?" for the closest known name, plus the full list of accepted names.
fn unknown_name_hint(name: &str, known: &[&str]) -> String {
    let lower = name.to_lowercase();
    let best = known.iter().map(|k| (edit_distance(&lower, k), *k)).min();
    let suggestion = match best {
        Some((d, k)) if d <= 2.max(name.len() / 3) => format!(" (did you mean '{k}'?)"),
        _ => String::new(),
    };
    format!("{suggestion}; accepted: {}", known.join(", "))
}

/// Append a compact 1-line usage signature when a progressive-topic op fails so agents can self-correct without an extra `inspect(topic=...)` turn.
/// The note for an op that works about the part origin (Blender's object origin) by default:
/// only when the origin is not (0,0,0) and no option of the op puts the centre elsewhere, so
/// ordinary output stays as short as before.
fn origin_use_note(op: &str, pos: &[Val], kw: &HashMap<String, Val>, origin: Vec3) -> Option<String> {
    if origin == Vec3::ZERO {
        return None;
    }
    let word = |k: &str, i: usize| -> Option<String> {
        kw.get(k).or_else(|| pos.get(i)).and_then(|v| if let Val::Str(s) = v { Some(s.trim().to_ascii_lowercase()) } else { None })
    };
    let uses = match op {
        "deform" => {
            let mode = word("mode", 0).unwrap_or_else(|| "twist".into());
            ["twist", "bend", "taper", "stretch"].contains(&mode.as_str()) && !kw.contains_key("origin")
        }
        "wave" => true,
        "cast" => !kw.contains_key("center"),
        "normal_edit" => !kw.contains_key("center"),
        "displace" => kw.contains_key("texture") || kw.contains_key("tex") || matches!(pos.get(1), Some(Val::Str(_))),
        "vweight_proximity" => !kw.contains_key("origin") && word("mode", usize::MAX).is_none_or(|m| m == "object"),
        _ => false,
    };
    let global = op == "displace"
        && (word("space", usize::MAX).is_some_and(|s| s == "global" || s == "world")
            || word("texture_coords", usize::MAX).is_some_and(|s| s != "local"));
    (uses && !global).then(|| format!("{op}: about the part origin ({:.4}, {:.4}, {:.4}), as Blender's object origin", origin.x, origin.y, origin.z))
}

/// What a simplifying op did to the part's size and volume, when either moved by over 2 percent.
fn shape_change_note(op: &str, size: marmor_core::math::Vec3, vol: f64, out: &PolyMesh) -> Option<String> {
    const TOLD: f64 = 0.02;
    let now = out.aabb().size();
    let moved = |a: f64, b: f64| if a.abs() > 1e-9 { b / a - 1.0 } else { 0.0 };
    let mut told: Vec<String> = [("x", size.x, now.x), ("y", size.y, now.y), ("z", size.z, now.z)]
        .into_iter()
        .filter(|&(_, a, b)| moved(a, b).abs() > TOLD)
        .map(|(n, a, b)| format!("size {n} {a:.3} -> {b:.3} ({:+.0}%)", 100.0 * moved(a, b)))
        .collect();
    if !out.surface {
        let v = moved(vol, out.signed_volume().abs());
        if v.abs() > TOLD {
            told.push(format!("volume {:+.0}%", 100.0 * v));
        }
    }
    (!told.is_empty()).then(|| format!("{op}() changed the shape: {}", told.join(", ")))
}

fn attach_topic_usage_hint(name: &str, err: String) -> String {
    if let Some(usage) = crate::op_usage_hint(name) {
        if !err.contains("usage:") {
            return format!("{err} (usage: {usage})");
        }
    }
    err
}

/// Faces `mat(...)` / `color(...)` colour: `faces=` takes any face selector expression
/// (`"top and z>0.4"`, `"tag:cap or tag:rim"`, `"normal:+x"`); `tag=` names one tag. A `faces=`
/// string that is exactly a tag on the part keeps its earlier meaning (the faces with that tag),
/// so scripts written for the tag-only form give the same result. `None` = the whole part.
fn material_faces(mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<Option<Vec<usize>>, String> {
    let tagged = |t: &str| (0..mesh.faces.len()).filter(|&fi| mesh.faces[fi].has_tag(t)).collect::<Vec<_>>();
    if let Some(v) = kw.get("faces") {
        let s = v.as_str(ctx)?;
        if mesh.faces.iter().any(|f| f.has_tag(s)) {
            return Ok(Some(tagged(s)));
        }
        let sel = FaceSelector::parse_simple(s).map_err(|e| format!("{ctx}: faces: {e}"))?;
        return Ok(Some(sel.select(mesh)));
    }
    match kw.get("tag") {
        Some(v) => Ok(Some(tagged(v.as_str(ctx)?))),
        None => Ok(None),
    }
}

/// The textures and texture options of a `mat()` call (`None` when it has none). `alpha` is the
/// scalar opacity, `name` that of the material. Warns when the painted faces have no UVs for the images.
fn material_maps(
    scene: &mut Scene,
    mesh: &PolyMesh,
    kw: &HashMap<String, Val>,
    alpha: f32,
    faces: Option<&[usize]>,
    preset: Option<&marmor_core::texture::MaterialMaps>,
    (name, ctx): (&str, &str),
) -> Result<Option<std::sync::Arc<marmor_core::texture::MaterialMaps>>, String> {
    use marmor_core::texture::{AlphaMode, MapSources};
    const KEYS: [&str; 30] = [
        "color_map", "opacity_map", "metallic_map", "roughness_map", "ao_map", "orm_map", "normal_map", "normal", "emissive_map",
        "normal_strength", "ao_strength", "alpha_mode", "alpha_cutoff", "uv_scale", "uv_offset", "uv_rotate", "clearcoat", "clearcoat_map",
        "sheen", "sheen_roughness", "anisotropy", "anisotropy_rotation", "iridescence", "iridescence_ior", "iridescence_thickness", "thickness", "attenuation_color",
        "attenuation_distance", "specular", "dispersion",
    ];
    // What the call leaves out keeps the value of its `preset=`.
    let usual = preset.cloned().unwrap_or_default();
    let coated = usual.clearcoat > 0.0 && kw.contains_key("clearcoat_roughness");
    if !coated && !KEYS.iter().any(|k| kw.contains_key(*k)) {
        return match ["normal_format", "clearcoat_roughness"].iter().find(|k| kw.contains_key(**k)) {
            Some(k) => Err(format!("{ctx}: {k}= needs {}=", if *k == "normal_format" { "normal_map" } else { "clearcoat" })),
            None => Ok(None),
        };
    }
    let mut image = |key: &str| -> Result<Option<_>, String> {
        let Some(v) = kw.get(key) else { return Ok(None) };
        let path = v.as_str(ctx)?;
        scene.load_texture(path).map(Some).map_err(|e| format!("{ctx}: {key}: {e}"))
    };
    let src = MapSources {
        color: image("color_map")?,
        opacity: image("opacity_map")?,
        metallic: image("metallic_map")?,
        roughness: image("roughness_map")?,
        ao: image("ao_map")?,
        orm: image("orm_map")?,
        normal: match image("normal_map")? {
            Some(t) => Some(t),
            None => image("normal")?,
        },
        normal_directx: match kw.get("normal_format").map(|v| v.as_str(ctx)).transpose()? {
            None | Some("opengl") => false,
            Some("directx") => true,
            Some(o) => return Err(format!("{ctx}: normal_format '{o}' (use \"opengl\", green up, or \"directx\", green down)")),
        },
        emissive: image("emissive_map")?,
        clearcoat: image("clearcoat_map")?,
    };
    let mut maps = src.build(name, &mut scene.textures).map_err(|e| format!("{ctx}: {e}"))?;
    let num = |key: &str, d: f32, lo: f64, hi: f64| -> Result<f32, String> {
        match kw.get(key) {
            None => Ok(d),
            Some(v) => Ok(v.as_num(ctx)?.clamp(lo, hi) as f32),
        }
    };
    let pair = |key: &str, d: [f32; 2]| -> Result<[f32; 2], String> {
        match kw.get(key) {
            None => Ok(d),
            Some(Val::Num(x)) if key == "uv_scale" => Ok([*x as f32; 2]),
            Some(Val::List(v)) if v.len() == 2 => Ok([v[0].as_num(ctx)? as f32, v[1].as_num(ctx)? as f32]),
            Some(_) => Err(format!("{ctx}: {key}= takes (u, v){}", if key == "uv_scale" { " or one number" } else { "" })),
        }
    };
    maps.normal_strength = num("normal_strength", 1.0, 0.0, 10.0)?;
    maps.ao_strength = num("ao_strength", 1.0, 0.0, 1.0)?;
    maps.clearcoat = num("clearcoat", if maps.clearcoat_map.is_some() { 1.0 } else { usual.clearcoat }, 0.0, 1.0)?;
    maps.clearcoat_roughness = num("clearcoat_roughness", usual.clearcoat_roughness, 0.0, 1.0)?;
    maps.finish = finish(kw, usual.finish, ctx)?;
    maps.uv.scale = pair("uv_scale", [1.0, 1.0])?;
    maps.uv.offset = pair("uv_offset", [0.0, 0.0])?;
    maps.uv.rotate_deg = num("uv_rotate", 0.0, -36000.0, 36000.0)?;
    maps.shared = kw.get("shared").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    let cutoff = num("alpha_cutoff", 0.5, 0.0, 1.0)?;
    maps.alpha = match kw.get("alpha_mode").map(|v| v.as_str(ctx)).transpose()? {
        Some("opaque") => AlphaMode::Opaque,
        Some("mask") => AlphaMode::Mask(cutoff),
        Some("blend") => AlphaMode::Blend,
        Some(o) => return Err(format!("{ctx}: alpha_mode '{o}' (use \"opaque\", \"mask\" or \"blend\")")),
        None if kw.contains_key("alpha_cutoff") => AlphaMode::Mask(cutoff),
        None if alpha < 1.0 - 1e-4 => AlphaMode::Blend,
        None => maps.alpha,
    };
    if maps.has_textures() {
        let bare = |fi: usize| mesh.faces[fi].uvs.len() != mesh.faces[fi].verts.len();
        let (n, total) = match faces {
            Some(f) => (f.iter().filter(|&&fi| bare(fi)).count(), f.len()),
            None => ((0..mesh.faces.len()).filter(|&fi| bare(fi)).count(), mesh.faces.len()),
        };
        if n > 0 {
            scene.push_warning(format!("{ctx}: {n} of {total} textured faces have no UVs and show one texel of the image; add unwrap() or uv_project()"));
        }
    }
    Ok(Some(std::sync::Arc::new(maps)))
}

/// Sheen, brushing, iridescence, depth and reflection of a `mat()` call.
fn finish(kw: &HashMap<String, Val>, d: marmor_core::texture::Finish, ctx: &str) -> Result<marmor_core::texture::Finish, String> {
    let num = |key: &str, d: f32, lo: f64, hi: f64| -> Result<f32, String> {
        let Some(v) = kw.get(key) else { return Ok(d) };
        let v = v.as_num(ctx)?;
        if !(lo..=hi).contains(&v) {
            return Err(format!("{ctx}: {key} must be between {lo} and {hi} (got {v})"));
        }
        Ok(v as f32)
    };
    // A colour, or one number for grey.
    let rgb = |key: &str, d: [f32; 3]| -> Result<[f32; 3], String> {
        match kw.get(key) {
            None => Ok(d),
            Some(Val::Num(v)) => Ok([v.clamp(0.0, 1.0) as f32; 3]),
            Some(v) => {
                let c = marmor_core::export::srgb_rgba_to_linear(v.as_rgba(ctx)?);
                Ok([c[0], c[1], c[2]])
            }
        }
    };
    let (sheen, brushed, film, thick) = (d.has_sheen(), d.anisotropy > 0.0, d.iridescence > 0.0, d.thickness > 0.0);
    for (key, needs, has) in [
        ("sheen_roughness", "sheen", sheen), ("anisotropy_rotation", "anisotropy", brushed), ("iridescence_ior", "iridescence", film),
        ("iridescence_thickness", "iridescence", film), ("attenuation_color", "thickness", thick), ("attenuation_distance", "thickness", thick),
    ] {
        if kw.contains_key(key) && !has && !kw.contains_key(needs) {
            return Err(format!("{ctx}: {key}= needs {needs}="));
        }
    }
    let (specular, specular_color) = match kw.get("specular") {
        None => (d.specular, d.specular_color),
        Some(Val::Num(_)) => (num("specular", 1.0, 0.0, 1.0)?, d.specular_color),
        Some(_) => (1.0, rgb("specular", d.specular_color)?),
    };
    Ok(marmor_core::texture::Finish {
        sheen: rgb("sheen", d.sheen)?,
        sheen_roughness: num("sheen_roughness", if sheen { d.sheen_roughness } else { 0.4 }, 0.0, 1.0)?,
        anisotropy: num("anisotropy", d.anisotropy, 0.0, 1.0)?,
        anisotropy_turn: num("anisotropy_rotation", d.anisotropy_turn, -36000.0, 36000.0)?,
        iridescence: num("iridescence", d.iridescence, 0.0, 1.0)?,
        iridescence_ior: num("iridescence_ior", d.iridescence_ior, 1.0, 3.0)?,
        iridescence_thickness: num("iridescence_thickness", d.iridescence_thickness, 0.0, 2000.0)?,
        thickness: num("thickness", d.thickness, 0.0, 1e6)?,
        tint: rgb("attenuation_color", d.tint)?,
        tint_distance: num("attenuation_distance", if kw.contains_key("attenuation_color") { kw.get("thickness").map_or(Ok(f64::from(d.thickness)), |v| v.as_num(ctx))? as f32 } else { d.tint_distance }, 0.0, 1e9)?,
        specular,
        specular_color,
        dispersion: num("dispersion", d.dispersion, 0.0, 10.0)?,
    })
}

/// Gems for `mat(preset=)`. They are plain values, so they need no place in the catalogue of
/// painted materials.
const GEMS: &str = "ruby, emerald, sapphire, amethyst, diamond";

fn scalar_gem_preset(name: &str) -> Option<marmor_core::Material> {
    let (color, transmission, ior) = match name {
        "ruby" => ([0.48, 0.015, 0.03, 1.0], 0.35_f32, 1.77_f32),
        "emerald" => ([0.02, 0.36, 0.14, 1.0], 0.35, 1.58),
        "sapphire" => ([0.03, 0.10, 0.52, 1.0], 0.35, 1.77),
        "amethyst" => ([0.34, 0.08, 0.48, 1.0], 0.40, 1.55),
        "diamond" => ([0.96, 0.98, 1.00, 1.0], 0.92, 2.42),
        _ => return None,
    };
    let maps = marmor_core::texture::MaterialMaps { clearcoat: 0.65, clearcoat_roughness: 0.05, ..Default::default() };
    Some(marmor_core::Material {
        name: name.into(),
        color,
        metallic: 0.0,
        roughness: 0.05,
        transmission,
        ior,
        maps: Some(std::sync::Arc::new(maps)),
        ..marmor_core::Material::default()
    })
}

/// The plain values of a catalogue material, and whether its look also depends on painted layers
/// (grain, pattern, worn edges, rust), which only `smart_mat` and a bake can show. Dirt, dust and
/// scratches do not count: every material has them.
fn scalar_preset(name: &str, ctx: &str) -> Result<(marmor_core::Material, bool), String> {
    use marmor_core::paint_presets::{preset, Settings, Tag, Weather};
    if let Some(gem) = scalar_gem_preset(name) {
        return Ok((gem, false));
    }
    let weather = Weather { dirt: Some(0.0), scratches: Some(0.0), dust: Some(0.0), ..Weather::default() };
    let (mat, layers) = preset(name, &Settings { weather, ..Settings::default() }, Tag { space: 0, seed: 0, preset: true })
        .map_err(|e| format!("{ctx}: {e}. Gems (mat only): {GEMS}"))?;
    Ok((mat, layers.iter().any(|l| l.color.is_some() && l.opacity > 0.0)))
}

/// The material a `mat(...)` call describes (also the images of a sheet).
fn material_from(scene: &mut Scene, mesh: &PolyMesh, kw: &HashMap<String, Val>, pos: &[Val], faces: Option<&[usize]>, ctx: &str) -> Result<marmor_core::Material, String> {
    let mname = kw.get("name").or_else(|| pos.first()).map(|v| v.as_str(ctx)).transpose()?.unwrap_or("mat").to_string();
    let base_preset = match kw.get("preset").map(|v| v.as_str(ctx)).transpose()? {
        None => None,
        Some(preset) => {
            let (mat, painted) = scalar_preset(preset, ctx)?;
            if painted {
                scene.push_note(format!("mat: preset=\"{preset}\" gives the plain values only; its grain, wear or rust need smart_mat(\"{preset}\") and bake()"));
            }
            Some(mat)
        }
    };
    let mut rgba = if let Some(cv) = kw.get("color").or_else(|| pos.get(1)) {
        cv.as_rgba(ctx)?
    } else if let Some(p) = base_preset.as_ref().filter(|_| !kw.contains_key("color_map")) {
        p.color
    } else {
        // An image is multiplied by the scalar value, so without one the image is used as it is.
        if kw.contains_key("color_map") { [1.0; 4] } else { [0.78, 0.80, 0.84, 1.0] }
    };
    let orm = kw.contains_key("orm_map");
    // An image in the call replaces the preset's value; a scalar in the call replaces both.
    let def_m = if orm || kw.contains_key("metallic_map") { 1.0 } else { base_preset.as_ref().map_or(0.0, |p| p.metallic) };
    let def_r = if orm || kw.contains_key("roughness_map") { 1.0 } else { base_preset.as_ref().map_or(0.5, |p| p.roughness) };
    let metallic = kw.get("metallic").or_else(|| kw.get("m")).or_else(|| pos.get(2)).map(|v| v.as_num(ctx)).transpose()?.map(|v| v as f32).unwrap_or(def_m);
    let roughness = kw.get("roughness").or_else(|| kw.get("r")).or_else(|| pos.get(3)).map(|v| v.as_num(ctx)).transpose()?.map(|v| v as f32).unwrap_or(def_r);
    if let Some(av) = kw.get("alpha").or_else(|| kw.get("opacity")).or_else(|| kw.get("a")).or_else(|| pos.get(4)) {
        rgba[3] = av.as_num(ctx)? as f32;
    }
    rgba = [
        rgba[0].clamp(0.0, 1.0),
        rgba[1].clamp(0.0, 1.0),
        rgba[2].clamp(0.0, 1.0),
        rgba[3].clamp(0.0, 1.0),
    ];
    let emissive = if let Some(ev) = kw.get("emissive") {
        let v = if matches!(ev, Val::Str(_)) {
            let c = ev.as_rgba(ctx)?;
            [c[0], c[1], c[2]]
        } else {
            let v = ev.as_vec3(ctx)?;
            [v.x as f32, v.y as f32, v.z as f32]
        };
        v.map(|c| c.clamp(0.0, 1.0))
    } else if kw.contains_key("emissive_map") {
        [1.0, 1.0, 1.0]
    } else if let Some(ref p) = base_preset {
        p.emissive
    } else {
        [0.0, 0.0, 0.0]
    };
    let emissive_strength = kw
        .get("emissive_strength")
        .map(|v| v.as_num(ctx))
        .transpose()?
        .map(|v| v as f32)
        .unwrap_or_else(|| base_preset.as_ref().map_or(1.0, |p| p.emissive_strength));
    let transmission = kw
        .get("transmission")
        .map(|v| v.as_num(ctx))
        .transpose()?
        .map(|v| v as f32)
        .unwrap_or_else(|| base_preset.as_ref().map_or(0.0, |p| p.transmission));
    let ior = kw
        .get("ior")
        .map(|v| v.as_num(ctx))
        .transpose()?
        .map(|v| v as f32)
        .unwrap_or_else(|| base_preset.as_ref().map_or(1.5, |p| p.ior));
    let double_sided = kw
        .get("double_sided")
        .map(|v| v.as_bool(ctx))
        .transpose()?
        .unwrap_or_else(|| base_preset.as_ref().is_some_and(|p| p.double_sided));
    let usual = base_preset.and_then(|p| p.maps);
    let maps = material_maps(scene, mesh, kw, rgba[3], faces, usual.as_deref(), (&mname, ctx))?.or(usual);
    Ok(marmor_core::Material {
        name: mname,
        color: rgba,
        metallic: metallic.clamp(0.0, 1.0),
        roughness: roughness.clamp(0.0, 1.0),
        emissive,
        emissive_strength: emissive_strength.fmax(0.0),
        transmission: transmission.clamp(0.0, 1.0),
        ior: ior.clamp(1.0, 3.0),
        double_sided,
        maps,
        paint: None,
    })
}

/// Assign `mat` to `faces` (all faces when `None`); untouched faces keep their material (slot 0
/// = the default when the part had none). Warns when the selection matched nothing.
fn assign_material_to(scene: &mut Scene, mesh: &mut PolyMesh, mat: marmor_core::Material, faces: Option<Vec<usize>>, ctx: &str) {
    let Some(faces) = faces else {
        mesh.assign_material(mat, None);
        return;
    };
    if mesh.materials.is_empty() {
        mesh.materials.push(marmor_core::Material::default());
    }
    let id = mesh.add_material(mat);
    if faces.is_empty() {
        scene.push_warning(format!("{ctx}: faces=/tag= matched no faces; the material is unused"));
    }
    for fi in faces {
        mesh.faces[fi].mat_id = id;
    }
}

/// `bevel(material=)`: a material slot index of the part (`-1` = the faces beside the band, the
/// default) or the name of one of its materials.
/// A bevel's custom profile: a preset name (Blender's "line", "support_loops", "cornice_molding",
/// "crown_molding", "steps"; "supports", "cornice", "crown" too) or the points of the curve from
/// (1, 0) to (0, 1), each `(x, y)` or `(x, y, handle)` with handle "auto" (default), "vector",
/// "free" or "aligned" (or a pair, one per side), a free or aligned point optionally followed by
/// its two handle positions: `(x, y, "free", (hx1, hy1), (hx2, hy2))`.
fn bevel_custom_profile(v: &Val, sampling: marmor_core::curve_profile::ProfileSampling, ctx: &str) -> Result<marmor_core::curve_profile::CustomProfile, String> {
    use marmor_core::curve_profile::{CustomProfile, HandleType, ProfilePoint, ProfilePreset};
    let usage = "profile= takes a number 0..1 (the superellipse), a preset (\"line\", \"support_loops\", \"cornice\", \"crown\", \"steps\") or the points of a custom profile [(1, 0), (x, y[, \"auto\"|\"vector\"|\"free\"|\"aligned\"]), ..., (0, 1)]";
    match v {
        Val::Str(name) => ProfilePreset::parse(name).map(|p| CustomProfile::preset(p, sampling)).ok_or_else(|| format!("{ctx}: unknown profile preset \"{name}\"; {usage}")),
        Val::List(items) => {
            let mut pts = Vec::with_capacity(items.len());
            for it in items {
                let Val::List(q) = it else { return Err(format!("{ctx}: {usage}")) };
                if !(2..=5).contains(&q.len()) || q.len() == 4 {
                    return Err(format!("{ctx}: a profile point is (x, y), (x, y, handle) or (x, y, handle, (hx1, hy1), (hx2, hy2)); {usage}"));
                }
                let (x, y) = (q[0].as_num(ctx)?, q[1].as_num(ctx)?);
                let (h1, h2) = match q.get(2) {
                    None => (HandleType::Auto, HandleType::Auto),
                    Some(Val::Str(h)) => {
                        let h = HandleType::parse(h).map_err(|e| format!("{ctx}: {e}"))?;
                        (h, h)
                    }
                    Some(Val::List(hs)) if hs.len() == 2 => (
                        HandleType::parse(hs[0].as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                        HandleType::parse(hs[1].as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                    ),
                    Some(_) => return Err(format!("{ctx}: a profile point's handle is \"auto\", \"vector\", \"free\" or \"aligned\" (or a pair of them)")),
                };
                let mut p = ProfilePoint { x, y, h1, h2, h1_loc: None, h2_loc: None };
                if q.len() == 5 {
                    let free = |h: HandleType| matches!(h, HandleType::Free | HandleType::Aligned);
                    if !free(h1) && !free(h2) {
                        return Err(format!("{ctx}: handle positions belong to a \"free\" or \"aligned\" profile point"));
                    }
                    let loc = |w: &Val| -> Result<(f64, f64), String> {
                        match w {
                            Val::List(c) if c.len() == 2 => Ok((c[0].as_num(ctx)?, c[1].as_num(ctx)?)),
                            _ => Err(format!("{ctx}: a profile handle position is (x, y)")),
                        }
                    };
                    p.h1_loc = free(h1).then(|| loc(&q[3])).transpose()?;
                    p.h2_loc = free(h2).then(|| loc(&q[4])).transpose()?;
                }
                pts.push(p);
            }
            CustomProfile::points(pts, sampling).map_err(|e| format!("{ctx}: {e}"))
        }
        _ => Err(format!("{ctx}: {usage}")),
    }
}

fn bevel_material(mesh: &PolyMesh, v: &Val, ctx: &str) -> Result<Option<u16>, String> {
    let slots = mesh.materials.len().max(1);
    let names = || mesh.materials.iter().map(|m| format!("\"{}\"", m.name)).collect::<Vec<_>>().join(", ");
    match v {
        Val::Str(name) => match mesh.materials.iter().position(|m| &m.name == name) {
            Some(i) => Ok(Some(i as u16)),
            None if mesh.materials.is_empty() => Err(format!("{ctx}: material=\"{name}\": the part has no materials yet (give it some with mat(...) first)")),
            None => Err(format!("{ctx}: material=\"{name}\" is not one of the part's materials ({})", names())),
        },
        _ => {
            let i = v.as_num(ctx)?;
            if i == -1.0 {
                return Ok(None);
            }
            if i.fract() != 0.0 || i < 0.0 || i >= slots as f64 {
                return Err(format!("{ctx}: material={i} must be -1 (the faces beside the band) or a slot index 0..{} of the part", slots - 1));
            }
            Ok(Some(i as u16))
        }
    }
}

fn is_reserved_constant(name: &str) -> bool {
    matches!(name, "true" | "True" | "false" | "False" | "pi" | "PI")
}

fn is_bare_selector_kw(id: &str) -> bool {
    matches!(
        id,
        "vertical"
            | "horizontal"
            | "top_rim"
            | "bottom_rim"
            | "outer_rim"
            | "rim"
            | "sharp"
            | "convex"
            | "concave"
            | "boundary"
            | "interior"
            | "loose"
            | "ungrouped"
            | "all"
            | "top"
            | "bottom"
            | "front"
            | "back"
            | "left"
            | "right"
            | "sides"
            | "side"
            | "x"
            | "y"
            | "z"
            | "min"
            | "center"
            | "mid"
            | "max"
    )
}

/// Built-in names younger than 0.7.0. A script may have had a macro of that name all along, so its
/// own `def` wins. Every new operation or function belongs here.
const YIELDING: &[&str] =
    &["animate", "attach", "clearance_sweep", "cracks", "frost", "moss", "mud", "oil", "peel", "polyhedron", "smudges", "snow", "socket", "soot", "stains", "sun_fade", "touching", "uv_rectify", "wet"];

fn is_builtin_name(name: &str) -> bool {
    CALL_NAMES.contains(&name)
        || curve_ops::CALLS.contains(&name)
        || PIPE_OP_NAMES.contains(&name)
        || deform_ops::FUNCS.contains(&name)
        || deform_ops::OPS.contains(&name)
        || topo_ops::OPS.contains(&name)
        || topo_ops::WIRE_OPS.contains(&name)
        || uv_ops::OPS.contains(&name)
        || proc_ops::is_builtin(name)
        || attr_ops::OPS.contains(&name)
        || paint_ops::OPS.contains(&name)
        || paint_ops::CALLS.contains(&name)
        || sheet_ops::OPS.contains(&name)
        || sheet_ops::CALLS.contains(&name)
        || anim_ops::CALLS.contains(&name)
        || socket_ops::CALLS.contains(&name)
        || socket_ops::OPS.contains(&name)
        || matches!(name, "def" | "for" | "in" | "range" | "if" | "else")
        || is_reserved_constant(name)
}

/// Every name the evaluator dispatches after `|` (from the dispatch tables), sorted. For the
/// grammar coverage test: grammar/marmor_pipe.gbnf must list each one in its `pipe-op` rule.
#[doc(hidden)]
pub fn known_pipe_ops() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = PIPE_OP_NAMES
        .iter()
        .chain(deform_ops::OPS)
        .chain(topo_ops::OPS)
        .chain(topo_ops::WIRE_OPS)
        .chain(uv_ops::OPS)
        .chain(attr_ops::OPS)
        .chain(paint_ops::OPS)
        .chain(sheet_ops::OPS)
        .chain(socket_ops::OPS)
        .chain(attr_ops::VGROUP_DEFORMERS)
        .chain(curve_ops::PATH_PIPE_OPS)
        .copied()
        .chain(proc_ops::pipe_ops())
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Every function name the evaluator knows as a call (`name(...)`), sorted.
#[doc(hidden)]
pub fn known_calls() -> Vec<&'static str> {
    let mut v: Vec<&'static str> =
        CALL_NAMES.iter().chain(paint_ops::CALLS).chain(sheet_ops::CALLS).chain(anim_ops::CALLS).chain(socket_ops::CALLS).chain(curve_ops::CALLS).chain(deform_ops::FUNCS).copied().chain(proc_ops::known()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

fn allowed_call_kwargs(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "sqrt" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "abs" | "deg" | "rad" => &["x"],
        "atan2" => &["y", "x"],
        "bezier" => &["points", "pts", "segs", "segments"],
        "nurbs" | "bspline" => &["points", "pts", "degree", "deg", "segs", "segments", "weights", "cyclic", "knots", "resolution_u"],
        "nurbs_surface" | "nurbs_surf" => {
            &["points", "pts", "grid", "net", "degree", "deg", "segs", "segments", "weights", "closed", "closed_u", "wrap_u"]
        }
        "clearance" => &["a", "b"],
        "clearance_sweep" => &["part", "others", "steps"],
        "touching" => &["a", "b", "depth"],
        "section" => &["part", "p", "z"],
        "features" | "facts" => &["part", "p"],
        "checkpoint" | "rollback" | "del" | "remove" => &["name", "tag"],
        "separate" => &["part", "name", "by", "prefix", "faces", "keep"],
        "group" => &["path", "name", "parts", "children"],
        "pivot" => &["part", "name", "at"],
        "joint" => &["part", "child", "parent", "type", "kind", "axis", "limits", "pivot"],
        "inst" | "instance" => &["part", "mesh", "proto", "at", "pos", "rot", "rotate", "scale", "group", "parent", "name"],
        "units" | "unit" => &["name", "unit"],
        "undo" => &[],
        "box" => &["sx", "x", "w", "width", "sy", "y", "d", "depth", "sz", "z", "h", "height", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "cyl" | "cylinder" | "prism" => &["r", "radius", "h", "height", "len", "length", "segs", "segments", "sides", "axis", "fill", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "cone" | "frustum" => &["r0", "r_bot", "r_bottom", "r1", "r_top", "h", "height", "segs", "segments", "axis", "fill", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "sphere" => &["r", "radius", "segs", "segments", "rings", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "icosphere" | "ico_sphere" => &["r", "radius", "subdivs", "subdivisions", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "torus" => &["R", "major", "r", "minor", "exterior", "interior", "segs", "segments", "rings", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "revolve" => &["profile", "points", "pts", "segs", "segments", "angle", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "arc_tube" => &["center", "at", "rx", "r_x", "rz", "r_z", "start", "start_deg", "a0", "end", "end_deg", "a1", "r", "tube_r", "radius", "segs", "segments", "arc_segs", "rot", "rotate", "z0"],
        "tube" => &[
            "points", "pts", "r", "radius", "segs", "segments", "closed", "cap", "caps", "cap_start", "cap_end", "taper", "tilt", "fill", "rot", "rotate", "at",
            "center", "z0", "bevel_resolution", "bezier", "nurbs", "resolution_u", "extrude", "fill_caps", "degree", "knots", "weights", "corners",
            "calc_uvs",
        ],
        "extrude2d" => &["points", "pts", "z0", "z1", "holes", "rot", "rotate", "at", "center", "calc_uvs"],
        "pipe" | "hollow_cyl" => &["r_out", "ro", "outer", "r", "r_in", "ri", "inner", "h", "height", "len", "length", "segs", "segments", "axis", "rot", "rotate", "at", "center", "z0"],
        "loft" => &["sections", "profiles", "segs", "segments", "thickness", "t", "wall", "align", "exact", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "sheet" => &["rows", "grid", "points", "pts", "thickness", "t", "wall", "wrap_u", "closed", "uv", "rot", "rotate", "at", "center", "z0"],
        "thread" | "helix" => &["r_minor", "r_min", "r_in", "r0", "r", "r_major", "r_maj", "r_out", "r1", "pitch", "p", "turns", "n", "segs", "segments", "rot", "rotate", "at", "center", "z0"],
        "sweep" => &["profile", "path", "closed", "scale_end", "taper", "twist", "twist_deg", "r", "radius", "tilt", "corners", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "text3d" | "text" => &[
            "text", "size", "h", "height", "depth", "d", "t", "rot", "rotate", "at", "center", "z0", "font", "spacing", "align",
            "line_spacing", "bevel", "bevel_segs", "kerning", "path", "resolution", "word_spacing", "align_y", "offset_x", "offset_y",
            "shear", "box", "boxes", "overflow", "underline", "underline_position", "underline_height", "small_caps", "small_caps_scale",
            "bold", "italic", "bold_font", "italic_font", "bold_italic_font", "extrude", "bend", "fill", "bevel_depth", "bevel_resolution",
            "offset", "calc_uvs",
        ],
        "gear" => &["teeth", "z", "n", "module", "m", "h", "height", "pressure_angle", "pa", "bore", "bore_r", "rot", "rotate", "at", "center", "z0"],
        "load" | "import" => &["path", "file", "yup", "weld", "parts", "clips", "rot", "rotate", "at", "center", "z0"],
        "plane" => &["sx", "x", "w", "width", "size", "sy", "y", "d", "depth", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "circle" => &["r", "radius", "segs", "segments", "sides", "fill", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "grid" => &["sx", "x", "w", "width", "size", "sy", "y", "d", "depth", "nx", "ny", "rot", "rotate", "at", "center", "z0", "calc_uvs"],
        "screw" => &["profile", "points", "pts", "axis", "origin", "angle", "screw", "steps", "iterations", "flip", "merge", "smooth", "calc_uvs", "stretch_u", "stretch_v", "rot", "rotate", "at", "center", "z0"],
        "skin" => &["points", "pts", "edges", "radius", "radii", "r", "voxel", "method", "root", "loose", "branch_smoothing", "symmetry", "smooth", "rot", "rotate", "at", "center", "z0"],
        "polyhedron" => &["points", "pts", "verts", "faces", "tags", "weights", "rot", "rotate", "at", "center", "z0"],
        _ => return curve_ops::allowed_kwargs(name),
    })
}

fn allowed_pipe_kwargs(op_name: &str) -> Option<&'static [&'static str]> {
    if let Some(k) = uv_ops::allowed_kwargs(op_name) {
        return Some(k);
    }
    if let Some(k) = attr_ops::allowed_kwargs(op_name) {
        return Some(k);
    }
    if let Some(k) = paint_ops::allowed_kwargs(op_name).or_else(|| sheet_ops::allowed_kwargs(op_name)).or_else(|| socket_ops::allowed_kwargs(op_name)) {
        return Some(k);
    }
    Some(match op_name {
        "add" | "union" => &["other", "at", "blend", "material_mode"],
        "cut" | "sub" | "diff" | "intersect" => &["other", "at", "material_mode"],
        "weld" => &["other", "r", "radius", "segs"],
        "bevel" => &["edges", "w", "width", "r", "radius", "segs", "segments", "profile", "mode", "angle", "clamp", "affect", "harden_normals", "mark_sharp", "mark_seam", "material", "face_strength", "loop_slide", "vmesh", "miter_outer", "miter_inner", "spread", "custom_profile", "profile_sampling", "corner_rule", "tag"],
        "fillet" => &["r", "radius", "edges", "segs", "segments", "harden_normals", "mark_sharp", "tag"],
        "shell" => &["t", "thickness", "wall", "open_top"],
        "extrude" => &["faces", "dist", "d", "mode", "dir", "tag"],
        "inset" => &["faces", "amt", "amount", "depth", "individual", "outset", "tag"],
        "subsurf" | "subdiv" => &["levels", "level", "n", "crease", "limit_surface", "type", "boundary", "use_creases", "quality", "uv_smooth", "use_custom_normals"],
        "move" | "translate" | "rot" | "rotate" | "scale" | "align_z0" | "flat" => &[],
        "color" => &["alpha", "opacity", "a", "faces", "tag"],
        "align" => &["axis", "mode", "val", "to"],
        "on" | "place_on" => &["base", "gap"],
        "shrinkwrap" => &["target", "mode", "dir", "offset", "subdivs", "falloff", "snap", "positive", "negative", "cull", "invert_cull", "limit", "levels", "aux"],
        "conform" => &["target", "dir", "gap", "offset"],
        "mat" | "material" => &[
            "name",
            "preset",
            "color",
            "metallic",
            "m",
            "roughness",
            "r",
            "alpha",
            "opacity",
            "a",
            "emissive",
            "emissive_strength",
            "transmission",
            "ior",
            "double_sided",
            "faces",
            "tag",
            "color_map",
            "opacity_map",
            "metallic_map",
            "roughness_map",
            "ao_map",
            "orm_map",
            "normal_map",
            "normal",
            "emissive_map",
            "normal_strength",
            "normal_format",
            "ao_strength",
            "alpha_mode",
            "alpha_cutoff",
            "shared",
            "uv_scale",
            "uv_offset",
            "uv_rotate",
            "clearcoat",
            "clearcoat_roughness",
            "clearcoat_map",
            "sheen",
            "sheen_roughness",
            "anisotropy",
            "anisotropy_rotation",
            "iridescence",
            "iridescence_ior",
            "iridescence_thickness",
            "thickness",
            "attenuation_color",
            "attenuation_distance",
            "specular",
            "dispersion",
        ],
        "mirror" => &["axis", "union", "bisect", "flip", "point", "normal", "merge", "mirror_vgroups"],
        "merge" => &["distance", "dist", "d", "mode", "faces", "edges", "verts", "at", "vgroup", "invert_vgroup"],
        "merge_by_distance" => &["distance", "dist", "d", "mode", "vgroup", "invert_vgroup"],
        "symmetrize" => &["axis", "side", "point", "normal"],
        "wireframe" => &["thickness", "t", "offset", "replace", "even", "relative", "boundary", "vgroup", "invert_vgroup", "vgroup_factor", "crease", "use_crease", "crease_weight", "material_offset"],
        "poke" => &["faces", "offset"],
        "build" => &["fraction", "f", "reverse", "random", "seed"],
        "vertex_random" | "randomize" => &["offset", "amount", "uniform", "normal", "seed", "sel"],
        "tris_to_quads" => &["angle", "shape", "faces"],
        "beautify" => &["angle", "faces"],
        "edge_split" => &["angle", "edges", "by_angle", "by_sharp"],
        "pattern_linear" | "array" => {
            &["count", "n", "step", "union", "rot", "scale", "relative", "fit", "along", "merge", "start_cap", "end_cap", "uv_offset", "merge_first_last"]
        }
        "pattern_radial" | "radial" => &["count", "n", "r", "radius", "axis", "union"],
        "decimate" | "lod" => &["ratio", "faces", "target_faces", "mode", "iterations", "angle", "vgroup", "invert_vgroup", "vgroup_factor", "symmetry", "use_symmetry", "symmetry_axis", "triangulate", "delimit", "all_boundaries"],
        "smooth" => &["angle", "weighted", "weight", "by_angle"],
        "solidify" | "thicken" => &[
            "t", "thickness", "offset", "open_top", "mitre", "vgroup", "invert_vgroup", "vgroup_factor", "even", "quality_normals", "rim", "rim_only", "flip", "clamp",
            "angle_clamp", "material_offset", "material_offset_rim", "crease_inner", "crease_outer", "crease_rim", "bevel_convex", "shell_vgroup", "rim_vgroup", "mode",
            "thickness_mode", "boundary", "flat_faces", "merge_threshold",
        ],
        "delete" => &["faces", "verts", "edges"],
        "fill" => &["mode", "sides", "loops", "edges"],
        "extrude_edges" => &["d", "dist", "offset", "loops", "edges"],
        "bridge" => &["other", "loops", "cuts", "edges", "twist", "interpolation", "smoothness", "profile", "factor", "merge", "merge_factor", "mode"],
        "deform" => &[
            "mode", "axis", "path", "corners", "angle", "factor", "subdivs", "grid", "points", "offsets", "interp", "bounds", "limits",
            "origin", "lock", "along", "closed", "tilt", "radius", "fit", "bezier", "segs", "sel", "falloff", "falloff_type", "connected", "projected",
            "strength",
        ],
        "unwrap" | "uv" => &["angle", "margin"],
        "remesh" => &["voxel_size", "size", "mode", "depth", "scale", "faces", "ratio", "edge_length", "seed", "smooth_normals", "preserve_sharp", "preserve_boundary", "symmetry", "remove_disconnected", "threshold", "sharpness"],
        "bisect" => &["normal", "offset", "clear_inner"],
        "triangulate" => &["min_verts", "quad_method", "ngon_method"],
        "smooth_verts" => &["factor", "iterations", "repeat", "sel", "falloff", "falloff_type", "connected", "axes", "vgroup", "invert_vgroup"],
        "cast" => &["shape", "factor", "axis", "radius", "size", "influence", "use_radius_as_size", "center", "rot", "axes", "subdivs"],
        "convex_hull" => &["planar"],
        "subdivide" => &["n", "levels"],
        "tag" => &["faces", "name"],
        "shear" => &["faces", "edges", "verts", "factor", "axis", "by", "pivot", "falloff", "falloff_type", "connected", "projected"],
        "push_pull" => &["faces", "edges", "verts", "d", "dist", "pivot", "falloff", "falloff_type", "connected", "projected"],
        "shrink_fatten" => &["faces", "edges", "verts", "d", "dist", "even", "falloff", "falloff_type", "connected", "projected"],
        "hook" => &[
            "faces", "edges", "verts", "to", "target", "strength", "falloff", "falloff_type", "connected", "projected", "center",
            "rot", "scale", "falloff_radius", "falloff_curve", "uniform",
        ],
        "snap" => &["faces", "edges", "verts", "to", "target", "mode", "dir", "offset", "falloff", "falloff_type", "connected", "projected"],
        "to_sphere" => &["faces", "edges", "verts", "factor", "pivot", "falloff", "falloff_type", "connected", "projected"],
        "transform" => &["faces", "edges", "verts", "move", "rot", "scale", "pivot", "falloff", "falloff_type", "connected", "projected", "along", "axes", "mirror"],
        "imprint" => &["outline", "outlines", "part", "tool", "dir", "tag", "through", "closed", "snap"],
        "knife" => &["normal", "offset", "above", "below"],
        "limited_dissolve" | "split_nonplanar" => &["angle"],
        "dissolve" => &["faces", "edges", "verts"],
        "make_planar" => &["factor", "iterations", "n"],
        "split_concave" | "delete_loose" => &[],
        "dissolve_degenerate" => &["dist", "d"],
        "group" => &["path", "name"],
        "pivot" => &["at"],
        "joint" => &["parent", "type", "kind", "axis", "limits", "pivot"],
        _ => return None,
    })
}

#[derive(Clone)]
struct MacroParam {
    name: String,
    default_range: Option<(usize, usize)>,
}

#[derive(Clone)]
struct MacroDef {
    params: Vec<MacroParam>,
    body_start: usize,
    body_end: usize,
}

struct Parser<'a> {
    toks: Vec<(Tok, usize)>,
    /// Some token is `if`: expressions look for `a if condition else b`.
    has_if: bool,
    /// A formula in quotes is being evaluated, where only functions that give a value can stand.
    in_formula: bool,
    pos: usize,
    depth: usize,
    stmts: usize,
    comp_steps: usize,
    macro_depth: usize,
    macro_calls: usize,
    scene: &'a mut Scene,
    vars: HashMap<String, Val>,
    macros: HashMap<String, MacroDef>,
    last_stmt_bare_selector: Option<(usize, String, String)>,
    pending_group: Option<String>,
    pending_pivot: Option<marmor_core::rig::PivotSpec>,
    pending_joint: Option<(Option<String>, Option<marmor_core::rig::Joint>)>,
    /// Width factors `bevel(limit=...)` read from the part's weights, for the bevel about to run.
    pending_bevel_scales: Option<attr_ops::BevelScales>,
    /// How the list that the next boolean gets was made.
    listed_from: ListedFrom,
    /// `mirror(mirror_vgroups=true)`: the input and planes, applied after the attribute carry.
    pub(super) pending_mirror_groups: Option<(PolyMesh, Vec<marmor_core::modifiers::MirrorPlane>)>,
    /// `solidify(crease_*=, bevel_convex=, shell_vgroup=, rim_vgroup=)`: values written after the
    /// attribute carry (Blender adds them to the values copied from the original edges).
    pub(super) pending_solidify: Option<marmor_core::solidify_simple::SolidifyExtras>,
    /// `subsurf(use_custom_normals=false)` (Blender's default): the result has no custom normals.
    pub(super) pending_drop_normals: bool,
    /// Multires stacks shown during this evaluation (see `multires_ops::stack_of`).
    multires_recent: Vec<std::sync::Arc<marmor_core::multires::Multires>>,
    /// Ops of the current statement whose new faces got (0, 0) UVs: (line, op, faces).
    uv_unset_stmt: Vec<(usize, String, usize)>,
    /// The name the current statement assigns to.
    stmt_name: Option<String>,
    /// Strokes of the current statement that miss the surface: (where, layer, what).
    missed_strokes: Vec<(String, usize, String)>,
    /// The same per part, noted once per part at the end of the script: (part, faces, ops).
    uv_unset_parts: Vec<(String, usize, Vec<String>)>,
    /// How many `inst` sets without `name=` each part has had in this script.
    inst_unnamed: HashMap<String, usize>,
    /// The set the last `inst` call placed, and the token after the call: a pipe there means its copies.
    last_inst: Option<(String, usize)>,
    /// The arguments of every full `mat("name", color=...)` of this script, by the name.
    looks: HashMap<String, (Vec<Val>, HashMap<String, Val>)>,
}

/// An op of a pipe with its positional and named arguments.
type PipeCall = (String, Vec<Val>, HashMap<String, Val>);

/// A list with at least one part and nothing else in it.
fn all_parts(items: &[Val]) -> bool {
    !items.is_empty() && items.iter().all(|v| matches!(v, Val::Mesh(_)))
}

impl<'a> Parser<'a> {
    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH {
            return Err(format!("line {}: expression nesting exceeds limit ({MAX_PARSE_DEPTH})", self.line()));
        }
        Ok(())
    }
    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].0
    }
    fn line(&self) -> usize {
        self.toks[self.pos].1
    }
    fn bump(&mut self) -> Tok {
        let t = self.toks[self.pos].0.clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }
    fn expect(&mut self, expected: &Tok) -> Result<(), String> {
        if self.peek() == expected {
            self.bump();
            Ok(())
        } else {
            Err(format!("line {}: expected {}, got {}", self.line(), expected.describe(), self.peek().describe()))
        }
    }

    fn run(&mut self) -> Result<(), String> {
        while !matches!(self.peek(), Tok::Eof) {
            while matches!(self.peek(), Tok::Newline) {
                self.bump();
            }
            if matches!(self.peek(), Tok::Eof) {
                break;
            }
            self.stmts += 1;
            let max_stmts = self.scene.max_statements;
            if max_stmts > 0 && self.stmts > max_stmts {
                return Err(format!("script exceeds maximum statement limit ({max_stmts})"));
            }
            let (line, what) = (self.line(), self.peek().clone());
            let timed = timing::scope(timing::Kind::Statement, || match what {
                Tok::Ident(n) => format!("line {line}: {n}"),
                _ => format!("line {line}"),
            });
            self.parse_stmt()?;
            paint_ops::tell_missed_strokes(self);
            drop(timed);
            while matches!(self.peek(), Tok::Newline) {
                self.bump();
            }
        }
        self.note_unset_uvs();
        paint_ops::note_unbaked(self);
        anim_ops::note_lost(self);
        socket_ops::note_lost(self);
        if let Some((line, name, sel)) = self.last_stmt_bare_selector.take() {
            let fallback = self.scene.last_part_name().unwrap_or("none").to_string();
            if self.scene.strict_manifold {
                return Err(format!(
                    "line {line}: '{name} = {sel}' evaluates to selector keyword '{sel}', not a part (no part '{name}' was created; export would fall back to '{fallback}')"
                ));
            }
            self.scene.push_warning(format!(
                "line {line}: '{name} = {sel}' evaluates to selector keyword '{sel}', not a part; exporting '{fallback}'"
            ));
        }
        Ok(())
    }

    fn parse_stmt(&mut self) -> Result<(), String> {
        let stmt_line = self.line();
        topo_ops::clear_shell_checks();
        self.last_stmt_bare_selector = None;
        self.pending_group = None;
        self.pending_pivot = None;
        self.pending_joint = None;
        self.uv_unset_stmt.clear();
        self.stmt_name = None;
        // Check `def name(p1, p2=default) = expr`
        if matches!(self.peek(), Tok::Ident(s) if s == "def")
            && !matches!(self.toks.get(self.pos + 1).map(|t| &t.0), Some(Tok::Eq))
        {
            return self.parse_def_stmt();
        }
        // Check `ID = expr`
        if let Tok::Ident(name) = self.peek().clone() {
            if self.pos + 1 < self.toks.len() && matches!(self.toks[self.pos + 1].0, Tok::Eq) {
                if is_reserved_constant(&name) {
                    return Err(format!(
                        "line {stmt_line}: cannot assign to built-in constant '{name}'"
                    ));
                }
                self.bump(); // ident
                self.bump(); // '='
                self.stmt_name = Some(name.clone());
                let rhs_start = self.pos;
                let val = self.parse_pipe()?;
                let rhs_end = self.pos;
                if rhs_end == rhs_start + 1 {
                    if let Tok::Ident(ref rhs_id) = self.toks[rhs_start].0 {
                        if is_bare_selector_kw(rhs_id)
                            && matches!(&val, Val::Str(s) if s == rhs_id)
                        {
                            self.last_stmt_bare_selector =
                                Some((stmt_line, name.clone(), rhs_id.clone()));
                        }
                    }
                }
                // `feet = [box(...) for ...]` and no word of feet afterwards: the parts belong in the scene.
                let val = match val {
                    Val::List(items) if !name.starts_with('_') && all_parts(&items) && !self.named_later(&name) => {
                        let n = items.len();
                        let whole = self.one_part(Val::List(items), &format!("line {stmt_line}: {name}"), stmt_line)?;
                        if n > 1 {
                            self.scene.push_note(format!("line {stmt_line}: the {n} parts of the list are one part, {name}; inst(part, at=[...]) is lighter for copies"));
                        }
                        Val::Mesh(whole)
                    }
                    v => v,
                };
                let stored_val = match val {
                    Val::Mesh(m) => {
                        if !name.starts_with('_') {
                            topo_ops::run_shell_checks(&m)?;
                            self.scene
                                .set_part(name.clone(), m)
                                .map_err(|e| format!("line {stmt_line}: {e}"))?;
                            if let Some(grp) = self.pending_group.take() {
                                self.scene
                                    .set_part_group(&name, grp)
                                    .map_err(|e| format!("line {stmt_line}: {e}"))?;
                            }
                            if let Some(spec) = self.pending_pivot.take() {
                                self.scene
                                    .set_part_pivot(&name, spec)
                                    .map_err(|e| format!("line {stmt_line}: {e}"))?;
                            }
                            if let Some((parent, joint)) = self.pending_joint.take() {
                                self.scene
                                    .set_part_joint(&name, parent.as_deref(), joint)
                                    .map_err(|e| format!("line {stmt_line}: {e}"))?;
                            }
                            // Keep Parser::vars synced with the winding-corrected mesh stored in Scene.
                            Val::Mesh(
                                (**self
                                    .scene
                                    .get_part(&name)
                                    .map_err(|e| format!("line {stmt_line}: {e}"))?)
                                .clone(),
                            )
                        } else {
                            Val::Mesh(m)
                        }
                    }
                    Val::Num(n) => {
                        if !name.starts_with('_') && n.is_finite() {
                            self.scene.set_scalar(name.clone(), n);
                        }
                        Val::Num(n)
                    }
                    other => other,
                };
                self.file_unset_uvs(&format!("part '{name}'"));
                self.vars.insert(name, stored_val);
                return Ok(());
            }
        }
        let val = self.parse_pipe()?;
        // If a standalone expression evaluates to a mesh and scene has no parts yet, keep it as "result"
        if let Val::Mesh(m) = val {
            if self.scene.part_names().is_empty() {
                topo_ops::run_shell_checks(&m)?;
                self.scene
                    .set_part("result", m)
                    .map_err(|e| format!("line {stmt_line}: {e}"))?;
            }
        }
        self.file_unset_uvs(&format!("the expression on line {stmt_line}"));
        Ok(())
    }

    /// The rest of the script says `name` again.
    fn named_later(&self, name: &str) -> bool {
        self.toks[self.pos..].iter().any(|(t, _)| matches!(t, Tok::Ident(s) if s == name))
    }

    /// File the current statement's faces that got (0, 0) UVs under `part` ("part 'name'").
    fn file_unset_uvs(&mut self, part: &str) {
        for (line, op, n) in std::mem::take(&mut self.uv_unset_stmt) {
            let op = format!("line {line}: | {op}()");
            match self.uv_unset_parts.iter_mut().find(|e| e.0 == part) {
                Some(e) => {
                    e.1 += n;
                    if !e.2.contains(&op) {
                        e.2.push(op);
                    }
                }
                None => self.uv_unset_parts.push((part.to_string(), n, vec![op])),
            }
        }
    }

    /// One note per part whose new faces had no old face to take UVs from.
    fn note_unset_uvs(&mut self) {
        for (part, n, ops) in std::mem::take(&mut self.uv_unset_parts) {
            let shown = if ops.len() > 4 { format!("{} and {} more", ops[..4].join(", "), ops.len() - 4) } else { ops.join(", ") };
            self.scene.push_note(format!(
                "marks: {part}: {n} new face(s) had no old face to take UVs from and got (0, 0), as in Blender (from {shown})"
            ));
        }
    }

    fn parse_def_stmt(&mut self) -> Result<(), String> {
        let def_line = self.line();
        self.bump(); // 'def'
        let macro_name = match self.bump() {
            Tok::Ident(s) => s,
            other => {
                return Err(format!(
                    "line {def_line}: expected macro name after 'def', got {}",
                    other.describe()
                ))
            }
        };
        if YIELDING.contains(&macro_name.as_str()) {
            self.scene.push_note(format!("def {macro_name}: in this script it takes the place of the built-in {macro_name}()"));
        } else if is_builtin_name(&macro_name) {
            return Err(format!("line {def_line}: cannot redefine built-in '{macro_name}'"));
        }
        self.expect(&Tok::LParen)?;
        let mut params: Vec<MacroParam> = Vec::new();
        let mut seen_default = false;
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            let p_line = self.line();
            let pname = match self.bump() {
                Tok::Ident(s) => s,
                other => {
                    return Err(format!(
                        "line {p_line}: expected parameter name in macro '{macro_name}', got {}",
                        other.describe()
                    ))
                }
            };
            if params.iter().any(|p| p.name == pname) {
                return Err(format!(
                    "line {p_line}: duplicate parameter '{pname}' in macro '{macro_name}'"
                ));
            }
            let default_range = if matches!(self.peek(), Tok::Eq) {
                self.bump(); // '='
                let d_start = self.pos;
                let mut p_depth = 0usize;
                let mut b_depth = 0usize;
                while !matches!(self.peek(), Tok::Eof) {
                    if p_depth == 0 && b_depth == 0 && matches!(self.peek(), Tok::Comma | Tok::RParen) {
                        break;
                    }
                    match self.peek() {
                        Tok::LParen => p_depth += 1,
                        Tok::RParen => p_depth = p_depth.saturating_sub(1),
                        Tok::LBracket => b_depth += 1,
                        Tok::RBracket => b_depth = b_depth.saturating_sub(1),
                        _ => {}
                    }
                    self.bump();
                }
                let d_end = self.pos;
                if d_start == d_end {
                    return Err(format!(
                        "line {p_line}: missing default expression for parameter '{pname}' in macro '{macro_name}'"
                    ));
                }
                seen_default = true;
                Some((d_start, d_end))
            } else {
                if seen_default {
                    return Err(format!(
                        "line {p_line}: non-default parameter '{pname}' follows default parameter in macro '{macro_name}'"
                    ));
                }
                None
            };
            params.push(MacroParam {
                name: pname,
                default_range,
            });
            if matches!(self.peek(), Tok::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        self.expect(&Tok::RParen)?;
        self.expect(&Tok::Eq)?;
        let body_start = self.pos;
        let mut p_depth = 0usize;
        let mut b_depth = 0usize;
        while !matches!(self.peek(), Tok::Newline | Tok::Eof) {
            match self.peek() {
                Tok::LParen => p_depth += 1,
                Tok::RParen => {
                    if p_depth == 0 {
                        return Err(format!("line {}: unmatched ')' in macro '{macro_name}'", self.line()));
                    }
                    p_depth -= 1;
                }
                Tok::LBracket => b_depth += 1,
                Tok::RBracket => {
                    if b_depth == 0 {
                        return Err(format!("line {}: unmatched ']' in macro '{macro_name}'", self.line()));
                    }
                    b_depth -= 1;
                }
                _ => {}
            }
            self.bump();
        }
        if p_depth != 0 || b_depth != 0 {
            return Err(format!("line {def_line}: unclosed delimiter in macro '{macro_name}'"));
        }
        let body_end = self.pos;
        if body_start == body_end {
            return Err(format!("line {def_line}: macro '{macro_name}' requires a body expression after '='"));
        }
        self.macros.insert(
            macro_name,
            MacroDef {
                params,
                body_start,
                body_end,
            },
        );
        Ok(())
    }

    fn parse_pipe(&mut self) -> Result<Val, String> {
        match if self.has_if { self.parse_choice() } else { None } {
            Some(v) => v,
            None => self.parse_piped(),
        }
    }

    fn parse_piped(&mut self) -> Result<Val, String> {
        self.enter()?;
        let res = (|| {
            let mut cur = self.parse_add()?;
            while matches!(self.peek(), Tok::Pipe) {
                let placed = self.last_inst.take().filter(|(_, end)| *end == self.pos);
                self.bump();
                let line = self.line();
                let op_name = match self.bump() {
                    Tok::Ident(s) => s,
                    other => return Err(format!("line {line}: expected op name after '|', got {}", other.describe())),
                };
                let (op_name, pos_args, kw_args) = if matches!(self.peek(), Tok::LParen) {
                    let (pos, kw) = self.parse_call_args()?;
                    (op_name, pos, kw)
                } else {
                    self.op_without_brackets(op_name, line)?
                };
                if let Some((set, _)) = placed {
                    self.pipe_into_copies(&set, &op_name, pos_args, kw_args, line)?;
                    self.last_inst = Some((set, self.pos));
                    continue;
                }
                // Wire forms: spin / fill / extrude_edges / extrude_verts / bridge on a path (pipeline_topo.rs).
                // `part | paint_it(2)`: the script's own macro, the piped value as its first argument.
                if YIELDING.contains(&op_name.as_str()) || !PIPE_OP_NAMES.contains(&op_name.as_str()) && allowed_pipe_kwargs(&op_name).is_none() {
                    if let Some(mdef) = self.macros.get(&op_name).cloned() {
                        let mut args = pos_args;
                        args.insert(0, cur);
                        cur = self.eval_macro_call(&op_name, mdef, args, kw_args, line)?;
                        continue;
                    }
                }
                if let Some(res) = topo_ops::wire_pipe(self, &cur, &op_name, &pos_args, &kw_args, line) {
                    cur = res?;
                    continue;
                }
                // A path piped into move / rot / scale or a path op stays a path.
                if let Some(res) = curve_ops::pipe(self, &cur, &op_name, &pos_args, &kw_args, line) {
                    cur = res?;
                    continue;
                }
                if let Some(res) = proc_ops::pipe(self, &cur, &op_name, &pos_args, &kw_args, line) {
                    cur = res?;
                    continue;
                }
                let base = self.one_part(cur, &format!("line {line}: pipe into '{op_name}'"), line)?;
                let next_mesh = self.apply_pipe_op(base, &op_name, pos_args, kw_args, line)?;
                cur = Val::Mesh(next_mesh);
            }
            Ok(cur)
        })();
        self.leave();
        res
    }

    /// `part | smooth`, `part | cream`: an op or macro without brackets takes its defaults, and a
    /// material defined as `steel = mat("steel", ...)` is put on the part.
    fn op_without_brackets(&self, op: String, line: usize) -> Result<PipeCall, String> {
        if !self.macros.contains_key(&op) && !PIPE_OP_NAMES.contains(&op.as_str()) && allowed_pipe_kwargs(&op).is_none() {
            match self.vars.get(&op) {
                Some(Val::Str(look)) if self.looks.contains_key(look) => return Ok(("mat".into(), vec![Val::Str(look.clone())], HashMap::default())),
                Some(Val::Mesh(_)) => return Err(format!("line {line}: '{op}' is a part, not an op; | add({op}) joins it, | cut({op}) cuts it away")),
                _ => {}
            }
        }
        Ok((op, Vec::new(), HashMap::default()))
    }

    /// A part, or the parts of a list joined into one: `[box(...), box(...)] | bevel(...)`.
    fn one_part(&mut self, v: Val, ctx: &str, line: usize) -> Result<PolyMesh, String> {
        match v {
            Val::Mesh(m) => Ok(m),
            Val::List(mut items) if all_parts(&items) => {
                let first = items.remove(0).as_mesh(ctx)?;
                if items.is_empty() {
                    return Ok(first);
                }
                // Open surfaces enclose nothing, so a boolean cannot melt them: leaves, cards and cloths are put side by side.
                if first.surface || items.iter().any(|v| matches!(v, Val::Mesh(m) if m.surface)) {
                    return self.apply_pipe_op(first, "join", vec![Val::List(items)], HashMap::default(), line);
                }
                self.listed_from.first = 2;
                let keep_looks = HashMap::from_iter([("material_mode".to_string(), Val::Str("transfer".into()))]);
                self.apply_pipe_op(first, "add", vec![Val::List(items)], keep_looks, line)
            }
            other => other.as_mesh(ctx),
        }
    }

    /// `mat("steel")` and nothing else means the material of that name, as in Blender: the one this
    /// script has defined, or one that a part of the scene has. The definition is given back.
    fn known_look(&mut self, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, faces: Option<&[usize]>, ctx: &str) -> Result<Option<marmor_core::Material>, String> {
        let name = match (pos, kw.get("name")) {
            ([Val::Str(n)], None) | ([], Some(Val::Str(n))) => n.clone(),
            _ => return Ok(None),
        };
        if kw.keys().any(|k| !matches!(k.as_str(), "name" | "faces" | "tag")) {
            return Ok(None);
        }
        if let Some((pos, kw)) = self.looks.get(&name).cloned() {
            return material_from(self.scene, mesh, &kw, &pos, faces, ctx).map(Some);
        }
        let plain = |m: &marmor_core::Material| m.name == name && m.paint.is_none() && m.maps.is_none();
        if let Some(m) = mesh.materials.iter().find(|m| plain(m)) {
            return Ok(Some(m.clone()));
        }
        for part in self.scene.part_names() {
            if let Ok(p) = self.scene.get_part(&part) {
                if let Some(m) = p.materials.iter().find(|m| plain(m)) {
                    return Ok(Some(m.clone()));
                }
            }
        }
        self.scene.push_note(format!("{ctx}: no material \"{name}\" is defined before this line, so it is plain grey; give color= (and metallic=, roughness=) once, then mat(\"{name}\") uses it again"));
        Ok(None)
    }

    /// Keep a full `mat("steel", color=...)` for the later `mat("steel")`.
    fn keep_look(&mut self, pos: &[Val], kw: &HashMap<String, Val>) {
        let Some(Val::Str(name)) = kw.get("name").or_else(|| pos.first()) else { return };
        let mut kw = kw.clone();
        kw.remove("faces");
        kw.remove("tag");
        self.looks.insert(name.clone(), (pos.to_vec(), kw));
    }

    /// `inst(part, at=[...]) | mat(...)`: the look goes onto the one part that all copies share.
    fn pipe_into_copies(&mut self, set: &str, op_name: &str, pos: Vec<Val>, kw: HashMap<String, Val>, line: usize) -> Result<(), String> {
        let Some((proto, transforms, group)) = self.scene.instance_set(set) else {
            return Err(format!("line {line}: pipe into '{op_name}': the copies '{set}' are gone"));
        };
        let own = (!PIPE_OP_NAMES.contains(&op_name)).then(|| self.macros.get(op_name).cloned()).flatten();
        let part = if let Some(mdef) = own {
            let mut args = pos;
            args.insert(0, Val::Mesh(proto));
            self.eval_macro_call(op_name, mdef, args, kw, line)?.as_mesh(&format!("line {line}: | {op_name}() on the copies of inst()"))?
        } else if matches!(op_name, "mat" | "material" | "color" | "smooth" | "flat") {
            self.apply_pipe_op(proto, op_name, pos, kw, line)?
        } else {
            return Err(format!(
                "line {line}: | {op_name}(): inst() has already placed the copies. Put | {op_name}(...) on the part before inst(), and use at=, rot= and scale= of inst() to move them (after inst() only mat, color, smooth and flat)"
            ));
        };
        self.scene.add_instances(set, part, transforms, group).map_err(|e| format!("line {line}: | {op_name}(): {e}"))?;
        Ok(())
    }

    fn parse_add(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_mul()?;
        while matches!(self.peek(), Tok::Plus | Tok::Minus) {
            let line = self.line();
            let op = self.bump();
            let rhs = self.parse_mul()?;
            let ctx = format!("line {line}: arithmetic");
            // `"in_sphere((0,0,1), 0.5)" + " and top"`: `+` joins selector strings (numbers are
            // written in full) so selections can be built from script values.
            if op == Tok::Plus && (matches!(lhs, Val::Str(_)) || matches!(rhs, Val::Str(_))) {
                lhs = Val::Str(format!("{}{}", sel_text(&lhs, &ctx)?, sel_text(&rhs, &ctx)?));
                continue;
            }
            // `[(0,0), (1,0)] + [(x(i), y(i)) for i in range(9)]`: an outline from several runs.
            if let (Tok::Plus, Val::List(a), Val::List(b)) = (&op, &mut lhs, &rhs) {
                let numbers = |l: &[Val]| !l.is_empty() && l.iter().all(|v| matches!(v, Val::Num(_)));
                if numbers(a) && numbers(b) && a.len() == b.len() && matches!(a.len(), 2 | 3) {
                    return Err(format!("{ctx}: '+' joins lists; add the numbers of two points one by one: (ax+bx, ay+by, az+bz)"));
                }
                if numbers(a) != numbers(b) && !a.is_empty() && !b.is_empty() {
                    return Err(format!("{ctx}: '+' joins two lists of the same kind; to add one point put it in a list: points + [(x, y)]"));
                }
                if a.len() + b.len() > MAX_TOTAL_COMP_STEPS {
                    return Err(format!("{ctx}: the joined list is longer than {MAX_TOTAL_COMP_STEPS}"));
                }
                a.extend(b.iter().cloned());
                continue;
            }
            let a = lhs.as_num(&ctx)?;
            let b = rhs.as_num(&ctx)?;
            let r = if op == Tok::Plus { a + b } else { a - b };
            lhs = Val::Num(check_finite(r, &ctx)?);
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_unary()?;
        while matches!(self.peek(), Tok::Star | Tok::Slash | Tok::Percent | Tok::Floor) {
            let line = self.line();
            let op = self.bump();
            let rhs = self.parse_unary()?;
            let ctx = format!("line {line}: arithmetic");
            let a = lhs.as_num(&ctx)?;
            let b = rhs.as_num(&ctx)?;
            let r = match op {
                Tok::Star => a * b,
                Tok::Slash => a / b,
                Tok::Floor => (a / b).floor(),
                // As in Python: the result has the sign of the divisor.
                _ => {
                    let r = a % b;
                    if r != 0.0 && (r < 0.0) != (b < 0.0) { r + b } else { r }
                }
            };
            lhs = Val::Num(check_finite(r, &ctx)?);
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Val, String> {
        self.enter()?;
        let res = if matches!(self.peek(), Tok::Minus) {
            let line = self.line();
            self.bump();
            let v = self.parse_unary()?;
            Ok(Val::Num(-v.as_num(&format!("line {line}: unary '-'"))?))
        } else if matches!(self.peek(), Tok::Plus) {
            self.bump();
            self.parse_unary()
        } else {
            self.parse_atom().and_then(|mut v| {
                while matches!(self.peek(), Tok::LBracket) {
                    v = self.parse_index(v)?;
                }
                if matches!(self.peek(), Tok::Power) {
                    let ctx = format!("line {}: arithmetic", self.line());
                    self.bump();
                    let e = self.parse_unary()?.as_num(&ctx)?;
                    v = Val::Num(check_finite(v.as_num(&ctx)?.fpowf(e), &ctx)?);
                }
                Ok(v)
            })
        };
        self.leave();
        res
    }

    fn parse_atom(&mut self) -> Result<Val, String> {
        let line = self.line();
        match self.bump() {
            Tok::Num(n) => Ok(Val::Num(n)),
            Tok::Str(s) => Ok(Val::Str(s)),
            Tok::LParen => {
                if matches!(self.peek(), Tok::RParen) {
                    self.bump();
                    return Ok(Val::List(Vec::new()));
                }
                let first = self.parse_pipe()?;
                if matches!(self.peek(), Tok::Comma) {
                    let mut items = vec![first];
                    while matches!(self.peek(), Tok::Comma) {
                        self.bump();
                        if matches!(self.peek(), Tok::RParen) {
                            break;
                        }
                        items.push(self.parse_pipe()?);
                    }
                    self.expect(&Tok::RParen)?;
                    Ok(Val::List(items))
                } else {
                    self.expect(&Tok::RParen)?;
                    Ok(first)
                }
            }
            Tok::LBracket => {
                if let Some(for_pos) = self.find_list_comp_for() {
                    return self.parse_list_comp(self.pos, for_pos, line);
                }
                let mut items = Vec::new();
                while !matches!(self.peek(), Tok::RBracket | Tok::Eof) {
                    items.push(self.parse_pipe()?);
                    if matches!(self.peek(), Tok::Comma) {
                        self.bump();
                    } else {
                        break;
                    }
                }
                self.expect(&Tok::RBracket)?;
                Ok(Val::List(items))
            }
            Tok::Ident(id) => {
                if matches!(self.peek(), Tok::LParen) {
                    if let Some(res) = proc_ops::fast_call(self, &id, line) {
                        return res;
                    }
                    let (pos_args, kw_args, arg_names) = match self.parse_call_args_named() {
                        Ok(x) => x,
                        Err(e) if !self.macros.contains_key(&id) => return Err(sel_mode_hint(&id, e)),
                        Err(e) => return Err(e),
                    };
                    return self.eval_call(&id, pos_args, kw_args, &arg_names, line);
                }
                match id.as_str() {
                    "true" | "True" => Ok(Val::Bool(true)),
                    "false" | "False" => Ok(Val::Bool(false)),
                    "pi" | "PI" => Ok(Val::Num(PI)),
                    _ => {
                        if let Some(v) = self.vars.get(&id) {
                            Ok(v.clone())
                        } else if let Ok(m) = self.scene.get_part(&id) {
                            Ok(Val::Mesh((**m).clone()))
                        } else if is_bare_selector_kw(id.as_str()) {
                            Ok(Val::Str(id))
                        } else if matches!(id.as_str(), "and" | "or" | "not") {
                            Err(format!(
                                "line {line}: '{id}' combines selectors only inside one quoted string, e.g. faces=\"not top\" or edges=\"sharp and not vertical\""
                            ))
                        } else {
                            let mut candidates: Vec<String> = self.vars.keys().cloned().collect();
                            for p in self.scene.part_names() {
                                if !self.vars.contains_key(&p) {
                                    candidates.push(p);
                                }
                            }
                            let lower = id.to_lowercase();
                            let best = candidates
                                .iter()
                                .map(|k| (edit_distance(&lower, &k.to_lowercase()), k.as_str()))
                                .min();
                            let hint = match best {
                                Some((d, k)) if d <= 2.max(id.len() / 3) => format!(" (did you mean '{k}'?)"),
                                _ => String::new(),
                            };
                            Err(format!("line {line}: unknown identifier '{id}'{hint}"))
                        }
                    }
                }
            }
            other => Err(format!("line {line}: unexpected {}", other.describe())),
        }
    }

    /// Look ahead from just after `[` for a top-level `for` keyword before any depth-0 `,` or `]`.
    fn find_list_comp_for(&self) -> Option<usize> {
        let mut k = self.pos;
        let mut p_depth = 0usize;
        let mut b_depth = 0usize;
        while k < self.toks.len() {
            match &self.toks[k].0 {
                Tok::Eof => return None,
                Tok::LParen => p_depth += 1,
                Tok::RParen => p_depth = p_depth.saturating_sub(1),
                Tok::LBracket => b_depth += 1,
                Tok::RBracket => {
                    if b_depth == 0 && p_depth == 0 {
                        return None;
                    }
                    b_depth = b_depth.saturating_sub(1);
                }
                Tok::Comma if p_depth == 0 && b_depth == 0 => return None,
                Tok::Ident(s) if p_depth == 0 && b_depth == 0 && s == "for" => return Some(k),
                _ => {}
            }
            k += 1;
        }
        None
    }

    fn eval_macro_call(
        &mut self,
        name: &str,
        mdef: MacroDef,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        line: usize,
    ) -> Result<Val, String> {
        let ctx = format!("line {line}: {name}()");
        if self.macro_depth >= MAX_MACRO_DEPTH {
            return Err(format!("{ctx}: macro call depth exceeds limit ({MAX_MACRO_DEPTH})"));
        }
        self.macro_calls += 1;
        if self.macro_calls > MAX_MACRO_CALLS {
            return Err(format!("{ctx}: total macro calls exceed limit ({MAX_MACRO_CALLS}); macros that call macros multiply, so keep a repeated result in a variable"));
        }
        if pos.len() > mdef.params.len() {
            return Err(format!(
                "{ctx}: takes at most {} positional argument(s), got {}",
                mdef.params.len(),
                pos.len()
            ));
        }
        let param_names: Vec<&str> = mdef.params.iter().map(|p| p.name.as_str()).collect();
        check_allowed_kwargs(&kw, &param_names, &ctx)?;
        for (i, p) in mdef.params.iter().enumerate() {
            if i < pos.len() && kw.contains_key(&p.name) {
                return Err(format!(
                    "{ctx}: parameter '{}' passed both positionally and by keyword",
                    p.name
                ));
            }
        }

        let saved_pos = self.pos;
        self.macro_depth += 1;
        let mut shadowed: Vec<(String, Option<Val>)> = Vec::with_capacity(mdef.params.len());

        let result: Result<Val, String> = (|| {
            for (i, param) in mdef.params.iter().enumerate() {
                let val = if i < pos.len() {
                    pos[i].clone()
                } else if let Some(v) = kw.get(&param.name) {
                    v.clone()
                } else if let Some((d_start, d_end)) = param.default_range {
                    self.pos = d_start;
                    let v = self.parse_pipe()?;
                    if self.pos != d_end {
                        return Err(format!(
                            "line {}: unexpected {} in default value for parameter '{}'",
                            self.line(),
                            self.peek().describe(),
                            param.name
                        ));
                    }
                    v
                } else {
                    return Err(format!("{ctx}: missing required argument '{}'", param.name));
                };
                let old = self.vars.insert(param.name.clone(), val);
                shadowed.push((param.name.clone(), old));
            }
            self.pos = mdef.body_start;
            let val = self.parse_pipe()?;
            if self.pos != mdef.body_end {
                return Err(format!(
                    "line {}: unexpected {} in body of macro '{name}'",
                    self.line(),
                    self.peek().describe()
                ));
            }
            Ok(val)
        })();

        for (pname, old) in shadowed.into_iter().rev() {
            match old {
                Some(v) => {
                    self.vars.insert(pname, v);
                }
                None => {
                    self.vars.remove(&pname);
                }
            }
        }
        self.pos = saved_pos;
        self.macro_depth = self.macro_depth.saturating_sub(1);
        result
    }

    fn parse_call_args(&mut self) -> Result<(Vec<Val>, HashMap<String, Val>), String> {
        let (pos, kw, _) = self.parse_call_args_named()?;
        Ok((pos, kw))
    }

    fn parse_call_args_named(&mut self) -> Result<ParsedCallArgs, String> {
        self.expect(&Tok::LParen)?;
        let mut pos_args = Vec::new();
        let mut kw_args = HashMap::default();
        let mut names = ArgNames::default();
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            if let Tok::Ident(k) = self.peek().clone() {
                if self.pos + 1 < self.toks.len() && matches!(self.toks[self.pos + 1].0, Tok::Eq) {
                    self.bump();
                    self.bump();
                    let arg_start = self.pos;
                    let v = self.parse_pipe()?;
                    if self.pos == arg_start + 1 {
                        if let Tok::Ident(ref id) = self.toks[arg_start].0 {
                            names.kw.insert(k.clone(), id.clone());
                        }
                    }
                    kw_args.insert(k, v);
                } else {
                    let arg_start = self.pos;
                    let v = self.parse_pipe()?;
                    let arg_name = if self.pos == arg_start + 1 {
                        if let Tok::Ident(ref id) = self.toks[arg_start].0 {
                            Some(id.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    pos_args.push(v);
                    names.pos.push(arg_name);
                }
            } else {
                let arg_start = self.pos;
                let v = self.parse_pipe()?;
                let arg_name = if self.pos == arg_start + 1 {
                    if let Tok::Ident(ref id) = self.toks[arg_start].0 {
                        Some(id.clone())
                    } else {
                        None
                    }
                } else {
                    None
                };
                pos_args.push(v);
                names.pos.push(arg_name);
            }
            if let Tok::Ident(w) = self.peek() {
                if matches!(w.as_str(), "and" | "or" | "not") {
                    return Err(format!(
                        "line {}: '{w}' combines selectors only inside one quoted string, e.g. edges=\"sharp and not vertical\" or faces=\"top and z>0.4\"",
                        self.line()
                    ));
                }
            }
            if matches!(self.peek(), Tok::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        self.expect(&Tok::RParen)?;
        Ok((pos_args, kw_args, names))
    }

    fn eval_call(
        &mut self,
        name: &str,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        arg_names: &ArgNames,
        line: usize,
    ) -> Result<Val, String> {
        let _timed = timing::scope(timing::Kind::Op, || format!("{name}()"));
        self.eval_call_inner(name, pos, kw, arg_names, line)
            .map_err(|err| attach_topic_usage_hint(name, err))
    }

    fn eval_call_inner(
        &mut self,
        name: &str,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        arg_names: &ArgNames,
        line: usize,
    ) -> Result<Val, String> {
        if let Some(mdef) = self.macros.get(name).cloned() {
            return self.eval_macro_call(name, mdef, pos, kw, line);
        }
        let ctx = format!("line {line}: {name}()");
        if let Some(res) = deform_ops::call(self, name, &pos, &kw, line, &ctx) {
            return res;
        }
        if let Some(res) = topo_ops::call(self, name, &pos, &kw, line, &ctx) {
            return res;
        }
        if let Some(res) = proc_ops::call(self, name, &pos, &kw, arg_names, line, &ctx) {
            return res;
        }
        if let Some(res) = paint_ops::call(self, name, &pos, &kw, &ctx).or_else(|| sheet_ops::call(self, name, &pos, &kw, &ctx)).or_else(|| anim_ops::call(self, name, &pos, &kw, &ctx)).or_else(|| socket_ops::call(self, name, &pos, &kw, &ctx)) {
            return res;
        }
        // Selector functions (`in_sphere((x,0,1), r)`, `grow(top, 2)`, `loop((0,0,1))`) called in
        // the script return the selector text, so selections can use script values.
        if marmor_core::selection::is_sel_fn(name) && !CALL_NAMES.contains(&name) && !curve_ops::CALLS.contains(&name) && !PIPE_OP_NAMES.contains(&name) {
            let mut args: Vec<String> = pos.iter().map(|v| sel_text(v, &ctx)).collect::<Result<_, _>>()?;
            let mut keys: Vec<&String> = kw.keys().collect();
            keys.sort();
            for k in keys {
                args.push(format!("{k}={}", sel_text(&kw[k], &ctx)?));
            }
            marmor_core::selection::check_fn_args(name, &args).map_err(|e| format!("line {line}: {e}"))?;
            return Ok(Val::Str(format!("{name}({})", args.join(", "))));
        }
        if let Some(allowed) = allowed_call_kwargs(name) {
            check_allowed_kwargs(&kw, allowed, &ctx)?;
        }
        check_positional_count(pos.len(), max_call_positional(name), allowed_call_kwargs(name), &ctx)?;
        // The curve, sweep, text, revolve, extrude and loft constructors write Blender's UV map
        // of the converted curve (marmor_core::gen_uvs) unless `calc_uvs=false`; every other call
        // (and anything nested in it) builds without, until this guard drops.
        let _uv_scope = {
            let uv_ctor = matches!(name, "tube" | "sweep" | "ribbon" | "text3d" | "text" | "revolve" | "extrude2d" | "loft");
            let on = uv_ctor && kw.get("calc_uvs").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(true);
            marmor_core::gen_uvs::scope(on)
        };
        if let Some(res) = curve_ops::call(self, name, &pos, &kw, arg_names, line, &ctx) {
            return res;
        }
        let get_num_any = |idx: usize, keys: &[&str], def: Option<f64>| -> Result<f64, String> {
            for &k in keys {
                if let Some(v) = kw.get(k) {
                    return v.as_num(&ctx);
                }
            }
            if idx < pos.len() {
                pos[idx].as_num(&ctx)
            } else if let Some(d) = def {
                Ok(d)
            } else {
                Err(format!("{ctx}: missing argument '{}' (pos {idx})", keys[0]))
            }
        };
        let get_num = |idx: usize, key: &str, def: Option<f64>| -> Result<f64, String> {
            get_num_any(idx, &[key], def)
        };

        // Math helpers & spatial inspection queries
        match name {
            "sqrt" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.sqrt(), "sqrt")?)),
            "sin" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.fsin(), "sin")?)),
            "cos" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.fcos(), "cos")?)),
            "tan" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.ftan(), "tan")?)),
            "asin" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.fasin(), "asin")?)),
            "acos" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.facos(), "acos")?)),
            "atan" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.fatan(), "atan")?)),
            "atan2" => {
                let y = get_num(0, "y", None)?;
                let x = get_num(1, "x", None)?;
                return Ok(Val::Num(check_finite(y.fatan2(x), "atan2")?));
            }
            "abs" => return Ok(Val::Num(get_num(0, "x", None)?.abs())),
            "deg" => return Ok(Val::Num(get_num(0, "x", None)?.to_degrees())),
            "rad" => return Ok(Val::Num(get_num(0, "x", None)?.to_radians())),
            "bezier" => {
                let ctrl = kw.get("points").or_else(|| kw.get("pts")).or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing control points"))?.as_vec3_list(&ctx)?;
                let segs = whole_count(get_num_any(1, &["segs", "segments"], Some(24.0))?, &ctx)?;
                warn_if_clamped(self.scene, "bezier", "segs", segs, 4, 128);
                let pts = marmor_core::curves::eval_bezier_3d(&ctrl, segs).map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::List(pts.into_iter().map(|p| Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)])).collect()));
            }
            "nurbs" | "bspline" => {
                let ctrl = kw.get("points").or_else(|| kw.get("pts")).or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing control points"))?.as_vec3_list(&ctx)?;
                let degree = whole_count(get_num_any(1, &["degree", "deg"], Some(3.0))?, &ctx)?;
                let segs = whole_count(get_num_any(2, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "nurbs", "segs", segs, 4, 128);
                let weights: Option<Vec<f64>> = kw.get("weights").map(|v| match v {
                    Val::List(items) => items.iter().map(|it| it.as_num(&ctx)).collect::<Result<Vec<_>, _>>(),
                    _ => Err(format!("{ctx}: weights must be list of numbers")),
                }).transpose()?;
                let pts = marmor_core::curves::eval_nurbs_3d(&ctrl, weights.as_deref(), degree, segs)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::List(pts.into_iter().map(|p| Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)])).collect()));
            }
            "nurbs_surface" | "nurbs_surf" => {
                let net = kw.get("points").or_else(|| kw.get("pts")).or_else(|| kw.get("grid")).or_else(|| kw.get("net"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing control net [[(x,y,z),...], ...] (one list per row)"))?;
                let ctrl: Vec<Vec<Vec3>> = match net {
                    Val::List(rows) => rows.iter().map(|r| r.as_vec3_list(&ctx)).collect::<Result<_, _>>()?,
                    _ => return Err(format!("{ctx}: control net must be a list of rows of (x,y,z) points")),
                };
                // degree / segs: one number for both directions, or a (u, v) pair
                let pair = |v: Option<&Val>, default: usize| -> Result<(usize, usize), String> {
                    match v {
                        None => Ok((default, default)),
                        Some(Val::List(items)) if items.len() == 2 => {
                            Ok((whole_count(items[0].as_num(&ctx)?, &ctx)?, whole_count(items[1].as_num(&ctx)?, &ctx)?))
                        }
                        Some(other) => {
                            let k = whole_count(other.as_num(&ctx)?, &ctx)?;
                            Ok((k, k))
                        }
                    }
                };
                let degree = pair(kw.get("degree").or_else(|| kw.get("deg")).or_else(|| pos.get(1)), 3)?;
                let segs = pair(kw.get("segs").or_else(|| kw.get("segments")).or_else(|| pos.get(2)), 24)?;
                warn_if_clamped(self.scene, "nurbs_surface", "segs", segs.0.max(segs.1), 1, 256);
                let closed = kw.get("closed").or_else(|| kw.get("closed_u")).or_else(|| kw.get("wrap_u"))
                    .map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let weights: Option<Vec<Vec<f64>>> = kw.get("weights").map(|v| match v {
                    Val::List(rows) => rows.iter().map(|r| match r {
                        Val::List(items) => items.iter().map(|it| it.as_num(&ctx)).collect::<Result<Vec<_>, _>>(),
                        _ => Err(format!("{ctx}: weights must be rows of numbers, shaped like the control net")),
                    }).collect::<Result<Vec<_>, _>>(),
                    _ => Err(format!("{ctx}: weights must be rows of numbers, shaped like the control net")),
                }).transpose()?;
                let grid = marmor_core::curves::eval_nurbs_surface(&ctrl, weights.as_deref(), degree, segs, closed)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::List(grid.into_iter().map(|row| Val::List(row.into_iter()
                    .map(|p| Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)])).collect())).collect()));
            }
            "clearance" => {
                let first = pos.first().map(|v| (v, arg_names.pos.first().and_then(|o| o.as_deref()))).or_else(|| Some((kw.get("a")?, arg_names.kw.get("a").map(String::as_str))));
                let second = pos.get(1).map(|v| (v, arg_names.pos.get(1).and_then(|o| o.as_deref()))).or_else(|| Some((kw.get("b")?, arg_names.kw.get("b").map(String::as_str))));
                let (v, name) = first.ok_or(format!("{ctx}: missing part a"))?;
                let mut left = self.parts_to_measure(v, (name.unwrap_or("a"), name.is_some()), &ctx)?;
                let right = match second {
                    Some((w, name)) => {
                        let mut right = self.parts_to_measure(w, (name.unwrap_or("b"), name.is_some()), &ctx)?;
                        // Two single parts are always measured, also one part against itself moved.
                        let single = |v: &Val| matches!(v, Val::Mesh(_)) || matches!(v, Val::Str(n) if !n.contains('*'));
                        if single(v) && single(w) {
                            left.iter_mut().chain(&mut right).for_each(|m| m.named = false);
                        }
                        Some(right)
                    }
                    None if matches!(v, Val::Mesh(_)) => return Err(format!("{ctx}: missing part b")),
                    None => None,
                };
                return self.measure_pairs(left, right, &ctx);
            }
            "clearance_sweep" => {
                let first = pos.first().map(|v| (v, arg_names.pos.first().and_then(|o| o.as_deref()))).or_else(|| Some((kw.get("part")?, arg_names.kw.get("part").map(String::as_str))));
                let part = match first {
                    Some((Val::Str(n), _)) => n.clone(),
                    Some((Val::Mesh(_), Some(n))) => n.to_string(),
                    _ => return Err(format!("{ctx}: name the part that turns or slides, as in clearance_sweep(\"door\", \"hull_*\")")),
                };
                let all = Val::Str("*".into());
                let given = pos.get(1).map(|v| (v, arg_names.pos.get(1).and_then(|o| o.as_deref()))).or_else(|| Some((kw.get("others")?, arg_names.kw.get("others").map(String::as_str))));
                let (others, name) = given.unwrap_or((&all, None));
                let steps = get_num(2, "steps", Some(12.0))?.round().clamp(0.0, 1e6) as usize;
                warn_if_clamped(self.scene, "clearance_sweep", "steps", steps, 1, 360);
                let mut others = self.parts_to_measure(others, (name.unwrap_or("others"), name.is_some()), &ctx)?;
                let own = self.scene.moves_with(&part);
                let mut seen: std::collections::HashSet<String> = own.iter().cloned().collect();
                others.retain(|o| !o.named || seen.insert(o.name.clone()));
                if others.is_empty() {
                    return Err(format!("{ctx}: nothing to measure '{part}' against: these are parts that move with it"));
                }
                if own.len() * others.len() > MAX_CLEARANCE_PAIRS {
                    return Err(format!("{ctx}: too many pairs (the limit is {MAX_CLEARANCE_PAIRS}); name fewer parts"));
                }
                let against: Vec<(&str, &PolyMesh)> = others.iter().map(|o| (o.name.as_str(), &o.mesh)).collect();
                let found = self.scene.clearance_sweep(&part, &against, steps.clamp(1, 360)).map_err(|e| format!("{ctx}: {e}"))?;
                self.scene.push_note(found.summary());
                return Ok(Val::Num(found.least()));
            }
            "touching" => {
                let word = |i: usize, key: &str| pos.get(i).or_else(|| kw.get(key)).map(|v| v.as_str(&ctx).map(str::to_string)).transpose();
                let a = word(0, "a")?.ok_or(format!("{ctx}: name the parts that may sink into each other, as in touching(\"mount_*\", \"wing_*\")"))?;
                let pair = marmor_core::scene::Touching {
                    a,
                    b: word(1, "b")?.unwrap_or_else(|| "*".into()),
                    depth: pos.get(2).or_else(|| kw.get("depth")).map(|v| v.as_num(&ctx)).transpose()?,
                };
                self.scene.touching.retain(|t| (&t.a, &t.b) != (&pair.a, &pair.b));
                self.scene.touching.push(pair);
                return Ok(Val::Bool(true));
            }
            "section" => {
                let (m, part_name) = if let Some(v) = pos.first() {
                    (v.as_mesh(&ctx)?, arg_names.pos.first().and_then(|o| o.as_deref()).unwrap_or("part"))
                } else if let Some(v) = kw.get("part") {
                    (v.as_mesh(&ctx)?, arg_names.kw.get("part").map(String::as_str).unwrap_or("part"))
                } else if let Some(v) = kw.get("p") {
                    (v.as_mesh(&ctx)?, arg_names.kw.get("p").map(String::as_str).unwrap_or("part"))
                } else {
                    return Err(format!("{ctx}: missing part"));
                };
                let z = get_num(1, "z", Some(0.0))?;
                let rep = marmor_core::spatial::section_z(&m, z);
                self.scene.push_note(rep.summary(part_name));
                return Ok(Val::Num(rep.area));
            }
            "features" | "facts" => {
                let (val, part_name) = if let Some(v) = pos.first() {
                    (v, arg_names.pos.first().and_then(|o| o.as_deref()))
                } else if let Some(v) = kw.get("part") {
                    (v, arg_names.kw.get("part").map(String::as_str))
                } else if let Some(v) = kw.get("p") {
                    (v, arg_names.kw.get("p").map(String::as_str))
                } else {
                    return Err(format!("{ctx}: missing part"));
                };
                if let Some(name) = part_name {
                    if let Ok((_, rep)) = self.scene.features(Some(name)) {
                        let count = (rep.planes.len() + rep.cylinders.len()) as f64;
                        let summary = rep.summary(name, self.scene.unit);
                        self.scene.push_note(summary);
                        return Ok(Val::Num(count));
                    }
                }
                let m = val.as_mesh(&ctx)?;
                if m.surface {
                    return Err(format!("{ctx}: {}", marmor_core::surface::needs_solid_msg("features()")));
                }
                let rep = marmor_core::features::extract_features(&m);
                let count = (rep.planes.len() + rep.cylinders.len()) as f64;
                self.scene.push_note(rep.summary(part_name.unwrap_or("part"), self.scene.unit));
                return Ok(Val::Num(count));
            }
            "checkpoint" => {
                let tag = pos.first().or_else(|| kw.get("name")).or_else(|| kw.get("tag")).ok_or(format!("{ctx}: missing tag"))?.as_str(&ctx)?;
                self.scene.checkpoint(tag);
                return Ok(Val::Bool(true));
            }
            "rollback" => {
                let tag = pos.first().or_else(|| kw.get("name")).or_else(|| kw.get("tag")).ok_or(format!("{ctx}: missing tag"))?.as_str(&ctx)?;
                self.scene.rollback(tag).map_err(|e| format!("{ctx}: {e}"))?;
                self.vars.clear();
                for (k, &v) in self.scene.scalars() {
                    self.vars.insert(k.clone(), Val::Num(v));
                }
                return Ok(Val::Bool(true));
            }
            "units" | "unit" => {
                let name = pos.first().or_else(|| kw.get("unit")).or_else(|| kw.get("name")).ok_or(format!("{ctx}: missing unit name (m, cm, mm, um, in, ft)"))?.as_str(&ctx)?;
                self.scene.unit = marmor_core::Unit::parse(name).map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::Bool(true));
            }
            "undo" => {
                self.scene.undo().map_err(|e| format!("{ctx}: {e}"))?;
                self.vars.clear();
                for (k, &v) in self.scene.scalars() {
                    self.vars.insert(k.clone(), Val::Num(v));
                }
                return Ok(Val::Bool(true));
            }
            "del" | "remove" => {
                let target = pos
                    .first()
                    .or_else(|| kw.get("name"))
                    .or_else(|| kw.get("tag"))
                    .ok_or(format!("{ctx}: missing part name"))?
                    .as_str(&ctx)?;
                // A helper of the script (`_x`, a list, a macro) can go too.
                let helper = self.vars.remove(target).is_some() | self.macros.remove(target).is_some();
                match self.scene.remove_part(target) {
                    Err(e) if !helper => return Err(format!("{ctx}: {e}")),
                    _ => return Ok(Val::Bool(true)),
                }
            }
            "separate" => {
                // separate("body", by="loose"|"material", prefix="body"): body -> body_1, body_2, ...
                let target = match pos.first().or_else(|| kw.get("part")).or_else(|| kw.get("name")) {
                    Some(Val::Str(s)) => s.clone(),
                    Some(Val::Mesh(_)) => arg_names
                        .pos
                        .first()
                        .and_then(|o| o.clone())
                        .or_else(|| arg_names.kw.get("part").cloned())
                        .ok_or(format!("{ctx}: give the part by name, e.g. separate(\"body\")"))?,
                    Some(_) => return Err(format!("{ctx}: the part must be a name, e.g. separate(\"body\")")),
                    None => return Err(format!("{ctx}: missing part name, e.g. separate(\"body\")")),
                };
                let by = kw.get("by").map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("loose").to_string();
                let prefix = kw.get("prefix").map(|v| v.as_str(&ctx)).transpose()?.unwrap_or(&target).to_string();
                if by.trim().eq_ignore_ascii_case("selection") {
                    let name = kw.get("prefix").map(|v| v.as_str(&ctx)).transpose()?.map(str::to_string).unwrap_or(format!("{target}_sel"));
                    return topo_ops::separate_selection(self, &target, kw.get("faces"), kw.get("keep"), &name, &ctx).map(|n| Val::Num(n as f64));
                }
                if kw.contains_key("faces") || kw.contains_key("keep") {
                    return Err(format!("{ctx}: faces= and keep= apply to by=\"selection\""));
                }
                let n = self.separate_part(&target, &by, &prefix, &ctx)?;
                return Ok(Val::Num(n as f64));
            }
            "group" => {
                let path = pos
                    .first()
                    .or_else(|| kw.get("path"))
                    .or_else(|| kw.get("name"))
                    .ok_or(format!("{ctx}: missing group path (e.g. group(\"pavilion/drum\", [\"a\", \"b\"]))"))?
                    .as_str(&ctx)?
                    .to_string();
                let parts_val = kw
                    .get("parts")
                    .or_else(|| kw.get("children"))
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing parts list (e.g. [\"a\", \"b\"])"))?;
                let mut count = 0usize;
                match parts_val {
                    Val::Str(s) => {
                        self.scene.set_part_group(s, &path).map_err(|e| format!("{ctx}: {e}"))?;
                        count += 1;
                    }
                    Val::List(items) => {
                        for it in items {
                            let pname = it.as_str(&ctx)?;
                            self.scene.set_part_group(pname, &path).map_err(|e| format!("{ctx}: {e}"))?;
                            count += 1;
                        }
                    }
                    _ => return Err(format!("{ctx}: parts must be a part name string or list of part name strings")),
                }
                return Ok(Val::Num(count as f64));
            }
            "pivot" => {
                let target = kw
                    .get("part")
                    .or_else(|| kw.get("name"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing part name (e.g. pivot(\"wheel\", \"center\"))"))?
                    .as_str(&ctx)?
                    .to_string();
                let spec = pivot_spec_arg(kw.get("at"), &pos[usize::from(!(kw.contains_key("part") || kw.contains_key("name"))).min(pos.len())..], &ctx)?;
                self.scene.set_part_pivot(&target, spec).map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::Bool(true));
            }
            "joint" => {
                let child = kw
                    .get("part")
                    .or_else(|| kw.get("child"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing child part (e.g. joint(\"wheel\", \"hub\", \"revolute\", (0,1,0)))"))?
                    .as_str(&ctx)?
                    .to_string();
                let rest = &pos[usize::from(!(kw.contains_key("part") || kw.contains_key("child"))).min(pos.len())..];
                let (parent, joint) = joint_args(&kw, rest, &ctx)?;
                if let Some(pv) = kw.get("pivot") {
                    let spec = pivot_spec_arg(Some(pv), &[], &ctx)?;
                    self.scene.set_part_pivot(&child, spec).map_err(|e| format!("{ctx}: {e}"))?;
                }
                self.scene
                    .set_part_joint(&child, parent.as_deref(), joint)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::Bool(true));
            }
            "inst" | "instance" => {
                let proto = kw
                    .get("part")
                    .or_else(|| kw.get("mesh"))
                    .or_else(|| kw.get("proto"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing prototype mesh"))?
                    .as_mesh(&ctx)?;
                let at_val = kw
                    .get("at")
                    .or_else(|| kw.get("pos"))
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing at=(x,y,z) or at=[(x,y,z), ...]"))?;
                let positions: Vec<Vec3> = if let Ok(v) = at_val.as_vec3(&ctx) {
                    vec![v]
                } else {
                    at_val.as_vec3_list(&ctx)?
                };
                let n = positions.len();
                if n == 0 {
                    return Err(format!("{ctx}: at list must not be empty"));
                }
                let rots: Vec<Vec3> = if let Some(rv) = kw.get("rot").or_else(|| kw.get("rotate")).or_else(|| pos.get(2)) {
                    if let Ok(v) = rv.as_vec3(&ctx) {
                        vec![v; n]
                    } else {
                        let list = rv.as_vec3_list(&ctx)?;
                        if list.len() == 1 {
                            vec![list[0]; n]
                        } else if list.len() == n {
                            list
                        } else {
                            return Err(format!("{ctx}: rot list length ({}) must match at length ({n})", list.len()));
                        }
                    }
                } else {
                    vec![Vec3::ZERO; n]
                };
                let parse_scale_item = |v: &Val| -> Result<Vec3, String> {
                    if let Ok(s) = v.as_num(&ctx) {
                        if !s.is_finite() || s <= 1e-9 {
                            return Err(format!("{ctx}: scale must be positive (got {s})"));
                        }
                        Ok(Vec3::splat(s))
                    } else {
                        let sv = v.as_vec3(&ctx)?;
                        if sv.x <= 1e-9 || sv.y <= 1e-9 || sv.z <= 1e-9 {
                            return Err(format!("{ctx}: scale components must be positive"));
                        }
                        Ok(sv)
                    }
                };
                let scales: Vec<Vec3> = if let Some(sv) = kw.get("scale").or_else(|| pos.get(3)) {
                    if let Ok(one) = parse_scale_item(sv) {
                        vec![one; n]
                    } else if let Val::List(items) = sv {
                        let mut out = Vec::with_capacity(items.len());
                        for it in items {
                            out.push(parse_scale_item(it)?);
                        }
                        if out.len() == 1 {
                            vec![out[0]; n]
                        } else if out.len() == n {
                            out
                        } else {
                            return Err(format!("{ctx}: scale list length ({}) must match at length ({n})", out.len()));
                        }
                    } else {
                        return Err(format!("{ctx}: invalid scale value"));
                    }
                } else {
                    vec![Vec3::new(1.0, 1.0, 1.0); n]
                };
                let grp = kw
                    .get("group")
                    .or_else(|| kw.get("parent"))
                    .map(|v| v.as_str(&ctx).map(str::to_string))
                    .transpose()?;
                let default_name = arg_names
                    .pos
                    .first()
                    .and_then(|o| o.as_deref())
                    .or_else(|| arg_names.kw.get("part").map(String::as_str))
                    .or_else(|| arg_names.kw.get("proto").map(String::as_str))
                    .map(|s| s.trim_start_matches('_'))
                    .filter(|s| !s.is_empty())
                    .unwrap_or("inst");
                let inst_name = match kw.get("name") {
                    Some(v) => v.as_str(&ctx)?.to_string(),
                    // A second unnamed set of the same part in one script gets a name of its own;
                    // running the script again still replaces the first.
                    None => {
                        let n = self.inst_unnamed.entry(default_name.to_string()).or_insert(0);
                        *n += 1;
                        if *n == 1 { default_name.to_string() } else { format!("{default_name}_{n}") }
                    }
                };
                let transforms: Vec<marmor_core::instancing::Trs> = (0..n)
                    .map(|i| {
                        marmor_core::instancing::Trs::from_translation_rot_deg_scale(
                            positions[i],
                            rots[i],
                            scales[i],
                        )
                    })
                    .collect();
                self.last_inst = Some((inst_name.clone(), self.pos));
                let added = self
                    .scene
                    .add_instances(inst_name, proto, transforms, grp)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::Num(added as f64));
            }
            // Functional call equivalents of pipeline ops: e.g. cut(base, cyl(...)), bevel(nut, top_rim, 0.1)
            "add" | "union" | "cut" | "sub" | "diff" | "intersect" | "bevel" | "fillet" | "shell"
            | "extrude" | "inset" | "subsurf" | "subdiv" | "move" | "translate" | "rot"
            | "rotate" | "scale" | "align_z0" | "align" | "on" | "place_on" | "mirror"
            | "shrinkwrap" | "conform" | "weld" | "pattern_linear" | "pattern_radial" | "array" | "radial"
            | "mat" | "material" | "color"
            | "decimate" | "lod" | "smooth" | "flat" | "solidify" | "deform"
            | "unwrap" | "uv" | "remesh" | "bisect"
            | "triangulate" | "subdivide" | "convex_hull" | "cast" | "smooth_verts"
            | "transform" | "tag" | "shear" | "push_pull" | "shrink_fatten" | "hook" | "snap" | "to_sphere"
            | "thicken" | "delete" | "fill" | "extrude_edges" | "bridge"
            | "imprint" | "knife"
            | "merge" | "merge_by_distance" | "symmetrize" | "wireframe"
            | "poke" | "build" | "vertex_random" | "randomize" | "tris_to_quads" | "beautify" | "edge_split"
            | "limited_dissolve" | "dissolve" | "make_planar" | "split_nonplanar" | "split_concave" | "delete_loose"
            | "dissolve_degenerate" => {
                if pos.is_empty() {
                    return Err(format!("{ctx}: requires target mesh as first argument (or use `mesh | {name}(...)`)"));
                }
                if name == "convex_hull" && matches!(pos.first(), Some(Val::List(_))) {
                    // convex_hull([(x,y,z), ...]): hull of a point list.
                    check_allowed_kwargs(&kw, &["planar"], &ctx)?;
                    check_positional_count(pos.len(), Some(1), None, &ctx)?;
                    let pts = pos[0].as_vec3_list(&ctx)?;
                    let planar = kw.get("planar").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                    let op_id = self.scene.next_op();
                    let out = marmor_core::hull::convex_hull_points_ex(&pts, op_id, planar).map_err(|e| format!("{ctx}: {e}"))?;
                    return Ok(Val::Mesh(out));
                }
                // steel = mat("steel", color=...): a definition, for part | mat(steel) or part | steel.
                if let ("mat" | "material", Some(Val::Str(look))) = (name, pos.first()) {
                    let look = look.clone();
                    if let Some(allowed) = allowed_pipe_kwargs(name) {
                        check_allowed_kwargs(&kw, allowed, &ctx)?;
                    }
                    check_positional_count(pos.len(), max_pipe_positional(name), allowed_pipe_kwargs(name), &ctx)?;
                    if pos.len() > 1 || !kw.is_empty() {
                        self.keep_look(&pos, &kw);
                    } else if !self.looks.contains_key(&look) {
                        return Err(format!("{ctx}: \"{look}\" needs color= (and metallic=, roughness=) to be a definition; on a part it is part | mat(\"{look}\")"));
                    }
                    return Ok(Val::Str(look));
                }
                let mut rest = pos;
                // add([a, b, c]): the first part takes the others. add([a, b], c, at=...): c comes last.
                if let ("add" | "union", [Val::List(items), more @ ..]) = (name, rest.as_mut_slice()) {
                    if items.is_empty() {
                        return Err(format!("{ctx}: the list is empty"));
                    }
                    let first = items.remove(0).as_mesh(&format!("{ctx}: item 1 of the list"))?;
                    self.listed_from.first = 2;
                    if !more.is_empty() {
                        let others = rest.remove(0);
                        let mut how = kw.clone();
                        how.remove("at");
                        rest.insert(0, Val::Mesh(self.apply_pipe_op(first, name, vec![others], how, line)?));
                    } else {
                        rest.insert(0, Val::Mesh(first));
                    }
                }
                let base = self.one_part(rest.remove(0), &ctx, line)?;
                let out = self.apply_pipe_op(base, name, rest, kw, line)?;
                return Ok(Val::Mesh(out));
            }
            n if uv_ops::OPS.contains(&n) || attr_ops::OPS.contains(&n) || paint_ops::OPS.contains(&n) || sheet_ops::OPS.contains(&n) || socket_ops::OPS.contains(&n) => {
                // Functional form of the UV / normals ops: seam(part, "top_rim").
                if !matches!(pos.first(), Some(Val::Mesh(_))) {
                    return Err(format!("{ctx}: requires target mesh as first argument (or use `mesh | {name}(...)`)"));
                }
                let mut rest = pos;
                let base = rest.remove(0).as_mesh(&ctx)?;
                let out = self.apply_pipe_op(base, name, rest, kw, line)?;
                return Ok(Val::Mesh(out));
            }
            _ => {}
        }

        let op_id = self.scene.next_op();
        // Blender's Generate UVs (`calc_uvs`, on by default) and End Fill Type Nothing.
        let calc_uvs = match kw.get("calc_uvs") {
            Some(v) => v.as_bool(&ctx)?,
            None => true,
        };
        let mut mesh = match name {
            "box" => {
                // Blender's Cube: size 2.
                let sx = get_num_any(0, &["sx", "x", "w", "width"], Some(2.0))?;
                let sy = get_num_any(1, &["sy", "y", "d", "depth"], Some(sx))?;
                let sz = get_num_any(2, &["sz", "z", "h", "height"], Some(sy))?;
                if !sx.is_finite() || !sy.is_finite() || !sz.is_finite() || sx <= 1e-9 || sy <= 1e-9 || sz <= 1e-9 {
                    return Err(format!("{ctx}: box requires positive dimensions (sx={sx}, sy={sy}, sz={sz})"));
                }
                blender_box(sx, sy, sz, calc_uvs, op_id)
            }
            "cyl" | "cylinder" | "prism" => {
                // Blender's Cylinder: radius 1, depth 2, 32 vertices, the first on +Y.
                let r = get_num_any(0, &["r", "radius"], Some(1.0))?;
                let h = get_num_any(1, &["h", "height", "len", "length"], Some(2.0))?;
                if !r.is_finite() || !h.is_finite() || r <= 1e-9 || h <= 1e-9 {
                    return Err(format!("{ctx}: cyl requires positive radius and height (r={r}, h={h})"));
                }
                let segs = whole_count(get_num_any(2, &["segs", "segments", "sides"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "cyl", "segs", segs, 3, 128);
                let mut m = build_cone(r, r, h, segs, false, kw.get("fill"), calc_uvs, &ctx, op_id)?;
                turn_to_axis(&mut m, kw.get("axis").or_else(|| pos.get(3)), &ctx)?;
                m
            }
            "cone" | "frustum" => {
                // Blender's Cone: radius1 1, radius2 0, depth 2, 32 vertices, the first on +Y.
                let r0 = get_num_any(0, &["r0", "r_bot", "r_bottom"], Some(1.0))?;
                let r1 = get_num_any(1, &["r1", "r_top"], Some(0.0))?;
                let h = get_num_any(2, &["h", "height"], Some(2.0))?;
                if !h.is_finite() || h <= 1e-9 || !r0.is_finite() || !r1.is_finite() || r0 < 0.0 || r1 < 0.0 || r0.fmax(r1) <= 1e-9 {
                    return Err(format!("{ctx}: cone requires positive height and at least one positive radius (r0={r0}, r1={r1}, h={h})"));
                }
                let segs = whole_count(get_num_any(3, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "cone", "segs", segs, 3, 128);
                let mut m = build_cone(r0, r1, h, segs, true, kw.get("fill"), calc_uvs, &ctx, op_id)?;
                turn_to_axis(&mut m, kw.get("axis"), &ctx)?;
                m
            }
            "sphere" => {
                // Blender's UV Sphere: radius 1, 32 segments, 16 rings.
                let r = get_num_any(0, &["r", "radius"], Some(1.0))?;
                if !r.is_finite() || r <= 1e-9 {
                    return Err(format!("{ctx}: sphere requires positive radius (r={r})"));
                }
                let segs = whole_count(get_num_any(1, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "sphere", "segs", segs, 4, 96);
                let rings = match kw.get("rings") {
                    Some(v) => whole_count(v.as_num(&ctx)?, &ctx)?,
                    None => 16,
                };
                warn_if_clamped(self.scene, "sphere", "rings", rings, 3, 48);
                blender_sphere(r, segs, rings, calc_uvs, op_id)
            }
            "icosphere" | "ico_sphere" => {
                // Blender's Ico Sphere: radius 1, 2 subdivisions.
                let r = get_num_any(0, &["r", "radius"], Some(1.0))?;
                if !r.is_finite() || r <= 1e-9 {
                    return Err(format!("{ctx}: icosphere requires positive radius (r={r})"));
                }
                let subdivs = whole_count(get_num_any(1, &["subdivs", "subdivisions"], Some(2.0))?, &ctx)?;
                warn_if_clamped(self.scene, "icosphere", "subdivs", subdivs, 1, marmor_core::primitives::MAX_ICOSPHERE_SUBDIVS);
                let mut m = marmor_core::primitives::make_icosphere(r, subdivs, op_id);
                if calc_uvs {
                    marmor_core::primitive_uvs::ico_uvs(&mut m);
                }
                m
            }
            "torus" => {
                // Blender's Exterior/Interior dimensions: the outer and inner radius of the ring.
                let (maj, min) = match (kw.get("exterior"), kw.get("interior")) {
                    // Blender's Torus: major radius 1, minor radius 0.25.
                    (None, None) => (get_num_any(0, &["R", "major"], Some(1.0))?, get_num_any(1, &["r", "minor"], Some(0.25))?),
                    (Some(e), Some(i)) => {
                        let (e, i) = (e.as_num(&ctx)?, i.as_num(&ctx)?);
                        if !(e > i && i >= 0.0) {
                            return Err(format!("{ctx}: torus needs exterior > interior >= 0 (exterior={e}, interior={i})"));
                        }
                        ((e + i) / 2.0, (e - i) / 2.0)
                    }
                    _ => return Err(format!("{ctx}: torus exterior= and interior= go together")),
                };
                if !maj.is_finite() || !min.is_finite() || maj <= 1e-9 || min <= 1e-9 {
                    return Err(format!("{ctx}: torus requires positive major and minor radii (R={maj}, r={min})"));
                }
                // Blender's 48 major and 12 minor segments.
                let segs = whole_count(get_num_any(2, &["segs", "segments"], Some(48.0))?, &ctx)?;
                warn_if_clamped(self.scene, "torus", "segs", segs, 6, 96);
                let rings = match kw.get("rings") {
                    Some(v) => whole_count(v.as_num(&ctx)?, &ctx)?,
                    None => 12,
                };
                warn_if_clamped(self.scene, "torus", "rings", rings, 4, 48);
                torus_self_crossing_check(self.scene, maj, min, &ctx)?;
                blender_torus(maj, min, segs, rings, calc_uvs, op_id)
            }
            "revolve" => {
                let prof_val = kw
                    .get("profile")
                    .or_else(|| kw.get("points"))
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing profile list"))?;
                let prof = prof_val.as_vec2_list(&ctx)?;
                let segs = whole_count(get_num_any(1, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "revolve", "segs", segs, 6, 128);
                // The section of a ring that is not closed: its ends stand off the axis on the inner side.
                if let [first, .., last] = prof[..] {
                    let inner = prof.iter().map(|p| p.0).fold(f64::INFINITY, Fmath::fmin);
                    if prof.len() > 3 && inner > 1e-7 && first.0 == inner && last.0 == inner && first != last {
                        self.scene.push_note(format!("{ctx}: open profile, so its ends are joined to the axis and the part is solid; for a ring repeat the first point at the end"));
                    }
                }
                match kw.get("angle").or_else(|| pos.get(2)) {
                    Some(a) => {
                        let angle = a.as_num(&ctx)?;
                        marmor_core::primitives::make_revolve_angle(&prof, segs, angle, op_id)
                            .map_err(|e| format!("{ctx}: {e}"))?
                    }
                    None => marmor_core::primitives::make_revolve(&prof, segs, op_id).map_err(|e| format!("{ctx}: {e}"))?,
                }
            }
            "arc_tube" => {
                let center = if let Some(v) = kw.get("center").or_else(|| kw.get("at")).or_else(|| pos.first()) {
                    v.as_vec3(&ctx)?
                } else {
                    Vec3::ZERO
                };
                let rx = get_num_any(1, &["rx", "r_x"], None)?;
                let rz = get_num_any(2, &["rz", "r_z"], Some(rx))?;
                let start = get_num_any(3, &["start", "start_deg", "a0"], Some(-90.0))?;
                let end = get_num_any(4, &["end", "end_deg", "a1"], Some(90.0))?;
                let r = get_num_any(5, &["r", "tube_r", "radius"], Some(0.08))?;
                let segs = whole_count(get_num_any(6, &["segs", "segments", "arc_segs"], Some(16.0))?, &ctx)?;
                warn_if_clamped(self.scene, "arc_tube", "segs", segs, 4, 128);
                marmor_core::primitives::make_arc_tube(center, rx, rz, start, end, r, segs, 12, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "tube" => {
                let pts = kw
                    .get("points")
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing points"))?
                    .as_vec3_list(&ctx)?;
                let r = get_num_any(1, &["r", "radius"], Some(0.08))?;
                let segs = whole_count(get_num_any(2, &["segs", "segments"], Some(12.0))?, &ctx)?;
                warn_if_clamped(self.scene, "tube", "segs", segs, 6, 64);
                let closed = kw.get("closed").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let caps = tube_caps(&kw, &ctx)?;
                match marmor_core::primitives::make_tube_capped(&pts, r, segs, closed, caps, op_id) {
                    Ok(m) => m,
                    Err(e) => {
                        // A round link whose straight sides are all but gone (rect_path with r just
                        // under half its width) has two points in one place: one point does.
                        // A path that ends on its first point is a loop, as in make_tube_capped.
                        let closed = closed || pts.len() > 2 && (pts[0] - pts[pts.len() - 1]).len() <= 1e-6 * r;
                        let fewer = merge_close_points(&pts, closed, 0.1 * r);
                        let dropped = pts.len() - fewer.len();
                        let again = (dropped > 0).then(|| marmor_core::primitives::make_tube_capped(&fewer, r, segs, closed, caps, op_id).ok()).flatten();
                        let m = again.ok_or(format!("{ctx}: {e}"))?;
                        self.scene.push_note(format!(
                            "{ctx}: {dropped} path point(s) lay closer than a tenth of the radius to the next one, too close to bend there; each such pair is now one point"
                        ));
                        m
                    }
                }
            }
            "extrude2d" => {
                let pts = kw
                    .get("points")
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing points"))?
                    .as_vec2_list(&ctx)?;
                let z0 = get_num(1, "z0", Some(0.0))?;
                let z1 = get_num(2, "z1", Some(1.0))?;
                if let Some(holes_v) = kw.get("holes") {
                    let mut holes: Vec<Vec<(f64, f64)>> = Vec::new();
                    if let Val::List(items) = holes_v {
                        for h in items {
                            holes.push(h.as_vec2_list(&ctx)?);
                        }
                    } else {
                        return Err(format!("{ctx}: holes must be list of 2D polygons"));
                    }
                    marmor_core::curves::make_extrude_2d_with_holes(&pts, &holes, z0, z1, op_id)
                        .map_err(|e| format!("{ctx}: {e}"))?
                } else {
                    marmor_core::primitives::make_extrude_2d(&pts, z0, z1, op_id)
                        .map_err(|e| format!("{ctx}: {e}"))?
                }
            }
            "pipe" | "hollow_cyl" => {
                let r_out = get_num_any(0, &["r_out", "ro", "outer", "r"], None)?;
                let r_in = get_num_any(1, &["r_in", "ri", "inner"], None)?;
                let h = get_num_any(2, &["h", "height", "len", "length"], None)?;
                let segs = whole_count(get_num_any(3, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "pipe", "segs", segs, 6, 128);
                let mut m = marmor_core::primitives::make_pipe(r_out, r_in, h, segs, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                turn_to_axis(&mut m, kw.get("axis").or_else(|| pos.get(4)), &ctx)?;
                m
            }
            "loft" => {
                let secs_val = kw
                    .get("sections")
                    .or_else(|| kw.get("profiles"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing sections [(z, [(x,y),...]), ...]"))?;
                let mut sections: Vec<(f64, Vec<(f64, f64)>)> = Vec::new();
                if let Val::List(items) = secs_val {
                    for it in items {
                        if let Val::List(pair) = it {
                            if pair.len() == 2 {
                                let z = pair[0].as_num(&ctx)?;
                                let poly = pair[1].as_vec2_list(&ctx)?;
                                sections.push((z, poly));
                                continue;
                            }
                        }
                        return Err(format!("{ctx}: each loft section must be (z, [(x,y), ...])"));
                    }
                } else {
                    return Err(format!("{ctx}: sections must be a list"));
                }
                let segs = whole_count(get_num_any(1, &["segs", "segments"], Some(24.0))?, &ctx)?;
                let thickness = get_num_any(2, &["thickness", "t", "wall"], Some(0.0))?;
                let align = kw
                    .get("align")
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(true);
                // Sections with the same number of points keep their own vertices (corners stay
                // corners) unless `segs=` asks for resampling, a wall `thickness=` is given or
                // `exact=false` is said; different counts are resampled to `segs` points.
                let segs_given = pos.get(1).is_some() || kw.contains_key("segs") || kw.contains_key("segments");
                let same_counts = sections.windows(2).all(|w| w[0].1.len() == w[1].1.len());
                let exact = match kw.get("exact") {
                    Some(v) => v.as_bool(&ctx)?,
                    None => same_counts && !segs_given && thickness == 0.0,
                };
                if exact {
                    if thickness > 0.0 {
                        return Err(format!("{ctx}: exact=true lofts are solid (drop thickness=)"));
                    }
                    marmor_core::primitives::make_loft_exact(&sections, op_id).map_err(|e| format!("{ctx}: {e}"))?
                } else {
                    warn_if_clamped(self.scene, "loft", "segs", segs, 8, 128);
                    marmor_core::primitives::make_loft_ext(&sections, segs, thickness, align, op_id)
                        .map_err(|e| format!("{ctx}: {e}"))?
                }
            }
            "sheet" => {
                let rows_val = kw
                    .get("rows")
                    .or_else(|| kw.get("grid"))
                    .or_else(|| kw.get("points"))
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing 3D point grid [[(x,y,z),...], ...]"))?;
                let mut grid: Vec<Vec<Vec3>> = Vec::new();
                if let Val::List(row_vals) = rows_val {
                    for rv in row_vals {
                        grid.push(rv.as_vec3_list(&ctx)?);
                    }
                } else {
                    return Err(format!("{ctx}: rows must be a list of 3D point lists"));
                }
                let thickness = get_num_any(1, &["thickness", "t", "wall"], Some(0.02))?;
                let wrap_u = kw
                    .get("wrap_u")
                    .or_else(|| kw.get("closed"))
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(false);
                let mut m = marmor_core::primitives::make_sheet(&grid, thickness, wrap_u, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                if kw.get("uv").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false) {
                    marmor_core::primitives::sheet_uvs(&mut m, &grid, wrap_u);
                }
                m
            }
            "thread" | "helix" => {
                let r_min = get_num_any(0, &["r_minor", "r_min", "r_in", "r0", "r"], None)?;
                let r_maj = get_num_any(1, &["r_major", "r_maj", "r_out", "r1"], Some(r_min * 1.15))?;
                let pitch = get_num_any(2, &["pitch", "p"], Some(r_min * 0.3))?;
                let turns = get_num_any(3, &["turns", "n"], Some(4.0))?;
                let segs = whole_count(get_num_any(4, &["segs", "segments"], Some(28.0))?, &ctx)?;
                warn_if_clamped(self.scene, "thread", "segs", segs, 12, 96);
                marmor_core::primitives::make_thread(r_min, r_maj, pitch, turns, segs, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "sweep" => {
                let prof = kw
                    .get("profile")
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing 2D profile"))?
                    .as_vec2_list(&ctx)?;
                let path = kw
                    .get("path")
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing 3D path"))?
                    .as_vec3_list(&ctx)?;
                let closed = kw.get("closed").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let scale_end = kw.get("scale_end").or_else(|| kw.get("taper")).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(1.0);
                let twist_deg = kw.get("twist").or_else(|| kw.get("twist_deg")).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                if (scale_end - 1.0).abs() > 1e-6 || twist_deg.abs() > 1e-6 {
                    marmor_core::curves::make_sweep_advanced(&prof, &path, scale_end, twist_deg, closed, op_id)
                        .map_err(|e| format!("{ctx}: {e}"))?
                } else {
                    marmor_core::primitives::make_sweep(&prof, &path, closed, op_id)
                        .map_err(|e| format!("{ctx}: {e}"))?
                }
            }
            "text3d" | "text" => {
                let txt = kw
                    .get("text")
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing text string"))?
                    .as_str(&ctx)?;
                let h = get_num_any(1, &["size", "h", "height"], Some(0.5))?;
                let d = get_num_any(2, &["depth", "d", "t"], Some(0.1))?;
                marmor_core::primitives::make_text_3d(txt, h, d, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "gear" => {
                let teeth = whole_count(get_num_any(0, &["teeth", "z", "n"], None)?, &ctx)?;
                let module = get_num_any(1, &["module", "m"], Some(1.0))?;
                let h = get_num_any(2, &["h", "height"], Some(1.0))?;
                let pa = get_num_any(3, &["pressure_angle", "pa"], Some(20.0))?;
                let bore = get_num_any(4, &["bore", "bore_r"], Some(0.0))?;
                marmor_core::primitives::make_gear(teeth, module, h, pa, bore, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "load" | "import" => {
                let path_or_key = kw
                    .get("path")
                    .or_else(|| kw.get("file"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing path/asset string"))?
                    .as_str(&ctx)?;
                let yup = kw
                    .get("yup")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?;
                // `weld=true` (default): points of the file closer than 1e-5 are one vertex;
                // `weld=false` keeps every point (OBJ, GLB); a number is the weld distance.
                let weld = match kw.get("weld") {
                    None => Some(marmor_core::import::WELD_DISTANCE),
                    Some(Val::Num(d)) => Some(*d),
                    Some(v) => v.as_bool(&ctx)?.then_some(marmor_core::import::WELD_DISTANCE),
                };
                let parts = match kw.get("parts") {
                    None => Vec::new(),
                    Some(Val::List(l)) => l.iter().map(|v| v.as_str(&ctx).map(str::to_string)).collect::<Result<_, _>>()?,
                    Some(v) => vec![v.as_str(&ctx)?.to_string()],
                };
                let m = self
                    .scene
                    .load_model_mesh(path_or_key, &marmor_core::import::ImportOptions { yup, weld, parts, ..Default::default() })
                    .map_err(|e| format!("{ctx}: {e}"))?;
                let n = marmor_core::import::left_out();
                if n > 0 {
                    self.scene.push_note(format!("load: left out {n} lower level(s) and collision shape(s); parts=[\"name_LOD1\"] reads them"));
                }
                if let Some(w) = marmor_core::import::unseen_images() {
                    self.scene.push_warning(format!("load: {w}"));
                }
                let moves = self.scene.loaded_moves();
                if let Some(w) = &moves.warning {
                    self.scene.push_warning(format!("load: {w}"));
                }
                if !moves.clips.is_empty() {
                    let names = moves.clips.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ");
                    if kw.get("clips").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false) {
                        if ["rot", "rotate", "at", "center", "z0"].iter().any(|k| kw.contains_key(*k)) {
                            return Err(format!("{ctx}: clips=true reads the movements as they stand in the file; move or turn the part afterwards with move() and rot()"));
                        }
                        self.scene.push_note(format!("load: clips {names}"));
                        moves.clips.into_iter().for_each(|c| self.scene.put_clip(c));
                    } else {
                        self.scene.push_note(format!("load: the file also has the clips {names}; clips=true reads them"));
                    }
                }
                m
            }
            "plane" | "circle" | "grid" => surface_ops::primitive(name, &pos, &kw, &ctx, op_id)?,
            "screw" | "skin" | "polyhedron" => mods_ops::primitive(self, name, &pos, &kw, &ctx, op_id)?,
            _ => {
                if self.in_formula {
                    let mut own: Vec<&str> = self.macros.keys().map(String::as_str).collect();
                    own.sort_unstable();
                    own.extend_from_slice(proc_ops::IN_FORMULA);
                    return Err(format!("{ctx}: unknown function '{name}' in a formula{}", unknown_name_hint(name, &own)));
                }
                let mut known: Vec<&str> = CALL_NAMES.to_vec();
                known.extend_from_slice(curve_ops::CALLS);
                known.extend_from_slice(PIPE_OP_NAMES);
                known.extend_from_slice(deform_ops::FUNCS);
                known.extend_from_slice(deform_ops::OPS);
                known.extend_from_slice(topo_ops::OPS);
                known.extend(proc_ops::known());
                return Err(format!("{ctx}: unknown function '{name}'{}", unknown_name_hint(name, &known)));
            }
        };

        // Optional placement kwargs common to all primitives: rot=, at= (single OR multi-point!), z0=
        // A new part's origin is where it is built: (0,0,0), carried by at= / center= / z0= (Blender
        // adds an object at the cursor); several at= points keep the first one's.
        mesh.origin = Vec3::ZERO;
        if let Some(rot) = kw.get("rot").or_else(|| kw.get("rotate")) {
            let rv = rot.as_vec3(&ctx)?;
            mesh.rotate_object_deg(rv.x, rv.y, rv.z);
            let turn = Vec3::euler_xyz_deg_matrix(rv.x, rv.y, rv.z);
            marmor_core::attributes::move_bones(&mut mesh, |p| p.mul_mat3(&turn));
        }
        if name != "arc_tube" {
            if let Some(at) = kw.get("at").or_else(|| kw.get("center")) {
                let pts = at.as_vec3_list(&ctx)?;
                if pts.len() > MAX_BATCH_POINTS {
                    return Err(format!("{ctx}: at=[...] count {} exceeds limit ({MAX_BATCH_POINTS})", pts.len()));
                }
                if pts.len() == 1 {
                    mesh.translate_object(pts[0]);
                    marmor_core::attributes::move_bones(&mut mesh, |p| p + pts[0]);
                } else if pts.len() > 1 {
                    let first = pts[0];
                    let base = mesh;
                    let base_bb = base.aabb();
                    let mut combined = PolyMesh::new();
                    let mut inst_bbs: Vec<Aabb> = Vec::with_capacity(pts.len());
                    for p in pts {
                        let mut inst = base.clone();
                        inst.translate(p);
                        let ibb = if base_bb.is_valid() {
                            Aabb {
                                min: base_bb.min + p,
                                max: base_bb.max + p,
                            }
                        } else {
                            inst.aabb()
                        };
                        if combined.faces.is_empty() {
                            combined = inst;
                        } else if !base.surface && inst_bbs.iter().any(|b| b.overlaps(&ibb, 1e-5)) {
                            combined = marmor_core::gen_uvs::boolean_keep_uvs(&combined, &inst, BoolOp::Union, op_id)
                                .map_err(|e| format!("{ctx}: {e}"))?;
                        } else {
                            combined.append_mesh(&inst);
                        }
                        if self.scene.max_faces_per_part > 0 && combined.faces.len() > self.scene.max_faces_per_part {
                            return Err(format!(
                                "{ctx}: at=[...] exceeded face limit ({} > {})",
                                combined.faces.len(),
                                self.scene.max_faces_per_part
                            ));
                        }
                        inst_bbs.push(ibb);
                    }
                    combined.origin = first;
                    mesh = combined;
                }
            }
        }
        if name != "extrude2d" {
            if let Some(z0v) = kw.get("z0") {
                let z0 = z0v.as_num(&ctx)?;
                let bb = mesh.aabb();
                if bb.is_valid() {
                    let up = Vec3::new(0.0, 0.0, z0 - bb.min.z);
                    mesh.translate_object(up);
                    marmor_core::attributes::move_bones(&mut mesh, |p| p + up);
                }
            }
        }
        Ok(Val::Mesh(mesh))
    }

    /// The parts an argument of `clearance` stands for: a part, a name in quotes in which `*` stands
    /// for any letters, or a list of both. `label`: what to call a part, and whether that is its name.
    fn parts_to_measure(&self, v: &Val, (label, named): (&str, bool), ctx: &str) -> Result<Vec<Measured>, String> {
        let by_name = |n: &str| match self.vars.get(n) {
            Some(Val::Mesh(m)) => Some(m.clone()),
            Some(_) => None,
            None => self.scene.get_part(n).ok().map(|m| PolyMesh::clone(m)),
        };
        match v {
            Val::List(items) => {
                let mut out: Vec<Measured> = Vec::new();
                for (i, v) in items.iter().enumerate() {
                    // In a list a variable has lost its name: it is the one of the same shape, and
                    // not a helper (`_x`) or one that stands in the list already, if it can be.
                    let same = |o: &PolyMesh, m: &PolyMesh| o.verts == m.verts && o.faces.len() == m.faces.len();
                    let own = match v {
                        Val::Mesh(m) => {
                            let vars = self.vars.iter().filter(|(_, v)| matches!(v, Val::Mesh(o) if same(o, m))).map(|(n, _)| n.clone());
                            let parts = self.scene.part_names().into_iter().filter(|n| !self.vars.contains_key(n) && self.scene.get_part(n).is_ok_and(|o| same(o, m)));
                            vars.chain(parts).min_by_key(|n| (out.iter().any(|o| o.name == *n), n.starts_with('_'), n.clone()))
                        }
                        _ => None,
                    };
                    let place = format!("{label}[{i}]");
                    out.extend(self.parts_to_measure(v, (own.as_deref().unwrap_or(&place), own.is_some()), ctx)?);
                }
                Ok(out)
            }
            Val::Str(name) if !name.contains('*') => match by_name(name) {
                Some(mesh) => Ok(vec![Measured { name: name.clone(), named: true, mesh }]),
                None => Err(format!("{ctx}: no part is called '{name}' (parts: {})", self.scene.part_names().join(", "))),
            },
            Val::Str(pattern) => {
                // Helpers (`_x`) only when the pattern asks for them.
                let mut names: Vec<String> = self.scene.part_names().into_iter().chain(self.vars.iter().filter(|(_, v)| matches!(v, Val::Mesh(_))).map(|(n, _)| n.clone())).collect();
                names.retain(|n| marmor_core::game_ready::fits(pattern, n) && (pattern.starts_with('_') || !n.starts_with('_')) && !self.scene.is_secondary(n));
                names.sort_unstable();
                names.dedup();
                if names.is_empty() {
                    return Err(format!("{ctx}: no part fits '{pattern}' (parts: {})", self.scene.part_names().join(", ")));
                }
                Ok(names.into_iter().filter_map(|name| by_name(&name).map(|mesh| Measured { name, named: true, mesh })).collect())
            }
            v => {
                let mesh = v.as_mesh(ctx).map_err(|e| format!("{e} (a part, its name in quotes, \"wing_*\", or a list of them)"))?;
                Ok(vec![Measured { name: label.to_string(), named, mesh }])
            }
        }
    }

    /// `clearance` of every part of `left` against every part of `right`, or of those of `left`
    /// against each other. One pair gives the usual line, more a table; the value is the smallest
    /// distance.
    fn measure_pairs(&mut self, left: Vec<Measured>, right: Option<Vec<Measured>>, ctx: &str) -> Result<Val, String> {
        let split = right.as_ref().map(|_| left.len());
        let all: Vec<Measured> = left.into_iter().chain(right.into_iter().flatten()).collect();
        let mut seen: std::collections::HashSet<(&str, &str)> = Default::default();
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for i in 0..split.unwrap_or(all.len()) {
            for j in split.unwrap_or(i + 1)..all.len() {
                // A part that two names fit is not its own partner, and its pairs count once.
                let (a, b) = (all[i].name.as_str(), all[j].name.as_str());
                if !all[i].named || !all[j].named || a != b && seen.insert(if a < b { (a, b) } else { (b, a) }) {
                    pairs.push((i, j));
                }
            }
        }
        if pairs.is_empty() {
            return Err(format!("{ctx}: these names give no pair of two parts"));
        }
        if pairs.len() > MAX_CLEARANCE_PAIRS {
            return Err(format!("{ctx}: {} pairs exceed the limit ({MAX_CLEARANCE_PAIRS}); name fewer parts", pairs.len()));
        }
        let meshes: Vec<&PolyMesh> = all.iter().map(|p| &p.mesh).collect();
        let found = marmor_core::spatial::clearances(&meshes, &pairs);
        let least = found.iter().fold(f64::INFINITY, |m, r| m.fmin(r.min_distance));
        let rows: Vec<_> = pairs.iter().zip(found).map(|(&(i, j), r)| (all[i].name.clone(), all[j].name.clone(), r)).collect();
        self.scene.push_note(match rows.as_slice() {
            [(a, b, r)] => r.summary(a, b),
            _ => marmor_core::spatial::clearance_table(&rows),
        });
        Ok(Val::Num(least))
    }

    /// Smooth union for `weld(...)` and `add(..., blend=r)`, with a note and capped-budget warning.
    fn weld_into(&mut self, a: &PolyMesh, b: &PolyMesh, r: f64, segs: usize, op_id: u32, ctx: &str) -> Result<PolyMesh, String> {
        let (out, stats) = marmor_core::weld::weld(a, b, r, segs, op_id).map_err(|e| format!("{ctx}: {e}"))?;
        if stats.capped {
            self.scene.push_warning(format!(
                "{ctx}: blend refinement hit the face budget ({}); lower segs= for a smoother result",
                marmor_core::weld::MAX_WELD_FACES
            ));
        }
        if stats.unconverged > 0 {
            self.scene.push_warning(format!("{ctx}: {} blend vertices did not settle on the surface", stats.unconverged));
        }
        self.scene.push_note(stats.summary(r));
        Ok(out)
    }

    fn apply_pipe_op(
        &mut self,
        mut mesh: PolyMesh,
        op_name: &str,
        mut pos: Vec<Val>,
        mut kw: HashMap<String, Val>,
        line: usize,
    ) -> Result<PolyMesh, String> {
        let _timed = timing::scope(timing::Kind::Op, || format!("| {op_name}"));
        // Open-surface parts: refuse solid-only ops up front, keep the kind through the rest.
        surface_ops::guard(op_name, &mesh, &pos, &kw, line)?;
        let was_surface = mesh.surface;
        // The part origin (PolyMesh::origin) stays where it is through every op but the whole-part
        // moves, and those carry it along; an op that works about it says so when it is not (0,0,0).
        let origin_in = mesh.origin;
        let first_in = mesh.verts.first().copied();
        // So does the mark that its UVs are a layout made for it, which a bake then keeps.
        let own_uvs = mesh.own_uvs;
        let uvs_in = (op_name == "data_transfer").then(|| mesh.faces.iter().map(|f| f.uvs.clone()).collect::<Vec<_>>());
        let origin_note = origin_use_note(op_name, &pos, &kw, origin_in);
        let mapped = op_name == "remesh" && mesh.materials.iter().any(|m| m.maps.is_some()) && marmor_core::marks_layers::has_active_uvs(&mesh);
        let shape_in = matches!(op_name, "remesh" | "decimate" | "lod").then(|| (mesh.aabb().size(), mesh.signed_volume().abs()));
        if let Some(each) = attr_ops::take_operand(&mesh, &mut pos, &mut kw, op_name) {
            self.listed_from.each = each;
        }
        // Each side of a boolean keeps its own shading, flat beside smooth.
        let tool_creases = attr_ops::settle_shading(&mut mesh, &mut pos, &kw, op_name);
        // Seams, sharp marks, UV maps and custom normals follow the part (marmor_core::marks).
        let carry = marmor_core::marks::MarksCarry::take(&mesh);
        // ... and through topology changes as hidden layers of the attribute carry.
        let marks_in = if carry.is_some() || marmor_core::marks_layers::has_active_uvs(&mesh) { marmor_core::marks_layers::inject(&mut mesh) } else { None };
        // Stored attributes follow the part too (marmor_core::attributes).
        self.pending_bevel_scales = if op_name == "bevel" { attr_ops::take_bevel_limit(&mesh, &mut pos, &mut kw, line)? } else { None };
        let vgroup = attr_ops::take_vgroup(&mesh, op_name, &mut pos, &mut kw, line)?;
        let attr_carry = attr_ops::prepare_carry(&mut mesh, &mut pos, &mut kw, op_name);
        let vg_input = vgroup.as_ref().map(|_| mesh.clone());
        // A boolean that hands back a folded result records where (marmor_core::boolean): this op
        // reports only its own. Keep what an op around this one recorded before calling it, and
        // give that back afterwards, error or not.
        let outer = marmor_core::boolean::take_folded_result();
        let outer_contact = marmor_core::boolean::take_exact_contact();
        let out = self
            .apply_pipe_op_inner(mesh, op_name, pos, kw, line)
            .map(|out| surface_ops::settle(op_name, was_surface, out))
            .map_err(|err| attach_topic_usage_hint(op_name, err));
        let solidify_extras = self.pending_solidify.take();
        let drop_normals = std::mem::take(&mut self.pending_drop_normals);
        let folded = marmor_core::boolean::take_folded_result();
        let contact = marmor_core::boolean::take_exact_contact();
        if let Some(p) = outer {
            marmor_core::boolean::restore_folded_result(p);
        }
        if outer_contact {
            marmor_core::boolean::restore_exact_contact();
        }
        let mut out = out?;
        if let (Some(w), Some(input)) = (vgroup, vg_input) {
            out = marmor_core::vgroups::blend_deform(&input, &out, &w, &format!("line {line}: | {op_name}()"))?;
        }
        let marks_note = carry.and_then(|c| c.apply(&mut out));
        let attr_note = attr_carry.and_then(|c| c.finish(&mut out));
        if let Some((input, planes)) = self.pending_mirror_groups.take() {
            mods_ops::swap_mirrored_groups(&mut out, &input, &planes);
        }
        if let Some(ex) = solidify_extras {
            ex.apply(&mut out).map_err(|e| format!("line {line}: | {op_name}(): {e}"))?;
        }
        let marks_note = match &marks_in {
            Some(b) => {
                let (note, unset) = marmor_core::marks_layers::restore(&mut out, b, marks_note);
                if unset > 0 {
                    self.uv_unset_stmt.push((line, op_name.to_string(), unset));
                }
                note
            }
            None => marks_note,
        };
        if drop_normals {
            out.marks.custom_normals.clear();
        }
        if !tool_creases.is_empty() {
            marmor_core::marks::mark_sharp_segments(&mut out, &tool_creases);
        }
        for note in [marks_note, attr_note].into_iter().flatten() {
            self.scene.push_note(note);
        }
        match op_name {
            // move / rot / scale carry the origin themselves (PolyMesh::*_object).
            "move" | "translate" | "rot" | "rotate" | "scale" => {}
            // Placements that slide the whole part: the origin goes with it.
            "align" | "align_z0" | "on" | "place_on" => {
                out.origin = match (first_in, out.verts.first()) {
                    (Some(a), Some(b)) => origin_in + (*b - a),
                    _ => origin_in,
                };
            }
            _ => out.origin = origin_in,
        }
        let laid = uv_ops::lays_out(op_name) || uvs_in.is_some_and(|old| old.len() != out.faces.len() || old.iter().zip(&out.faces).any(|(a, f)| *a != f.uvs));
        out.own_uvs = (out.own_uvs || own_uvs || laid) && op_name != "uv_reset" && out.faces.iter().any(|f| f.uvs.len() == f.verts.len());
        if let Some(note) = origin_note {
            self.scene.push_note(note);
        }
        if mapped {
            self.scene.push_warning(format!("line {line}: | remesh(): the new faces do not follow the old UV islands, so the image textures break along the old seams; run uv_tile(), uv_fit() or unwrap() after it, or remesh before mat()"));
        }
        if let Some(note) = shape_in.and_then(|(size, vol)| shape_change_note(op_name, size, vol, &out)) {
            self.scene.push_note(format!("line {line}: | {note}"));
        }
        // A boolean inside the op could not build a clean result: say where, and refuse under strict.
        if let Some(p) = folded {
            let msg = format!("line {line}: | {op_name}(): the {}", crate::folded_boolean_message(p, contact));
            if self.scene.strict_manifold {
                return Err(format!("{msg}; refused under strict"));
            }
            self.scene.push_warning(msg);
        }
        Ok(out)
    }

    fn apply_pipe_op_inner(
        &mut self,
        mut mesh: PolyMesh,
        op_name: &str,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        line: usize,
    ) -> Result<PolyMesh, String> {
        let ctx = format!("line {line}: | {op_name}()");
        if let Some(allowed) = allowed_pipe_kwargs(op_name) {
            check_allowed_kwargs(&kw, allowed, &ctx)?;
        }
        check_positional_count(pos.len(), max_pipe_positional(op_name), allowed_pipe_kwargs(op_name), &ctx)?;
        let op_id = self.scene.next_op();
        // Edge / vertex selection forms of delete, fill, bridge, extrude_edges (pipeline_topo.rs).
        if let Some(res) = topo_ops::intercept(self, &mesh, op_name, &pos, &kw, &ctx, op_id) {
            return res;
        }
        if let Some(res) = proc_ops::intercept(self, &mesh, op_name, &pos, &kw, &ctx, op_id) {
            return res;
        }
        if let Some(res) = mods_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx, op_id) {
            return res;
        }
        if let Some(res) = surface_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx, op_id) {
            return res;
        }
        if let Some(res) = deform_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx, op_id) {
            return res;
        }
        if let Some(res) = topo_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx, op_id) {
            return res;
        }
        if let Some(res) = uv_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx, op_id) {
            return res;
        }
        if let Some(res) = proc_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx, op_id) {
            return res;
        }
        if let Some(res) = attr_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx, op_id) {
            return res;
        }
        if let Some(res) = paint_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx).or_else(|| sheet_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx)).or_else(|| socket_ops::dispatch(self, &mesh, op_name, &pos, &kw, &ctx)) {
            return res;
        }
        match op_name {
            "add" | "union" | "cut" | "sub" | "diff" | "intersect" => {
                let kind = match op_name {
                    "add" | "union" => BoolOp::Union,
                    "intersect" => BoolOp::Intersect,
                    _ => BoolOp::Difference,
                };
                let from = std::mem::take(&mut self.listed_from);
                // `take_operand` moved it to the front unless a part stood there.
                if kw.contains_key("other") {
                    let all = if kind == BoolOp::Intersect { "intersect(add([b, c]))".to_string() } else { format!("{op_name}([b, c])") };
                    return Err(format!("{ctx}: other= names the one part to {op_name}, and one is there already; several go in a list: {all}"));
                }
                let operand = pos.first().ok_or_else(|| {
                    let several = if kind == BoolOp::Intersect { String::new() } else { format!(", {op_name}(part, [a, b])") };
                    format!("{ctx}: missing operand: {op_name}(part, other){several} or part | {op_name}(other)")
                })?;
                let listed = matches!(operand, Val::List(_));
                let mut tools: Vec<PolyMesh> = match operand {
                    Val::List(_) if kind == BoolOp::Intersect => {
                        return Err(format!("{ctx}: takes one part, not a list (join them first: intersect(add([a, b])))"))
                    }
                    Val::List(items) => items
                        .iter()
                        .enumerate()
                        .map(|(i, v)| v.as_mesh(&format!("{ctx}: item {} of the list", i / from.each + from.first)))
                        .collect::<Result<_, _>>()?,
                    one => vec![one.as_mesh(&ctx)?],
                };
                // Blender's Boolean Materials: Index Based by default (the operand's faces keep
                // their slot number in this part's materials); "transfer" adds its materials.
                match kw.get("material_mode").map(|v| v.as_str(&ctx)).transpose()?.map(|s| s.trim().to_ascii_lowercase()) {
                    Some(m) if m == "transfer" => {}
                    Some(m) if m != "index" && m != "index_based" => {
                        return Err(format!("{ctx}: material_mode must be \"index\" (Blender's default) or \"transfer\" (got \"{m}\")"))
                    }
                    _ => {
                        use marmor_core::paint::{is_painted, follows_uvs};
                        if kind == BoolOp::Union && tools.iter().any(|t| is_painted(t) && !is_painted(&mesh) || follows_uvs(t) && !follows_uvs(&mesh)) {
                            self.scene.push_note(format!("{ctx}: the added part takes this part's material, so its own paint is gone; add(..., material_mode=\"transfer\") keeps it"));
                        }
                        tools.iter_mut().for_each(|t| index_based_materials(&mesh, t));
                    }
                }
                let placements = if let Some(at) = kw.get("at") {
                    let pts = at.as_vec3_list(&ctx)?;
                    if pts.len() > MAX_BATCH_POINTS {
                        return Err(format!("{ctx}: at=[...] count {} exceeds limit ({MAX_BATCH_POINTS})", pts.len()));
                    }
                    pts
                } else {
                    vec![Vec3::ZERO]
                };
                let blend = kw.get("blend").map(|v| v.as_num(&ctx)).transpose()?;
                // Faces a cut or intersect takes from the tool are tagged `bool:cut` /
                // `bool:intersect` (select them later with "tag:bool:cut").
                let tool_tag = match kind {
                    BoolOp::Difference => Some("cut"),
                    BoolOp::Intersect => Some("intersect"),
                    BoolOp::Union => None,
                };
                if tools.len() * placements.len() > MAX_BATCH_POINTS {
                    return Err(format!("{ctx}: {} parts at {} places exceed the limit ({MAX_BATCH_POINTS})", tools.len(), placements.len()));
                }
                let mut tools: Vec<PolyMesh> = tools
                    .into_iter()
                    .flat_map(|t| {
                        placements.iter().map(move |&p| {
                            let mut inst = t.clone();
                            if p.len_sq() > 1e-12 {
                                inst.translate(p);
                            }
                            inst
                        })
                    })
                    .collect();
                if let Some(r) = blend.filter(|r| *r != 0.0) {
                    for inst in &tools {
                        mesh = self.weld_into(&mesh, inst, r, DEFAULT_WELD_SEGS, op_id, &ctx)?;
                    }
                    return Ok(mesh);
                }
                if tools.len() == 1 {
                    let tool = tools.remove(0);
                    return marmor_core::boolean::boolean_op(&mesh, &tool, kind, tool_tag, op_id).map_err(|e| format!("{ctx}: {e}"));
                }
                match marmor_core::boolean::boolean_batch(&mesh, &tools, kind, tool_tag, op_id) {
                    Ok(m) => Ok(m),
                    Err(_) if listed => {
                        // What the refused try has recorded is not about the list part by part.
                        marmor_core::boolean::take_folded_result();
                        marmor_core::boolean::take_exact_contact();
                        list_boolean(mesh, tools, ListedFrom { each: from.each * placements.len().max(1), ..from }, kind, tool_tag, op_id, &ctx)
                    }
                    Err(e) => Err(format!("{ctx}: {e}")),
                }
            }
            "bevel" => {
                // Blender's Bevel modifier defaults: `bevel()` = every edge sharper than 30
                // degrees, width 0.1, one segment. A number first is the width (`bevel(0.2)`).
                let shifted: Vec<Val>;
                let pos: &[Val] = if matches!(pos.first(), Some(Val::Num(_))) {
                    if kw.contains_key("w") || kw.contains_key("width") || kw.contains_key("r") || kw.contains_key("radius") {
                        return Err(format!("{ctx}: a number first is the width; give the edges first (bevel(\"sharp\", 0.1)) or by keyword"));
                    }
                    if pos.len() > 2 {
                        return Err(format!("{ctx}: bevel(w, segs) takes two numbers; give the edges first for more (bevel(\"all\", w, segs))"));
                    }
                    shifted = std::iter::once(Val::Str("all".into())).chain(pos.iter().cloned()).collect();
                    &shifted
                } else {
                    &pos
                };
                let sel_s = kw.get("edges").or_else(|| pos.first()).map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("all");
                let sel = EdgeSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?;
                let w = kw
                    .get("w")
                    .or_else(|| kw.get("width"))
                    .or_else(|| kw.get("r"))
                    .or_else(|| kw.get("radius"))
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.1);
                let segs = whole_count(
                    kw.get("segs")
                        .or_else(|| kw.get("segments"))
                        .or_else(|| pos.get(2))
                        .map(|v| v.as_num(&ctx))
                        .transpose()?
                        .unwrap_or(1.0),
                    &ctx,
                )?;
                let mut opts = marmor_core::bevel::BevelOptions { width: w, segments: segs, ..Default::default() };
                // Blender's Profile Type: a number is the superellipse (Superellipse), a preset
                // name or a list of points a custom profile (Custom); `custom_profile=` sets the
                // custom one beside a superellipse number (which still shapes miter arcs).
                let sampling = match kw.get("profile_sampling") {
                    Some(v) => marmor_core::curve_profile::ProfileSampling::parse(v.as_str(&ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                    None => Default::default(),
                };
                if let Some(p) = kw.get("profile") {
                    match p {
                        Val::Num(n) => opts.profile = *n,
                        other => opts.custom_profile = Some(bevel_custom_profile(other, sampling, &ctx)?),
                    }
                }
                if let Some(p) = kw.get("custom_profile") {
                    if opts.custom_profile.is_some() {
                        return Err(format!("{ctx}: give the custom profile once (profile= or custom_profile=)"));
                    }
                    opts.custom_profile = Some(bevel_custom_profile(p, sampling, &ctx)?);
                }
                if kw.contains_key("profile_sampling") && opts.custom_profile.is_none() {
                    return Err(format!("{ctx}: profile_sampling= applies to a custom profile (profile=\"cornice\" or a list of points)"));
                }
                if let Some(m) = kw.get("mode") {
                    let m = m.as_str(&ctx)?;
                    opts.mode = marmor_core::bevel::WidthMode::parse(m).map_err(|e| format!("{ctx}: {e}"))?;
                }
                // `angle=30` by default only for broad selectors (`all`, `sharp`, `convex`, `concave`):
                // an explicit selection is bevelled whole, as Blender's Bevel tool does.
                opts.angle_deg = match kw.get("angle") {
                    Some(a) => a.as_num(&ctx)?,
                    None if broad_edge_selector(&sel) => 30.0,
                    None => 0.0,
                };
                // A bare `sharp` / `convex` / `concave` takes its angle from the bevel's `angle=`
                // (default 30, Blender's Bevel modifier) instead of the selector's own 35, so the
                // angle limit alone decides, as in Blender; `convex:40` keeps its own number.
                let sel = bare_broad_at_angle(sel, sel_s, opts.angle_deg);
                // A broad selector (`concave`) stops where a seam flattens out under its angle
                // (two round parts of equal radius meeting at saddle points): the bevel follows
                // the seam through.
                opts.complete_seams = shape_only_selector(&sel);
                // `clamp="blender"`: always Blender's limit (the Bevel modifier's Clamp Overlap);
                // `true` (default) narrows only where the full width does not fit.
                if let Some(c) = kw.get("clamp") {
                    match c.as_bool(&ctx) {
                        Ok(b) => opts.clamp = b,
                        Err(_) => match c.as_str(&ctx)? {
                            "blender" => {
                                opts.clamp = true;
                                opts.clamp_blender = true;
                            }
                            other => return Err(format!("{ctx}: clamp must be true, false or \"blender\" (got \"{other}\")")),
                        },
                    }
                }
                // Hardened normals by default on smooth-shaded parts (flat faces beside the band stay
                // flat); `harden_normals=false` is Blender's default.
                opts.harden_normals = match kw.get("harden_normals") {
                    Some(h) => h.as_bool(&ctx)?,
                    None => marmor_core::bevel::harden_by_default(&mesh),
                };
                if let Some(m) = kw.get("mark_sharp") {
                    opts.mark_sharp = m.as_bool(&ctx)?;
                }
                if let Some(m) = kw.get("mark_seam") {
                    opts.mark_seam = m.as_bool(&ctx)?;
                }
                if let Some(m) = kw.get("loop_slide") {
                    opts.loop_slide = m.as_bool(&ctx)?;
                }
                if let Some(m) = kw.get("vmesh") {
                    opts.vmesh_cutoff = match m.as_str(&ctx)? {
                        "grid" | "grid_fill" => false,
                        "cutoff" => true,
                        other => return Err(format!("{ctx}: vmesh must be \"grid\" or \"cutoff\" (got \"{other}\")")),
                    };
                }
                if let Some(m) = kw.get("miter_outer") {
                    opts.miter_outer = marmor_core::bevel::Miter::parse(m.as_str(&ctx)?, false).map_err(|e| format!("{ctx}: {e}"))?;
                }
                if let Some(m) = kw.get("miter_inner") {
                    opts.miter_inner = marmor_core::bevel::Miter::parse(m.as_str(&ctx)?, true).map_err(|e| format!("{ctx}: {e}"))?;
                }
                if let Some(m) = kw.get("corner_rule") {
                    opts.corner_rule = marmor_core::bevel::CornerRule::parse(m.as_str(&ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
                }
                if let Some(m) = kw.get("spread") {
                    let sp = m.as_num(&ctx)?;
                    if !sp.is_finite() || sp < 0.0 {
                        return Err(format!("{ctx}: spread must be a finite distance >= 0 (got {sp})"));
                    }
                    opts.spread = sp;
                }
                if let Some(m) = kw.get("material") {
                    opts.material = bevel_material(&mesh, m, &ctx)?;
                }
                if let Some(f) = kw.get("face_strength") {
                    opts.face_strength = marmor_core::bevel::FaceStrengthMode::parse(f.as_str(&ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
                }
                if let Some(a) = kw.get("affect") {
                    opts.vertices = match a.as_str(&ctx)? {
                        "edges" => false,
                        "vertices" | "verts" => true,
                        other => return Err(format!("{ctx}: affect must be \"edges\" or \"vertices\" (got \"{other}\")")),
                    };
                }
                if let Some((edge_scale, vertex_scale)) = self.pending_bevel_scales.take() {
                    opts.edge_scale = edge_scale;
                    opts.vertex_scale = vertex_scale;
                }
                let (mut out, warn) = marmor_core::ops::bevel_edges_opts(&mesh, &sel, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
                if let Some(msg) = warn {
                    let part = self.stmt_name.as_ref().map_or(String::new(), |n| format!("part '{n}', "));
                    self.scene.push_warning(format!("{msg} ({part}line {line})"));
                }
                if let Some(t) = kw.get("tag") {
                    tag_bevel_call(&mut out, op_id, t.as_str(&ctx)?);
                }
                Ok(out)
            }
            "fillet" => {
                // fillet(r=0.1, edges="sharp", segs=6): rolling-ball round on any sharp edge, convex
                // (material removed) or concave (weld-style bead added); the radius defaults to
                // the Bevel modifier's width.
                let r = kw.get("r").or_else(|| kw.get("radius")).or_else(|| pos.first()).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.1);
                let sel_s = kw.get("edges").or_else(|| pos.get(1)).map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("sharp");
                let sel = EdgeSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?;
                let segs = whole_count(
                    kw.get("segs")
                        .or_else(|| kw.get("segments"))
                        .or_else(|| pos.get(2))
                        .map(|v| v.as_num(&ctx))
                        .transpose()?
                        .unwrap_or(6.0),
                    &ctx,
                )?;
                // Hardened normals by default on smooth-shaded parts, as for bevel.
                let harden = match kw.get("harden_normals") {
                    Some(h) => h.as_bool(&ctx)?,
                    None => marmor_core::bevel::harden_by_default(&mesh),
                };
                let mark = kw.get("mark_sharp").map(|m| m.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let mut res = marmor_core::bevel::fillet_any(&mesh, &sel, r, segs, op_id).map_err(|e| format!("{ctx}: {e}"))?;
                marmor_core::bevel::finish_shading(&mesh, &mut res.mesh, op_id, harden, mark);
                for msg in res.warnings {
                    self.scene.push_warning(msg);
                }
                if let Some(t) = kw.get("tag") {
                    tag_bevel_call(&mut res.mesh, op_id, t.as_str(&ctx)?);
                }
                Ok(res.mesh)
            }
            "shell" => {
                // (The thickness defaults to the Solidify modifier's, 0.01.)
                let t = kw
                    .get("t")
                    .or_else(|| kw.get("thickness"))
                    .or_else(|| kw.get("wall"))
                    .or_else(|| pos.first())
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.01);
                let open_top = kw.get("open_top").or_else(|| pos.get(1)).map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(true);
                marmor_core::ops::shell_solid(&mesh, t, open_top, op_id).map_err(|e| format!("{ctx}: {e}"))
            }
            "extrude" => {
                // (No defaults: Blender's Extrude starts at 0 on the selected faces, which a
                // script has to name.)
                let sel_s = kw.get("faces").or_else(|| pos.first()).ok_or(format!("{ctx}: missing faces selector, e.g. extrude(\"top\", 0.5)"))?.as_str(&ctx)?;
                let sel = FaceSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?;
                let dist = kw
                    .get("dist")
                    .or_else(|| kw.get("d"))
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing dist (Blender's Extrude starts at 0, which changes nothing), e.g. extrude(\"{sel_s}\", 0.5)"))?
                    .as_num(&ctx)?;
                let mode = match kw.get("mode") {
                    Some(m) => marmor_core::extrude::ExtrudeMode::parse(m.as_str(&ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                    None => marmor_core::extrude::ExtrudeMode::Normals,
                };
                let dir = kw.get("dir").map(|v| v.as_vec3(&ctx)).transpose()?;
                let tag = kw.get("tag").map(|v| v.as_str(&ctx)).transpose()?;
                let mut out = marmor_core::ops::extrude_faces_mode(&mesh, &sel, dist, mode, dir, op_id).map_err(|e| format!("{ctx}: {e}"))?;
                scope_call_tags(&mut out, &|f| f.op_id == op_id, "extrude", &["cap", "wall"], call_prefix(tag, sel_s));
                Ok(out)
            }
            "inset" => {
                // (No defaults: Blender's Inset Faces starts at 0 on the selected faces.)
                let sel_s = kw.get("faces").or_else(|| pos.first()).ok_or(format!("{ctx}: missing faces selector, e.g. inset(\"top\", 0.1)"))?.as_str(&ctx)?;
                let sel = FaceSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?;
                let amt = kw
                    .get("amt")
                    .or_else(|| kw.get("amount"))
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing amount (Blender's Inset Faces starts at 0, which changes nothing), e.g. inset(\"{sel_s}\", 0.1)"))?
                    .as_num(&ctx)?;
                let depth = kw.get("depth").or_else(|| pos.get(2)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let individual = kw.get("individual").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let outset = kw.get("outset").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let tag = kw.get("tag").map(|v| v.as_str(&ctx)).transpose()?;
                // The inner faces are the selected faces themselves (same lineage, earlier op id).
                let picked: marmor_core::hash::HashSet<_> = sel.select(&mesh).into_iter().map(|f| mesh.faces[f].lineage).collect();
                let mut out = marmor_core::ops::inset_faces_opts(&mesh, &sel, amt, depth, individual, outset, op_id).map_err(|e| format!("{ctx}: {e}"))?;
                let this_call = |f: &marmor_core::mesh::Face| f.op_id == op_id || (f.has_tag("inner") && picked.contains(&f.lineage));
                scope_call_tags(&mut out, &this_call, "inset", &["inner", "rim"], call_prefix(tag, sel_s));
                Ok(out)
            }
            "subsurf" | "subdiv" => {
                let lv = kw
                    .get("levels")
                    .or_else(|| kw.get("level"))
                    .or_else(|| kw.get("n"))
                    .or_else(|| pos.first())
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(1.0);
                let lv = whole_count(lv, &ctx)?;
                warn_if_clamped(self.scene, "subsurf", "levels", lv, 0, 4);
                let crease_deg = if let Some(cv) = kw.get("crease").or_else(|| pos.get(1)) {
                    match cv {
                        Val::Bool(true) => Some(55.0),
                        Val::Bool(false) => None,
                        Val::Num(deg) if deg.is_finite() && *deg > 0.0 => Some(*deg),
                        Val::Num(deg) if deg.is_finite() && *deg <= 0.0 => None,
                        _ => {
                            return Err(format!(
                                "{ctx}: invalid crease value (expected bool or finite angle in degrees)"
                            ))
                        }
                    }
                } else {
                    None
                };
                let eff_lv = lv.min(4);
                if self.scene.max_faces_per_part > 0 && eff_lv > 0 {
                    let corners: usize = mesh.faces.iter().map(|f| f.verts.len()).sum();
                    let est_faces = corners.saturating_mul(4usize.saturating_pow((eff_lv - 1) as u32));
                    if est_faces > self.scene.max_faces_per_part {
                        return Err(format!(
                            "{ctx}: subsurf({lv}) would produce ~{est_faces} faces, exceeding max_faces_per_part ({})",
                            self.scene.max_faces_per_part
                        ));
                    }
                }
                Ok(marmor_core::ops::subsurf_catmull_clark_creased(&mesh, lv, crease_deg, op_id))
            }
            "move" | "translate" => {
                let v = if pos.len() == 1 {
                    pos[0].as_vec3(&ctx)?
                } else {
                    Vec3::new(
                        pos.first().map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0),
                        pos.get(1).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0),
                        pos.get(2).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0),
                    )
                };
                mesh.translate_object(v);
                Ok(mesh)
            }
            "rot" | "rotate" => {
                let rx = pos.first().map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let ry = pos.get(1).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let rz = pos.get(2).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                mesh.rotate_object_deg(rx, ry, rz);
                Ok(mesh)
            }
            "scale" => {
                let sx = pos.first().ok_or(format!("{ctx}: missing scale"))?.as_num(&ctx)?;
                let sy = pos.get(1).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(sx);
                let sz = pos.get(2).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(sy);
                if !sx.is_finite() || !sy.is_finite() || !sz.is_finite()
                    || sx.abs() <= 1e-9 || sy.abs() <= 1e-9 || sz.abs() <= 1e-9
                {
                    return Err(format!("{ctx}: scale requires non-zero finite axes (sx={sx}, sy={sy}, sz={sz})"));
                }
                mesh.scale_object(Vec3::new(sx, sy, sz));
                Ok(mesh)
            }
            "align_z0" => {
                let z = pos.first().map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let bb = mesh.aabb();
                if bb.is_valid() {
                    mesh.translate(Vec3::new(0.0, 0.0, z - bb.min.z));
                }
                Ok(mesh)
            }
            "align" => {
                let ax = kw.get("axis").or_else(|| pos.first()).ok_or(format!("{ctx}: missing axis"))?.as_str(&ctx)?.chars().next().unwrap_or('z');
                let mode = kw.get("mode").or_else(|| pos.get(1)).map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("min");
                let val = kw.get("val").or_else(|| kw.get("to")).or_else(|| pos.get(2)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                marmor_core::spatial::align_mesh(&mut mesh, ax, mode, val).map_err(|e| format!("{ctx}: {e}"))?;
                Ok(mesh)
            }
            "on" | "place_on" => {
                let base = pos.first().or_else(|| kw.get("base")).ok_or(format!("{ctx}: missing base part"))?.as_mesh(&ctx)?;
                let gap = kw.get("gap").or_else(|| pos.get(1)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                marmor_core::spatial::place_on_mesh(&mut mesh, &base, gap);
                Ok(mesh)
            }
            "shrinkwrap" => {
                use marmor_core::shrinkwrap::{Cull, ShrinkwrapOptions, SnapMode, WrapMode};
                let target = pos.first().or_else(|| kw.get("target")).ok_or(format!("{ctx}: missing target part"))?.as_mesh(&ctx)?;
                let mode = match kw.get("mode").or_else(|| pos.get(1)) {
                    Some(v) => WrapMode::parse(v.as_str(&ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                    // dir= alone means a projection; otherwise Blender's default, Nearest Surface Point.
                    None if kw.contains_key("dir") => WrapMode::Project,
                    None => WrapMode::Nearest,
                };
                let falloff = kw.get("falloff").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let dir = match kw.get("dir") {
                    Some(v) => wrap_dir_arg(v, true, &ctx)?,
                    // Blender projects along the vertex normals; drape and falloff keep -Z.
                    None if mode == WrapMode::Project && falloff == 0.0 => marmor_core::shrinkwrap::WrapDir::Normal,
                    None => marmor_core::shrinkwrap::WrapDir::Axis(Vec3::new(0.0, 0.0, -1.0)),
                };
                let offset = kw.get("offset").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let subdivs = whole_count(kw.get("subdivs").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0), &ctx)?;
                let flag = |k: &str, d: bool| -> Result<bool, String> { kw.get(k).map(|v| v.as_bool(&ctx)).transpose().map(|b| b.unwrap_or(d)) };
                let opts = ShrinkwrapOptions {
                    mode,
                    dir,
                    offset,
                    subdivs,
                    falloff,
                    snap: kw.get("snap").map(|v| SnapMode::parse(v.as_str(&ctx)?).map_err(|e| format!("{ctx}: {e}"))).transpose()?.unwrap_or_default(),
                    positive: flag("positive", true)?,
                    negative: flag("negative", false)?,
                    cull: kw.get("cull").map(|v| Cull::parse(v.as_str(&ctx)?).map_err(|e| format!("{ctx}: {e}"))).transpose()?.unwrap_or_default(),
                    invert_cull: flag("invert_cull", false)?,
                    limit: kw.get("limit").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0),
                    levels: whole_count(kw.get("levels").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0), &ctx)?,
                };
                let aux = kw.get("aux").map(|v| v.as_mesh(&ctx)).transpose()?;
                let (out, stats) = marmor_core::shrinkwrap::shrinkwrap_aux(&mesh, &target, aux.as_ref(), &opts, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                if stats.subdivs < subdivs {
                    self.scene.push_warning(format!(
                        "{ctx}: subdivs={subdivs} reduced to {} (face budget {})",
                        stats.subdivs,
                        marmor_core::shrinkwrap::MAX_WRAP_FACES
                    ));
                }
                if stats.missed > 0 {
                    let fate = if falloff > 0.0 { "rode along rigidly" } else { "stayed put" };
                    self.scene.push_warning(format!(
                        "{ctx}: {} of {} vertices missed the target and {fate} (check dir= and placement)",
                        stats.missed, stats.verts
                    ));
                }
                self.scene.push_note(stats.summary(mode));
                Ok(out)
            }
            "weld" => {
                if matches!(pos.first(), Some(Val::Num(_))) && !kw.contains_key("other") {
                    return Err(format!(
                        "{ctx}: weld(part, r) is a smooth union with another part (an SDF fillet blend, like add(part, blend=r)); \
                         to merge vertices closer than a distance (Blender's Weld modifier) use merge_by_distance(d)"
                    ));
                }
                let other = pos.first().or_else(|| kw.get("other")).ok_or(format!("{ctx}: missing part to weld"))?.as_mesh(&ctx)?;
                let r = kw.get("r").or_else(|| kw.get("radius")).or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing blend radius r="))?.as_num(&ctx)?;
                let segs = match kw.get("segs") {
                    Some(v) => whole_count(v.as_num(&ctx)?, &ctx)?,
                    None => DEFAULT_WELD_SEGS,
                };
                self.weld_into(&mesh, &other, r, segs, op_id, &ctx)
            }
            "conform" => {
                let target = pos.first().or_else(|| kw.get("target")).ok_or(format!("{ctx}: missing target part"))?.as_mesh(&ctx)?;
                let dir = match kw.get("dir") {
                    Some(v) => match wrap_dir_arg(v, false, &ctx)? {
                        marmor_core::shrinkwrap::WrapDir::Axis(d) => d,
                        marmor_core::shrinkwrap::WrapDir::Normal => return Err(format!("{ctx}: dir must be (x,y,z) or an axis")),
                    },
                    None => Vec3::new(0.0, 0.0, -1.0),
                };
                let gap = kw.get("gap").or_else(|| kw.get("offset")).or_else(|| pos.get(1))
                    .map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                marmor_core::shrinkwrap::conform(&mut mesh, &target, dir, gap).map_err(|e| format!("{ctx}: {e}"))?;
                Ok(mesh)
            }
            "mat" | "material" => {
                let face_filter = material_faces(&mesh, &kw, &ctx)?;
                let mat = match self.known_look(&mesh, &pos, &kw, face_filter.as_deref(), &ctx)? {
                    Some(m) => m,
                    None => {
                        self.keep_look(&pos, &kw);
                        material_from(self.scene, &mesh, &kw, &pos, face_filter.as_deref(), &ctx)?
                    }
                };
                assign_material_to(self.scene, &mut mesh, mat, face_filter, &ctx);
                Ok(mesh)
            }
            "color" => {
                let mut rgba = if pos.len() == 1 {
                    pos[0].as_rgba(&ctx)?
                } else {
                    let r = pos.first().ok_or(format!("{ctx}: missing r"))?.as_num(&ctx)? as f32;
                    let g = pos.get(1).ok_or(format!("{ctx}: missing g"))?.as_num(&ctx)? as f32;
                    let b = pos.get(2).ok_or(format!("{ctx}: missing b"))?.as_num(&ctx)? as f32;
                    let a = pos.get(3).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(1.0) as f32;
                    [r, g, b, a]
                };
                if let Some(av) = kw.get("alpha").or_else(|| kw.get("opacity")).or_else(|| kw.get("a")) {
                    rgba[3] = av.as_num(&ctx)? as f32;
                }
                rgba = [
                    rgba[0].clamp(0.0, 1.0),
                    rgba[1].clamp(0.0, 1.0),
                    rgba[2].clamp(0.0, 1.0),
                    rgba[3].clamp(0.0, 1.0),
                ];
                let face_filter = material_faces(&mesh, &kw, &ctx)?;
                let name = if rgba[3] < 1.0 - 1e-4 {
                    format!("rgba_{:.2}_{:.2}_{:.2}_{:.2}", rgba[0], rgba[1], rgba[2], rgba[3])
                } else {
                    format!("rgb_{:.2}_{:.2}_{:.2}", rgba[0], rgba[1], rgba[2])
                };
                let mat = marmor_core::Material {
                    name,
                    color: rgba,
                    metallic: 0.0,
                    roughness: 0.5,
                    ..Default::default()
                };
                assign_material_to(self.scene, &mut mesh, mat, face_filter, &ctx);
                Ok(mesh)
            }
            "mirror" => {
                let ax = pos.first().or_else(|| kw.get("axis")).ok_or(format!("{ctx}: missing axis"))?.as_str(&ctx)?.chars().next().unwrap_or('x');
                let u = kw.get("union").or_else(|| pos.get(1)).map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(true);
                marmor_core::ops::mirror_mesh(&mesh, ax, u, op_id).map_err(|e| format!("{ctx}: {e}"))
            }
            "pattern_linear" | "array" => {
                let cnt = whole_count(kw.get("count").or_else(|| kw.get("n")).or_else(|| pos.first()).ok_or(format!("{ctx}: missing count"))?.as_num(&ctx)?, &ctx)?;
                let step = kw.get("step").or_else(|| pos.get(1)).ok_or(format!("{ctx}: missing step (dx,dy,dz)"))?.as_vec3(&ctx)?;
                let u = kw.get("union").or_else(|| pos.get(2)).map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(true);
                let out = marmor_core::ops::array_linear_bounded(&mesh, cnt, step, u, self.scene.max_faces_per_part, op_id).map_err(|e| format!("{ctx}: {e}"))?;
                if !u {
                    topo_ops::defer_shell_check(&ctx, "array", "with union=false the copies", "drop union=false (the default unions the copies), merge(d) afterwards to weld touching copies, a step longer than the part so the copies stand apart, or instances (inst)");
                }
                Ok(out)
            }
            "pattern_radial" | "radial" => {
                let cnt = whole_count(kw.get("count").or_else(|| kw.get("n")).or_else(|| pos.first()).ok_or(format!("{ctx}: missing count"))?.as_num(&ctx)?, &ctx)?;
                let (pos_r, pos_u) = match pos.get(1) {
                    Some(Val::Bool(_)) => (None, pos.get(1)),
                    Some(_) => (pos.get(1), pos.get(2)),
                    None => (None, None),
                };
                let radius = kw.get("r").or_else(|| kw.get("radius")).or(pos_r).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let axis = match kw.get("axis") {
                    Some(v) => v.as_str(&ctx)?.chars().next().unwrap_or('z'),
                    None => 'z',
                };
                let u = kw.get("union").or(pos_u).map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(true);
                marmor_core::ops::array_radial_ex_bounded(&mesh, cnt, radius, axis, u, self.scene.max_faces_per_part, op_id).map_err(|e| format!("{ctx}: {e}"))
            }
            "decimate" | "lod" => {
                // Blender's Decimate: ratio 1 (no change).
                let ratio = kw.get("ratio").or_else(|| pos.first()).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(1.0);
                let target_faces = kw.get("faces").or_else(|| kw.get("target_faces")).map(|v| v.as_num(&ctx)).transpose()?.map(|x| x.fmax(4.0) as usize);
                let vw = attr_ops::vgroup_weights_kw(&mesh, &kw, &ctx)?;
                let factor = kw.get("vgroup_factor").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(1.0);
                // Blender's Symmetry: `symmetry="x"|"y"|"z"` (or `use_symmetry=true, symmetry_axis=`).
                let axis_of = |v: &Val| -> Result<usize, String> {
                    match v.as_str(&ctx)?.to_ascii_lowercase().as_str() {
                        "x" => Ok(0),
                        "y" => Ok(1),
                        "z" => Ok(2),
                        o => Err(format!("{ctx}: symmetry axis must be \"x\", \"y\" or \"z\" (got \"{o}\")")),
                    }
                };
                let symmetry = match (kw.get("symmetry"), kw.get("use_symmetry"), kw.get("symmetry_axis")) {
                    (Some(Val::Bool(false)), _, _) | (None, Some(Val::Bool(false)), _) | (None, None, None) => None,
                    (Some(Val::Bool(true)), _, ax) | (None, Some(Val::Bool(true)), ax) => Some(ax.map(axis_of).transpose()?.unwrap_or(0)),
                    (Some(v), _, _) => Some(axis_of(v)?),
                    (None, Some(v), _) => return Err(format!("{ctx}: use_symmetry takes true or false (got {v:?})")),
                    (None, None, Some(_)) => return Err(format!("{ctx}: symmetry_axis= needs use_symmetry=true (or use symmetry=\"x\")")),
                };
                // Blender's Triangulate: off by default (quads kept where they can be).
                let triangulate = kw.get("triangulate").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                marmor_core::decimate_qem::decimate_with(&mesh, ratio, target_faces, vw.as_deref().map(|w| (w, factor)), symmetry, triangulate, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            "smooth" => {
                // smooth() is Blender's Shade Smooth (every edge smooth, edges marked sharp stay
                // sharp); smooth(angle) / smooth(by_angle=true) is Shade Auto Smooth / Smooth by
                // Angle, at 30 degrees by default (the angle new parts are auto smoothed at).
                let by_angle = kw.get("by_angle").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let angle = match kw.get("angle").or_else(|| pos.first()).map(|v| v.as_num(&ctx)).transpose()? {
                    Some(a) => a,
                    None if by_angle => marmor_core::mesh::DEFAULT_SMOOTH_ANGLE_DEG,
                    None => {
                        if mesh.marks.sharp.is_empty() && !marmor_core::normals::edges_sharper_than(&mesh, marmor_core::mesh::DEFAULT_SMOOTH_ANGLE_DEG).is_empty() {
                            self.scene.push_note(
                                "smooth(): Shade Smooth blends every edge, the rims of holes too, which looks like flutes and dents. Leave it out (parts are smooth up to 30 degrees by themselves), or smooth(angle=40), or mark_sharp".to_string(),
                            );
                        }
                        180.0
                    }
                };
                // Blender's Shade Smooth weights face normals by corner angle; `weight="area"` (or
                // the older `weighted=true`) also weights by face area.
                let weighted = match kw.get("weight") {
                    Some(v) => match v.as_str(&ctx)?.trim().to_ascii_lowercase().as_str() {
                        "angle" | "corner_angle" => false,
                        "area" | "area_angle" | "face_area_with_angle" => true,
                        o => return Err(format!("{ctx}: unknown weight '{o}' (use \"angle\" (Blender's Shade Smooth) or \"area\")")),
                    },
                    None => kw.get("weighted").or_else(|| pos.get(1)).map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false),
                };
                if marmor_core::marks::custom_normals_world(&mesh).is_some() {
                    self.scene.push_note("smooth(): the part keeps its custom normals (from the file, or from an op that sets them); flat() | smooth() shades it anew".to_string());
                }
                mesh.smooth_angle_deg = Some(angle.clamp(0.0, 180.0));
                mesh.weighted_normals = weighted;
                Ok(mesh)
            }
            "flat" => {
                mesh.smooth_angle_deg = None;
                mesh.weighted_normals = false;
                mesh.marks.custom_normals.clear(); // Shade Flat drops custom normals, as in Blender
                Ok(mesh)
            }
            "solidify" | "thicken" => {
                if let Some(k) = ["even", "quality_normals", "rim", "rim_only", "flip", "clamp"].iter().find(|k| kw.contains_key(**k)) {
                    return Err(format!("{ctx}: {k}= is an option of Blender's Solidify, not of the mitred shell (drop mitre=true / open_top=)"));
                }
                let t = kw.get("t").or_else(|| kw.get("thickness")).or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing thickness"))?.as_num(&ctx)?;
                let offset = kw.get("offset").or_else(|| pos.get(1)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(-1.0);
                let open_top = kw.get("open_top").or_else(|| pos.get(2)).map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let scale = attr_ops::vgroup_factor_weights(&mesh, &kw, 0.0, &ctx)?;
                marmor_core::deform::solidify_mesh_scaled(&mesh, t, offset, open_top, scale.as_deref(), op_id).map_err(|e| format!("{ctx}: {e}"))
            }
            "deform" => {
                let mode = kw.get("mode").or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing deform mode (bend|twist|taper|stretch|curve|lattice)"))?.as_str(&ctx)?;
                match mode.to_lowercase().as_str() {
                    "curve" => {
                        let path = kw.get("path").or_else(|| pos.get(1))
                            .ok_or(format!("{ctx}: deform('curve') missing path=[(x,y,z),...]"))?.as_vec3_list(&ctx)?;
                        let axis = axis_arg(kw.get("axis").or_else(|| pos.get(2)), 'z', &ctx)?;
                        marmor_core::deform::deform_curve(&mesh, &path, axis, op_id).map_err(|e| format!("{ctx}: {e}"))
                    }
                    "lattice" => {
                        if pos.len() > 2 || (pos.len() == 2 && kw.contains_key("corners")) {
                            return Err(format!("{ctx}: deform('lattice') takes the 8 corners once, by position or as corners="));
                        }
                        let pts = kw.get("corners").or_else(|| pos.get(1))
                            .ok_or(format!("{ctx}: deform('lattice') missing 8 corner points"))?.as_vec3_list(&ctx)?;
                        let corners: [Vec3; 8] = pts.try_into().map_err(|pts: Vec<Vec3>| {
                            format!("{ctx}: deform('lattice') requires exactly 8 corner points, got {}", pts.len())
                        })?;
                        marmor_core::deform::deform_lattice(&mesh, &corners, op_id).map_err(|e| format!("{ctx}: {e}"))
                    }
                    _ => {
                        let axis = axis_arg(kw.get("axis").or_else(|| pos.get(1)), 'z', &ctx)?;
                        let angle = kw.get("angle").or_else(|| pos.get(2)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(45.0);
                        let factor = kw.get("factor").or_else(|| pos.get(2)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(std::f64::consts::FRAC_PI_4);
                        let subdivs = whole_count(kw.get("subdivs").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0), &ctx)?;
                        marmor_core::deform::deform_simple(&mesh, mode, axis, angle, factor, subdivs, op_id)
                            .map_err(|e| format!("{ctx}: {e}"))
                    }
                }
            }
            "unwrap" | "uv" => {
                let angle = kw.get("angle").or_else(|| pos.first()).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(45.0);
                let margin = kw.get("margin").or_else(|| pos.get(1)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.01) as f32;
                let stats = marmor_core::uv::unwrap_lscm(&mut mesh, angle, margin).map_err(|e| format!("{ctx}: {e}"))?;
                self.scene.push_note(format!(
                    "uv: charts={} util={:.1}% stretch={:.3} inv={}",
                    stats.charts, stats.utilization * 100.0, stats.mean_stretch, stats.inverted_tris
                ));
                Ok(mesh)
            }
            "remesh" => {
                // Blender's Voxel Size (0.1) by default, unless the part is thinner than two
                // voxels (it would vanish); "auto" (or 0) = a size from the part (diagonal / 28).
                let sz = mesh.aabb().size();
                let smallest = sz.x.fmin(sz.y).fmin(sz.z);
                let (vs, how) = match kw.get("voxel_size").or_else(|| kw.get("size")).or_else(|| pos.first()) {
                    Some(Val::Str(s)) if s == "auto" => (0.0, " (automatic)".to_string()),
                    Some(v) => {
                        let v = v.as_num(&ctx).map_err(|_| format!("{ctx}: voxel_size= takes a size or \"auto\""))?;
                        if v == 0.0 { (0.0, " (automatic)".to_string()) } else { (v, String::new()) }
                    }
                    None if smallest >= 0.2 => (0.1, " (Blender's default)".to_string()),
                    None => (0.0, format!(" (automatic: Blender's default 0.1 would leave the {smallest:.3}-thin part empty)")),
                };
                let h = marmor_core::remesh::voxel_used(&mesh, vs);
                let how = if vs > 0.0 && (h - vs).abs() > 1e-12 { format!("{how} (raised from {vs} to stay within 128 cells per side)") } else { how };
                self.scene.push_note(proc_ops::voxel_note("remesh", h, &how, smallest, "voxel_size"));
                marmor_core::remesh::remesh_voxel(&mesh, vs, op_id).map_err(|e| format!("{ctx}: {e}"))
            }
            "transform" => self.apply_edit_op(mesh, op_name, &pos, &kw, &ctx),
            "to_sphere" => self.apply_edit_op(mesh, op_name, &pos, &kw, &ctx),
            "snap" => self.apply_edit_op(mesh, op_name, &pos, &kw, &ctx),
            "hook" => self.apply_edit_op(mesh, op_name, &pos, &kw, &ctx),
            "merge" => self.apply_edit_op(mesh, op_name, &pos, &kw, &ctx),
            "shrink_fatten" => self.apply_edit_op(mesh, op_name, &pos, &kw, &ctx),
            "push_pull" => self.apply_edit_op(mesh, op_name, &pos, &kw, &ctx),
            "shear" => self.apply_edit_op(mesh, op_name, &pos, &kw, &ctx),
            "tag" => self.apply_edit_op(mesh, op_name, &pos, &kw, &ctx),
            "bisect" => {
                let n = kw.get("normal").or_else(|| pos.first())
                    .map(|v| v.as_vec3(&ctx)).transpose()?.unwrap_or(Vec3::Z);
                let offset = kw.get("offset").or_else(|| pos.get(1)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let clear_inner = kw.get("clear_inner").or_else(|| pos.get(2)).map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                marmor_core::remesh::bisect_mesh(&mesh, n, offset, clear_inner, op_id).map_err(|e| format!("{ctx}: {e}"))
            }
            "subdivide" => {
                let n = whole_count(
                    kw.get("n").or_else(|| kw.get("levels")).or_else(|| pos.first())
                        .map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(1.0),
                    &ctx,
                )?;
                let budget = if self.scene.max_faces_per_part > 0 { self.scene.max_faces_per_part } else { 1_000_000 };
                marmor_core::mesh_tools::subdivide(&mesh, n, budget, op_id).map_err(|e| format!("{ctx}: {e}"))
            }
            "convex_hull" => {
                let planar = kw.get("planar").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                marmor_core::hull::convex_hull_ex(&mesh, op_id, planar).map_err(|e| format!("{ctx}: {e}"))
            }
            "cast" => {
                // cast(0.5) is the factor; cast("sphere", 0.5) the shape and the factor.
                let (shape_pos, factor_pos) = match pos.first() {
                    Some(Val::Num(_)) if pos.len() > 1 => {
                        return Err(format!("{ctx}: give the shape first, e.g. cast(\"sphere\", 0.5), or use shape= and factor="))
                    }
                    Some(Val::Num(_)) => (None, pos.first()),
                    _ => (pos.first(), pos.get(1)),
                };
                if factor_pos.is_some() && kw.contains_key("factor") {
                    return Err(format!("{ctx}: the factor is given twice, by position and as factor="));
                }
                let shape = marmor_core::mesh_tools::CastShape::parse(
                    kw.get("shape").or(shape_pos).map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("sphere"),
                )
                .map_err(|e| format!("{ctx}: {e}"))?;
                // Blender's Cast: factor 0.5, centred on the origin, Size from Radius on.
                let factor = kw.get("factor").or(factor_pos).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.5);
                let axis_s = kw.get("axis").map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("z");
                let axis = if axis_s.chars().count() == 1 { axis_s.chars().next().unwrap_or('?') } else { '?' };
                if kw.contains_key("radius") && kw.contains_key("size") {
                    return Err(format!("{ctx}: radius= and size= are the same setting (the shape's size); give one"));
                }
                let size = kw.get("size").or_else(|| kw.get("radius")).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let subdivs = whole_count(kw.get("subdivs").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0), &ctx)?;
                let budget = if self.scene.max_faces_per_part > 0 { self.scene.max_faces_per_part } else { 1_000_000 };
                let mut axes = [true; 3];
                if let Some(v) = kw.get("axes") {
                    let s = v.as_str(&ctx)?.to_ascii_lowercase();
                    if s.is_empty() || !s.chars().all(|c| "xyz".contains(c)) {
                        return Err(format!("{ctx}: axes= takes letters from \"xyz\" (got \"{s}\")"));
                    }
                    axes = [s.contains('x'), s.contains('y'), s.contains('z')];
                }
                let opts = marmor_core::mesh_tools::CastOpts {
                    shape,
                    factor,
                    axis,
                    size,
                    influence: kw.get("influence").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0),
                    // A size given is the size (Blender would need Size from Radius off).
                    size_from_radius: kw.get("use_radius_as_size").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(size <= 0.0),
                    center: match kw.get("center") {
                        Some(Val::Str(s)) if matches!(s.trim().to_ascii_lowercase().as_str(), "bounds" | "bbox" | "center") => None,
                        Some(v) => Some(v.as_vec3(&ctx)?),
                        None => None,
                    },
                    origin_center: !matches!(kw.get("center"), Some(Val::Str(_))),
                    blender_auto_radius: true,
                    rot_deg: kw.get("rot").map(|v| v.as_vec3(&ctx)).transpose()?,
                    axes,
                    subdivs,
                    max_faces: budget,
                };
                if opts.size_from_radius && size > 0.0 {
                    return Err(format!("{ctx}: use_radius_as_size=true takes the size from influence=, so size= / radius= is not used; give one of them"));
                }
                marmor_core::mesh_tools::cast_ex(&mesh, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))
            }
            "smooth_verts" => {
                let factor = kw.get("factor").or_else(|| pos.first()).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.5);
                let iterations = whole_count(
                    kw.get("iterations").or_else(|| kw.get("repeat")).or_else(|| pos.get(1))
                        .map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(1.0),
                    &ctx,
                )?;
                marmor_core::mesh_tools::smooth_verts(&mesh, factor, iterations).map_err(|e| format!("{ctx}: {e}"))
            }
            "triangulate" => {
                let min_verts = whole_count(
                    kw.get("min_verts").or_else(|| pos.first()).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(4.0),
                    &ctx,
                )?;
                marmor_core::mesh_tools::triangulate(&mesh, min_verts).map_err(|e| format!("{ctx}: {e}"))
            }
            "imprint" => {
                // imprint(outline | [outline, ...], dir=(0,0,1)|"top", tag="panel", through=false)
                // imprint(part, tag="panel"): intersect-knife with another solid.
                let src = pos
                    .first()
                    .or_else(|| kw.get("outline"))
                    .or_else(|| kw.get("outlines"))
                    .or_else(|| kw.get("part"))
                    .or_else(|| kw.get("tool"))
                    .ok_or(format!("{ctx}: missing outline [(x,y),...] or part"))?;
                let closed = kw.get("closed").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(true);
                let given = kw.get("tag").map(|v| v.as_str(&ctx)).transpose()?;
                let tag = given.unwrap_or(if closed { "panel" } else { "score" }).to_string();
                if given.is_some_and(|t| t.trim().is_empty()) {
                    return Err(format!("{ctx}: tag must not be empty"));
                }
                if !closed {
                    // Open lines (knife with an open path): see `marmor spec --topic topo`.
                    return topo_ops::imprint_open(self, &mesh, src, &pos, &kw, &tag, &ctx, op_id);
                }
                let (out, stats) = if let Val::Mesh(tool) = src {
                    if kw.contains_key("dir") || kw.contains_key("through") || kw.contains_key("snap") || pos.len() > 1 {
                        return Err(format!("{ctx}: dir=, through= and snap= apply to outlines, not to a part"));
                    }
                    marmor_core::knife::imprint_solid(&mesh, tool, NEW_PANEL, op_id).map_err(|e| format!("{ctx}: {e}"))?
                } else {
                    let mut outlines = outline_list_arg(src, &ctx)?;
                    let dir = match kw.get("dir").or_else(|| pos.get(1)) {
                        Some(Val::Str(s)) => marmor_core::knife::parse_dir_name(s).map_err(|e| format!("{ctx}: {e}"))?,
                        Some(v) => v.as_vec3(&ctx)?,
                        None => Vec3::Z,
                    };
                    let through = kw.get("through").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                    let snap = kw.get("snap").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                    let corners = marmor_core::knife::snap_outline_corners(&mesh, &mut outlines, dir, snap, true)
                        .map_err(|e| format!("{ctx}: {e}"))?;
                    if corners.moved > 0 {
                        self.scene.push_note(format!(
                            "imprint: snap={snap} moved {} corner(s) onto the part's vertices or edges (largest move {:.4})",
                            corners.moved, corners.largest_move
                        ));
                    }
                    let opts = marmor_core::knife::ImprintOptions { dir, tag: NEW_PANEL.to_string(), through };
                    let out = marmor_core::knife::imprint_outlines(&mesh, &outlines, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
                    if let Some(n) = corners.note(&out.0) {
                        self.scene.push_note(n);
                    }
                    out
                };
                // The call's faces get `tag=`; an untagged call's get `panel` (every untagged
                // panel) and `panel<n>` (this call's, numbered in call order).
                let mut out = out;
                let numbered = given.is_none().then(|| format!("{tag}{}", next_number(&out, &tag)));
                for f in &mut out.faces {
                    if f.has_tag(NEW_PANEL) {
                        f.tags.retain(|t| t != NEW_PANEL);
                        f.add_tag(&tag);
                        if let Some(n) = &numbered {
                            f.add_tag(n);
                        }
                    }
                }
                let tag = numbered.unwrap_or(tag);
                if stats.tagged_faces == 0 {
                    self.scene.push_warning(format!(
                        "{ctx}: no face was tagged '{tag}' (outline misses the part, or no enclosed face is seen from dir; try through=true)"
                    ));
                }
                self.scene.push_note(stats.summary("imprint", &tag));
                Ok(out)
            }
            "knife" => {
                let n = kw.get("normal").or_else(|| pos.first()).map(|v| v.as_vec3(&ctx)).transpose()?.unwrap_or(Vec3::Z);
                let offset = kw.get("offset").or_else(|| pos.get(1)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let above = kw.get("above").map(|v| v.as_str(&ctx)).transpose()?;
                let below = kw.get("below").map(|v| v.as_str(&ctx)).transpose()?;
                let (out, stats) = marmor_core::knife::knife_plane(&mesh, n, offset, above, below, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                if stats.faces_after == stats.faces_before && out.verts.len() == mesh.verts.len() {
                    self.scene.push_warning(format!("{ctx}: the plane does not cross the part (nothing was cut)"));
                }
                self.scene.push_note(format!(
                    "knife: faces {}->{} (+{} seam verts)",
                    stats.faces_before, stats.faces_after, stats.new_verts
                ));
                Ok(out)
            }
            "limited_dissolve" | "dissolve" | "make_planar" | "split_nonplanar" | "split_concave" | "delete_loose"
            | "dissolve_degenerate" => {
                let (out, note) = dissolve_ops::apply(op_name, &mesh, &pos, &kw, &ctx, op_id)?;
                self.scene.push_note(note);
                Ok(out)
            }
            "group" => {
                let path = kw.get("path").or_else(|| kw.get("name")).or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing group path (e.g. | group(\"pavilion/drum\"))"))?.as_str(&ctx)?;
                self.pending_group = Some(path.to_string());
                Ok(mesh)
            }
            "pivot" => {
                self.pending_pivot = Some(pivot_spec_arg(kw.get("at"), &pos, &ctx)?);
                Ok(mesh)
            }
            "joint" => {
                let (parent, joint) = joint_args(&kw, &pos, &ctx)?;
                if let Some(pv) = kw.get("pivot") {
                    self.pending_pivot = Some(pivot_spec_arg(Some(pv), &[], &ctx)?);
                }
                self.pending_joint = Some((parent, joint));
                Ok(mesh)
            }
            _ => Err(format!("{ctx}: unknown pipeline op '{op_name}'{}", unknown_name_hint(op_name, PIPE_OP_NAMES))),
        }
    }
}

/// Outline(s) for `imprint`: one point list `[(x,y),...]` or a list of them.
fn outline_list_arg(v: &Val, ctx: &str) -> Result<Vec<Vec<(f64, f64)>>, String> {
    let Val::List(items) = v else {
        return Err(format!("{ctx}: expected an outline [(x,y),...], a list of outlines, or a part"));
    };
    match items.first() {
        Some(Val::List(first)) if first.first().is_some_and(|x| matches!(x, Val::List(_))) => {
            items.iter().map(|o| o.as_vec2_list(ctx)).collect()
        }
        _ => Ok(vec![v.as_vec2_list(ctx)?]),
    }
}

/// `dir=` for shrinkwrap/conform: an `(x,y,z)` vector, an axis name (`"x"`, `"-z"`, ...), or
/// `"normal"` (each vertex's own normal; shrinkwrap project mode only).
fn wrap_dir_arg(v: &Val, allow_normal: bool, ctx: &str) -> Result<marmor_core::shrinkwrap::WrapDir, String> {
    use marmor_core::shrinkwrap::WrapDir;
    if let Val::Str(s) = v {
        let axis = match s.trim().to_ascii_lowercase().as_str() {
            "normal" | "normals" if allow_normal => return Ok(WrapDir::Normal),
            "x" | "+x" => Vec3::X,
            "-x" => -Vec3::X,
            "y" | "+y" => Vec3::Y,
            "-y" => -Vec3::Y,
            "z" | "+z" => Vec3::Z,
            "-z" => -Vec3::Z,
            other => {
                let normal = if allow_normal { ", \"normal\"" } else { "" };
                return Err(format!("{ctx}: unknown dir '{other}' (use (x,y,z), \"x\", \"-z\", ...{normal})"));
            }
        };
        return Ok(WrapDir::Axis(axis));
    }
    Ok(WrapDir::Axis(v.as_vec3(ctx)?))
}

/// Pivot from `at=` or positional args: a point `(x,y,z)`, three numbers, or a name
/// (`"center"`, `"bottom"`, `"top"`, `"origin"`).
fn pivot_spec_arg(at: Option<&Val>, pos: &[Val], ctx: &str) -> Result<marmor_core::rig::PivotSpec, String> {
    use marmor_core::rig::PivotSpec;
    let v = match (at, pos) {
        (Some(v), _) => v,
        (None, [x, y, z]) => return Ok(PivotSpec::Point(Vec3::new(x.as_num(ctx)?, y.as_num(ctx)?, z.as_num(ctx)?))),
        (None, [v, ..]) => v,
        (None, []) => return Err(format!("{ctx}: missing pivot: (x,y,z), \"center\", \"bottom\", \"top\" or \"origin\"")),
    };
    match v {
        Val::Str(s) => PivotSpec::parse_name(s).map_err(|e| format!("{ctx}: {e}")),
        other => Ok(PivotSpec::Point(other.as_vec3(ctx)?)),
    }
}

/// The path with every run of points closer than `gap` to each other drawn together to its middle.
fn merge_close_points(pts: &[Vec3], closed: bool, gap: f64) -> Vec<Vec3> {
    let mut out: Vec<(Vec3, f64)> = Vec::new();
    for &p in pts {
        match out.last_mut() {
            Some((sum, n)) if (*sum / *n - p).len() < gap => (*sum, *n) = (*sum + p, *n + 1.0),
            _ => out.push((p, 1.0)),
        }
    }
    if closed && out.len() > 1 {
        let ((a, n), (b, m)) = (out[0], out[out.len() - 1]);
        if (a / n - b / m).len() < gap {
            out.pop();
            out[0] = (a + b, n + m);
        }
    }
    out.into_iter().map(|(sum, n)| sum / n).collect()
}

/// Tube end caps: `cap=` for both ends (`flat`, `round`, or a number = rounded-rim fillet radius,
/// or a 2-list `(start, end)`), overridden per end by `cap_start=` / `cap_end=`.
fn tube_caps(
    kw: &HashMap<String, Val>,
    ctx: &str,
) -> Result<(marmor_core::primitives::TubeCap, marmor_core::primitives::TubeCap), String> {
    use marmor_core::primitives::TubeCap;
    let one = |v: &Val| match v {
        Val::Num(f) => Ok(TubeCap::Fillet(*f)),
        Val::Str(s) => TubeCap::parse(s).map_err(|e| format!("{ctx}: {e}")),
        _ => Err(format!("{ctx}: cap must be flat, round, a fillet radius, or (start, end)")),
    };
    let (mut a, mut b) = match kw.get("cap").or_else(|| kw.get("caps")) {
        None => (TubeCap::Flat, TubeCap::Flat),
        Some(Val::List(items)) if items.len() == 2 => (one(&items[0])?, one(&items[1])?),
        Some(v) => {
            let c = one(v)?;
            (c, c)
        }
    };
    if let Some(v) = kw.get("cap_start") {
        a = one(v)?;
    }
    if let Some(v) = kw.get("cap_end") {
        b = one(v)?;
    }
    Ok((a, b))
}

/// `parent, type, axis, limits` from keywords or positionals. An empty parent (`""`/`"none"`)
/// detaches. Type defaults to revolute when an axis is given, otherwise fixed.
fn joint_args(
    kw: &HashMap<String, Val>,
    pos: &[Val],
    ctx: &str,
) -> Result<(Option<String>, Option<marmor_core::rig::Joint>), String> {
    use marmor_core::rig::{Joint, JointKind};
    let parent = match kw.get("parent").or_else(|| pos.first()) {
        Some(v) => {
            let p = v.as_str(ctx)?.trim();
            if p.is_empty() || p.eq_ignore_ascii_case("none") { None } else { Some(p.to_string()) }
        }
        None => None,
    };
    let axis = kw.get("axis").or_else(|| pos.get(2)).map(|v| match v {
        Val::Str(s) => match s.trim().to_lowercase().as_str() {
            "x" | "+x" => Ok(Vec3::X),
            "y" | "+y" => Ok(Vec3::Y),
            "z" | "+z" => Ok(Vec3::Z),
            "-x" => Ok(-Vec3::X),
            "-y" => Ok(-Vec3::Y),
            "-z" => Ok(-Vec3::Z),
            o => Err(format!("{ctx}: unknown axis '{o}' (x, y, z, -x, -y, -z or (x,y,z))")),
        },
        other => other.as_vec3(ctx),
    }).transpose()?;
    let kind = match kw.get("type").or_else(|| kw.get("kind")).or_else(|| pos.get(1)) {
        Some(v) => JointKind::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None if axis.is_some() => JointKind::Revolute,
        None => JointKind::Fixed,
    };
    if kind != JointKind::Fixed && axis.is_none() {
        return Err(format!("{ctx}: a {} joint needs axis=(x,y,z) or axis=\"x\"|\"y\"|\"z\"", kind.as_str()));
    }
    let limits = match kw.get("limits").or_else(|| pos.get(3)) {
        Some(Val::List(items)) if items.len() == 2 => Some((items[0].as_num(ctx)?, items[1].as_num(ctx)?)),
        Some(_) => return Err(format!("{ctx}: limits must be (lo, hi)")),
        None => None,
    };
    Ok((parent, Some(Joint { kind, axis: axis.unwrap_or(Vec3::Z), limits })))
}

pub fn eval_pipe(scene: &mut Scene, src: &str) -> Result<(), String> {
    let toks = tokenize(src)?;
    let mut vars = HashMap::default();
    for (k, &v) in scene.scalars() {
        vars.insert(k.clone(), Val::Num(v));
    }
    let mut p = Parser {
        has_if: expr_ops::uses_if(&toks),
        in_formula: false,
        toks,
        pos: 0,
        depth: 0,
        stmts: 0,
        comp_steps: 0,
        macro_depth: 0,
        macro_calls: 0,
        scene,
        vars,
        macros: HashMap::default(),
        last_stmt_bare_selector: None,
        pending_group: None,
        pending_pivot: None,
        pending_joint: None,
        pending_bevel_scales: None,
        listed_from: ListedFrom::default(),
        pending_mirror_groups: None,
        pending_solidify: None,
        pending_drop_normals: false,
        multires_recent: Vec::new(),
        uv_unset_stmt: Vec::new(),
        stmt_name: None,
        missed_strokes: Vec::new(),
        uv_unset_parts: Vec::new(),
        inst_unnamed: HashMap::default(),
        last_inst: None,
        looks: HashMap::default(),
    };
    p.run()
}

// ---------------------------------------------------------------------------------------------
// Edit-mode vertex tools on a selection (transform, shear, push_pull, shrink_fatten, merge, hook)
// and user tags. Engine: marmor_core::edit.
// ---------------------------------------------------------------------------------------------

/// An unknown bare word given to a selector function that takes a mode word (`similar(seed,
/// area)`, `mirrored(sel, x)`): say to quote it and list the modes.
fn sel_mode_hint(func: &str, err: String) -> String {
    if !marmor_core::selection::is_sel_fn(func) || err.contains("quote the mode") {
        return err;
    }
    let Some((_, words)) = marmor_core::selection::fn_mode_words(func) else { return err };
    let Some(start) = err.find("unknown identifier '") else { return err };
    let rest = &err[start + "unknown identifier '".len()..];
    let Some(end) = rest.find('\'') else { return err };
    let word = &rest[..end];
    let prefix = &err[..start];
    let list = words.join(", ");
    if words.contains(&word.to_ascii_lowercase().as_str()) {
        format!("{prefix}{func}(): quote the mode: \"{word}\" (one of {list})")
    } else {
        format!("{prefix}{func}(): unknown identifier '{word}'; the mode is a quoted word, one of {list}")
    }
}

/// A value written into selector text: numbers in full, tuples as `(x, y, z)`, strings as is.
fn sel_text(v: &Val, ctx: &str) -> Result<String, String> {
    Ok(match v {
        Val::Num(n) => format!("{n}"),
        Val::Bool(b) => b.to_string(),
        Val::Str(s) => s.clone(),
        Val::List(items) => {
            let parts: Vec<String> = items.iter().map(|x| sel_text(x, ctx)).collect::<Result<_, _>>()?;
            format!("({})", parts.join(", "))
        }
        Val::Mesh(_) => return Err(format!("{ctx}: a part cannot be used in a selector")),
        Val::Sdf(_) => return Err(format!("{ctx}: an sdf value cannot be used in a selector")),
    })
}

/// Split an edit tool's positional arguments into the selection and the rest: with `faces=`,
/// `edges=` or `verts=` given, every positional argument is the rest (`shrink_fatten(verts="all", 0.1)`).
fn sel_split<'a>(pos: &'a [Val], kw: &HashMap<String, Val>) -> (&'a [Val], &'a [Val]) {
    // A selector string by position as well is left to `elem_sel_arg`, which refuses the pair.
    if ["faces", "edges", "verts"].iter().any(|k| kw.contains_key(*k)) && !matches!(pos.first(), Some(Val::Str(_))) {
        (&[], pos)
    } else {
        pos.split_at(pos.len().min(1))
    }
}

/// The selection of an edit tool: a positional face selector, or exactly one of `faces=`,
/// `edges=`, `verts=`.
fn elem_sel_arg(pos: &[Val], kw: &HashMap<String, Val>, op: &str, ctx: &str) -> Result<marmor_core::edit::ElemSel, String> {
    use marmor_core::edit::ElemSel;
    let given: Vec<&str> = ["faces", "edges", "verts"].into_iter().filter(|k| kw.contains_key(*k)).collect();
    if given.len() > 1 || (!given.is_empty() && !pos.is_empty()) {
        return Err(format!("{ctx}: give the selection once: a face selector as the first argument, or one of faces=, edges=, verts="));
    }
    let (key, v) = match (given.first(), pos.first()) {
        (Some(k), _) => (*k, &kw[*k]),
        (None, Some(v)) => ("faces", v),
        (None, None) => {
            return Err(format!(
                "{ctx}: missing selection: {op}(\"top\", ...) for faces, or edges=\"top_rim\" / verts=\"z>0.4\""
            ))
        }
    };
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: the selection must be a selector string such as \"top\" or \"z>0.4\""))?;
    let err = |e: String| format!("{ctx}: {e}");
    Ok(match key {
        "edges" => ElemSel::Edges(EdgeSelector::parse_simple(s).map_err(err)?),
        "verts" => ElemSel::Verts(marmor_core::selection::VertSelector::parse_simple(s).map_err(err)?),
        _ => ElemSel::Faces(FaceSelector::parse_simple(s).map_err(err)?),
    })
}

fn edit_pivot_arg(v: Option<&Val>, ctx: &str) -> Result<marmor_core::edit::Pivot, String> {
    use marmor_core::edit::Pivot;
    match v {
        None => Ok(Pivot::Median),
        Some(Val::Str(s)) => Pivot::parse_name(s).map_err(|e| format!("{ctx}: {e}")),
        Some(other) => Ok(Pivot::Point(other.as_vec3(ctx)?)),
    }
}

fn edit_falloff_args(kw: &HashMap<String, Val>, ctx: &str) -> Result<marmor_core::edit::Prop, String> {
    let r = kw.get("falloff").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    let ty = match kw.get("falloff_type") {
        Some(v) => marmor_core::edit::Falloff::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => marmor_core::edit::Falloff::Smooth,
    };
    let connected = kw.get("connected").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    let projected = kw.get("projected").map(|v| edit_axis_arg(v, ctx)).transpose()?;
    if (kw.contains_key("falloff_type") || kw.contains_key("connected") || kw.contains_key("projected")) && r <= 0.0 {
        return Err(format!("{ctx}: falloff_type= / connected= / projected= need a falloff= radius > 0"));
    }
    Ok(marmor_core::edit::Prop { radius: r, curve: ty, connected, projected })
}

/// Blender's Hook modifier (`hook(..., center=, rot=, scale=, falloff_radius=)`): the selected
/// vertices move with a hook object that sat at `center` (the selection's median by default) and
/// was moved to `to`, rotated by `rot` and scaled by `scale`, each by strength times the falloff
/// of its distance from `center` (and by its `vgroup=` weight, applied after, as for every
/// deformer: the move is linear in the factor, so this is Blender's product).
fn hook_modifier(
    mesh: &PolyMesh,
    sel_pos: &[Val],
    kw: &HashMap<String, Val>,
    to: Vec3,
    strength: f64,
    ctx: &str,
) -> Result<(PolyMesh, marmor_core::edit::EditStats), String> {
    use marmor_core::hook_bl::{hook_blender, BlenderHookOpts, HookFalloff};
    for k in ["falloff", "connected", "projected"] {
        if kw.contains_key(k) {
            return Err(format!(
                "{ctx}: {k}= is proportional editing; the hook-object form (center= / rot= / scale= / falloff_radius=) takes falloff_radius= and falloff_type="
            ));
        }
    }
    let sel = elem_sel_arg(sel_pos, kw, "hook", ctx)?;
    let (sel_verts, _) = sel.resolve(mesh);
    let mut weights = vec![0.0; mesh.verts.len()];
    for v in sel_verts {
        weights[v] = 1.0;
    }
    let hooked: Vec<usize> = (0..weights.len()).filter(|&i| weights[i] != 0.0).collect();
    if hooked.is_empty() {
        return Err(format!("{ctx}: the selection is empty"));
    }
    let center = match kw.get("center") {
        Some(v) => v.as_vec3(ctx)?,
        None => hooked.iter().fold(Vec3::ZERO, |s, &i| s + mesh.verts[i]) / hooked.len() as f64,
    };
    let rot_deg = kw.get("rot").map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO);
    let scale = match kw.get("scale") {
        None => Vec3::splat(1.0),
        Some(Val::Num(s)) => Vec3::splat(*s),
        Some(v) => v.as_vec3(ctx)?,
    };
    let falloff = match kw.get("falloff_type") {
        Some(v) => HookFalloff::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => HookFalloff::Smooth,
    };
    let radius = kw.get("falloff_radius").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    let curve = match kw.get("falloff_curve") {
        None => None,
        Some(_) if falloff != HookFalloff::Curve => {
            return Err(format!("{ctx}: falloff_curve= is read by falloff_type=\"curve\""));
        }
        Some(v) => Some(falloff_curve_arg(v, ctx)?),
    };
    // Blender's Uniform Falloff measures the distance in the hook object's rest space to undo
    // an object's non-uniform scale; Marmor parts have no object transform, so both give the same.
    kw.get("uniform").map(|v| v.as_bool(ctx)).transpose()?;
    let o = BlenderHookOpts { center, to, rot_deg, scale, strength, falloff, radius, curve };
    let verts = hook_blender(mesh, &weights, &o).map_err(|e| format!("{ctx}: {e}"))?;
    let mut out = mesh.clone();
    out.verts = verts;
    let out = marmor_core::validity::finish_moved(mesh, out, "hook", "lower strength= or move the hook less")
        .map_err(|e| format!("{ctx}: {e}"))?;
    Ok((out, marmor_core::edit::EditStats { selected: hooked.len(), ..Default::default() }))
}

/// `falloff_curve=[(x, y), (x, y, "vector"), ...]`: Blender's custom falloff curve (handle
/// `"auto"` by default, or `"auto_clamped"` / `"vector"`).
fn falloff_curve_arg(v: &Val, ctx: &str) -> Result<marmor_core::curve_map::CurveMap, String> {
    use marmor_core::curve_map::{CurveHandle, CurveMap, CurvePoint};
    let bad = || format!("{ctx}: falloff_curve= takes a list of points (x, y) or (x, y, \"auto\"|\"auto_clamped\"|\"vector\")");
    let Val::List(items) = v else { return Err(bad()) };
    let mut pts = Vec::with_capacity(items.len());
    for it in items {
        let Val::List(p) = it else { return Err(bad()) };
        let (x, y) = match (p.first(), p.get(1)) {
            (Some(Val::Num(x)), Some(Val::Num(y))) => (*x, *y),
            _ => return Err(bad()),
        };
        let handle = match p.get(2) {
            None => CurveHandle::Auto,
            Some(Val::Str(h)) => CurveHandle::parse(h).map_err(|e| format!("{ctx}: {e}"))?,
            Some(_) => return Err(bad()),
        };
        if p.len() > 3 {
            return Err(bad());
        }
        pts.push(CurvePoint { x, y, handle });
    }
    CurveMap::new(&pts).map_err(|e| format!("{ctx}: falloff_curve: {e}"))
}

/// Axis direction: `"x"`, `"-z"`, ... or `(x,y,z)`.
fn edit_axis_arg(v: &Val, ctx: &str) -> Result<Vec3, String> {
    match v {
        Val::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
            "x" | "+x" => Ok(Vec3::X),
            "-x" => Ok(-Vec3::X),
            "y" | "+y" => Ok(Vec3::Y),
            "-y" => Ok(-Vec3::Y),
            "z" | "+z" => Ok(Vec3::Z),
            "-z" => Ok(-Vec3::Z),
            o => Err(format!("{ctx}: unknown axis '{o}' (x, y, z, -x, ... or (x,y,z))")),
        },
        other => other.as_vec3(ctx),
    }
}

impl Parser<'_> {
    fn apply_edit_op(
        &mut self,
        mesh: PolyMesh,
        op_name: &str,
        pos: &[Val],
        kw: &HashMap<String, Val>,
        ctx: &str,
    ) -> Result<PolyMesh, String> {
        use marmor_core::edit::{MergeAt, Orient, TransformOpts};
        let wrap = |e: String| format!("{ctx}: {e}");
        let (out, stats) = match op_name {
            "transform" => {
                let sel = elem_sel_arg(pos, kw, op_name, ctx)?;
                let orient = match kw.get("along").map(|v| v.as_str(ctx)).transpose()? {
                    None => Orient::Global,
                    Some(s) => match s.trim().to_ascii_lowercase().as_str() {
                        "normal" | "normals" => Orient::Normal,
                        "global" | "world" => Orient::Global,
                        o => return Err(format!("{ctx}: unknown along='{o}' (use \"normal\" or \"global\")")),
                    },
                };
                let orient = match kw.get("axes") {
                    None => orient,
                    Some(_) if kw.contains_key("along") => return Err(format!("{ctx}: give along= or axes=, not both")),
                    Some(v) => {
                        let l = v.as_vec3_list(ctx)?;
                        if l.len() != 3 {
                            return Err(format!("{ctx}: axes= takes three directions ((xx,xy,xz), (yx,yy,yz), (zx,zy,zz)): the X, Y and Z axes"));
                        }
                        Orient::Axes([l[0], l[1], l[2]])
                    }
                };
                let mut mirror = [false; 3];
                if let Some(v) = kw.get("mirror") {
                    let w = v.as_str(ctx)?.trim().to_ascii_lowercase();
                    for c in w.chars() {
                        match c {
                            'x' => mirror[0] = true,
                            'y' => mirror[1] = true,
                            'z' => mirror[2] = true,
                            _ => return Err(format!("{ctx}: mirror= takes axis letters such as \"x\" or \"xy\" (got '{w}')")),
                        }
                    }
                }
                let mut opts = TransformOpts { orient, mirror, ..Default::default() };
                if let Some(v) = kw.get("move") {
                    opts.translate = match v {
                        Val::Num(d) if orient == Orient::Normal => Vec3::new(0.0, 0.0, *d),
                        Val::Num(_) => {
                            return Err(format!("{ctx}: move=<number> moves along the selection normal and needs along=\"normal\"; use move=(x,y,z) otherwise"))
                        }
                        other => other.as_vec3(ctx)?,
                    };
                }
                if let Some(v) = kw.get("rot") {
                    opts.rot_deg = match v {
                        Val::Num(a) => Vec3::new(0.0, 0.0, *a),
                        other => other.as_vec3(ctx)?,
                    };
                }
                if let Some(v) = kw.get("scale") {
                    opts.scale = match v {
                        Val::Num(s) => Vec3::splat(*s),
                        other => other.as_vec3(ctx)?,
                    };
                }
                if !kw.contains_key("move") && !kw.contains_key("rot") && !kw.contains_key("scale") {
                    return Err(format!("{ctx}: nothing to do: give move=(x,y,z), rot=(rx,ry,rz) and/or scale=s"));
                }
                opts.pivot = edit_pivot_arg(kw.get("pivot"), ctx)?;
                opts.prop = edit_falloff_args(kw, ctx)?;
                marmor_core::edit::transform(&mesh, &sel, &opts).map_err(wrap)?
            }
            "shear" => {
                let (sel_pos, rest) = sel_split(pos, kw);
                let sel = elem_sel_arg(sel_pos, kw, op_name, ctx)?;
                let factor = kw
                    .get("factor")
                    .or_else(|| rest.first())
                    .ok_or(format!("{ctx}: missing shear factor"))?
                    .as_num(ctx)?;
                let dir = edit_axis_arg(kw.get("axis").unwrap_or(&Val::Str("x".into())), ctx)?;
                let by = edit_axis_arg(kw.get("by").unwrap_or(&Val::Str("z".into())), ctx)?;
                let pivot = edit_pivot_arg(kw.get("pivot"), ctx)?;
                let prop = edit_falloff_args(kw, ctx)?;
                marmor_core::edit::shear(&mesh, &sel, factor, dir, by, pivot, &prop).map_err(wrap)?
            }
            "push_pull" => {
                let (sel_pos, rest) = sel_split(pos, kw);
                let sel = elem_sel_arg(sel_pos, kw, op_name, ctx)?;
                let d = kw.get("d").or_else(|| kw.get("dist")).or_else(|| rest.first()).ok_or(format!("{ctx}: missing distance"))?.as_num(ctx)?;
                let pivot = edit_pivot_arg(kw.get("pivot"), ctx)?;
                let prop = edit_falloff_args(kw, ctx)?;
                marmor_core::edit::push_pull(&mesh, &sel, d, pivot, &prop).map_err(wrap)?
            }
            "shrink_fatten" => {
                let (sel_pos, rest) = sel_split(pos, kw);
                let sel = elem_sel_arg(sel_pos, kw, op_name, ctx)?;
                let d = kw.get("d").or_else(|| kw.get("dist")).or_else(|| rest.first()).ok_or(format!("{ctx}: missing distance"))?.as_num(ctx)?;
                let even = kw.get("even").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
                let prop = edit_falloff_args(kw, ctx)?;
                marmor_core::edit::shrink_fatten(&mesh, &sel, d, even, &prop).map_err(wrap)?
            }
            "to_sphere" => {
                let (sel_pos, rest) = sel_split(pos, kw);
                let sel = elem_sel_arg(sel_pos, kw, op_name, ctx)?;
                let factor = kw.get("factor").or_else(|| rest.first()).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0);
                let pivot = edit_pivot_arg(kw.get("pivot"), ctx)?;
                let prop = edit_falloff_args(kw, ctx)?;
                marmor_core::edit::to_sphere(&mesh, &sel, factor, pivot, &prop).map_err(wrap)?
            }
            "merge" => {
                let sel = elem_sel_arg(pos, kw, op_name, ctx)?;
                let at = match kw.get("at") {
                    None => MergeAt::Center,
                    Some(Val::Str(s)) => MergeAt::parse_name(s).map_err(wrap)?,
                    Some(other) => MergeAt::Point(other.as_vec3(ctx)?),
                };
                marmor_core::edit::merge(&mesh, &sel, at).map_err(wrap)?
            }
            "hook" => {
                let (sel_pos, rest) = sel_split(pos, kw);
                let target = kw.get("to").or_else(|| kw.get("target")).or_else(|| rest.first()).ok_or(format!("{ctx}: missing target point to=(x,y,z)"))?.as_vec3(ctx)?;
                let strength = kw.get("strength").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0);
                let curve_type = matches!(kw.get("falloff_type"), Some(Val::Str(t)) if t.trim().eq_ignore_ascii_case("curve"));
                if curve_type || ["center", "rot", "scale", "falloff_radius", "falloff_curve", "uniform"].iter().any(|k| kw.contains_key(*k)) {
                    hook_modifier(&mesh, sel_pos, kw, target, strength, ctx)?
                } else {
                    let sel = elem_sel_arg(sel_pos, kw, op_name, ctx)?;
                    let prop = edit_falloff_args(kw, ctx)?;
                    marmor_core::edit::hook(&mesh, &sel, target, strength, &prop).map_err(wrap)?
                }
            }
            "snap" => {
                use marmor_core::edit::SnapMode;
                let (sel_pos, rest) = sel_split(pos, kw);
                let sel = elem_sel_arg(sel_pos, kw, op_name, ctx)?;
                let target = kw
                    .get("to")
                    .or_else(|| kw.get("target"))
                    .or_else(|| rest.first())
                    .ok_or(format!("{ctx}: missing target part: snap(\"bottom\", to=base)"))?
                    .as_mesh(ctx)?;
                let dir = kw.get("dir").map(|v| edit_axis_arg(v, ctx)).transpose()?;
                let mode = match kw.get("mode").map(|v| v.as_str(ctx)).transpose()? {
                    None if dir.is_some() => SnapMode::Project(dir.unwrap_or(-Vec3::Z)),
                    None => SnapMode::Nearest,
                    Some(m) => match m.trim().to_ascii_lowercase().as_str() {
                        "nearest" | "closest" => SnapMode::Nearest,
                        "project" | "projection" => SnapMode::Project(dir.unwrap_or(-Vec3::Z)),
                        o => return Err(format!("{ctx}: unknown snap mode '{o}' (use \"nearest\" or \"project\")")),
                    },
                };
                let offset = kw.get("offset").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
                let prop = edit_falloff_args(kw, ctx)?;
                let (out, stats) = marmor_core::edit::snap(&mesh, &sel, &target, mode, offset, &prop).map_err(wrap)?;
                if stats.missed > 0 {
                    self.scene.push_warning(format!(
                        "{ctx}: {} of {} selected vertices missed the target and stayed put",
                        stats.missed, stats.selected
                    ));
                }
                (out, stats)
            }
            "tag" => {
                let sel_v = kw.get("faces").or_else(|| pos.first()).ok_or(format!("{ctx}: missing face selection: tag(\"top and x>0\", \"lid\")"))?;
                let sel = FaceSelector::parse_simple(sel_v.as_str(ctx)?).map_err(wrap)?;
                let name_v = kw.get("name").or_else(|| if kw.contains_key("faces") { pos.first() } else { pos.get(1) });
                let name = name_v.ok_or(format!("{ctx}: missing tag name: tag(\"top\", \"lid\")"))?.as_str(ctx)?;
                let (out, n) = marmor_core::edit::tag_faces(&mesh, &sel, name).map_err(wrap)?;
                self.scene.push_note(format!("tag: {n} faces tagged '{}'", name.trim()));
                return Ok(out);
            }
            _ => return Err(format!("{ctx}: unknown edit op '{op_name}'")),
        };
        self.scene.push_note(stats.summary(op_name));
        Ok(out)
    }
}

/// The parts of a list one after the other, for a list the kernel does not take at once: a part that
/// is refused waits for the others (a plate that meets the part only at a corner fits once its
/// neighbour is there). The error names the part that never fits.
fn list_boolean(mut mesh: PolyMesh, tools: Vec<PolyMesh>, from: ListedFrom, kind: BoolOp, tag: Option<&str>, op_id: u32, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::boolean::{boolean_op, restore_exact_contact, restore_folded_result, take_exact_contact, take_folded_result};
    let mut left: Vec<(usize, PolyMesh)> = tools.into_iter().enumerate().collect();
    while !left.is_empty() {
        let mut refused: Option<(usize, String)> = None;
        let before = left.len();
        left.retain(|(i, t)| {
            // A try that is refused leaves no record of a fold: the next one may do it well.
            let before = (take_folded_result(), take_exact_contact());
            let tried = boolean_op(&mesh, t, kind, tag, op_id);
            if tried.is_err() {
                take_folded_result();
                take_exact_contact();
            }
            if let Some(at) = before.0 {
                restore_folded_result(at);
            }
            if before.1 {
                restore_exact_contact();
            }
            match tried {
                Ok(m) => {
                    mesh = m;
                    false
                }
                Err(e) => {
                    refused.get_or_insert((i / from.each + from.first, e));
                    true
                }
            }
        });
        if let Some((item, e)) = refused.filter(|_| left.len() == before) {
            return Err(format!("{ctx}: item {item} of the list: {e}"));
        }
    }
    Ok(mesh)
}

/// Blender's Boolean "Index Based" materials: the operand's faces keep their material slot
/// number, read in the target's slots (past the last slot: the last one; a target without
/// materials gives them none).
fn index_based_materials(target: &PolyMesh, operand: &mut PolyMesh) {
    if operand.materials.is_empty() && target.materials.is_empty() {
        return;
    }
    let last = target.materials.len().saturating_sub(1);
    #[expect(clippy::cast_possible_truncation, reason = "material slots fit in u16")]
    for f in &mut operand.faces {
        f.mat_id = (f.mat_id as usize).min(last) as u16;
    }
    operand.materials = target.materials.clone();
}

/// Whether a bevel selector picks edges by shape over the whole part (`all`, `sharp`, `convex`,
/// `concave`, alone or combined with `and` / `or`), so bevel's default angle limit applies.
fn broad_edge_selector(sel: &EdgeSelector) -> bool {
    use EdgeSelector as E;
    match sel {
        E::All | E::Sharp { .. } | E::Convex { .. } | E::Concave { .. } => true,
        E::And(a, b) | E::Or(a, b) => broad_edge_selector(a) || broad_edge_selector(b),
        _ => false,
    }
}

/// `bevel`'s bare broad selector (`sharp`, `convex`, `concave`, written alone) at the bevel's angle
/// limit (Blender's rule, `marmor_core::bevel::angle_limit_rad`); any other selector unchanged.
fn bare_broad_at_angle(sel: EdgeSelector, written: &str, angle_deg: f64) -> EdgeSelector {
    use EdgeSelector as E;
    let w = written.trim().to_ascii_lowercase();
    let min_deg = marmor_core::bevel::angle_limit_rad(angle_deg).to_degrees();
    match (sel, w.as_str()) {
        (E::Sharp { .. }, "sharp") => E::Sharp { min_deg },
        (E::Convex { .. }, "convex") => E::Convex { min_deg },
        (E::Concave { .. }, "concave") => E::Concave { min_deg },
        (other, _) => other,
    }
}

/// Whether a bevel selector picks edges by shape alone (`concave`, `sharp or convex`, ...): no
/// part of it narrows the choice by place, so the bevel may follow a seam past its angle.
fn shape_only_selector(sel: &EdgeSelector) -> bool {
    use EdgeSelector as E;
    match sel {
        E::All | E::Sharp { .. } | E::Convex { .. } | E::Concave { .. } => true,
        E::And(a, b) | E::Or(a, b) => shape_only_selector(a) && shape_only_selector(b),
        _ => false,
    }
}

// Blender's primitives, built one way for the pipe language and the compact dialect: Blender's
// vertex order (first vertex on +Y for the round ones), face order and first corners, and its
// Generate UVs map when `calc_uvs` is set.

/// Blender's Cube scaled to `sx` x `sy` x `sz`.
pub(crate) fn blender_box(sx: f64, sy: f64, sz: f64, calc_uvs: bool, op_id: u32) -> PolyMesh {
    use marmor_core::primitive_uvs as pu;
    let mut m = marmor_core::primitives::make_box(sx, sy, sz, op_id);
    pu::reorder_like(&mut m, &pu::cube_order(sx, sy, sz));
    if calc_uvs {
        pu::box_uvs(&mut m);
    }
    pu::faces_like(&mut m, &pu::cube_faces());
    m
}

/// Blender's Cylinder (`cone = false`, radius `r0`) or Cone (radii `r0` bottom, `r1` top) along
/// +Z, with its N-Gon caps and Generate UVs.
pub(crate) fn blender_cone(r0: f64, r1: f64, h: f64, segs: usize, cone: bool, op_id: u32) -> Result<PolyMesh, String> {
    build_cone(r0, r1, h, segs, cone, None, true, "", op_id)
}

/// [`blender_cone`] with the pipe language's `fill=` (End Fill Type) and `calc_uvs=`.
#[expect(clippy::too_many_arguments, reason = "Blender's Cylinder / Cone parameters plus the build context")]
fn build_cone(
    r0: f64,
    r1: f64,
    h: f64,
    segs: usize,
    cone: bool,
    fill: Option<&Val>,
    calc_uvs: bool,
    ctx: &str,
    op_id: u32,
) -> Result<PolyMesh, String> {
    use marmor_core::primitive_uvs as pu;
    let mut m = if cone {
        marmor_core::primitives::make_cone(r0, r1, h, segs, op_id)
    } else {
        marmor_core::primitives::make_cylinder(r0, h, segs, op_id)
    };
    m.rotate_deg(0.0, 0.0, 90.0);
    let mut m = match fill {
        Some(f) => mods_ops::cap_fill(m, f, ctx, op_id)?,
        None => m,
    };
    let fill_none = matches!(fill, Some(Val::Str(f)) if f.trim().eq_ignore_ascii_case("none"));
    let fan = matches!(fill, Some(Val::Str(f)) if f.trim().eq_ignore_ascii_case("fan"));
    let n = segs.clamp(3, 128);
    if let Some(order) = pu::cone_order(r0, r1, h, n, fan) {
        pu::reorder_like(&mut m, &order);
    }
    if calc_uvs {
        pu::cone_uvs(&mut m, r0, r1, n, !fill_none);
    }
    // Blender's face order and first corners (the n-gon top cap, the fans).
    pu::faces_like(&mut m, &pu::cone_faces(n, cone && r1 <= 1e-9, fan, !fill_none));
    Ok(m)
}

/// Blender's UV Sphere: the first meridian on +Y.
pub(crate) fn blender_sphere(r: f64, segs: usize, rings: usize, calc_uvs: bool, op_id: u32) -> PolyMesh {
    let mut m = marmor_core::primitives::make_sphere(r, segs, rings, op_id);
    m.rotate_deg(0.0, 0.0, 90.0);
    if calc_uvs {
        marmor_core::primitive_uvs::sphere_uvs(&mut m);
    }
    m
}

/// Blender's Torus.
pub(crate) fn blender_torus(major: f64, minor: f64, segs: usize, rings: usize, calc_uvs: bool, op_id: u32) -> PolyMesh {
    let mut m = marmor_core::primitives::make_torus(major, minor, segs, rings, op_id);
    if calc_uvs {
        marmor_core::primitive_uvs::torus_uvs(&mut m, major, segs.clamp(6, 96), rings.clamp(4, 48));
    }
    m
}

/// A torus whose minor radius reaches its major radius sends the tube through the axis: the
/// halves on opposite sides of the axis enclose the same space twice and meet only on the axis,
/// so the face-crossing check never sees a crossing (Blender builds the mesh all the same).
/// Strict mode refuses it as an invariant violation (exit code 3); otherwise it is built with a
/// warning. Shared by the pipe language and the compact dialect.
pub(crate) fn torus_self_crossing_check(scene: &mut Scene, major: f64, minor: f64, ctx: &str) -> Result<(), String> {
    if minor < major {
        return Ok(());
    }
    let why = format!(
        "self-intersecting torus: minor radius {minor} >= major radius {major} sends the tube through the axis, so the ring overlaps itself (Blender builds it; use a minor radius below the major radius)"
    );
    if scene.strict_manifold {
        return Err(format!("{ctx}: invariant violation on 'torus': {why}"));
    }
    scene.push_warning(format!("{ctx}: {why}"));
    Ok(())
}

/// The tag an imprint gives its faces while it runs (renamed right after).
const NEW_PANEL: &str = "__imprint_new";

/// One past the highest `<base><n>` tag on the part (1 when there is none).
fn next_number(mesh: &PolyMesh, base: &str) -> u32 {
    let mut n = 0u32;
    for f in &mesh.faces {
        for t in &f.tags {
            if let Some(k) = t.strip_prefix(base).and_then(|r| r.parse::<u32>().ok()) {
                n = n.max(k);
            }
        }
    }
    n + 1
}

/// The name an `inset` / `extrude` call gives its own faces: `tag=` if set, else the tag its
/// faces were picked by (`"tag:p1"` gives `p1`; not an op's own generic tag such as `cap`), else
/// none (numbered then).
fn call_prefix<'a>(tag: Option<&'a str>, sel: &'a str) -> Option<&'a str> {
    const GENERIC: &[&str] = &["inner", "rim", "cap", "wall", "bevel", "bevel_corner", "bevel_cap", "fillet", "panel", "score"];
    tag.or_else(|| {
        let t = sel.trim().strip_prefix("tag:")?.trim();
        (!t.is_empty() && !GENERIC.contains(&t) && t.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '.')).then_some(t)
    })
}

/// Per-call tags for an op that marks its new faces with generic names (`inset`: `inner`, `rim`;
/// `extrude`: `cap`, `wall`). The faces this call made (`this_call`) also get `<prefix>_<name>`
/// (`p2_inner`, or `inset2_inner` numbered in call order when there is no prefix), and faces of
/// earlier calls of the op drop the generic names, keeping their own: `tag:rim` means the latest
/// call's rim, `tag:p1_rim` an earlier one's. (Faces tagged by anything else, such as a pipe's
/// `inner` wall, keep their tags.)
fn scope_call_tags(mesh: &mut PolyMesh, this_call: &dyn Fn(&marmor_core::mesh::Face) -> bool, op: &str, generic: &[&str], prefix: Option<&str>) {
    let own = |t: &str, g: &str| t.len() > g.len() + 1 && t.ends_with(g) && t.as_bytes()[t.len() - g.len() - 1] == b'_';
    let prefix = match prefix {
        Some(p) => p.to_string(),
        None => {
            // The next free number: one past the highest `<op><n>_` already on the part.
            let mut n = 0u32;
            for f in &mesh.faces {
                for t in &f.tags {
                    if let Some(k) = t.strip_prefix(op).and_then(|r| r.split_once('_')).and_then(|(k, _)| k.parse::<u32>().ok()) {
                        n = n.max(k);
                    }
                }
            }
            format!("{op}{}", n + 1)
        }
    };
    for f in &mut mesh.faces {
        if this_call(f) {
            for g in generic {
                if f.has_tag(g) {
                    f.add_tag(format!("{prefix}_{g}"));
                }
            }
        } else {
            for g in generic {
                if f.has_tag(g) && f.tags.iter().any(|t| own(t, g)) {
                    f.tags.retain(|t| t != g);
                }
            }
        }
    }
}

/// `bevel(..., tag="x")` / `fillet(..., tag="x")`: the call's strips also get `x`, its corner
/// patches `x_corner` and its chain ends `x_cap` (the generic `bevel`, `bevel_corner`,
/// `bevel_cap` and `fillet` tags stay on every call's faces).
fn tag_bevel_call(mesh: &mut PolyMesh, op_id: u32, tag: &str) {
    for f in mesh.faces.iter_mut().filter(|f| f.op_id == op_id) {
        if f.has_tag("bevel_corner") {
            f.add_tag(format!("{tag}_corner"));
        } else if f.has_tag("bevel_cap") {
            f.add_tag(format!("{tag}_cap"));
        } else if f.has_tag("bevel") || f.has_tag("fillet") {
            f.add_tag(tag);
        }
    }
}
