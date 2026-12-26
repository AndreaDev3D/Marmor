//! Wavefront `.mtl` material libraries for `.obj` export and import.
//!
//! Written per material (`newmtl`, names made unique and free of spaces): `Kd` base colour and
//! `Ke` emission (linear RGB, as Blender writes them; Marmor's colours are display sRGB), `Ks 0.5`,
//! `Ns` from roughness as Blender (`(30 (1 - roughness))^2`), `Ni` index of refraction, `d`
//! alpha, `Pr` roughness and `Pm` metallic (the PBR extension Blender reads and writes), `illum 2`.
//! Read back: `Pr` / `Pm` when present (else roughness from `Ns`), `Kd`, `d` (or `Tr = 1 - d`),
//! `Ke`, `Ni`.

use crate::fmath::Fmath;
use crate::export::{fixed, linear_to_srgb, srgb_to_linear};
use crate::mesh::{Material, PolyMesh};

/// A name usable after `newmtl` / `usemtl` (no whitespace, not empty).
fn clean(name: &str, i: usize) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_whitespace() { '_' } else { c }).collect();
    if s.is_empty() {
        format!("material_{i}")
    } else {
        s
    }
}

/// The materials of `parts` as one library: `(name, material)` with unique names, and per part
/// the library name of each of its material slots. Parts without materials use a `default`
/// material when another part has some; with no materials anywhere, the library is empty.
pub fn library(parts: &[&PolyMesh]) -> (Vec<(String, Material)>, Vec<Vec<String>>) {
    let mut lib: Vec<(String, Material)> = Vec::new();
    let any = parts.iter().any(|m| !m.materials.is_empty());
    let mut slots = Vec::with_capacity(parts.len());
    for m in parts {
        if !any {
            slots.push(Vec::new());
            continue;
        }
        let mats: Vec<Material> = if m.materials.is_empty() { vec![Material::default()] } else { m.materials.clone() };
        let mut names = Vec::with_capacity(mats.len());
        for (i, mat) in mats.into_iter().enumerate() {
            if let Some((n, _)) = lib.iter().find(|(_, x)| x == &mat) {
                names.push(n.clone());
                continue;
            }
            let base = clean(&mat.name, lib.len() + i);
            let mut name = base.clone();
            let mut k = 2;
            while lib.iter().any(|(n, _)| n == &name) {
                name = format!("{base}_{k}");
                k += 1;
            }
            names.push(name.clone());
            lib.push((name, mat));
        }
        slots.push(names);
    }
    (lib, slots)
}

/// The `.mtl` text of a library from [`library`].
pub fn write_mtl(lib: &[(String, Material)]) -> Vec<u8> {
    let mut s = format!("# Exported by {}\n", crate::export::GENERATOR);
    let f = |x: f32| fixed(f64::from(x), 6);
    for (name, m) in lib {
        let lin = |c: f32| srgb_to_linear(c.clamp(0.0, 1.0));
        let r = m.roughness.clamp(0.0, 1.0);
        let ns = (30.0 * (1.0 - r)).powi(2);
        let e = m.emissive_strength.fmax(0.0);
        s.push_str(&format!("\nnewmtl {name}\n"));
        s.push_str(&format!("Kd {} {} {}\n", f(lin(m.color[0])), f(lin(m.color[1])), f(lin(m.color[2]))));
        s.push_str("Ks 0.5 0.5 0.5\n");
        s.push_str(&format!("Ns {}\n", f(ns)));
        s.push_str(&format!("Ke {} {} {}\n", f(lin(m.emissive[0]) * e), f(lin(m.emissive[1]) * e), f(lin(m.emissive[2]) * e)));
        s.push_str(&format!("Ni {}\n", f(m.ior)));
        s.push_str(&format!("d {}\n", f(m.color[3].clamp(0.0, 1.0))));
        s.push_str(&format!("Pr {}\n", f(r)));
        s.push_str(&format!("Pm {}\n", f(m.metallic.clamp(0.0, 1.0))));
        s.push_str("illum 2\n");
    }
    s.into_bytes()
}

/// Materials of an `.mtl` text, by name, in file order.
pub fn read_mtl(text: &str) -> Vec<Material> {
    let mut out: Vec<Material> = Vec::new();
    let mut ns: Vec<Option<f32>> = Vec::new();
    let mut pr: Vec<bool> = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        let mut it = l.split_whitespace();
        let Some(tag) = it.next() else { continue };
        let nums: Vec<f32> = it.clone().filter_map(|t| t.parse::<f32>().ok()).filter(|x| x.is_finite()).collect();
        if tag == "newmtl" {
            let name = l["newmtl".len()..].trim().to_string();
            out.push(Material { name, ..Material::default() });
            ns.push(None);
            pr.push(false);
            continue;
        }
        let Some(k) = out.len().checked_sub(1) else { continue };
        let m = &mut out[k];
        let rgb = |v: &[f32]| -> Option<[f32; 3]> {
            match v {
                [r, g, b, ..] => Some([*r, *g, *b]),
                [x] => Some([*x, *x, *x]),
                _ => None,
            }
        };
        match tag {
            "Kd" => {
                if let Some(c) = rgb(&nums) {
                    for (dst, &ci) in m.color.iter_mut().zip(&c) {
                        *dst = linear_to_srgb(ci.clamp(0.0, 1.0));
                    }
                }
            }
            "Ke" => {
                if let Some(c) = rgb(&nums) {
                    let peak = c.iter().fold(0.0f32, |a, &b| a.fmax(b));
                    let s = peak.fmax(1.0);
                    for (dst, &ci) in m.emissive.iter_mut().zip(&c) {
                        *dst = linear_to_srgb((ci / s).clamp(0.0, 1.0));
                    }
                    m.emissive_strength = s;
                }
            }
            "d" => {
                if let Some(&a) = nums.first() {
                    m.color[3] = a.clamp(0.0, 1.0);
                }
            }
            "Tr" => {
                if let Some(&t) = nums.first() {
                    m.color[3] = (1.0 - t).clamp(0.0, 1.0);
                }
            }
            "Ns" => ns[k] = nums.first().copied(),
            "Ni" => {
                if let Some(&x) = nums.first() {
                    m.ior = x.clamp(1.0, 3.0);
                }
            }
            "Pr" => {
                if let Some(&x) = nums.first() {
                    m.roughness = x.clamp(0.0, 1.0);
                    pr[k] = true;
                }
            }
            "Pm" => {
                if let Some(&x) = nums.first() {
                    m.metallic = x.clamp(0.0, 1.0);
                }
            }
            _ => {}
        }
    }
    for (k, m) in out.iter_mut().enumerate() {
        if !pr[k] {
            if let Some(x) = ns[k] {
                m.roughness = (1.0 - x.fmax(0.0).sqrt() / 30.0).clamp(0.0, 1.0);
            }
        }
    }
    out
}
