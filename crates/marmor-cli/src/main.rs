//! marmor: Unix-composable headless 3D modeling CLI for AI agents.
//!
//! Usage:
//!   marmor eval [--dialect pipe|compact] [--unit m|cm|mm|um|in|ft] [--strict|--no-strict] [--no-fs] [--allow-import-dir DIR] [--json] [--scene] [--out FILE] [--render PNG] [--draw SVG] [file|-]
//!   marmor render [--scene] [--no-fs] [--allow-import-dir DIR] [--size 512] [--view quad|front|back|right|left|top|iso] --out preview.png [file|-]
//!   marmor render ... --view back --center X,Y,Z --scale PX_PER_UNIT --size WxH [--mode mask] [--bg transparent] --out view.png
//!   marmor fit --ref calibration.json [--tol PX] [--out fit.png] [--json] [--validate] [file|-]
//!   marmor draw [--scene] [--no-fs] [--allow-import-dir DIR] --out blueprint.svg [file|-]
//!   marmor inspect [--unit m|cm|mm|um|in|ft] [--yup|--no-yup] [--json] <file.(glb|obj|stl)>
//!   marmor spec [--dialect pipe|compact] [--topic TOPIC] [--gbnf]
//!   marmor skills [NAME] | marmor skills --install [DIR]
//!   marmor version | --version | -V

use marmor_core::{timing, LintOptions, MeshInvariants, Scene, Unit};
use marmor_lang::{
    eval_script, is_invariant_violation_err, spec_topic, Dialect, SPEC_COMPACT, SPEC_PIPE,
    SPEC_PIPE_GBNF,
};
use std::io::{self, Read};
use std::path::PathBuf;
use std::process;

mod skills;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn print_help() {
    println!(
        "marmor {VERSION} — pure-Rust headless 3D polyhedral modeling engine for AI agents\n\
         \n\
         USAGE:\n\
           marmor eval [--scene] [--out FILE] [--render PNG] [--view VIEW] [--size 512] [--draw SVG] [--unit UNIT] [--strict|--no-strict] [--no-fs] [--allow-import-dir DIR] [--critique] [--draft] [--timings] [--no-cache] [--raw-box] [--json] [--dialect pipe|compact] [file|-]\n\
           marmor lint [--unit UNIT] [--strict|--no-strict] [--no-fs] [--allow-import-dir DIR] [--raw-box] [--json] [--dialect pipe|compact] [file|-]\n\
           marmor render [--scene] [--no-fs] [--allow-import-dir DIR] [--size 512] [--view quad|front|back|right|left|top|iso] --out preview.png [file|-]\n\
           marmor render ... --view VIEW --scale PX_PER_UNIT --size WxH [--center X,Y,Z | --origin-px PX,PY] [--right AX --up AX] [--mode shaded|mask] [--bg studio|white|transparent] --out view.png\n\
           marmor render ... --eye X,Y,Z --look X,Y,Z [--fov 60] [--eye ... --look ...] --size WxH [--mode blur] --out view.png\n\
           marmor fit --ref calibration.json [--tol PX] [--parts a,b] [--out fit.png] [--overlay-scale 2] [--no-overlay] [--json] [--validate] [file|-]\n\
           marmor draw [--scene] [--no-fs] [--allow-import-dir DIR] --out blueprint.svg [file|-]\n\
           marmor render | eval | draw | lint ... model.(glb|obj|stl)   a finished model instead of a script\n\
           marmor inspect [--unit m|cm|mm|um|in|ft] [--yup|--no-yup] [--json] <file.(glb|obj|stl)>\n\
           marmor spec [--dialect pipe|compact] [--topic bevel|deform|curves|uv|remesh|scene|surface|fit|edit|modifiers|topo|procedural|sculpt|attributes|materials|painting|baking|tiling|materials_list] [--gbnf]\n\
           marmor skills [NAME] | marmor skills --install [DIR]   guides for AI agents: list, print, install\n\
           marmor cache [--clear]                   finished bakes kept for the next run: size, delete\n\
           marmor version | --version | -V\n\
           marmor --help\n\
         \n\
         KEY OPTIONS:\n\
           --scene               Export/render/draw ALL named parts together\n\
                                 (default without --scene exports ONLY the last-modified part)\n\
           --out, -o FILE        Export mesh (.glb, .gltf, .usdz, .usda, .obj, .stl, .3mf, .step, .blend); eval takes it\n\
                                 several times (one file each: --out a.3mf --out b.step)\n\
           --render PNG          Render studio preview PNG (combine with --scene for full assembly)\n\
           --view VIEW           Preview angle: quad|front|back|right|left|top|iso (default: quad); overlays follow\n\
                                 with +: iso+wire (mesh lines), +tris (triangles), +clay (no materials),\n\
                                 +density or +density=512 (texture pixels per metre),\n\
                                 +rig (bones, joint axes and sockets with their names)\n\
                                 iso+photo = path-traced photograph (seconds); +photo=256 finer,\n\
                                 +light=studio|soft|dark|sun|sunset|overcast, +exposure=0.5 (stops)\n\
                                 @ shows a clip: iso@open:0.8 (at 0.8 s), iso@open (four moments);\n\
                                 a .gif shows it moving, or without @ the model turning round\n\
           --size PX             Preview PNG size in pixels (default: 512)\n\
           --scale PX_PER_UNIT   Measured, pixel-registered ortho camera (render / eval --render): needs --view\n\
                                 front|back|right|left|top|bottom (or --right/--up axes) and --size WxH;\n\
                                 --center X,Y,Z = model point at the image centre (or --origin-px of the model origin)\n\
           --eye X,Y,Z           Stand there and look at --look X,Y,Z, as in a first-person game; --fov 60 is the\n\
                                 angle from top to bottom; --mode blur shows where images are magnified.\n\
                                 Each further --eye is one more picture on the same sheet\n\
           --mode mask           Flat silhouette instead of studio shading;  --bg transparent: alpha background\n\
           --ref JSON            (fit) Reference calibration: per view image, crop, origin_px, px_per_unit, right/up\n\
                                 axes, traced outline/outline_px polylines or a mask image (see marmor spec --topic fit)\n\
           --tol PX              (fit) Bilateral profile tolerance in reference px (default: calibration tol_px, 2)\n\
           --draw SVG            Emit 3-view orthographic blueprint SVG (combine with --scene for full assembly)\n\
           --unit, -u UNIT       Model unit: m|cm|mm|um|in|ft (default: m)\n\
           --strict/--no-strict  Enforce watertight manifold geometry (default: --strict; a finished model: --no-strict)\n\
           --draft               Trial build: textures of 512 px where the UV islands fit, quick shadows; for looking, not for delivery\n\
           --no-cache            Bake again, even if the same bake was kept from an earlier run\n\
           --timings             Print where the time went: slowest statements, operations and bake stages (stderr)\n\
           --critique            Run deterministic craftsmanship lint & assembly contact checks\n\
           --json                Emit machine-readable JSON observation to stdout\n\
         \n\
         EXAMPLES:\n\
           marmor eval --scene --out scene.glb --render preview.png scene.marmor\n\
           marmor spec --topic deform     # also: bevel, curves, uv, remesh, scene, surface, fit, edit, modifiers, topo, procedural, sculpt, attributes, materials, painting, baking, tiling, materials_list\n\
           marmor fit --ref ref.json --out fit.png --tol 2 model.marmor\n\
         \n\
         EXIT CODES:\n\
           0  Success\n\
           1  Script, I/O, or export error\n\
           2  Invalid CLI usage or flag\n\
           3  Strict manifold/invariant check failed\n\
           4  Reference fit outside tolerance (marmor fit)"
    );
}

fn main() {
    marmor_core::power::full_speed();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "help" || args.iter().any(|a| a == "-h" || a == "--help") {
        print_help();
        return;
    }

    let kept = marmor_core::cache::usual_folder();
    match args[0].as_str() {
        "version" | "--version" | "-V" => {
            println!("marmor {VERSION}");
            return;
        }
        "cache" => {
            let Some(dir) = kept else {
                println!("no bakes are kept: MARMOR_CACHE is off, or there is no cache folder");
                return;
            };
            let mb = |bytes: u64| bytes as f64 / 1e6;
            match args.get(1).map(String::as_str) {
                None => {
                    let (n, bytes) = marmor_core::cache::size(&dir);
                    println!("{n} result(s), {:.1} MB, in {}", mb(bytes), dir.display());
                }
                Some("--clear" | "clear") => {
                    let (n, bytes) = marmor_core::cache::clear(&dir);
                    println!("deleted {n} result(s), {:.1} MB, in {}", mb(bytes), dir.display());
                }
                Some(other) => {
                    eprintln!("ERR: unknown option '{other}' (usage: marmor cache [--clear])");
                    process::exit(2);
                }
            }
            return;
        }
        "skills" | "skill" => {
            match skills::run(&args[1..]) {
                Ok(text) => println!("{text}"),
                Err((code, e)) => {
                    eprintln!("ERR: {e}");
                    process::exit(code);
                }
            }
            return;
        }
        "spec" => {
            let mut dialect = Dialect::Pipe;
            let mut gbnf = false;
            let mut topic: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--dialect" | "-d" => {
                        if i + 1 >= args.len() {
                            eprintln!("ERR: --dialect requires value (pipe|compact)");
                            process::exit(2);
                        }
                        dialect = Dialect::parse_name(&args[i + 1]).unwrap_or_else(|e| {
                            eprintln!("ERR: {e}");
                            process::exit(2);
                        });
                        i += 2;
                    }
                    "--topic" | "-t" => {
                        if i + 1 >= args.len() {
                            eprintln!("ERR: --topic requires value (bevel|deform|curves|uv|remesh|scene|surface|fit|edit|modifiers|topo|procedural|sculpt|attributes|materials|painting|baking|tiling|materials_list)");
                            process::exit(2);
                        }
                        topic = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--gbnf" => {
                        gbnf = true;
                        i += 1;
                    }
                    arg if arg.starts_with('-') => {
                        eprintln!("ERR: unknown flag '{arg}' for `marmor spec`. Run `marmor --help`.");
                        process::exit(2);
                    }
                    arg if topic.is_none() => {
                        topic = Some(arg.to_string());
                        i += 1;
                    }
                    arg => {
                        eprintln!("ERR: unexpected argument '{arg}' for `marmor spec`. Run `marmor --help`.");
                        process::exit(2);
                    }
                }
            }
            if let Some(t) = topic {
                match spec_topic(&t) {
                    Ok(s) => println!("{s}"),
                    Err(e) => {
                        eprintln!("ERR: {e}");
                        process::exit(2);
                    }
                }
            } else if gbnf {
                println!("{SPEC_PIPE_GBNF}");
            } else {
                println!(
                    "{}",
                    match dialect {
                        Dialect::Pipe => SPEC_PIPE,
                        Dialect::Compact => SPEC_COMPACT,
                    }
                );
            }
            return;
        }
        "inspect" => {
            let mut unit = Unit::default();
            let mut as_json = false;
            let mut yup: Option<bool> = None;
            let mut mesh_file: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--unit" | "-u" => {
                        if i + 1 >= args.len() {
                            eprintln!("ERR: --unit requires value (m|cm|mm|um|in|ft)");
                            process::exit(2);
                        }
                        unit = Unit::parse(&args[i + 1]).unwrap_or_else(|e| {
                            eprintln!("ERR: {e}");
                            process::exit(2);
                        });
                        i += 2;
                    }
                    "--json" => {
                        as_json = true;
                        i += 1;
                    }
                    "--yup" => {
                        yup = Some(true);
                        i += 1;
                    }
                    "--no-yup" => {
                        yup = Some(false);
                        i += 1;
                    }
                    arg if arg.starts_with('-') => {
                        eprintln!("ERR: unknown flag '{arg}' for `marmor inspect`. Run `marmor --help`.");
                        process::exit(2);
                    }
                    arg if mesh_file.is_none() => {
                        mesh_file = Some(arg.to_string());
                        i += 1;
                    }
                    arg => {
                        eprintln!("ERR: unexpected extra argument '{arg}' for `marmor inspect`");
                        process::exit(2);
                    }
                }
            }
            let Some(path_str) = mesh_file else {
                eprintln!("ERR: `marmor inspect` requires a mesh file (.glb, .obj, or .stl)");
                process::exit(2);
            };
            let path = PathBuf::from(&path_str);
            let t0 = std::time::Instant::now();
            match marmor_core::import::import_mesh_with_opts(&path, yup) {
                Ok(mesh) => {
                    let inv = MeshInvariants::compute(&mesh);
                    let feats = marmor_core::features::extract_features(&mesh);
                    let ms = t0.elapsed().as_secs_f64() * 1000.0;
                    let name = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("mesh");
                    let text = format!(
                        "OK [{ms:.2}ms]\n{}\n{}",
                        inv.summary_line(name),
                        feats.summary(name, unit)
                    );
                    if as_json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "ok": true,
                                "elapsed_ms": ms,
                                "part": name,
                                "unit": unit.symbol(),
                                "invariants": inv,
                                "features": feats,
                                "text": text,
                            })
                        );
                    } else {
                        println!("{text}");
                    }
                }
                Err(e) => {
                    if as_json {
                        println!("{}", serde_json::json!({ "ok": false, "error": e }));
                    } else {
                        eprintln!("ERR: {e}");
                    }
                    process::exit(1);
                }
            }
            return;
        }
        "eval" | "lint" | "render" | "draw" | "fit" => {}
        other => {
            eprintln!("ERR: unknown subcommand '{other}'. Run `marmor --help`.");
            process::exit(2);
        }
    }

    let is_lint_cmd = args[0] == "lint";
    let is_render_cmd = args[0] == "render";
    let is_draw_cmd = args[0] == "draw";
    let mut dialect = Dialect::Pipe;
    let mut unit: Option<Unit> = None;
    let mut strict: Option<bool> = None;
    let mut allow_fs_import = true;
    let mut fs_import_root: Option<PathBuf> = None;
    let mut critique = is_lint_cmd;
    let mut timings = false;
    let mut draft = false;
    let mut no_cache = false;
    let mut include_raw_box = false;
    let mut as_json = false;
    let mut export_scene = false;
    // `eval` takes `--out` several times (one export per path, like MCP's `out: [...]`).
    let mut out_paths: Vec<PathBuf> = Vec::new();
    let mut render_path: Option<PathBuf> = None;
    let mut draw_path: Option<PathBuf> = None;
    let mut render_size: usize = 512;
    let mut render_size_raw: Option<String> = None;
    let mut render_view: String = "quad".into();
    let mut view_given = false;
    let mut in_file: Option<String> = None;
    // measured camera (`--scale` switches render to a pixel-registered orthographic camera)
    let mut cam_json = serde_json::Map::new();
    // reference fit
    let is_fit_cmd = args[0] == "fit";
    let mut ref_path: Option<PathBuf> = None;
    let mut fit_tol: Option<f64> = None;
    let mut fit_overlay = true;
    let mut fit_overlay_scale: usize = 2;
    let mut fit_validate_only = false;
    let mut fit_parts: Option<Vec<String>> = None;

    let need = |i: usize, what: &str| {
        if i + 1 >= args.len() {
            eprintln!("ERR: {} requires {what}", args[i]);
            process::exit(2);
        }
    };
    let nums = |s: &str, n: usize, flag: &str| -> Vec<f64> {
        let v: Vec<f64> = s
            .split([',', 'x', 'X'])
            .map(|t| t.trim().parse::<f64>())
            .collect::<Result<_, _>>()
            .unwrap_or_default();
        if v.len() != n || v.iter().any(|f| !f.is_finite()) {
            eprintln!("ERR: invalid {flag} '{s}': expected {n} comma-separated numbers");
            process::exit(2);
        }
        v
    };

    let mut shots: Vec<serde_json::Map<String, serde_json::Value>> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--center" | "--centre" => {
                need(i, "X,Y,Z (model units)");
                cam_json.insert("center".into(), serde_json::json!(nums(&args[i + 1], 3, "--center")));
                i += 2;
            }
            "--origin-px" => {
                need(i, "PX,PY (image px of the model origin)");
                cam_json.insert("origin_px".into(), serde_json::json!(nums(&args[i + 1], 2, "--origin-px")));
                i += 2;
            }
            "--scale" => {
                need(i, "pixels per model unit (S or SX,SY)");
                let s = &args[i + 1];
                let v = if s.contains(',') { serde_json::json!(nums(s, 2, "--scale")) } else { serde_json::json!(nums(s, 1, "--scale")[0]) };
                cam_json.insert("scale".into(), v);
                i += 2;
            }
            "--right" | "--up" => {
                need(i, "an axis (+x|-x|+y|-y|+z|-z)");
                cam_json.insert(args[i].trim_start_matches('-').into(), serde_json::json!(args[i + 1]));
                i += 2;
            }
            "--eye" | "--look" => {
                need(i, "X,Y,Z (model units)");
                // One more --eye is one more picture; what is not said again stays as it was.
                if args[i] == "--eye" && cam_json.contains_key("eye") {
                    shots.push(["eye", "look", "fov"].iter().filter_map(|k| Some((k.to_string(), cam_json.get(*k)?.clone()))).collect());
                }
                cam_json.insert(args[i].trim_start_matches('-').into(), serde_json::json!(nums(&args[i + 1], 3, &args[i])));
                i += 2;
            }
            "--fov" => {
                need(i, "degrees from the top to the bottom of the picture");
                cam_json.insert("fov".into(), serde_json::json!(nums(&args[i + 1], 1, "--fov")[0]));
                i += 2;
            }
            "--fstop" => {
                need(i, "the lens opening of a photo, for example 2.8 (smaller = less in focus)");
                cam_json.insert("fstop".into(), serde_json::json!(nums(&args[i + 1], 1, "--fstop")[0]));
                i += 2;
            }
            "--mode" => {
                need(i, "shaded|mask|photo|wire|tris|clay|density=PX_PER_METRE");
                cam_json.insert("mode".into(), serde_json::json!(args[i + 1]));
                i += 2;
            }
            "--bg" | "--background" => {
                need(i, "studio|white|transparent");
                cam_json.insert("background".into(), serde_json::json!(args[i + 1]));
                i += 2;
            }
            "--transparent" => {
                cam_json.insert("background".into(), serde_json::json!("transparent"));
                i += 1;
            }
            "--ref" if is_fit_cmd => {
                need(i, "a reference calibration JSON path");
                ref_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--tol" if is_fit_cmd => {
                need(i, "a tolerance in reference-image px");
                fit_tol = Some(args[i + 1].parse::<f64>().ok().filter(|t| t.is_finite() && *t >= 0.0).unwrap_or_else(|| {
                    eprintln!("ERR: invalid --tol '{}': expected a non-negative number of px", args[i + 1]);
                    process::exit(2);
                }));
                i += 2;
            }
            "--no-overlay" if is_fit_cmd => {
                fit_overlay = false;
                i += 1;
            }
            "--overlay-scale" if is_fit_cmd => {
                need(i, "an integer 1..8");
                fit_overlay_scale = args[i + 1].parse::<usize>().ok().filter(|s| (1..=8).contains(s)).unwrap_or_else(|| {
                    eprintln!("ERR: invalid --overlay-scale '{}': expected 1..8", args[i + 1]);
                    process::exit(2);
                });
                i += 2;
            }
            "--parts" if is_fit_cmd => {
                need(i, "comma-separated part names");
                fit_parts = Some(args[i + 1].split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect());
                i += 2;
            }
            "--validate" if is_fit_cmd => {
                fit_validate_only = true;
                i += 1;
            }
            "--dialect" | "-d" => {
                if i + 1 >= args.len() {
                    eprintln!("ERR: --dialect requires value (pipe|compact)");
                    process::exit(2);
                }
                dialect = Dialect::parse_name(&args[i + 1]).unwrap_or_else(|e| {
                    eprintln!("ERR: {e}");
                    process::exit(2);
                });
                i += 2;
            }
            "--unit" | "-u" => {
                if i + 1 >= args.len() {
                    eprintln!("ERR: --unit requires value (m|cm|mm|um|in|ft)");
                    process::exit(2);
                }
                unit = Some(Unit::parse(&args[i + 1]).unwrap_or_else(|e| {
                    eprintln!("ERR: {e}");
                    process::exit(2);
                }));
                i += 2;
            }
            "--out" | "-o" => {
                if i + 1 >= args.len() {
                    eprintln!("ERR: --out requires path");
                    process::exit(2);
                }
                if is_render_cmd || is_fit_cmd || is_draw_cmd {
                    let slot = if is_draw_cmd { &mut draw_path } else { &mut render_path };
                    if let Some(prev) = slot.as_ref() {
                        eprintln!(
                            "ERR: `marmor {}` writes one file; --out given twice ('{}' and '{}'). Use `marmor eval --out a --out b` for several exports",
                            args[0],
                            prev.display(),
                            args[i + 1]
                        );
                        process::exit(2);
                    }
                    *slot = Some(PathBuf::from(&args[i + 1]));
                } else {
                    let p = PathBuf::from(&args[i + 1]);
                    if out_paths.contains(&p) {
                        eprintln!("ERR: --out '{}' given twice", p.display());
                        process::exit(2);
                    }
                    out_paths.push(p);
                }
                i += 2;
            }
            "--render" => {
                if i + 1 >= args.len() {
                    eprintln!("ERR: --render requires PNG path");
                    process::exit(2);
                }
                render_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--draw" => {
                if i + 1 >= args.len() {
                    eprintln!("ERR: --draw requires SVG path");
                    process::exit(2);
                }
                draw_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--size" => {
                if i + 1 >= args.len() {
                    eprintln!("ERR: --size requires pixel integer");
                    process::exit(2);
                }
                render_size_raw = Some(args[i + 1].clone());
                if !args[i + 1].contains(['x', 'X', ',']) {
                    render_size = args[i + 1].parse().unwrap_or_else(|_| {
                        eprintln!("ERR: invalid --size '{}': expected positive integer (or WxH with --scale)", args[i + 1]);
                        process::exit(2);
                    });
                }
                i += 2;
            }
            "--view" => {
                if i + 1 >= args.len() {
                    eprintln!("ERR: --view requires value (quad|front|back|right|left|top|bottom|iso)");
                    process::exit(2);
                }
                render_view = args[i + 1].clone();
                view_given = true;
                i += 2;
            }
            "--strict" => {
                strict = Some(true);
                i += 1;
            }
            "--no-strict" => {
                strict = Some(false);
                i += 1;
            }
            "--no-fs" => {
                allow_fs_import = false;
                i += 1;
            }
            "--allow-import-dir" | "--fs-root" => {
                if i + 1 >= args.len() {
                    eprintln!("ERR: {} requires a directory path", args[i]);
                    process::exit(2);
                }
                fs_import_root = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--draft" => {
                draft = true;
                i += 1;
            }
            "--no-cache" => {
                no_cache = true;
                i += 1;
            }
            "--timings" => {
                timings = true;
                i += 1;
            }
            "--critique" => {
                critique = true;
                i += 1;
            }
            "--raw-box" => {
                include_raw_box = true;
                i += 1;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            "--scene" => {
                export_scene = true;
                i += 1;
            }
            arg if arg.starts_with('-') && arg != "-" => {
                eprintln!("ERR: unknown flag '{arg}'. Run `marmor --help`.");
                process::exit(2);
            }
            arg => {
                if in_file.is_some() {
                    eprintln!("ERR: unexpected extra input file '{arg}' (only one script file is accepted)");
                    process::exit(2);
                }
                in_file = Some(arg.to_string());
                i += 1;
            }
        }
    }

    let by_eye = cam_json.contains_key("eye") || cam_json.contains_key("look");
    // `--mode wire` on an ordinary preview is the same as `--view iso+wire`.
    if let (false, 1, Some(mode)) = (by_eye, cam_json.len(), cam_json.get("mode").and_then(|m| m.as_str()).filter(|m| !matches!(*m, "shaded" | "mask"))) {
        let (name, clip) = render_view.split_at(render_view.find('@').unwrap_or(render_view.len()));
        render_view = format!("{name}+{}{clip}", mode.trim_start_matches("shaded+"));
        cam_json.clear();
    }
    let film = render_path.as_ref().and_then(|p| p.extension()).is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    // The cameras before the last one: all their pictures go into one file.
    let mut earlier: Vec<marmor_core::render::MeasuredSpec> = Vec::new();
    let measured: Option<marmor_core::render::MeasuredSpec> = if cam_json.is_empty() {
        None
    } else {
        if !cam_json.contains_key("scale") && !by_eye {
            eprintln!("ERR: measured render flags (--center/--origin-px/--right/--up/--mode mask/--bg) need --scale PX_PER_UNIT");
            process::exit(2);
        }
        if !by_eye && !cam_json.contains_key("right") && !cam_json.contains_key("up") {
            if !view_given {
                eprintln!("ERR: measured render (--scale) needs --view front|back|right|left|top|bottom or --right/--up axes");
                process::exit(2);
            }
            cam_json.insert("view".into(), serde_json::json!(render_view.split(['+', '@']).next().unwrap_or("")));
        }
        if view_given {
            marmor_core::render::MeasuredSpec::take_view(&mut cam_json, &render_view);
        }
        if film {
            cam_json.insert("film".into(), serde_json::json!(true));
        }
        let Some(raw) = render_size_raw.as_deref() else {
            eprintln!("ERR: a render with --scale or --eye needs --size WxH (or N for square) in pixels");
            process::exit(2);
        };
        let wh = if raw.contains(['x', 'X', ',']) { nums(raw, 2, "--size") } else { vec![nums(raw, 1, "--size")[0]; 2] };
        cam_json.insert("size".into(), serde_json::json!(wh));
        if film && !shots.is_empty() {
            eprintln!("ERR: a film has one camera; give --eye once");
            process::exit(2);
        }
        let spec = |cam: serde_json::Map<String, serde_json::Value>| {
            marmor_core::render::MeasuredSpec::from_json(&serde_json::Value::Object(cam)).unwrap_or_else(|e| {
                eprintln!("ERR: {e}");
                process::exit(2);
            })
        };
        for s in std::mem::take(&mut shots) {
            let mut cam = cam_json.clone();
            cam.extend(s);
            earlier.push(spec(cam));
        }
        Some(spec(cam_json))
    };
    if measured.is_none() && render_size_raw.as_deref().is_some_and(|s| s.contains(['x', 'X', ','])) {
        eprintln!("ERR: --size WxH needs a measured camera (--scale); preview renders are square");
        process::exit(2);
    }

    let fit_cal: Option<(marmor_core::fit::RefCalibration, PathBuf)> = if is_fit_cmd {
        let Some(rp) = ref_path else {
            eprintln!("ERR: `marmor fit` requires `--ref calibration.json`");
            process::exit(2);
        };
        let text = std::fs::read_to_string(&rp).unwrap_or_else(|e| {
            eprintln!("ERR: cannot read '{}': {e}", rp.display());
            process::exit(1);
        });
        let mut cal = marmor_core::fit::RefCalibration::from_json(&text).unwrap_or_else(|e| {
            eprintln!("ERR: {e}");
            process::exit(2);
        });
        if let Some(p) = fit_parts.take() {
            cal.parts = Some(p);
        }
        let base = rp.parent().map(PathBuf::from).unwrap_or_default();
        if fit_validate_only {
            let load = |p: &str| -> Result<Vec<u8>, String> { std::fs::read(resolve_ref_path(&base, p)).map_err(|e| e.to_string()) };
            match marmor_core::fit::check_images(&cal, &load) {
                Ok(lines) => {
                    if as_json {
                        println!("{}", serde_json::json!({ "ok": true, "calibration": cal.to_value(), "images": lines }));
                    } else {
                        println!("OK {}", cal.echo_text());
                        for l in lines {
                            println!("  {l}");
                        }
                    }
                    return;
                }
                Err(e) => {
                    eprintln!("ERR: {e}");
                    process::exit(2);
                }
            }
        }
        Some((cal, base))
    } else {
        None
    };

    if is_render_cmd && render_path.is_none() {
        eprintln!("ERR: `marmor render` requires `--out preview.png`");
        process::exit(2);
    }
    if is_draw_cmd && draw_path.is_none() {
        eprintln!("ERR: `marmor draw` requires `--out blueprint.svg`");
        process::exit(2);
    }

    // A model instead of a script: to look at it, draw it or check it, also when parts of it touch.
    let model = in_file.as_deref().filter(|p| [".glb", ".gltf", ".obj", ".stl"].iter().any(|e| p.to_ascii_lowercase().ends_with(e)));
    let strict = strict.unwrap_or(model.is_none());
    let src = match in_file.as_deref() {
        None | Some("-") => {
            let mut buf = String::new();
            if let Err(e) = io::stdin().read_to_string(&mut buf) {
                eprintln!("ERR: stdin read failed: {e}");
                process::exit(1);
            }
            buf
        }
        Some(_) if model.is_some() => String::new(),
        Some(path) => match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("ERR: cannot read '{path}': {e}");
                process::exit(1);
            }
        },
    };

    let mut scene = Scene::new();
    scene.strict_manifold = strict;
    scene.draft = draft;
    if !no_cache && allow_fs_import {
        marmor_core::cache::open(kept);
    }
    scene.allow_fs_import = allow_fs_import;
    scene.fs_import_root = fs_import_root;
    if let Some(u) = unit {
        scene.unit = u;
    }

    if timings {
        timing::start();
    }
    let result = match model {
        Some(path) => marmor_lang::open_model(&mut scene, path),
        None => eval_script(&mut scene, dialect, &src),
    };
    // All of a model is looked at, not its last part.
    let export_scene = export_scene || model.is_some() && scene.part_names().len() > 1;
    // A script that failed late is worth measuring too.
    let show = || timing::report(14).iter().for_each(|t| eprintln!("{t}"));
    if result.is_err() {
        show();
    }
    match result {
        Ok(obs) => {
            let total_objs = scene.part_names().len() + scene.total_instance_count();
            let wrote_any = !is_fit_cmd && (!out_paths.is_empty() || render_path.is_some() || draw_path.is_some());
            if !export_scene && wrote_any && total_objs > 1 {
                let last = scene.last_part_name().unwrap_or("last");
                eprintln!(
                    "NOTE: scene has {total_objs} objects, but exported/rendered only the last part ('{last}') because --scene was not set. Pass --scene to export/render all {total_objs} objects together."
                );
            }
            for out in &out_paths {
                let _timed = timing::scope(timing::Kind::Statement, || format!("write {}", out.display()));
                if export_scene {
                    if let Err(e) = scene.export_scene_path(out) {
                        eprintln!("ERR: scene export failed: {e}");
                        process::exit(1);
                    }
                } else if let Err(e) = scene.export(out, None) {
                    eprintln!("ERR: export failed: {e}");
                    process::exit(1);
                }
            }
            if let Some((cal, base)) = &fit_cal {
                let load = |p: &str| -> Result<Vec<u8>, String> {
                    std::fs::read(resolve_ref_path(base, p)).map_err(|e| e.to_string())
                };
                let opts = marmor_core::fit::FitOptions {
                    tol_px: fit_tol,
                    overlay: fit_overlay && render_path.is_some(),
                    overlay_scale: fit_overlay_scale,
                    ..Default::default()
                };
                let out = match scene.fit_reference(cal, &load, &opts) {
                    Ok(o) => o,
                    Err(e) => {
                        if as_json {
                            println!("{}", serde_json::json!({ "ok": false, "error": e.to_string() }));
                        } else {
                            eprintln!("ERR: fit failed: {e}");
                        }
                        process::exit(1);
                    }
                };
                if let (Some(png), Some(bytes)) = (&render_path, &out.overlay_png) {
                    if let Some(parent) = png.parent().filter(|d| !d.as_os_str().is_empty()) {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Err(e) = std::fs::write(png, bytes) {
                        eprintln!("ERR: cannot write '{}': {e}", png.display());
                        process::exit(1);
                    }
                }
                if as_json {
                    let mut v = serde_json::to_value(&out.report).expect("FitReport serialization is infallible");
                    if let (Some(obj), Some(png)) = (v.as_object_mut(), &render_path) {
                        obj.insert("overlay".into(), serde_json::json!(png.display().to_string()));
                    }
                    println!("{v}");
                } else {
                    println!("{}", cal.echo_text());
                    println!("{}", out.report.text);
                    if let Some(png) = &render_path {
                        println!("overlay: {}", png.display());
                    }
                }
                if !obs.ok && strict {
                    process::exit(3);
                }
                process::exit(if out.report.pass { 0 } else { 4 });
            }
            if let (Some(png), Some(spec)) = (&render_path, &measured) {
                let shoot = |s: &marmor_core::render::MeasuredSpec| scene.render_measured_bytes(None, export_scene, s).map_err(|e| e.to_string());
                let res = if earlier.is_empty() { shoot(spec) } else { earlier.iter().chain([spec]).map(shoot).collect::<Result<Vec<_>, _>>().and_then(|p| marmor_core::render::contact_sheet(&p)) }
                    .and_then(|b| std::fs::write(png, b).map_err(|e| e.to_string()));
                if let Err(e) = res {
                    eprintln!("ERR: render failed: {e}");
                    process::exit(1);
                }
                for s in earlier.iter().chain([spec]) {
                    eprintln!("NOTE: measured render {} -> {}", s.describe(), png.display());
                }
                if let Some(note) = scene.camera_note(spec) {
                    eprintln!("NOTE: {note}");
                }
            } else if let Some(ref png) = render_path {
                let _timed = timing::scope(timing::Kind::Statement, || format!("render {}", png.display()));
                let res = if export_scene {
                    scene.render_preview_scene_view(png, render_size, &render_view)
                } else {
                    scene.render_preview_view(png, None, render_size, &render_view)
                };
                if let Err(e) = res {
                    eprintln!("ERR: render failed: {e}");
                    process::exit(1);
                }
            }
            if let Some(ref svg) = draw_path {
                let res = if export_scene {
                    scene.export_blueprint_svg_scene(svg)
                } else {
                    scene.export_blueprint_svg(svg, None)
                };
                if let Err(e) = res {
                    eprintln!("ERR: draw failed: {e}");
                    process::exit(1);
                }
            }
            let lint_report = if critique {
                let opts = LintOptions {
                    include_raw_box,
                    ..Default::default()
                };
                Some(scene.lint(opts))
            } else {
                (export_scene && !as_json && !scene.draft).then(|| scene.lint_floating())
            };
            if is_lint_cmd {
                let rep = lint_report.expect("is_lint_cmd forces critique = true");
                if as_json {
                    println!(
                        "{}",
                        serde_json::to_string(&rep)
                            .expect("LintReport serialization is infallible")
                    );
                } else {
                    println!("{}", rep.full_text());
                }
            } else if as_json {
                if let Some(rep) = lint_report {
                    let mut val = serde_json::to_value(&obs)
                        .expect("Observation serialization is infallible");
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert(
                            "lint".into(),
                            serde_json::to_value(&rep)
                                .expect("LintReport serialization is infallible"),
                        );
                    }
                    println!("{}", val);
                } else {
                    println!(
                        "{}",
                        serde_json::to_string(&obs)
                            .expect("Observation serialization is infallible")
                    );
                }
            } else {
                // The picture is the answer of `render` and `draw`; `eval` lists the parts.
                let picture = (is_render_cmd || is_draw_cmd) && obs.ok;
                let told = |l: &&str| !picture || !["- ", "  tags: ", "  attrs: ", "diff: "].iter().any(|k| l.starts_with(k));
                println!("{}", obs.text.lines().filter(told).collect::<Vec<_>>().join("\n"));
                if let Some(rep) = lint_report {
                    if let Some(crit) = rep.critique_text() {
                        println!("{crit}");
                    }
                }
            }
            show();
            if strict && !obs.ok {
                process::exit(3);
            }
        }
        Err(e) => {
            if as_json {
                println!("{}", serde_json::json!({ "ok": false, "error": e }));
            } else {
                eprintln!("ERR: {e}");
            }
            if strict && is_invariant_violation_err(&e) {
                process::exit(3);
            }
            process::exit(1);
        }
    }
}

/// Resolve an image path named in a reference calibration against the calibration file's folder.
fn resolve_ref_path(base: &std::path::Path, p: &str) -> PathBuf {
    let path = PathBuf::from(p);
    if path.is_absolute() || base.as_os_str().is_empty() {
        path
    } else {
        base.join(path)
    }
}
