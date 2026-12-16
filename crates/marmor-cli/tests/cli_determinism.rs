//! The same script gives byte-identical exports in two separate `marmor` processes (each process
//! has its own hash seeds, so any hash order reaching the output shows up here).

use std::io::Write;
use std::process::{Command, Stdio};

const SCRIPTS: &[(&str, &str)] = &[
    ("thicken", "p = grid(2,2,8,8) | thicken(0.1)"),
    ("subsurf", "p = box(2,2,2) | crease(\"top_rim\", 0.5) | subsurf(2, limit_surface=true)"),
    ("boolean", "p = cyl(1.2, 0.15, segs=48) | cut(cyl(0.05, 1, segs=16), at=[(0.9*cos(2*pi*i/6), 0.9*sin(2*pi*i/6), 0) for i in range(6)]) | bevel(\"sharp and z>0\", 0.02, segs=2)"),
    ("imprint", "p = sphere(1, segs=32) | imprint([(-0.4,-0.3),(0.4,-0.3),(0.4,0.3),(-0.4,0.3)], dir=\"top\", tag=\"pn\") | inset(\"tag:pn\", 0.05, depth=-0.02)"),
    ("offset_round", "p = box(1,0.6,0.4) | offset(0.1)"),
    ("offset_miter", "p = cyl(0.5, 0.3, segs=6) | offset(0.1, join=\"miter\")"),
    ("offset_chamfer", "p = box(1,0.6,0.4) | offset(0.1, join=\"chamfer\")"),
    ("offset_concave", "p = box(1,1,0.4) | cut(box(0.4,0.4,1), at=(0.3,0.3,0)) | offset(0.08)"),
    ("multires", "p = sphere(1) | multires(2) | displace(0.1, \"marmor_noise\", scale=4)"),
    ("sculpt", "p = sphere(1) | sculpt([(0,0,1),(0.5,0,0.8)], brush=\"draw\", radius=0.4, strength=0.5)"),
    ("sculpt_dyntopo", "p = sphere(1) | sculpt([(0,0,1),(0.5,0,0.8)], brush=\"draw\", radius=0.4, strength=0.5, dyntopo=0.05)"),
    ("scatter", "_b = box(2,2,0.2)\np = _b | add(sphere(0.08, segs=8), at=scatter(_b, 20, mode=\"poisson\", seed=7))"),
    ("sdf_blend", "p = sdf(sphere(0.5)) | sdf_union(box(0.8,0.8,0.8) | move(0.4,0,0), blend=0.2) | to_mesh(voxel=0.04, threshold=0, adaptivity=0.5)"),
    ("quad_remesh", "p = box(2,2,1) | add(cyl(0.4,1), at=(0,0,0.5)) | remesh(mode=\"quad\", faces=600, preserve_sharp=true)"),
    ("dual_mesh", "p = sphere(1, segs=16) | dual_mesh()"),
];

fn export(dir: &std::path::Path, run: usize, name: &str, src: &str, ext: &str) -> Vec<u8> {
    // Same file name in a separate folder per run: an .obj names its .mtl library.
    let run_dir = dir.join(format!("run{run}"));
    std::fs::create_dir_all(&run_dir).expect("create run dir");
    let path = run_dir.join(format!("{name}.{ext}"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_marmor"))
        .args(["eval", "--out", path.to_str().expect("utf-8 temp path")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn marmor");
    child.stdin.as_mut().expect("piped stdin").write_all(src.as_bytes()).expect("write script");
    let out = child.wait_with_output().expect("wait for marmor");
    assert!(out.status.success(), "{name}.{ext}: {}", String::from_utf8_lossy(&out.stdout));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{name}.{ext}: {e}"))
}

#[test]
fn exports_are_byte_identical_across_processes() {
    let dir = std::env::temp_dir().join(format!("marmor_cli_determinism_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, src) in SCRIPTS {
        for ext in ["obj", "glb", "stl", "3mf"] {
            let a = export(&dir, 0, name, src, ext);
            let b = export(&dir, 1, name, src, ext);
            assert!(!a.is_empty(), "{name}.{ext} is empty");
            assert!(a == b, "{name}.{ext} differs between two runs of the same script");
            if ext == "obj" {
                // A part without a material writes no library.
                let ma = std::fs::read(dir.join(format!("run0/{name}.mtl"))).ok();
                let mb = std::fs::read(dir.join(format!("run1/{name}.mtl"))).ok();
                assert!(ma == mb, "{name}.mtl differs between two runs of the same script");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
