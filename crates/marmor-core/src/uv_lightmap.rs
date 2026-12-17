//! Lightmap Pack: a port of Blender 5.1's `uv.lightmap_pack` (`uvcalc_lightmap.py`) with the
//! box packer it calls (`BLI_box_pack_2d`) and the sort routines that decide its order.
//!
//! Every face becomes its own rectangle: quads keep their corners, two triangles of similar
//! edge lengths share a rectangle (split along its diagonal), n-gons are fitted to their best
//! bounding box. Widths and heights are snapped to powers of two of the largest face's size,
//! equal boxes are grouped two by two (tall ones) or four by four (square ones) up to 1/`quality`
//! of the map, and the groups are packed by Blender's corner-vertex box packer. The packed area
//! is stretched to the unit square on each axis, as Blender does.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use std::cmp::Ordering;

// ---------------------------------------------------------------------------------------------
// Sorting as Blender sorts
// ---------------------------------------------------------------------------------------------

/// `BLI_qsort_r` (FreeBSD's qsort): Blender's own, deterministic for a given input.
fn bsd_qsort<T>(v: &mut [T], cmp: &mut dyn FnMut(&T, &T) -> i32) {
    let mut lo = 0usize;
    let mut n = v.len();
    loop {
        let a = lo;
        let mut swap_cnt = false;
        if n < 7 {
            insertion(v, a, n, cmp);
            return;
        }
        let mut pm = a + n / 2;
        if n > 7 {
            let mut pl = a;
            let mut pn = a + n - 1;
            if n > 40 {
                let d = n / 8;
                pl = med3(v, pl, pl + d, pl + 2 * d, cmp);
                pm = med3(v, pm - d, pm, pm + d, cmp);
                pn = med3(v, pn - 2 * d, pn - d, pn, cmp);
            }
            pm = med3(v, pl, pm, pn, cmp);
        }
        v.swap(a, pm);
        let (mut pa, mut pb) = (a + 1, a + 1);
        let (mut pc, mut pd) = (a + n - 1, a + n - 1);
        loop {
            while pb <= pc {
                let r = cmp(&v[pb], &v[a]);
                if r > 0 {
                    break;
                }
                if r == 0 {
                    swap_cnt = true;
                    v.swap(pa, pb);
                    pa += 1;
                }
                pb += 1;
            }
            while pb <= pc {
                let r = cmp(&v[pc], &v[a]);
                if r < 0 {
                    break;
                }
                if r == 0 {
                    swap_cnt = true;
                    v.swap(pc, pd);
                    pd -= 1;
                }
                pc -= 1;
            }
            if pb > pc {
                break;
            }
            v.swap(pb, pc);
            swap_cnt = true;
            pb += 1;
            pc -= 1;
        }
        if !swap_cnt {
            insertion(v, a, n, cmp);
            return;
        }
        let pn = a + n;
        let r = (pa - a).min(pb - pa);
        vecswap(v, a, pb - r, r);
        let r = (pd - pc).min(pn - pd - 1);
        vecswap(v, pb, pn - r, r);
        let r = pb - pa;
        if r > 1 {
            bsd_qsort(&mut v[a..a + r], cmp);
        }
        let r = pd - pc;
        if r > 1 {
            lo = pn - r;
            n = r;
            continue;
        }
        return;
    }
}

fn insertion<T>(v: &mut [T], a: usize, n: usize, cmp: &mut dyn FnMut(&T, &T) -> i32) {
    for pm in a + 1..a + n {
        let mut pl = pm;
        while pl > a && cmp(&v[pl - 1], &v[pl]) > 0 {
            v.swap(pl, pl - 1);
            pl -= 1;
        }
    }
}

fn med3<T>(v: &[T], a: usize, b: usize, c: usize, cmp: &mut dyn FnMut(&T, &T) -> i32) -> usize {
    if cmp(&v[a], &v[b]) < 0 {
        if cmp(&v[b], &v[c]) < 0 {
            b
        } else if cmp(&v[a], &v[c]) < 0 {
            c
        } else {
            a
        }
    } else if cmp(&v[b], &v[c]) > 0 {
        b
    } else if cmp(&v[a], &v[c]) < 0 {
        a
    } else {
        c
    }
}

fn vecswap<T>(v: &mut [T], a: usize, b: usize, n: usize) {
    for i in 0..n {
        v.swap(a + i, b + i);
    }
}

/// The C runtime's `qsort` of Blender's Windows builds (Microsoft's UCRT: median-of-three
/// quicksort, selection sort below 9 elements). `BLI_box_pack_2d` sorts its boxes with it.
pub(crate) fn msvc_qsort<T>(v: &mut [T], cmp: &mut dyn FnMut(&T, &T) -> i32) {
    let num = v.len();
    if num < 2 {
        return;
    }
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let (mut lo, mut hi) = (0usize, num - 1);
    loop {
        let size = hi - lo + 1;
        if size <= 8 {
            // shortsort: move the largest to the end, repeatedly.
            let mut h = hi;
            while h > lo {
                let mut max = lo;
                for p in lo + 1..=h {
                    if cmp(&v[p], &v[max]) > 0 {
                        max = p;
                    }
                }
                v.swap(max, h);
                h -= 1;
            }
        } else {
            let mut mid = lo + size / 2;
            if cmp(&v[lo], &v[mid]) > 0 {
                v.swap(lo, mid);
            }
            if cmp(&v[lo], &v[hi]) > 0 {
                v.swap(lo, hi);
            }
            if cmp(&v[mid], &v[hi]) > 0 {
                v.swap(mid, hi);
            }
            let mut loguy = lo;
            let mut higuy = hi;
            loop {
                if mid > loguy {
                    loop {
                        loguy += 1;
                        if !(loguy < mid && cmp(&v[loguy], &v[mid]) <= 0) {
                            break;
                        }
                    }
                }
                if mid <= loguy {
                    loop {
                        loguy += 1;
                        if !(loguy <= hi && cmp(&v[loguy], &v[mid]) <= 0) {
                            break;
                        }
                    }
                }
                loop {
                    higuy -= 1;
                    if !(higuy > mid && cmp(&v[higuy], &v[mid]) > 0) {
                        break;
                    }
                }
                if higuy < loguy {
                    break;
                }
                v.swap(loguy, higuy);
                if mid == higuy {
                    mid = loguy;
                }
            }
            higuy += 1;
            if mid < higuy {
                loop {
                    higuy -= 1;
                    if !(higuy > mid && cmp(&v[higuy], &v[mid]) == 0) {
                        break;
                    }
                }
            }
            if mid >= higuy {
                loop {
                    if higuy == 0 {
                        break;
                    }
                    higuy -= 1;
                    if !(higuy > lo && cmp(&v[higuy], &v[mid]) == 0) {
                        break;
                    }
                }
            }
            // Smaller part first, the other on the stack.
            if higuy as isize - lo as isize >= hi as isize - loguy as isize {
                if lo < higuy {
                    stack.push((lo, higuy));
                }
                if loguy < hi {
                    lo = loguy;
                    continue;
                }
            } else {
                if loguy < hi {
                    stack.push((loguy, hi));
                }
                if lo < higuy {
                    hi = higuy;
                    continue;
                }
            }
        }
        match stack.pop() {
            Some((l, h)) => {
                lo = l;
                hi = h;
            }
            None => return,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// BLI_box_pack_2d
// ---------------------------------------------------------------------------------------------

const BL: usize = 0;
const TR: usize = 1;
const TL: usize = 2;
const BR: usize = 3;
const BLF: u8 = 1;
const TRF: u8 = 2;
const TLF: u8 = 4;
const BRF: u8 = 8;
const CORNERFLAGS: u8 = BLF | TRF | TLF | BRF;
const EPS: f32 = 0.000_000_1;
const EPS_MERGE: f32 = 0.000_01;
const EPS_BIAS: f32 = 0.000_001;

#[derive(Clone)]
struct BVert {
    x: f32,
    y: f32,
    free: u8,
    used: bool,
    bias: f32,
    trb: Option<usize>,
    blb: Option<usize>,
    brb: Option<usize>,
    tlb: Option<usize>,
    isect: [Option<usize>; 4],
}

struct PBox {
    w: f32,
    h: f32,
    x: f32,
    y: f32,
    index: usize,
    v: [usize; 4],
}

struct Packer {
    boxes: Vec<PBox>,
    verts: Vec<BVert>,
}

impl Packer {
    fn xmin(&self, b: usize) -> f32 {
        self.verts[self.boxes[b].v[BL]].x
    }
    fn xmax(&self, b: usize) -> f32 {
        self.verts[self.boxes[b].v[TR]].x
    }
    fn ymin(&self, b: usize) -> f32 {
        self.verts[self.boxes[b].v[BL]].y
    }
    fn ymax(&self, b: usize) -> f32 {
        self.verts[self.boxes[b].v[TR]].y
    }
    fn v34x(&mut self, b: usize) {
        let v = self.boxes[b].v;
        self.verts[v[TL]].x = self.verts[v[BL]].x;
        self.verts[v[BR]].x = self.verts[v[TR]].x;
    }
    fn v34y(&mut self, b: usize) {
        let v = self.boxes[b].v;
        self.verts[v[TL]].y = self.verts[v[TR]].y;
        self.verts[v[BR]].y = self.verts[v[BL]].y;
    }
    fn xmin_set(&mut self, b: usize, f: f32) {
        let (v, w) = (self.boxes[b].v, self.boxes[b].w);
        self.verts[v[TR]].x = f + w;
        self.verts[v[BL]].x = f;
        self.v34x(b);
    }
    fn xmax_set(&mut self, b: usize, f: f32) {
        let (v, w) = (self.boxes[b].v, self.boxes[b].w);
        self.verts[v[BL]].x = f - w;
        self.verts[v[TR]].x = f;
        self.v34x(b);
    }
    fn ymin_set(&mut self, b: usize, f: f32) {
        let (v, h) = (self.boxes[b].v, self.boxes[b].h);
        self.verts[v[TR]].y = f + h;
        self.verts[v[BL]].y = f;
        self.v34y(b);
    }
    fn ymax_set(&mut self, b: usize, f: f32) {
        let (v, h) = (self.boxes[b].v, self.boxes[b].h);
        self.verts[v[BL]].y = f - h;
        self.verts[v[TR]].y = f;
        self.v34y(b);
    }
    fn isect(&self, a: usize, b: usize) -> bool {
        !(self.xmin(a) + EPS >= self.xmax(b) || self.ymin(a) + EPS >= self.ymax(b) || self.xmax(a) - EPS <= self.xmin(b) || self.ymax(a) - EPS <= self.ymin(b))
    }
    fn bias_update(&mut self, v: usize) {
        let vt = &mut self.verts[v];
        vt.bias = (vt.x * vt.y) * EPS_BIAS;
    }
    /// Merge two coincident free corners: the used one keeps the intersection of the flags.
    fn merge(&mut self, a: usize, b: usize, mask: u8) -> (usize, usize) {
        if self.verts[a].used {
            self.verts[a].free &= self.verts[b].free & !mask;
            (a, a)
        } else {
            self.verts[b].free &= self.verts[a].free & !mask;
            (b, b)
        }
    }
}

/// `BLI_box_pack_2d(boxes, sort_boxes)`: returns the packed positions (by input index) and the
/// total width and height.
pub(crate) fn box_pack_2d(sizes: &[(f32, f32)], sort_boxes: bool) -> (Vec<(f32, f32)>, f32, f32) {
    let len = sizes.len();
    if len == 0 {
        return (Vec::new(), 0.0, 0.0);
    }
    let mut boxes: Vec<PBox> = sizes.iter().enumerate().map(|(i, &(w, h))| PBox { w, h, x: 0.0, y: 0.0, index: i, v: [0; 4] }).collect();
    if sort_boxes {
        msvc_qsort(&mut boxes, &mut |a: &PBox, b: &PBox| {
            let (a1, a2) = (a.w * a.h, b.w * b.h);
            if a1 < a2 {
                1
            } else if a1 > a2 {
                -1
            } else {
                0
            }
        });
    }
    let blank = BVert { x: 0.0, y: 0.0, free: 0, used: false, bias: 0.0, trb: None, blb: None, brb: None, tlb: None, isect: [None; 4] };
    let mut verts: Vec<BVert> = Vec::with_capacity(4 * len);
    for (bi, b) in boxes.iter_mut().enumerate() {
        let base = verts.len();
        let mut v0 = blank.clone();
        v0.free = CORNERFLAGS & !TRF;
        v0.trb = Some(bi);
        let mut v1 = blank.clone();
        v1.free = CORNERFLAGS & !BLF;
        v1.blb = Some(bi);
        let mut v2 = blank.clone();
        v2.free = CORNERFLAGS & !BRF;
        v2.brb = Some(bi);
        let mut v3 = blank.clone();
        v3.free = CORNERFLAGS & !TLF;
        v3.tlb = Some(bi);
        verts.extend([v0, v1, v2, v3]);
        b.v = [base, base + 1, base + 2, base + 3];
    }
    let mut pk = Packer { boxes, verts };
    let mut pack: Vec<usize> = Vec::with_capacity(3 * len);
    // First box.
    {
        let v = pk.boxes[0].v;
        pk.verts[v[BL]].free = 0;
        pk.verts[v[BR]].free &= !(BLF | BRF);
        pk.verts[v[TL]].free &= !(BLF | TLF);
    }
    let mut tot_x = pk.boxes[0].w;
    let mut tot_y = pk.boxes[0].h;
    pk.xmin_set(0, 0.0);
    pk.ymin_set(0, 0.0);
    pk.boxes[0].x = 0.0;
    pk.boxes[0].y = 0.0;
    for i in 0..4 {
        let v = pk.boxes[0].v[i];
        pk.verts[v].used = true;
        pk.bias_update(v);
    }
    for i in 0..3 {
        pack.push(pk.boxes[0].v[i + 1]);
    }
    for bi in 1..len {
        let (bw, bh) = (pk.boxes[bi].w, pk.boxes[bi].h);
        {
            let verts = &pk.verts;
            bsd_qsort(&mut pack, &mut |&p1: &usize, &p2: &usize| {
                let (v1, v2) = (&verts[p1], &verts[p2]);
                if v1.free == 0 && v2.free == 0 {
                    return 0;
                }
                if v1.free == 0 {
                    return 1;
                }
                if v2.free == 0 {
                    return -1;
                }
                let a1 = (v1.x + bw).fmax(v1.y + bh) + v1.bias;
                let a2 = (v2.x + bw).fmax(v2.y + bh) + v2.bias;
                if a1 > a2 {
                    1
                } else if a1 < a2 {
                    -1
                } else {
                    0
                }
            });
        }
        // Strip the used-up vertices at the end.
        let mut i = pack.len() - 1;
        while i != 0 && pk.verts[pack[i]].free == 0 {
            i -= 1;
        }
        pack.truncate(i + 1);
        let mut isect = true;
        let mut vi = 0;
        while vi < pack.len() && isect {
            let vert = pack[vi];
            let mut j = 0;
            while j < 4 && isect {
                if pk.verts[vert].free & (1 << j) != 0 {
                    let (vx, vy) = (pk.verts[vert].x, pk.verts[vert].y);
                    match j {
                        BL => {
                            pk.xmax_set(bi, vx);
                            pk.ymax_set(bi, vy);
                        }
                        TR => {
                            pk.xmin_set(bi, vx);
                            pk.ymin_set(bi, vy);
                        }
                        TL => {
                            pk.xmax_set(bi, vx);
                            pk.ymin_set(bi, vy);
                        }
                        _ => {
                            pk.xmin_set(bi, vx);
                            pk.ymax_set(bi, vy);
                        }
                    }
                    isect = false;
                    let cached = pk.verts[vert].isect[j];
                    if pk.xmin(bi) < 0.0 || pk.ymin(bi) < 0.0 || cached.is_some_and(|c| pk.isect(bi, c)) {
                        isect = true;
                    } else {
                        for t in 0..bi {
                            if pk.isect(bi, t) {
                                pk.verts[vert].isect[j] = Some(t);
                                isect = true;
                                break;
                            }
                        }
                    }
                    if !isect {
                        tot_x = tot_x.fmax(pk.xmax(bi));
                        tot_y = tot_y.fmax(pk.ymax(bi));
                        pk.verts[vert].free &= !(1 << j);
                        match j {
                            TR => {
                                pk.boxes[bi].v[BL] = vert;
                                pk.verts[vert].trb = Some(bi);
                            }
                            TL => {
                                pk.boxes[bi].v[BR] = vert;
                                pk.verts[vert].tlb = Some(bi);
                            }
                            BR => {
                                pk.boxes[bi].v[TL] = vert;
                                pk.verts[vert].brb = Some(bi);
                            }
                            _ => {
                                pk.boxes[bi].v[TR] = vert;
                                pk.verts[vert].blb = Some(bi);
                            }
                        }
                        let bv = pk.boxes[bi].v;
                        if pk.xmin(bi) <= 0.0 {
                            pk.verts[bv[TL]].free &= !(TLF | BLF);
                            pk.verts[bv[BL]].free &= !(TLF | BLF);
                        } else if pk.ymin(bi) <= 0.0 {
                            pk.verts[bv[BL]].free &= !(BRF | BLF);
                            pk.verts[bv[BR]].free &= !(BRF | BLF);
                        }
                        let vt = pk.verts[vert].clone();
                        // Vertical neighbours.
                        if let (Some(tlb), Some(trb)) = (vt.tlb, vt.trb).filter_both(|a, b| bi == a || bi == b) {
                            if (pk.boxes[tlb].h - pk.boxes[trb].h).abs() < EPS_MERGE {
                                let (a, b) = (pk.boxes[trb].v[TL], pk.boxes[tlb].v[TR]);
                                let (na, nb) = pk.merge(a, b, BLF | BRF);
                                pk.boxes[trb].v[TL] = na;
                                pk.boxes[tlb].v[TR] = nb;
                            } else if pk.boxes[tlb].h > pk.boxes[trb].h {
                                let a = pk.boxes[trb].v[TL];
                                pk.verts[a].free &= !(TLF | BLF);
                            } else {
                                let b = pk.boxes[tlb].v[TR];
                                pk.verts[b].free &= !(TRF | BRF);
                            }
                        } else if let (Some(blb), Some(brb)) = (vt.blb, vt.brb).filter_both(|a, b| bi == a || bi == b) {
                            if (pk.boxes[blb].h - pk.boxes[brb].h).abs() < EPS_MERGE {
                                let (a, b) = (pk.boxes[blb].v[BR], pk.boxes[brb].v[BL]);
                                let (na, nb) = pk.merge(a, b, TRF | TLF);
                                pk.boxes[blb].v[BR] = na;
                                pk.boxes[brb].v[BL] = nb;
                            } else if pk.boxes[blb].h > pk.boxes[brb].h {
                                let a = pk.boxes[brb].v[BL];
                                pk.verts[a].free &= !(TLF | BLF);
                            } else {
                                let b = pk.boxes[blb].v[BR];
                                pk.verts[b].free &= !(TRF | BRF);
                            }
                        }
                        // Horizontal neighbours.
                        if let (Some(tlb), Some(blb)) = (vt.tlb, vt.blb).filter_both(|a, b| bi == a || bi == b) {
                            if (pk.boxes[tlb].w - pk.boxes[blb].w).abs() < EPS_MERGE {
                                let (a, b) = (pk.boxes[blb].v[TL], pk.boxes[tlb].v[BL]);
                                let (na, nb) = pk.merge(a, b, TRF | BRF);
                                pk.boxes[blb].v[TL] = na;
                                pk.boxes[tlb].v[BL] = nb;
                            } else if pk.boxes[tlb].w > pk.boxes[blb].w {
                                let a = pk.boxes[blb].v[TL];
                                pk.verts[a].free &= !(TLF | TRF);
                            } else {
                                let b = pk.boxes[tlb].v[BL];
                                pk.verts[b].free &= !(BLF | BRF);
                            }
                        } else if let (Some(trb), Some(brb)) = (vt.trb, vt.brb).filter_both(|a, b| bi == a || bi == b) {
                            if (pk.boxes[trb].w - pk.boxes[brb].w).abs() < EPS_MERGE {
                                let (a, b) = (pk.boxes[brb].v[TR], pk.boxes[trb].v[BR]);
                                let (na, nb) = pk.merge(a, b, TLF | BLF);
                                pk.boxes[brb].v[TR] = na;
                                pk.boxes[trb].v[BR] = nb;
                            } else if pk.boxes[trb].w > pk.boxes[brb].w {
                                let a = pk.boxes[brb].v[TR];
                                pk.verts[a].free &= !(TLF | TRF);
                            } else {
                                let b = pk.boxes[trb].v[BR];
                                pk.verts[b].free &= !(BLF | BRF);
                            }
                        }
                        for k in 0..4 {
                            let v = pk.boxes[bi].v[k];
                            if !pk.verts[v].used {
                                pk.verts[v].used = true;
                                pk.bias_update(v);
                                pack.push(v);
                            }
                        }
                        pk.boxes[bi].x = pk.xmin(bi);
                        pk.boxes[bi].y = pk.ymin(bi);
                    }
                }
                j += 1;
            }
            vi += 1;
        }
    }
    let mut out = vec![(0.0f32, 0.0f32); len];
    for b in &pk.boxes {
        out[b.index] = (b.x, b.y);
    }
    (out, tot_x, tot_y)
}

trait FilterBoth {
    fn filter_both(self, f: impl Fn(usize, usize) -> bool) -> (Option<usize>, Option<usize>);
}

impl FilterBoth for (Option<usize>, Option<usize>) {
    /// Both present and `f` holds, else `(None, None)`.
    fn filter_both(self, f: impl Fn(usize, usize) -> bool) -> (Option<usize>, Option<usize>) {
        match self {
            (Some(a), Some(b)) if f(a, b) => (Some(a), Some(b)),
            _ => (None, None),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Box fit of an n-gon (mathutils.geometry.box_fit_2d)
// ---------------------------------------------------------------------------------------------

/// `BLI_convexhull_2d`: hull indices, counter-clockwise, as Blender orders them.
pub(crate) fn convex_hull_2d(pts: &[[f32; 2]]) -> Vec<usize> {
    let n = pts.len();
    if n < 2 {
        return (0..n).collect();
    }
    let mut map: Vec<usize> = (0..n).collect();
    map.sort_by(|&a, &b| {
        let (pa, pb) = (pts[a], pts[b]);
        pa[1].partial_cmp(&pb[1]).unwrap_or(Ordering::Equal).then(pa[0].partial_cmp(&pb[0]).unwrap_or(Ordering::Equal))
    });
    let p: Vec<[f32; 2]> = map.iter().map(|&i| pts[i]).collect();
    let is_left = |p0: [f32; 2], p1: [f32; 2], p2: [f32; 2]| (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
    let mut r: Vec<usize> = Vec::with_capacity(n + 1);
    let push = |r: &mut Vec<usize>, idx: usize| {
        while r.len() >= 3 && is_left(p[r[r.len() - 2]], p[idx], p[r[r.len() - 1]]) >= 0.0 {
            r.pop();
        }
        r.push(idx);
    };
    let (minmin, maxmax) = (0usize, n - 1);
    let xmin = p[0][0];
    let mut i = 1;
    while i <= maxmax && p[i][0] == xmin {
        i += 1;
    }
    let minmax = i - 1;
    if minmax == maxmax {
        push(&mut r, minmin);
        if p[minmax][1] != p[minmin][1] {
            push(&mut r, minmax);
        }
        return r.iter().map(|&k| map[k]).collect();
    }
    let xmax = p[maxmax][0];
    let mut i = maxmax as isize - 1;
    while i >= 0 && p[i as usize][0] == xmax {
        i -= 1;
    }
    let maxmin = (i + 1) as usize;
    push(&mut r, minmin);
    let mut i = minmax;
    loop {
        i += 1;
        if i > maxmin {
            break;
        }
        if i < maxmin && is_left(p[minmin], p[maxmin], p[i]) >= 0.0 {
            continue;
        }
        while r.len() > 1 {
            if is_left(p[r[r.len() - 2]], p[r[r.len() - 1]], p[i]) > 0.0 {
                break;
            }
            r.pop();
        }
        push(&mut r, i);
    }
    if maxmax != maxmin {
        push(&mut r, maxmax);
    }
    let bot = r.len() - 1;
    let mut i = maxmin as isize;
    'upper: loop {
        i -= 1;
        if i < minmax as isize {
            break;
        }
        let iu = i as usize;
        if iu > minmax && is_left(p[maxmax], p[minmax], p[iu]) >= 0.0 {
            continue;
        }
        while r.len() - 1 > bot {
            if is_left(p[r[r.len() - 2]], p[r[r.len() - 1]], p[iu]) > 0.0 {
                break;
            }
            r.pop();
        }
        if p[iu][0] == p[r[0]][0] && p[iu][1] == p[r[0]][1] {
            break 'upper;
        }
        push(&mut r, iu);
    }
    if minmax != minmin && r[0] != minmin {
        push(&mut r, minmin);
    }
    // stack_finalize: drop non-convex ends.
    let (mut b, mut t) = (0usize, r.len() - 1);
    while t >= b + 2 {
        if is_left(p[r[t - 1]], p[r[b]], p[r[t]]) >= 0.0 {
            t -= 1;
            continue;
        }
        if is_left(p[r[t]], p[r[b + 1]], p[r[b]]) >= 0.0 {
            b += 1;
            continue;
        }
        break;
    }
    // Blender reads the hull from index 0 whatever the start of the range (it is 0 in practice).
    let num = t - b + 1;
    r.iter().take(num).map(|&k| map[k]).collect()
}

/// `BLI_convexhull_aabb_fit_points_2d`: the rotation (radians) whose axis-aligned box of the
/// points has the least area, from the hull edges in order (the first wins a tie).
pub(crate) fn box_fit_2d(pts: &[[f32; 2]]) -> f32 {
    let hull: Vec<[f32; 2]> = convex_hull_2d(pts).into_iter().map(|i| pts[i]).collect();
    if hull.len() < 2 {
        return 0.0;
    }
    aabb_fit_hull(&hull)
}

/// `math::normalize_and_get_length` for a 2D f32 vector.
fn norm2(v: [f32; 2]) -> ([f32; 2], f32) {
    let l2 = v[0] * v[0] + v[1] * v[1];
    if l2 > 1.0e-35 {
        let l = l2.sqrt();
        ([v[0] / l, v[1] / l], l)
    } else {
        ([0.0, 0.0], 0.0)
    }
}

fn rot_cw_x(sc: [f32; 2], p: [f32; 2]) -> f32 {
    sc[0] * p[0] + sc[1] * p[1]
}

fn rot_cw_y(sc: [f32; 2], p: [f32; 2]) -> f32 {
    sc[1] * p[0] - sc[0] * p[1]
}

/// `sincos_canonical`: any edge direction mapped into the first quadrant.
fn sincos_canonical(sc: [f32; 2]) -> [f32; 2] {
    if sc[0] < 0.0 {
        if sc[1] < 0.0 {
            [-sc[0], -sc[1]]
        } else if sc[0] == -1.0 && sc[1] == 0.0 {
            [-sc[0], sc[1]]
        } else {
            [sc[1], -sc[0]]
        }
    } else if sc[1] < 0.0 {
        [-sc[1], sc[0]]
    } else if sc[0] == 0.0 && sc[1] == 1.0 {
        [sc[1], sc[0]]
    } else {
        sc
    }
}

#[derive(Clone, Copy, Default)]
struct HullAngle {
    sincos: [f32; 2],
    canon: [f32; 2],
    index: usize,
}

/// `hull_angle_canonical_cmp`.
fn hull_angle_cmp(a: &HullAngle, b: &HullAngle) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    if a.canon[0] < b.canon[0] {
        return Less;
    }
    if a.canon[0] > b.canon[0] {
        return Greater;
    }
    if a.canon[1] > b.canon[1] {
        return Less;
    }
    if a.canon[1] < b.canon[1] {
        return Greater;
    }
    b.index.cmp(&a.index)
}

#[derive(Clone, Copy, Default)]
struct HullStep {
    angle: HullAngle,
    index: usize,
    index_max: usize,
    done: bool,
}

/// `convexhull_2d_angle_iter_step_on_axis`.
fn hull_step_on_axis(hull: &[[f32; 2]], st: &mut HullStep) -> bool {
    let n = hull.len();
    while st.index != st.index_max {
        let cur = st.index;
        let next = (cur + 1) % n;
        let (sc, l) = norm2([hull[next][0] - hull[cur][0], hull[next][1] - hull[cur][1]]);
        st.index = next;
        if l != 0.0 {
            st.angle = HullAngle { sincos: sc, canon: sincos_canonical(sc), index: cur };
            return true;
        }
    }
    st.done = true;
    false
}

/// Inserts step `k` into `order` (kept with the greatest angle first, as Blender's list).
fn hull_insert(order: &mut Vec<usize>, steps: &[HullStep; 4], k: usize) {
    let at = order.iter().position(|&o| hull_angle_cmp(&steps[o].angle, &steps[k].angle) != std::cmp::Ordering::Greater).unwrap_or(order.len());
    order.insert(at, k);
}

/// `convexhull_2d_compute_extent_on_axis`: walk forward while the value keeps improving.
fn hull_extent(hull: &[[f32; 2]], sc: [f32; 2], axis: usize, sign_min: bool, index: &mut usize) -> f32 {
    let n = hull.len();
    let val = |i: usize| if axis == 0 { rot_cw_x(sc, hull[i]) } else { rot_cw_y(sc, hull[i]) };
    let init = *index;
    let mut best_i = init;
    let mut best = val(best_i);
    for count in 1..n {
        let t = (init + count) % n;
        let v = val(t);
        if if sign_min { v > best } else { v < best } {
            break;
        }
        best = v;
        best_i = t;
    }
    *index = best_i;
    best
}

/// `convexhull_aabb_fit_hull_2d`: the rotating calipers, ties to the lowest edge index.
fn aabb_fit_hull(hull: &[[f32; 2]]) -> f32 {
    let n = hull.len();
    // steps: [x max, x min, y max, y min] = Blender's axis[0][0], [0][1], [1][0], [1][1].
    let mut steps = [HullStep::default(); 4];
    let mut range = [[hull[0][0], hull[0][0]], [hull[0][1], hull[0][1]]];
    for (i, p) in hull.iter().enumerate().skip(1) {
        for axis in 0..2 {
            if range[axis][0] < p[axis] {
                range[axis][0] = p[axis];
                steps[axis * 2].index = i;
            }
            if range[axis][1] > p[axis] {
                range[axis][1] = p[axis];
                steps[axis * 2 + 1].index = i;
            }
        }
    }
    for axis in 0..2 {
        for side in 0..2 {
            let k = axis * 2 + side;
            let orig = steps[k].index;
            let mut cur = orig;
            loop {
                let prev = (cur + n - 1) % n;
                if prev == orig {
                    break;
                }
                let (sc, l) = norm2([hull[cur][0] - hull[prev][0], hull[cur][1] - hull[prev][1]]);
                if l != 0.0 {
                    if sc[axis].abs() > 0.5 {
                        break;
                    }
                    if sincos_canonical(sc)[0] != 1.0 {
                        break;
                    }
                }
                cur = prev;
                steps[k].index = cur;
            }
        }
    }
    steps[0].index_max = steps[2].index;
    steps[2].index_max = steps[1].index;
    steps[1].index_max = steps[3].index;
    steps[3].index_max = steps[0].index;
    let mut order: Vec<usize> = Vec::new();
    for k in 0..4 {
        steps[k].angle.index = steps[k].index;
        let mut st = steps[k];
        let ok = hull_step_on_axis(hull, &mut st);
        steps[k] = st;
        if ok {
            hull_insert(&mut order, &steps, k);
        }
    }
    let (mut bx_min, mut bx_max, mut by_min, mut by_max) = (steps[1].angle.index, steps[0].angle.index, steps[2].angle.index, steps[3].angle.index);
    let mut area_best = f32::MAX;
    let mut sc_best = [0.0f32, 1.0];
    let mut index_best = usize::MAX;
    while let Some(&k) = order.first() {
        let a = steps[k].angle;
        let c = a.canon;
        let x0 = hull_extent(hull, c, 0, true, &mut bx_min);
        let x1 = hull_extent(hull, c, 0, false, &mut bx_max);
        let y0 = hull_extent(hull, c, 1, true, &mut by_min);
        let y1 = hull_extent(hull, c, 1, false, &mut by_max);
        let area = (x1 - x0) * (y1 - y0);
        if area < area_best || (area == area_best && a.index < index_best) {
            area_best = area;
            sc_best = a.sincos;
            index_best = a.index;
        }
        order.remove(0);
        let mut st = steps[k];
        let ok = hull_step_on_axis(hull, &mut st);
        steps[k] = st;
        if ok {
            hull_insert(&mut order, &steps, k);
        }
    }
    if area_best == f32::MAX {
        0.0
    } else {
        sc_best[0].fatan2(sc_best[1])
    }
}

/// `normalize_v3_v3`: scaled by the reciprocal of the length; zero below 1e-35 squared.
pub(crate) fn normalize3(v: [f32; 3]) -> ([f32; 3], f32) {
    let d = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if d > 1.0e-35 {
        let l = d.sqrt();
        let m = 1.0 / l;
        ([v[0] * m, v[1] * m, v[2] * m], l)
    } else {
        ([0.0; 3], 0.0)
    }
}

/// `BM_face_calc_normal`: a triangle's or quad's cross product, an n-gon's Newell sum (f32).
pub(crate) fn bm_face_normal(c: &[[f32; 3]]) -> [f32; 3] {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    match c.len() {
        3 => normalize3(cross(sub(c[0], c[1]), sub(c[1], c[2]))).0,
        4 => normalize3(cross(sub(c[0], c[2]), sub(c[1], c[3]))).0,
        _ => newell_normal(c),
    }
}

/// `BM_face_calc_area`: half the length of the Newell sum (f32).
pub(crate) fn bm_face_area(c: &[[f32; 3]]) -> f32 {
    let mut n = [0.0f32; 3];
    for (k, &prev) in c.iter().enumerate() {
        let cur = c[(k + 1) % c.len()];
        n[0] += (prev[1] - cur[1]) * (prev[2] + cur[2]);
        n[1] += (prev[2] - cur[2]) * (prev[0] + cur[0]);
        n[2] += (prev[0] - cur[0]) * (prev[1] + cur[1]);
    }
    (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() * 0.5
}

/// Blender's n-gon normal (`face_normal_calc`): Newell's sum in f32, then `normalize_v3`.
fn newell_normal(c: &[[f32; 3]]) -> [f32; 3] {
    let mut n = [0.0f32; 3];
    let mut prev = c[c.len() - 1];
    for &cur in c {
        n[0] += (prev[1] - cur[1]) * (prev[2] + cur[2]);
        n[1] += (prev[2] - cur[2]) * (prev[0] + cur[0]);
        n[2] += (prev[0] - cur[0]) * (prev[1] + cur[1]);
        prev = cur;
    }
    let (mut r, l) = normalize3(n);
    if l == 0.0 {
        r[2] = 1.0;
    }
    r
}

/// `normal.rotation_difference(Z) @ co` for each corner (mathutils, single precision).
fn project_to_z(n: [f32; 3], cos: &[[f32; 3]]) -> Vec<[f32; 2]> {
    let (a, _) = normalize3(n);
    let b = [0.0f32, 0.0, 1.0];
    let (axis, al) = normalize3([a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]);
    let q: [f32; 4] = if al > f32::EPSILON {
        let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let angle = if dot >= 0.0 {
            let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
            2.0 * ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 2.0).clamp(-1.0, 1.0).fasin()
        } else {
            let d = [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
            std::f32::consts::PI - 2.0 * ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 2.0).clamp(-1.0, 1.0).fasin()
        };
        let (s, c) = (0.5 * angle).fsin_cos();
        [c, axis[0] * s, axis[1] * s, axis[2] * s]
    } else if a[0] * b[0] + a[1] * b[1] + a[2] * b[2] > 0.0 {
        [1.0, 0.0, 0.0, 0.0]
    } else {
        // ortho_v3_v3 of the dominant axis, then a half turn about it.
        let ax = [a[0].abs(), a[1].abs(), a[2].abs()];
        let o = if ax[0] >= ax[1] && ax[0] >= ax[2] {
            [-a[1] - a[2], a[0], a[0]]
        } else if ax[1] >= ax[2] {
            [a[1], -a[0] - a[2], a[1]]
        } else {
            [a[2], a[2], -a[0] - a[1]]
        };
        let (o, ol) = normalize3(o);
        if ol == 0.0 {
            [1.0, 0.0, 0.0, 0.0]
        } else {
            let (s, c) = (0.5 * std::f32::consts::PI).fsin_cos();
            [c, o[0] * s, o[1] * s, o[2] * s]
        }
    };
    cos.iter()
        .map(|r| {
            let t0 = -q[1] * r[0] - q[2] * r[1] - q[3] * r[2];
            let t1 = q[0] * r[0] + q[2] * r[2] - q[3] * r[1];
            let t2 = q[0] * r[1] + q[3] * r[0] - q[1] * r[2];
            let r2 = q[0] * r[2] + q[1] * r[1] - q[2] * r[0];
            let x = t0 * -q[1] + t1 * q[0] - t2 * q[3] + r2 * q[2];
            let y = t0 * -q[2] + t2 * q[0] - r2 * q[1] + t1 * q[3];
            [x, y]
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// uvcalc_lightmap.lightmap_uvpack
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// Blender's KD-tree (BLI_kdtree.hh, 3D, f32), as `mathutils.kdtree` uses it: the triangle
// pairing depends on which of several equal candidates it finds first.

const KD_UNSET: u32 = u32::MAX;

struct KdNode {
    left: u32,
    right: u32,
    co: [f32; 3],
    index: usize,
    d: usize,
}

struct KdTree {
    nodes: Vec<KdNode>,
    root: u32,
}

fn dist_sq3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (x, y, z) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    x * x + y * y + z * z
}

impl KdTree {
    fn new(points: &[[f32; 3]]) -> Self {
        let mut nodes: Vec<KdNode> = points.iter().enumerate().map(|(index, &co)| KdNode { left: KD_UNSET, right: KD_UNSET, co, index, d: 0 }).collect();
        let n = nodes.len();
        let root = Self::balance(&mut nodes, 0, n, 0);
        KdTree { nodes, root }
    }

    /// `kdtree_balance`: quick-select around the median on `axis`, recursively.
    fn balance(nodes: &mut [KdNode], ofs: usize, len: usize, axis: usize) -> u32 {
        if len == 0 {
            return KD_UNSET;
        }
        if len == 1 {
            return ofs as u32;
        }
        let s = &mut nodes[ofs..ofs + len];
        let (mut left, mut right, median) = (0isize, len as isize - 1, len / 2);
        let swap_head = |s: &mut [KdNode], a: usize, b: usize| {
            // Swaps left/right/co/index but not `d`, as Blender's KDTreeNode_head swap.
            let (l, r, c, ix) = (s[a].left, s[a].right, s[a].co, s[a].index);
            s[a].left = s[b].left;
            s[a].right = s[b].right;
            s[a].co = s[b].co;
            s[a].index = s[b].index;
            s[b].left = l;
            s[b].right = r;
            s[b].co = c;
            s[b].index = ix;
        };
        while right > left {
            let co = s[right as usize].co[axis];
            let mut i = left - 1;
            let mut j = right;
            loop {
                i += 1;
                while s[i as usize].co[axis] < co {
                    i += 1;
                }
                j -= 1;
                while s[j as usize].co[axis] > co && j > left {
                    j -= 1;
                }
                if i >= j {
                    break;
                }
                swap_head(s, i as usize, j as usize);
            }
            swap_head(s, i as usize, right as usize);
            if i >= median as isize {
                right = i - 1;
            }
            if i <= median as isize {
                left = i + 1;
            }
        }
        s[median].d = axis;
        let next = (axis + 1) % 3;
        let l = Self::balance(nodes, ofs, median, next);
        let r = Self::balance(nodes, ofs + median + 1, len - (median + 1), next);
        nodes[ofs + median].left = l;
        nodes[ofs + median].right = r;
        (median + ofs) as u32
    }

    /// `kdtree_find_nearest_cb` with a keep/skip filter: (index, distance).
    fn find_nearest(&self, co: [f32; 3], keep: impl Fn(usize) -> bool) -> Option<(usize, f32)> {
        if self.root == KD_UNSET {
            return None;
        }
        let mut min_dist = f32::MAX;
        let mut min_node: Option<usize> = None;
        let mut stack: Vec<u32> = vec![self.root];
        while let Some(ni) = stack.pop() {
            let node = &self.nodes[ni as usize];
            let mut cur = node.co[node.d] - co[node.d];
            let test = |ni: usize, min_dist: &mut f32, min_node: &mut Option<usize>| {
                let n = &self.nodes[ni];
                let dsq = dist_sq3(n.co, co);
                if dsq < *min_dist && keep(n.index) {
                    *min_dist = dsq;
                    *min_node = Some(ni);
                }
            };
            if cur < 0.0 {
                cur = -cur * cur;
                if -cur < min_dist {
                    test(ni as usize, &mut min_dist, &mut min_node);
                    if node.left != KD_UNSET {
                        stack.push(node.left);
                    }
                }
                if node.right != KD_UNSET {
                    stack.push(node.right);
                }
            } else {
                cur *= cur;
                if cur < min_dist {
                    test(ni as usize, &mut min_dist, &mut min_node);
                    if node.right != KD_UNSET {
                        stack.push(node.right);
                    }
                }
                if node.left != KD_UNSET {
                    stack.push(node.left);
                }
            }
        }
        min_node.map(|n| (self.nodes[n].index, min_dist.sqrt()))
    }

    /// `kdtree_range_search`: indices within `range`, sorted by distance with the CRT qsort.
    fn range(&self, co: [f32; 3], range: f32) -> Vec<usize> {
        let mut found: Vec<(f32, usize)> = Vec::new();
        if self.root == KD_UNSET {
            return Vec::new();
        }
        let range_sq = range * range;
        let mut stack: Vec<u32> = vec![self.root];
        while let Some(ni) = stack.pop() {
            let node = &self.nodes[ni as usize];
            if co[node.d] + range < node.co[node.d] {
                if node.left != KD_UNSET {
                    stack.push(node.left);
                }
            } else if co[node.d] - range > node.co[node.d] {
                if node.right != KD_UNSET {
                    stack.push(node.right);
                }
            } else {
                let dsq = dist_sq3(co, node.co);
                if dsq <= range_sq {
                    found.push((dsq.sqrt(), node.index));
                }
                if node.left != KD_UNSET {
                    stack.push(node.left);
                }
                if node.right != KD_UNSET {
                    stack.push(node.right);
                }
            }
        }
        msvc_qsort(&mut found, &mut |a, b| if a.0 < b.0 { -1 } else if a.0 > b.0 { 1 } else { 0 });
        found.into_iter().map(|f| f.1).collect()
    }
}

#[derive(Clone, Copy)]
struct Tri {
    face: usize,
    lens: [f64; 3],
    ord: [usize; 3],
}

enum Kind {
    /// A quad: its corners in the order `place` writes them (turned by `spin`).
    Quad { face: usize, corners: [usize; 4] },
    /// An n-gon with its corners already fitted into the unit square.
    Ngon { face: usize, uv: Vec<[f32; 2]> },
    /// One or two triangles sharing a box.
    Tris(Tri, Option<Tri>),
    /// Two or four boxes joined into one.
    Group(Vec<usize>),
}

struct Pf {
    kind: Kind,
    w: f64,
    h: f64,
    xoff: f64,
    yoff: f64,
    has_parent: bool,
    rot: bool,
}

fn f32v(p: Vec3) -> [f32; 3] {
    [p.x as f32, p.y as f32, p.z as f32]
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `Vector.length` of a single-precision vector.
fn len3(v: [f32; 3]) -> f64 {
    // `dot_vn_vn`: f32 products summed in f64 from the last component.
    (0.0f64 + (v[2] * v[2]) as f64 + (v[1] * v[1]) as f64 + (v[0] * v[0]) as f64).sqrt()
}

/// `Vector.angle(other, pi)`.
fn angle3(a: [f32; 3], b: [f32; 3]) -> f64 {
    let (mut d, mut sa, mut sb) = (0.0f64, 0.0f64, 0.0f64);
    for k in 0..3 {
        sa += a[k] as f64 * a[k] as f64;
        sb += b[k] as f64 * b[k] as f64;
        d += a[k] as f64 * b[k] as f64;
    }
    if sa == 0.0 || sb == 0.0 {
        return std::f64::consts::PI;
    }
    let x = (d / (sa.sqrt() * sb.sqrt())) as f32;
    (if x <= -1.0 {
        std::f32::consts::PI
    } else if x >= 1.0 {
        0.0
    } else {
        x.facos()
    }) as f64
}

fn spin(pfs: &mut [Pf], i: usize) {
    let children = match &mut pfs[i].kind {
        Kind::Quad { corners, .. } => {
            corners.rotate_left(1);
            Vec::new()
        }
        Kind::Group(c) => c.clone(),
        _ => Vec::new(),
    };
    let p = &mut pfs[i];
    std::mem::swap(&mut p.w, &mut p.h);
    std::mem::swap(&mut p.xoff, &mut p.yoff);
    p.rot = !p.rot;
    for c in children {
        spin(pfs, c);
    }
}

/// A box of 2 (tall, side by side) or 4 (square) equal boxes.
fn group(pfs: &mut Vec<Pf>, data: Vec<usize>) -> usize {
    let (w, h);
    if data.len() == 2 {
        pfs[data[1]].xoff = pfs[data[0]].w;
        w = pfs[data[0]].w * 2.0;
        h = pfs[data[0]].h;
    } else {
        let d = pfs[data[0]].w;
        pfs[data[1]].xoff += d;
        pfs[data[2]].yoff += d;
        pfs[data[3]].xoff += d;
        pfs[data[3]].yoff += d;
        w = d * 2.0;
        h = d * 2.0;
    }
    for &c in &data {
        pfs[c].has_parent = true;
    }
    pfs.push(Pf { kind: Kind::Group(data), w, h, xoff: 0.0, yoff: 0.0, has_parent: false, rot: false });
    pfs.len() - 1
}

struct Placer<'a> {
    mesh: &'a PolyMesh,
    cos: &'a [[f32; 3]],
    uvs: &'a mut [Vec<[f32; 2]>],
    xfac: f64,
    yfac: f64,
    mw: f64,
    mh: f64,
}

impl Placer<'_> {
    fn place(&mut self, pfs: &[Pf], i: usize, xoff: f64, yoff: f64) {
        let pf = &pfs[i];
        let (xoff, yoff) = (xoff + pf.xoff, yoff + pf.yoff);
        if let Kind::Group(ch) = &pf.kind {
            for &c in ch {
                self.place(pfs, c, xoff, yoff);
            }
            return;
        }
        let x1 = xoff / self.xfac + self.mw;
        let x2 = (xoff + pf.w) / self.xfac - self.mw;
        let y1 = yoff / self.yfac + self.mh;
        let y2 = (yoff + pf.h) / self.yfac - self.mh;
        let (mw, mh) = (self.mw, self.mh);
        match &pf.kind {
            Kind::Tris(t1, t2) => {
                self.set_tri(t1.face, pf.rot, [x1, y1], [x1, y2 - mh], [x2 - mw, y1]);
                if let Some(t2) = t2 {
                    self.set_tri(t2.face, pf.rot, [x2, y2], [x2, y1 + mh], [x1 + mw, y2]);
                }
            }
            Kind::Quad { face, corners } => {
                let u = &mut self.uvs[*face];
                u[corners[1]] = [x1 as f32, y1 as f32];
                u[corners[2]] = [x1 as f32, y2 as f32];
                u[corners[3]] = [x2 as f32, y2 as f32];
                u[corners[0]] = [x2 as f32, y1 as f32];
            }
            Kind::Ngon { face, uv } => {
                let (xs, ys) = (x2 - x1, y2 - y1);
                for (k, p) in uv.iter().enumerate() {
                    self.uvs[*face][k] = [(x1 + p[0] as f64 * xs) as f32, (y1 + p[1] as f64 * ys) as f32];
                }
            }
            Kind::Group(_) => {}
        }
    }

    /// The corners of a triangle by angle: the largest gets `p1`.
    fn set_tri(&mut self, f: usize, rot: bool, p1: [f64; 2], p2: [f64; 2], p3: [f64; 2]) {
        let v = &self.mesh.faces[f].verts;
        let (a, b, c) = (self.cos[v[0]], self.cos[v[1]], self.cos[v[2]]);
        let a1 = angle3(sub3(b, a), sub3(c, a));
        let a2 = angle3(sub3(a, b), sub3(c, b));
        let a3 = std::f64::consts::PI - (a1 + a2);
        let mut ang = [(a1, 0usize), (a2, 1), (a3, 2)];
        ang.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(Ordering::Equal).then(x.1.cmp(&y.1)));
        let i = [ang[0].1, ang[1].1, ang[2].1];
        let u = &mut self.uvs[f];
        let f2 = |p: [f64; 2]| [p[0] as f32, p[1] as f32];
        u[i[2]] = f2(p1);
        if rot {
            u[i[1]] = f2(p2);
            u[i[0]] = f2(p3);
        } else {
            u[i[0]] = f2(p2);
            u[i[1]] = f2(p3);
        }
    }
}

/// Insertion-ordered map, as Python's dict.
struct OrderedMap<K: PartialEq + Copy> {
    items: Vec<(K, Vec<usize>)>,
}

impl<K: PartialEq + Copy> OrderedMap<K> {
    fn push(&mut self, k: K, v: usize) {
        match self.items.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1.push(v),
            None => self.items.push((k, vec![v])),
        }
    }
}

/// Blender's Lightmap Pack on the `faces` of `mesh` (all faces when `None`): writes their UVs.
/// `margin` is the inset of each face as a fraction of the map (Blender's Margin `m` gives
/// `1 / int(100 / m)`), `quality` its Pack Quality (1..48: the largest group of boxes is
/// 1/quality of the map). Returns the number of faces and the share of the unit square they
/// cover.
pub fn lightmap_pack(mesh: &mut PolyMesh, margin: f64, quality: usize, faces: Option<Vec<usize>>) -> Result<(usize, f64), String> {
    if !(margin.is_finite() && margin > 0.0 && margin < 0.5) {
        return Err("lightmap_pack: margin must be between 0 and 0.5 of the map".into());
    }
    let box_div = quality.clamp(1, 48) as f64;
    let margin_div = (1.0 / margin).round();
    let sel: Vec<usize> = match faces {
        Some(f) => {
            let mut f = f;
            f.sort_unstable();
            f.dedup();
            if let Some(&bad) = f.iter().find(|&&x| x >= mesh.faces.len()) {
                return Err(format!("lightmap_pack: face {bad} out of range"));
            }
            f
        }
        None => (0..mesh.faces.len()).collect(),
    };
    if sel.is_empty() {
        return Ok((0, 0.0));
    }
    let cos: Vec<[f32; 3]> = mesh.verts.iter().map(|&p| f32v(p)).collect();
    let mut uvs: Vec<Vec<[f32; 2]>> = mesh.faces.iter().map(|f| if f.uvs.len() == f.verts.len() { f.uvs.to_vec() } else { vec![[0.0, 0.0]; f.verts.len()] }).collect();
    let mut pfs: Vec<Pf> = Vec::new();
    let new_pf = |kind: Kind, w: f64, h: f64| Pf { kind, w, h, xoff: 0.0, yoff: 0.0, has_parent: false, rot: false };
    for &f in &sel {
        let v = &mesh.faces[f].verts;
        let c: Vec<[f32; 3]> = v.iter().map(|&i| cos[i]).collect();
        if v.len() == 4 {
            let w = (len3(sub3(c[0], c[1])) + len3(sub3(c[2], c[3]))) / 2.0;
            let h = (len3(sub3(c[1], c[2])) + len3(sub3(c[0], c[3]))) / 2.0;
            pfs.push(new_pf(Kind::Quad { face: f, corners: [0, 1, 2, 3] }, w, h));
        } else if v.len() > 4 {
            let n = newell_normal(&c);
            let c2 = project_to_z(n, &c);
            let angle = box_fit_2d(&c2);
            let (s, cs) = (angle.fsin(), angle.fcos());
            let r: Vec<[f32; 2]> = c2.iter().map(|p| [cs * p[0] - s * p[1], s * p[0] + cs * p[1]]).collect();
            let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
            for p in &r {
                x0 = x0.fmin(p[0] as f64);
                x1 = x1.fmax(p[0] as f64);
                y0 = y0.fmin(p[1] as f64);
                y1 = y1.fmax(p[1] as f64);
            }
            let (xs, ys) = (x1 - x0, y1 - y0);
            let uv: Vec<[f32; 2]> = if xs < 0.000_000_1 || ys < 0.000_000_1 {
                vec![[0.0, 0.0]; r.len()]
            } else {
                r.iter().map(|p| [((p[0] as f64 - x0) / xs) as f32, ((p[1] as f64 - y0) / ys) as f32]).collect()
            };
            pfs.push(new_pf(Kind::Ngon { face: f, uv }, xs, ys));
        }
    }
    // Triangles, paired by their sorted edge lengths.
    let tris: Vec<Tri> = sel
        .iter()
        .filter(|&&f| mesh.faces[f].verts.len() == 3)
        .map(|&f| {
            let v = &mesh.faces[f].verts;
            let c = [cos[v[0]], cos[v[1]], cos[v[2]]];
            let lens = [len3(sub3(c[0], c[1])), len3(sub3(c[1], c[2])), len3(sub3(c[2], c[0]))];
            let first = |pick: &dyn Fn(f64, f64) -> bool| {
                let mut b = 0;
                for i in 1..3 {
                    if pick(lens[i], lens[b]) {
                        b = i;
                    }
                }
                b
            };
            let lmin = first(&|a, b| a < b);
            let lmax = first(&|a, b| a > b);
            let lmid = (0..3).find(|&i| i != lmin && i != lmax).unwrap_or(0);
            Tri { face: f, lens, ord: [lmin, lmid, lmax] }
        })
        .collect();
    if !tris.is_empty() {
        let keys: Vec<[f32; 3]> = tris.iter().map(|t| [t.lens[t.ord[0]] as f32, t.lens[t.ord[1]] as f32, t.lens[t.ord[2]] as f32]).collect();
        let kd = KdTree::new(&keys);
        let pair = |a: Tri, b: Tri| new_pf(Kind::Tris(a, Some(b)), (a.lens[a.ord[0]] + b.lens[b.ord[0]]) / 2.0, (a.lens[a.ord[1]] + b.lens[b.ord[1]]) / 2.0);
        let mut added = vec![false; tris.len()];
        for i in 0..tris.len() {
            if added[i] {
                continue;
            }
            added[i] = true;
            let found = kd.find_nearest(keys[i], |ix| !added[ix]);
            // Blender treats index 0 as "none" too; it is always taken first, so never found.
            let Some((nearest, d)) = found.filter(|f| f.0 > 0) else {
                pfs.push(new_pf(Kind::Tris(tris[i], None), tris[i].lens[0], tris[i].lens[1]));
                break;
            };
            pfs.push(pair(tris[i], tris[nearest]));
            added[nearest] = true;
            const EQ: f32 = 0.000_01;
            if d < EQ {
                let cl: Vec<usize> = kd.range(keys[i], EQ).into_iter().filter(|&t| !added[t]).collect();
                if cl.len() > 1 {
                    for k in (0..cl.len() - cl.len() % 2).step_by(2) {
                        pfs.push(pair(tris[cl[k]], tris[cl[k + 1]]));
                        added[cl[k]] = true;
                        added[cl[k + 1]] = true;
                    }
                }
            }
        }
    }
    // Power-of-two lengths from the largest face down.
    let (mut max_area, mut min_area, mut tot_area) = (0.0f64, 100_000_000.0f64, 0.0f64);
    for &f in &sel {
        let a = mesh.face_area(f);
        max_area = max_area.fmax(a);
        min_area = min_area.fmin(a);
        tot_area += a;
    }
    let (max_len, min_len, side_len) = (max_area.sqrt(), min_area.sqrt(), tot_area.sqrt());
    let mut lengths: Vec<f64> = Vec::new();
    let mut cur = max_len;
    while cur > min_len {
        lengths.push(cur);
        cur /= 2.0;
        if cur / 4.0 < side_len / margin_div {
            break;
        }
    }
    if lengths.is_empty() {
        lengths.push(cur);
    }
    // (length, int), ascending: the smallest length is 1, each doubling doubles the int.
    let mut l2i: Vec<(f64, f64)> = Vec::new();
    let mut li = 1.0;
    for &l in lengths.iter().rev() {
        l2i.push((l, li));
        li *= 2.0;
    }
    l2i.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n_leaf = pfs.len();
    for i in 0..n_leaf {
        let (w, h) = (pfs[i].w, pfs[i].h);
        let (mut bw, mut bh) = (1_000_000_000.0f64, 1_000_000_000.0f64);
        let (mut nw, mut nh) = (0.0, 0.0);
        for &(l, k) in &l2i {
            let d = (l - w).abs();
            if d < bw {
                bw = d;
                nw = k;
            }
            let d = (l - h).abs();
            if d < bh {
                bh = d;
                nh = k;
            }
        }
        pfs[i].w = nw;
        pfs[i].h = nh;
        if nw > nh {
            spin(&mut pfs, i);
        }
    }
    // Group equal boxes: tall ones in pairs, square ones in fours.
    let mut even: OrderedMap<u64> = OrderedMap { items: Vec::new() };
    let mut odd: OrderedMap<(u64, u64)> = OrderedMap { items: Vec::new() };
    for (i, pf) in pfs.iter().enumerate().take(n_leaf) {
        let (w, h) = (pf.w, pf.h);
        if w == h {
            even.push(w as u64, i);
        } else {
            odd.push((w as u64, h as u64), i);
        }
    }
    let factor = l2i[0].0;
    let (max_int, mut ok) = if factor > 0.0 { (((side_len / factor) / box_div).trunc(), true) } else { (0.0, false) };
    while ok {
        ok = false;
        let n_odd = odd.items.len();
        for k in 0..n_odd {
            let d = odd.items[k].0;
            if (d.1 as f64) < max_int {
                while odd.items[k].1.len() >= 2 {
                    ok = true;
                    let a = odd.items[k].1.pop().expect("two boxes");
                    let b = odd.items[k].1.pop().expect("two boxes");
                    let g = group(&mut pfs, vec![a, b]);
                    let (w, h) = (pfs[g].w, pfs[g].h);
                    if w == h {
                        even.push(w as u64, g);
                    } else {
                        odd.push((w as u64, h as u64), g);
                    }
                }
            }
        }
        let n_even = even.items.len();
        for k in 0..n_even {
            let d = even.items[k].0;
            if (d as f64) < max_int {
                let mut list = std::mem::take(&mut even.items[k].1);
                list.sort_by_key(|&b| match &pfs[b].kind {
                    Kind::Group(c) => c.len(),
                    _ => 0,
                });
                even.items[k].1 = list;
                while even.items[k].1.len() >= 4 {
                    ok = true;
                    let mut four = Vec::with_capacity(4);
                    for _ in 0..4 {
                        four.push(even.items[k].1.pop().expect("four boxes"));
                    }
                    let g = group(&mut pfs, four);
                    let w = pfs[g].w;
                    even.push(w as u64, g);
                }
            }
        }
    }
    let top: Vec<usize> = (0..pfs.len()).filter(|&i| !pfs[i].has_parent).collect();
    // Turn every second tall box, from the end.
    let mut d = 0;
    for &i in top.iter().rev() {
        if pfs[i].w != pfs[i].h {
            d += 1;
            if d % 2 == 1 {
                spin(&mut pfs, i);
            }
        }
    }
    let sizes: Vec<(f32, f32)> = top.iter().map(|&i| (pfs[i].w as f32, pfs[i].h as f32)).collect();
    let (pos, pw, ph) = box_pack_2d(&sizes, true);
    let (pw, ph) = (pw as f64, ph as f64);
    let mut placer = Placer { mesh, cos: &cos, uvs: &mut uvs, xfac: pw, yfac: ph, mw: (pw / margin_div) / pw, mh: (ph / margin_div) / ph };
    for (k, &i) in top.iter().enumerate() {
        placer.place(&pfs, i, pos[k].0 as f64, pos[k].1 as f64);
    }
    let mut covered = 0.0;
    for &f in &sel {
        let u = &uvs[f];
        let n = u.len();
        let mut a = 0.0f64;
        for i in 0..n {
            let (p, q) = (u[i], u[(i + 1) % n]);
            a += p[0] as f64 * q[1] as f64 - q[0] as f64 * p[1] as f64;
        }
        covered += a.abs() / 2.0;
    }
    for &f in &sel {
        mesh.faces[f].uvs = std::mem::take(&mut uvs[f]);
    }
    Ok((sel.len(), covered.fmin(1.0)))
}
