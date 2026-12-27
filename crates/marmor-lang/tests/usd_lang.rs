//! USD export: the layer's structure, its materials, levels of detail and bones, the package's
//! layout, and the same bytes every time.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(code: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, code).unwrap_or_else(|e| panic!("{e}\n{code}"));
    assert!(o.ok, "{}\n{code}", o.text);
    s
}

fn layer(s: &Scene) -> String {
    s.usd_files("textures").expect("a layer").layer
}

/// The text of a prim from its opening line to the brace that closes it.
fn prim<'a>(usd: &'a str, head: &str) -> &'a str {
    let start = usd.find(head).unwrap_or_else(|| panic!("no {head} in\n{}", usd.chars().take(3000).collect::<String>()));
    let open = start + usd[start..].find("\n{").or_else(|| usd[start..].find(" {\n")).map_or(0, |x| x);
    let indent = usd[..start].rsplit('\n').next().unwrap_or("").len();
    let close = format!("\n{}}}", " ".repeat(indent));
    let end = usd[open.max(start)..].find(&close).map_or(usd.len(), |x| open.max(start) + x + close.len());
    &usd[start..end]
}

/// The values of `name = [...]` in a piece of the layer, split at the outer commas.
fn list(text: &str, name: &str) -> Vec<String> {
    let at = text.find(&format!("{name} = [")).unwrap_or_else(|| panic!("no {name}")) + name.len() + 4;
    let body = &text[at..at + text[at..].find("]\n").or_else(|| text[at..].find("] (")).expect("a closing bracket")];
    let (mut depth, mut out) = (0, vec![String::new()]);
    for c in body.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if c == ',' && depth == 0 { out.push(String::new()) } else { out.last_mut().expect("one").push(c) }
    }
    out
}

fn ints(text: &str, name: &str) -> Vec<usize> {
    list(text, name).iter().map(|x| x.parse().expect("a whole number")).collect()
}

const TWO: &str = "units(\"cm\")\nplate = box(6, 3, 1) | cut(cyl(0.5, 4)) | mat(\"steel\", metallic=0.9, roughness=0.25) | mat(\"red lamp\", emissive=(1,0,0), emissive_strength=2, faces=top)\nball = sphere(1, at=(0, 5, 0)) | mat(\"glass\", transmission=0.8, ior=1.45)";

#[test]
fn a_part_is_an_xform_with_its_polygons_and_materials() {
    let s = run(TWO);
    let usd = layer(&s);
    assert!(usd.starts_with("#usda 1.0\n(\n") && usd.contains("defaultPrim = \"Root\"") && usd.contains("metersPerUnit = 0.01") && usd.contains("upAxis = \"Z\""));
    assert_eq!(usd.matches('{').count(), usd.matches('}').count());
    let ball = prim(&usd, "def Mesh \"ball\"");
    let m = s.get_part("ball").expect("ball");
    assert_eq!(list(ball, "point3f[] points").len(), m.verts.len());
    let counts = ints(ball, "int[] faceVertexCounts");
    assert_eq!(counts, m.faces.iter().map(|f| f.verts.len()).collect::<Vec<_>>());
    let corners: usize = counts.iter().sum();
    for (values, index) in [("normal3f[] primvars:normals", "int[] primvars:normals:indices"), ("texCoord2f[] primvars:st", "int[] primvars:st:indices")] {
        let (v, i) = (list(ball, values).len(), ints(ball, index));
        assert!(i.len() == corners && i.iter().all(|&x| x < v), "{values}");
    }
    assert!(ball.contains("uniform token subdivisionScheme = \"none\"") && ball.contains("rel material:binding = </Root/Materials/glass>"));
    // Two materials: every face is in one of the two subsets.
    let plate = prim(&usd, "def Mesh \"plate\"");
    let mut all: Vec<usize> = ["steel", "red_lamp"].iter().flat_map(|n| ints(prim(plate, &format!("def GeomSubset \"{n}\"")), "int[] indices")).collect();
    all.sort_unstable();
    assert_eq!(all, (0..ints(plate, "int[] faceVertexCounts").len()).collect::<Vec<_>>());
    let glass = prim(&usd, "def Material \"glass\"");
    assert!(glass.contains("float inputs:opacity = 0.2\n") && glass.contains("float inputs:ior = 1.45\n"), "{glass}");
    let lamp = prim(&usd, "def Material \"red_lamp\"");
    assert!(lamp.contains("displayName = \"red lamp\"") && lamp.contains("color3f inputs:emissiveColor = (2,0,0)"), "{lamp}");
}

#[test]
fn a_face_a_viewer_would_fill_wrongly_is_cut() {
    // An L: one concave face above and one below. Viewers fill polygons as fans.
    let s = run("ell = extrude2d([(0,0),(3,0),(3,1),(1,1),(1,3),(0,3)], 0, 1)");
    let usd = layer(&s);
    let ell = prim(&usd, "def Mesh \"ell\"");
    let (counts, index) = (ints(ell, "int[] faceVertexCounts"), ints(ell, "int[] faceVertexIndices"));
    let points: Vec<[f64; 3]> = list(ell, "point3f[] points").iter().map(|p| {
        let v: Vec<f64> = p.trim_matches(['(', ')']).split(',').map(|x| x.parse().expect("a number")).collect();
        [v[0], v[1], v[2]]
    }).collect();
    let (mut at, mut fans, mut faces) = (0, 0.0, 0.0);
    for n in counts {
        let f = &index[at..at + n];
        at += n;
        let mut sum = [0.0; 3];
        for k in 1..n - 1 {
            let (a, b, c) = (points[f[0]], points[f[k]], points[f[k + 1]]);
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let x = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            fans += (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt() / 2.0;
            (0..3).for_each(|i| sum[i] += x[i] / 2.0);
        }
        faces += (sum[0] * sum[0] + sum[1] * sum[1] + sum[2] * sum[2]).sqrt();
    }
    // A fan that leaves its polygon covers more than the polygon.
    assert!((fans - faces).abs() < 1e-9 && (faces - 22.0).abs() < 1e-9, "{fans} {faces}");
}

#[test]
fn joints_and_copies_keep_their_places() {
    let s = run("frame = box(4, 1, 0.5)\nwheel = cyl(0.5, 0.2, axis=\"y\", at=(1.5, 0.7, 0)) | joint(\"frame\", \"revolute\", axis=\"y\", pivot=(1.5, 0.7, 0))\n\
                 cap = box(0.1, 0.1, 0.1, at=(1.5, 0.9, 0)) | joint(\"wheel\", \"prismatic\", axis=\"y\", limits=(0, 0.1), pivot=\"center\")\n\
                 bolt = cyl(0.1, 0.4)\ninst(bolt, at=[(0,3,0),(1,3,0)], group=\"set/bolts\")");
    let usd = layer(&s);
    let frame = prim(&usd, "def Xform \"frame\"");
    let wheel = prim(frame, "def Xform \"wheel\"");
    assert!(wheel.contains("double3 xformOp:translate = (1.5,0.7,0)") && wheel.contains("marmor_joint_type = \"revolute\""), "{}", wheel.chars().take(900).collect::<String>());
    let cap = prim(wheel, "def Xform \"cap\"");
    assert!(cap.contains("double3 xformOp:translate = (0,0.2,0)") && cap.contains("marmor_joint_limits = (0,0.1)"), "{}", cap.chars().take(900).collect::<String>());
    let set = prim(&usd, "def Xform \"set\"");
    assert_eq!(set.matches("prepend references = </Root/Prototypes/").count(), 2);
    assert!(!set.contains("def Mesh"), "copies share one mesh");
}

#[test]
fn a_game_asset_switches_all_its_levels_at_once() {
    let s = run("body = cyl(0.5, 1.2, segs=48) | bevel(all, 0.04, 3) | smart_mat(\"painted_steel\")\n\
                 wheel = cyl(0.2, 0.1, segs=48, axis=\"y\", at=(0, 0.7, 0)) | smart_mat(\"rubber\") | joint(\"body\", \"revolute\", axis=\"y\", pivot=\"center\")\n\
                 game_ready(target_tris=500, texture_size=64, lods=[1.0, 0.4], name=\"drum\")");
    let files = s.usd_files("textures").expect("a layer");
    let usd = &files.layer;
    assert_eq!(files.textures.len(), 6, "colour, normal and ORM for two levels");
    let drum = prim(usd, "def Xform \"drum\"");
    assert!(drum.starts_with("def Xform \"drum\" (\n        variants = { string LOD = \"LOD0\" }"), "{}", &drum[..200]);
    let low = drum.rsplit("\"LOD1\" {").next().expect("a second level");
    assert!(low.contains("def Mesh \"drum_LOD1\"") && low.contains("over \"wheel\" (") && low.contains("variants = { string LOD = \"LOD1\" }"));
    let hull = prim(usd, "def Mesh \"drum_collision\"");
    assert!(hull.contains("PhysicsMeshCollisionAPI") && hull.contains("uniform token purpose = \"guide\""));
    let mat = prim(usd, "def Material \"drum\"");
    for t in ["inputs:sourceColorSpace = \"sRGB\"", "inputs:sourceColorSpace = \"raw\"", "inputs:scale = (2,2,2,1)", "inputs:bias = (-1,-1,-1,0)", "inputs:varname = \"st\"", "@./textures/"] {
        assert!(mat.contains(t), "{t} in {mat}");
    }
}

#[test]
fn bones_become_a_skeleton_with_weights() {
    let s = run("limb = cyl(0.3, 2, 16) | subdivide(2) | armature(bones=[(\"low\", (0,0,-1), (0,0,0)), (\"up.L\", (0,0,0), (0,0,1), \"low\")], weights=\"auto\")");
    let usd = layer(&s);
    let root = prim(&usd, "def SkelRoot \"limb\"");
    assert_eq!(list(root, "uniform token[] joints"), ["\"low\"", "\"low/up_L\""]);
    assert_eq!(list(root, "uniform token[] jointNames"), ["\"low\"", "\"up.L\""]);
    assert_eq!((list(root, "uniform matrix4d[] bindTransforms").len(), list(root, "uniform matrix4d[] restTransforms").len()), (2, 2));
    let n = s.get_part("limb").expect("limb").verts.len();
    let (joints, weights) = (ints(root, "int[] primvars:skel:jointIndices"), list(root, "float[] primvars:skel:jointWeights"));
    let wide = joints.len() / n;
    assert!(wide == 2 && weights.len() == n * wide && joints.iter().all(|&j| j < 2), "{wide}");
    for w in weights.chunks(wide) {
        let sum: f64 = w.iter().map(|x| x.parse::<f64>().expect("a weight")).sum();
        assert!((sum - 1.0).abs() < 1e-5, "{w:?}");
    }
    assert!(root.contains("rel skel:skeleton = </Root/limb/limb_armature>"));
}

#[test]
fn a_package_is_aligned_and_repeatable() {
    let code = "crate = box(1, 1, 1) | bevel(all, 0.05, 2) | smart_mat(\"painted_steel\")\nbake(resolution=64)";
    let zip = run(code).export_usd_bytes("usdz").expect("a package");
    assert_eq!(zip, run(code).export_usd_bytes("usdz").expect("a package"));
    let (mut at, mut names) = (0, Vec::new());
    while zip[at..at + 4] == [0x50, 0x4B, 3, 4] {
        let u16_at = |i: usize| u16::from_le_bytes([zip[at + i], zip[at + i + 1]]) as usize;
        let u32_at = |i: usize| u32::from_le_bytes(zip[at + i..at + i + 4].try_into().expect("four bytes")) as usize;
        let (method, size, packed, name, extra) = (u16_at(8), u32_at(22), u32_at(18), u16_at(26), u16_at(28));
        let data = at + 30 + name + extra;
        assert!(method == 0 && size == packed && data % 64 == 0, "stored and aligned: {method} {size} {packed} {data}");
        names.push(String::from_utf8(zip[at + 30..at + 30 + name].to_vec()).expect("a name"));
        at = data + size;
    }
    assert_eq!(zip[at..at + 4], [0x50, 0x4B, 1, 2]);
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(names[0].ends_with(".usda") && names[1..].iter().all(|n| n.starts_with("textures/") && n.ends_with(".png")), "{names:?}");
    // The text file needs a folder for its images, which bytes alone cannot hold.
    assert!(run(code).export_usd_bytes("usda").expect_err("no folder").to_string().contains("use .usdz"));
    let plain = run(TWO).export_usd_bytes("usda").expect("no images");
    assert!(plain.starts_with(b"#usda 1.0"));
}

#[test]
fn a_text_file_puts_its_images_beside_it() {
    let dir = std::env::temp_dir().join(format!("marmor_usd_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let s = run("crate = box(1, 1, 1) | smart_mat(\"painted_steel\")\nbake(resolution=64)");
    s.export_scene_path(&dir.join("my crate.usda")).expect("written");
    let text = std::fs::read_to_string(dir.join("my crate.usda")).expect("the layer");
    let files: Vec<&str> = text.split('@').skip(1).step_by(2).collect();
    assert_eq!(files.len(), 3, "{files:?}");
    assert!(files.iter().all(|f| f.starts_with("./my_crate_textures/") && dir.join(f).is_file()), "{files:?}");
    std::fs::remove_dir_all(&dir).expect("cleaned up");
}

#[test]
fn shape_keys_are_blend_shapes_that_a_clip_moves() {
    let s = run("ball = sphere(1) | shape_key(\"up\", offset=\"(0, 0, max(0, z))\") | shape_key(\"eye.L\", offset=\"(x, 0, 0)\", mute=true) | joint(\"foot\", \"revolute\", axis=\"y\", pivot=(0, 0, -1))\n\
        foot = box(1, 1, 0.2, at=(0, 0, -1.1))\nanimate(\"grow\", \"up\", shape=[(0, 0), (1, 1)], ease=\"linear\")\nanimate(\"grow\", \"ball\", [(0, 0), (1, 90)], ease=\"linear\")");
    let usd = layer(&s);
    let ball = prim(&usd, "def SkelRoot \"ball\"");
    // USD moves blend shapes by way of a skeleton: one bone that stays where it is.
    assert!(ball.contains("def Skeleton \"ball_armature\"") && ball.contains("uniform token[] joints = [\"root\"]"));
    assert!(ball.contains("uniform token[] skel:blendShapes = [\"up\"]") && ball.contains("/ball/ball/up>]"), "a muted key stays out");
    let up = prim(ball, "def BlendShape \"up\"");
    let m = s.get_part("ball").expect("ball");
    let moved = ints(up, "uniform int[] pointIndices");
    assert_eq!((moved.len(), list(up, "uniform vector3f[] offsets").len()), (m.verts.iter().filter(|v| v.z > 0.0).count(), moved.len()));
    let clip = &usd[usd.find("variantSet \"Clip\"").expect("a clip")..];
    assert!(clip.contains("uniform token[] blendShapes = [\"up\"]") && clip.contains("0: [0],") && clip.contains("24: [1],"), "{clip}");
    assert!(!clip.contains("uniform token[] joints") && clip.contains("xformOp:orient:joint"));
}
