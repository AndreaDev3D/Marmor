use std::io::Write;
use std::process::{Command, Stdio};

fn run_marmor(args: &[&str], stdin_data: &str) -> (i32, String, String) {
    let bin = env!("CARGO_BIN_EXE_marmor");
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn marmor binary");
    // A command that is refused for its arguments may end before it has read its input.
    let written = child.stdin.as_mut().expect("stdin piped").write_all(stdin_data.as_bytes());
    assert!(written.as_ref().map_or_else(|e| e.kind() == std::io::ErrorKind::BrokenPipe, |()| true), "write stdin to marmor: {written:?}");
    let out = child.wait_with_output().expect("wait for marmor process");
    let code = out.status.code().unwrap_or(-1);
    (
        code,
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn issue_84_strict_invariant_failure_exits_with_code_3() {
    // 1. Self-intersecting torus in --strict mode exits 3
    // (The old 32 x 16 resolution, given explicitly, so the scene's self-intersection check is
    // what refuses it; the torus itself also refuses a minor radius >= the major radius under
    // strict at every resolution, see marmor-lang's self_crossing_primitives_lang.)
    let (code, _, stderr) = run_marmor(&["eval", "--strict", "-"], "a = torus(0.5, 1, 32, rings=16)\n");
    assert_eq!(code, 3, "expected exit code 3 for strict self-intersection, stderr={stderr}");
    assert!(stderr.contains("invariant violation"), "stderr={stderr}");

    // 2. Overlapping multi-shell array in --strict mode exits 3
    let (code2, _, stderr2) = run_marmor(
        &["eval", "--strict", "-"],
        "a = box(1, 1, 1) | array(2, step=(0.5, 0, 0), union=false)\n",
    );
    assert_eq!(code2, 3, "expected exit code 3 for overlapping shells, stderr={stderr2}");

    // 3. JSON mode still exits 3 on strict invariant failure
    let (code3, stdout3, _) = run_marmor(&["eval", "--strict", "--json", "-"], "a = torus(0.5, 1, 32, rings=16)\n");
    assert_eq!(code3, 3, "expected exit code 3 in --json mode, stdout={stdout3}");
    assert!(stdout3.contains("\"ok\":false"), "stdout={stdout3}");

    // 4. Syntax/script error still exits 1
    let (code_syn, _, _) = run_marmor(&["eval", "--strict", "-"], "a = box(1,\n");
    assert_eq!(code_syn, 1, "syntax error must still exit 1");

    // 5. Unknown flag still exits 2
    let (code_flag, _, _) = run_marmor(&["eval", "--bogus-flag"], "a = box(1,1,1)\n");
    assert_eq!(code_flag, 2, "unknown flag must still exit 2");

    // 6. Valid solid exits 0
    let (code_ok, stdout_ok, _) = run_marmor(&["eval", "--strict", "-"], "a = box(1,1,1)\n");
    assert_eq!(code_ok, 0);
    assert!(stdout_ok.contains("WT=ok"));
}

#[test]
fn eval_writes_every_out_and_single_output_commands_refuse_a_second() {
    let dir = std::env::temp_dir().join(format!("marmor_multi_out_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let (a, b) = (dir.join("a.3mf"), dir.join("b.step"));
    let (sa, sb) = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned());
    let (code, _, stderr) = run_marmor(&["eval", "--out", &sa, "-o", &sb, "-"], "a = box(1,1,1)\n");
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(a.metadata().is_ok_and(|m| m.len() > 0), "first --out written");
    assert!(b.metadata().is_ok_and(|m| m.len() > 0), "second --out written");
    let (code, _, stderr) = run_marmor(&["eval", "--out", &sa, "--out", &sa, "-"], "a = box(1,1,1)\n");
    assert_eq!(code, 2, "the same path twice is refused");
    assert!(stderr.contains("given twice"), "stderr={stderr}");
    let png = dir.join("p.png").to_string_lossy().into_owned();
    let png2 = dir.join("q.png").to_string_lossy().into_owned();
    let (code, _, stderr) = run_marmor(&["render", "--out", &png, "--out", &png2, "-"], "a = box(1,1,1)\n");
    assert_eq!(code, 2, "render writes one file");
    assert!(stderr.contains("writes one file"), "stderr={stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_model_file_is_looked_at_like_a_script() {
    let dir = std::env::temp_dir().join(format!("marmor_model_file_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let (glb, png) = (dir.join("two.glb"), dir.join("two.png"));
    let (g, p) = (glb.to_str().expect("a path"), png.to_str().expect("a path"));
    // Two boxes that meet at an edge: fine as two parts, not as one watertight solid.
    let (code, _, e) = run_marmor(&["eval", "--scene", "--out", g, "-"], "a = box(1, 1, 1)\nb = box(1, 1, 1, at=(1, 1, 0))\n");
    assert_eq!(code, 0, "{e}");
    let (code, _, e) = run_marmor(&["render", g, "--out", p, "--size", "64"], "");
    assert_eq!(code, 0, "{e}");
    assert!(std::fs::metadata(&png).is_ok_and(|m| m.len() > 100));
    // Its parts keep their names, and no dialect matters.
    let (code, out, e) = run_marmor(&["lint", g], "");
    assert!(code == 0 && out.contains("a<->b"), "{out}{e}");
    let (code, out, e) = run_marmor(&["eval", "--dialect", "compact", g], "");
    assert!(code == 0 && out.contains("- a:") && out.contains("- b:"), "{out}{e}");
    // An open box: looked at as it is, refused with --strict.
    let open = dir.join("open.obj");
    std::fs::write(&open, "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nf 4 3 2 1\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n").expect("a file");
    let o = open.to_str().expect("a path");
    let (code, out, e) = run_marmor(&["eval", o], "");
    assert!(code == 0 && format!("{out}{e}").contains("WT=BAD"), "{out}{e}");
    let (code, _, e) = run_marmor(&["eval", "--strict", o], "");
    assert_eq!(code, 3, "{e}");
    std::fs::remove_dir_all(&dir).expect("the folder goes");
}

#[test]
fn a_gltf_in_place_of_a_script_is_named_and_not_parsed() {
    let file = std::env::temp_dir().join(format!("marmor_cli_{}.gltf", std::process::id()));
    std::fs::write(&file, "{\"asset\": {\"version\": \"2.0\"}}").expect("write the .gltf");
    let path = file.to_str().expect("a path");
    for args in [vec!["eval", path], vec!["lint", path], vec!["render", path, "--out", "never.png"]] {
        let (code, _, err) = run_marmor(&args, "");
        assert!(code != 0 && err.contains("missing meshes") && !err.contains("unexpected character"), "{args:?}: {err}");
    }
    let _ = std::fs::remove_file(&file);
}

#[test]
fn every_command_answers_help() {
    // Agents ask `marmor eval --help` first; "unknown flag '--help'" cost them a turn.
    for args in [&["--help"][..], &["eval", "--help"], &["render", "-h"], &["spec", "--help"], &["skills", "--help"], &["inspect", "--help"]] {
        let (code, stdout, stderr) = run_marmor(args, "");
        assert_eq!(code, 0, "{args:?}: {stderr}");
        assert!(stdout.contains("USAGE:"), "{args:?}: {stdout}");
    }
}

#[test]
fn render_answers_with_the_picture_and_what_is_wrong() {
    let png = std::env::temp_dir().join(format!("marmor-short-report-{}.png", std::process::id()));
    let to = png.to_str().expect("a path in UTF-8");
    let two = "a = box(1,1,1)\nb = box(1,1,1, at=(3,0,0))\nsection(a, 0)\n";
    let (code, out, err) = run_marmor(&["render", "--scene", "--size", "64", "--out", to, "-"], two);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("OK ") && out.contains("parts=2") && out.contains("query: section(a"), "{out}");
    assert!(!out.contains("- a: ") && !out.contains("tags: ") && !out.contains("diff: "), "{out}");
    // What is wrong is told.
    let (_, out, _) = run_marmor(&["render", "--no-strict", "--size", "64", "--out", to, "-"], "a = box(1,1,1) | delete(faces=top) | mat(\"x\", color=(1,0,0))\n");
    assert!(out.contains("open surface"), "{out}");
    let (_, out, _) = run_marmor(&["eval", "--scene", "-"], two);
    assert!(out.contains("- a: ") && out.contains("tags: "), "{out}");
    std::fs::remove_file(&png).ok();
}

#[test]
fn several_cameras_give_one_sheet() {
    let dir = std::env::temp_dir().join(format!("marmor_cameras_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("folder");
    let size = |name: &str, more: &[&str]| {
        let out = dir.join(name);
        let mut args = vec!["render", "-", "--scene", "--size", "64x48", "--mode", "shaded", "--out", out.to_str().expect("path"), "--eye", "3,-3,2", "--look", "0,0,0"];
        args.extend(more);
        let (code, o, e) = run_marmor(&args, "b = box(1,1,1) | mat(\"steel\")\n");
        assert_eq!(code, 0, "{o}{e}");
        let png = std::fs::read(&out).expect("picture");
        let at = |i: usize| u32::from_be_bytes([png[i], png[i + 1], png[i + 2], png[i + 3]]);
        (at(16), at(20))
    };
    assert_eq!(size("one.png", &[]), (64, 48));
    let two = size("two.png", &["--eye", "-3,-3,1"]);
    assert!(two.0 >= 128 && two.1 >= 48, "two pictures side by side: {two:?}");
    std::fs::remove_dir_all(&dir).ok();
}
