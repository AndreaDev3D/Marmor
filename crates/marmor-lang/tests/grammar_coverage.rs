//! The GBNF grammar (grammar/marmor_pipe.gbnf) and the documented examples stay in step with the
//! evaluator: every pipe op the dispatch tables know is in the grammar's `pipe-op` rule (and
//! nothing stale is), and every example in the language reference and the spec topics runs.
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, pipeline, spec_topic, Dialect, SPEC_PIPE_GBNF, SPEC_TOPICS};

/// The quoted alternatives of grammar rule `name` (up to the next rule).
fn rule_alternatives(grammar: &str, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in grammar.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix(name) {
            if rest.trim_start().starts_with("::=") {
                inside = true;
            }
        } else if inside && t.contains("::=") {
            break;
        }
        if inside {
            let mut parts = line.split('"');
            parts.next();
            while let (Some(lit), Some(_)) = (parts.next(), parts.next()) {
                out.push(lit.to_string());
            }
        }
    }
    out
}

#[test]
fn grammar_lists_every_pipe_op_the_evaluator_knows() {
    let in_grammar = rule_alternatives(SPEC_PIPE_GBNF, "pipe-op");
    assert!(in_grammar.len() > 50, "pipe-op rule not found: {in_grammar:?}");
    let known = pipeline::known_pipe_ops();
    let missing: Vec<&str> = known.iter().copied().filter(|n| !in_grammar.iter().any(|g| g == n)).collect();
    assert!(missing.is_empty(), "grammar/marmor_pipe.gbnf pipe-op lacks: {missing:?}");
    // And the grammar offers no op the evaluator would reject as unknown.
    let stale: Vec<&String> = in_grammar.iter().filter(|g| !known.contains(&g.as_str())).collect();
    assert!(stale.is_empty(), "grammar lists ops the evaluator does not know: {stale:?}");
}

#[test]
fn grammar_accepts_the_lexical_forms_scripts_use() {
    // Keywords and syntax the tokenizer accepts.
    for kw in ["\"def\"", "\"for\"", "\"in\"", "\"range\""] {
        assert!(SPEC_PIPE_GBNF.contains(kw), "grammar lacks keyword {kw}");
    }
    // Calls are generic (`ident "(" ...`), so every function name is accepted.
    assert!(SPEC_PIPE_GBNF.contains("call       ::= ident \"(\""), "calls must take any identifier");
    for name in pipeline::known_calls() {
        assert!(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "{name}");
    }
    // Strings hold anything but their own quote (selectors with `\n` in text3d, nested quotes).
    let string_rule = SPEC_PIPE_GBNF.lines().find(|l| l.starts_with("string")).unwrap();
    assert!(!string_rule.contains("\\\\"), "string rule must allow backslashes: {string_rule}");
    // Backslash-newline line continuation.
    for rule in ["ws ", "ws-nl "] {
        let ws_rule = SPEC_PIPE_GBNF.lines().find(|l| l.starts_with(rule)).unwrap();
        assert!(ws_rule.contains("\\\\"), "{rule}rule must allow a backslash-newline continuation: {ws_rule}");
    }
}

#[test]
fn every_grammar_pipe_op_dispatches() {
    // `box | op()` must never fail as an unknown op (it may fail on missing arguments).
    for op in rule_alternatives(SPEC_PIPE_GBNF, "pipe-op") {
        let mut s = Scene::new();
        let src = format!("p = box(1, 1, 1) | {op}()");
        if let Err(e) = eval_script(&mut s, Dialect::Pipe, &src) {
            assert!(!e.contains("unknown pipe op") && !e.contains("unknown op"), "{op}: {e}");
        }
    }
}

/// The font name documented examples use for "a font file of your own".
const EXAMPLE_FONT: &str = "path/to/your-font.ttf";

/// Image files the documented `mat()` examples name; small grey images stand in for them.
const EXAMPLE_IMAGES: &[&str] = &["steel.png", "steel_n.png", "steel_r.png", "steel_ao.png", "steel_orm.png"];

/// Evaluates in a fresh scene. The repository's font (Roboto Regular, tests/fonts) is attached as
/// the asset `path/to/your-font.ttf`, so font examples run for real on every system: a font
/// name is looked up among the attached assets before the file system.
fn eval_fresh(src: &str) -> Result<(), String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s.insert_asset(EXAMPLE_FONT, repository_font().to_vec());
    for name in EXAMPLE_IMAGES {
        s.insert_asset(*name, marmor_core::render::encode_png_rgb_bytes(2, 2, &[128; 12]));
    }
    eval_script(&mut s, Dialect::Pipe, src).map(|_| ())
}

fn repository_font() -> &'static [u8] {
    static FONT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fonts/Roboto-Regular.ttf");
        std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    })
}

/// Fenced example blocks of the language reference. A block preceded by `<!-- fragment -->`
/// uses names defined elsewhere (or files that are not shipped) and is not run.
#[test]
fn language_reference_examples_evaluate() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reference/language-and-formats.md");
    let text = std::fs::read_to_string(path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let mut failures = Vec::new();
    let mut i = 0;
    let mut blocks = 0;
    while i < lines.len() {
        let fence = lines[i].trim_end();
        if fence == "```text" || fence == "```marmor" {
            let start = i + 1;
            let mut end = start;
            while end < lines.len() && lines[end].trim_end() != "```" {
                end += 1;
            }
            let prev = lines[..i].iter().rev().find(|l| !l.trim().is_empty()).copied().unwrap_or("");
            if !prev.contains("<!-- fragment") {
                blocks += 1;
                let src = lines[start..end].join("\n");
                if let Err(e) = eval_fresh(&src) {
                    failures.push(format!("block at line {}: {e}", i + 1));
                }
            }
            i = end + 1;
            continue;
        }
        i += 1;
    }
    assert!(blocks >= 20, "only {blocks} example blocks found");
    assert!(failures.is_empty(), "examples in language-and-formats.md that no longer run:\n{}", failures.join("\n"));
}

/// Inline examples in the spec topics that use names defined elsewhere (explicit fragments).
const TOPIC_FRAGMENTS: &[&str] = &[
    "fixed = bent |",
    "lean = col |",
    "boss = cyl(0.3,0.2,z0=1.1) | shrinkwrap(ball,",
    "boss = cyl(0.3, 0.5, z0=0.05) | weld(plate,",
    "hull = loft(...)",
    "part = expr |",
    "wheel = expr |",
    "scope = expr |",
    "_bar = ...",
    "px = origin_px",
    "py = origin_px",
    "x = (1035 - px)",
    "body = half |",
    "offset = step + relative",
    "plate = plate |",
];

#[test]
fn spec_topic_examples_evaluate() {
    let mut failures = Vec::new();
    let mut n = 0;
    for t in SPEC_TOPICS {
        let text = spec_topic(t).unwrap();
        for (k, span) in text.split('`').enumerate() {
            if k % 2 == 0 {
                continue;
            }
            let Some((lhs, rhs)) = span.split_once(" = ") else { continue };
            if !lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || lhs.is_empty() || rhs.trim().is_empty() {
                continue;
            }
            if TOPIC_FRAGMENTS.iter().any(|f| span.starts_with(f)) {
                continue;
            }
            n += 1;
            if let Err(e) = eval_fresh(span) {
                failures.push(format!("topic {t}: `{span}`: {e}"));
            }
        }
    }
    assert!(n >= 20, "only {n} inline examples found");
    assert!(failures.is_empty(), "spec topic examples that no longer run:\n{}", failures.join("\n"));
}
