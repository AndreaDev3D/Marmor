//! Animated GIFs: one palette for the whole film, chosen from its own colours, a fixed dither that
//! does not swim, and only the pixels that change from frame to frame. Whole numbers only, so the
//! bytes are the same on every computer.

/// The palette's last entry: "as in the frame before".
const SAME: u8 = 255;
/// Bits kept of each channel when colours are counted.
const BITS: u32 = 6;
/// Frames whose colours are looked at, at most.
const SAMPLES: usize = 24;

/// A film of `w` x `h` pixels that repeats without end. `draw(i)` gives frame `i` as RGB, top row
/// first; `delays`: how long each frame stays, in hundredths of a second.
pub fn film(w: usize, h: usize, delays: &[u16], draw: impl Fn(usize) -> Result<Vec<u8>, String> + Sync) -> Result<Vec<u8>, String> {
    let n = delays.len();
    if w == 0 || h == 0 || w > 65535 || h > 65535 || n == 0 {
        return Err("a GIF needs at least one frame of 1 to 65535 pixels a side".into());
    }
    let shot = |i: usize| draw(i).and_then(|f| if f.len() == w * h * 3 { Ok(f) } else { Err("the frames of a GIF must all have the same size".to_string()) });
    // The colours come from some frames spread over the film. A film is drawn a dozen frames at a
    // time, so a long one does not fill the memory.
    let step = n.div_ceil(SAMPLES);
    let mut drawn = crate::par::each(n.div_ceil(step), |k| shot(k * step)).into_iter().collect::<Result<Vec<_>, _>>()?;
    let palette = palette(&drawn);
    let sampled = crate::par::each(drawn.len(), |k| paint(&drawn[k], w, &palette));
    drawn.clear();
    let mut parts: Vec<Vec<u8>> = Vec::with_capacity(n);
    let mut before: Option<Vec<u8>> = None;
    for from in (0..n).step_by(12) {
        let count = 12.min(n - from);
        let now = crate::par::each(count, |k| match from + k {
            i if i % step == 0 => Ok(sampled[i / step].clone()),
            i => shot(i).map(|f| paint(&f, w, &palette)),
        });
        let now = now.into_iter().collect::<Result<Vec<_>, _>>()?;
        parts.extend(crate::par::each(count, |k| {
            let last = if k == 0 { before.as_deref() } else { Some(now[k - 1].as_slice()) };
            frame(&now[k], last, w, h, delays[from + k])
        }));
        before = now.into_iter().next_back();
    }
    let mut out = b"GIF89a".to_vec();
    out.extend((w as u16).to_le_bytes());
    out.extend((h as u16).to_le_bytes());
    // A palette of 256 colours, 8 bits a channel; background colour 0, square pixels.
    out.extend([0xF7, 0, 0]);
    out.extend(palette.iter().flatten());
    out.extend(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\x00\x00\x00");
    out.extend(parts.into_iter().flatten());
    out.push(0x3B);
    Ok(out)
}

fn cell(c: [u8; 3]) -> usize {
    let k = 8 - BITS;
    ((c[0] >> k) as usize) << (2 * BITS) | ((c[1] >> k) as usize) << BITS | (c[2] >> k) as usize
}

/// Up to 255 colours by median cut: the box of colours with the most pixels times width is halved
/// until there are enough boxes, and each gives its average.
fn palette(frames: &[Vec<u8>]) -> [[u8; 3]; 256] {
    // Count and sum per cell.
    let mut cells = vec![[0u64; 4]; 1 << (3 * BITS)];
    for f in frames {
        for p in f.chunks_exact(3) {
            let c = &mut cells[cell([p[0], p[1], p[2]])];
            c[0] += 1;
            for k in 0..3 {
                c[k + 1] += p[k] as u64;
            }
        }
    }
    let mut used: Vec<[u64; 4]> = cells.into_iter().filter(|c| c[0] > 0).collect();
    let average = |c: &[u64; 4], k: usize| c[k + 1] / c[0];
    // (range in `used`, channel to cut, how much the cut is worth)
    let weigh = |b: &[[u64; 4]]| -> (usize, u64) {
        let count: u64 = b.iter().map(|c| c[0]).sum();
        let wide = |k: usize| {
            let (lo, hi) = b.iter().fold((255, 0), |(lo, hi), c| (average(c, k).min(lo), average(c, k).max(hi)));
            // The eye sees green best and blue least.
            hi.saturating_sub(lo) * [3, 4, 2][k]
        };
        let k = (0..3).max_by_key(|&k| (wide(k), 2 - k)).unwrap_or(0);
        // The root of the count, so that small but colourful things keep their colours.
        (k, if b.len() < 2 { 0 } else { wide(k) * wide(k) * ((count as f64).sqrt() as u64 + 1) })
    };
    let mut boxes = vec![(0..used.len(), weigh(&used))];
    while boxes.len() < SAME as usize {
        let Some(i) = (0..boxes.len()).max_by_key(|&i| (boxes[i].1 .1, usize::MAX - i)) else { break };
        let (range, (k, worth)) = boxes[i].clone();
        if worth == 0 {
            break;
        }
        let b = &mut used[range.clone()];
        b.sort_by_key(|c| (average(c, k), average(c, (k + 1) % 3), average(c, (k + 2) % 3)));
        let half: u64 = b.iter().map(|c| c[0]).sum::<u64>() / 2;
        let mut sum = 0;
        let at = b.iter().position(|c| { sum += c[0]; sum > half }).unwrap_or(0).clamp(1, b.len() - 1);
        let (left, right) = (range.start..range.start + at, range.start + at..range.end);
        boxes[i] = (left.clone(), weigh(&used[left]));
        boxes.push((right.clone(), weigh(&used[right])));
    }
    let mut out = [[0u8; 3]; 256];
    for (o, (range, _)) in out.iter_mut().zip(&boxes) {
        let sum = used[range.clone()].iter().fold([0u64; 4], |s, c| std::array::from_fn(|k| s[k] + c[k]));
        *o = std::array::from_fn(|k| ((sum[k + 1] + sum[0] / 2) / sum[0].max(1)) as u8);
    }
    let last = out[boxes.len() - 1];
    out[boxes.len()..].fill(last);
    out
}

/// Palette numbers of a frame. The dither depends on the place alone, so what stands still stays
/// the same in every frame.
fn paint(rgb: &[u8], w: usize, palette: &[[u8; 3]; 256]) -> Vec<u8> {
    const BAYER: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let mut nearest = vec![u16::MAX; 1 << (3 * BITS)];
    let mut find = |c: [u8; 3]| -> u8 {
        let slot = &mut nearest[cell(c)];
        if *slot == u16::MAX {
            // Of the middle of the cell, so the first colour that falls into it decides nothing.
            let mid = |v: u8| ((v >> (8 - BITS)) << (8 - BITS)) as i32 + (1 << (7 - BITS));
            let c = c.map(mid);
            let far = |p: &[u8; 3]| -> i32 { (0..3).map(|k| (p[k] as i32 - c[k]).pow(2) * [3, 4, 2][k]).sum() };
            *slot = (0..SAME as usize).min_by_key(|&i| (far(&palette[i]), i)).unwrap_or(0) as u16;
        }
        *slot as u8
    };
    rgb.chunks_exact(3)
        .enumerate()
        .map(|(i, p)| {
            // -4 to 4: about half the distance between neighbouring colours of a smooth backdrop.
            let d = (BAYER[i / w % 4][i % w % 4] * 2 - 15) * 4 / 15;
            find([p[0], p[1], p[2]].map(|v| (v as i32 + d).clamp(0, 255) as u8))
        })
        .collect()
}

/// One frame: the rectangle that differs from the frame before, unchanged pixels left out.
fn frame(now: &[u8], before: Option<&[u8]>, w: usize, h: usize, delay: u16) -> Vec<u8> {
    let differs = |x: usize, y: usize| before.is_none_or(|b| b[y * w + x] != now[y * w + x]);
    let rows: Vec<usize> = (0..h).filter(|&y| (0..w).any(|x| differs(x, y))).collect();
    let (y0, y1) = (rows.first().copied().unwrap_or(0), rows.last().map_or(1, |y| y + 1));
    let x0 = (0..w).find(|&x| (y0..y1).any(|y| differs(x, y))).unwrap_or(0);
    let x1 = (x0..w).rev().find(|&x| (y0..y1).any(|y| differs(x, y))).map_or(x0 + 1, |x| x + 1);
    // Graphic control: leave the frame standing, colour SAME is see-through.
    let mut out = vec![0x21, 0xF9, 4, 0x05];
    out.extend(delay.to_le_bytes());
    out.extend([SAME, 0, 0x2C]);
    for v in [x0, y0, x1 - x0, y1 - y0] {
        out.extend((v as u16).to_le_bytes());
    }
    out.push(0);
    let data: Vec<u8> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| if differs(x, y) { now[y * w + x] } else { SAME }).collect();
    lzw(&data, &mut out);
    out
}

/// LZW as GIF wants it: codes of 9 to 12 bits, lowest bit first, in blocks of up to 255 bytes.
fn lzw(data: &[u8], out: &mut Vec<u8>) {
    const CLEAR: u32 = 256;
    const END: u32 = 257;
    const SLOTS: usize = 1 << 14;
    let mut packed: Vec<u8> = Vec::with_capacity(data.len() / 4);
    let (mut bits, mut held) = (0u32, 0u32);
    let mut put = |code: u32, width: u32, packed: &mut Vec<u8>| {
        bits |= code << held;
        held += width;
        while held >= 8 {
            packed.push(bits as u8);
            bits >>= 8;
            held -= 8;
        }
    };
    // Known strings: (code of the string without its last byte, last byte) -> code, open addressing.
    let mut keys = vec![u32::MAX; SLOTS];
    let mut codes = vec![0u16; SLOTS];
    let (mut next, mut width) = (END + 1, 9);
    put(CLEAR, width, &mut packed);
    let mut bytes = data.iter().copied();
    let Some(first) = bytes.next() else { return };
    let mut string = first as u32;
    for b in bytes {
        let key = string << 8 | b as u32;
        let mut slot = (key.wrapping_mul(0x9E37_79B1) >> 18) as usize;
        while keys[slot] != u32::MAX && keys[slot] != key {
            slot = (slot + 1) % SLOTS;
        }
        if keys[slot] == key {
            string = codes[slot] as u32;
            continue;
        }
        put(string, width, &mut packed);
        if next < 4096 {
            keys[slot] = key;
            codes[slot] = next as u16;
            // The reader learns each string one code later, so the width grows after this one.
            if next == 1 << width {
                width += 1;
            }
            next += 1;
        } else {
            put(CLEAR, width, &mut packed);
            keys.fill(u32::MAX);
            (next, width) = (END + 1, 9);
        }
        string = b as u32;
    }
    put(string, width, &mut packed);
    // The reader adds one more string after that code.
    if next == 1 << width && width < 12 {
        width += 1;
    }
    put(END, width, &mut packed);
    put(0, 7, &mut packed);
    out.push(8);
    for block in packed.chunks(255) {
        out.push(block.len() as u8);
        out.extend(block);
    }
    out.push(0);
}

#[cfg(test)]
mod tests {
    /// Reads a GIF back: the frames as the viewer shows them, with their delays.
    fn decode(gif: &[u8]) -> (usize, usize, Vec<(Vec<u8>, u16)>) {
        let u16_at = |i: usize| u16::from_le_bytes([gif[i], gif[i + 1]]) as usize;
        let (w, h) = (u16_at(6), u16_at(8));
        let palette: Vec<[u8; 3]> = gif[13..13 + 768].chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
        let mut at = 13 + 768;
        let mut canvas = vec![0u8; w * h * 3];
        let (mut delay, mut clear) = (0, None);
        let mut frames = Vec::new();
        loop {
            match gif[at] {
                0x3B => break,
                0x21 => {
                    if gif[at + 1] == 0xF9 {
                        delay = u16_at(at + 4) as u16;
                        clear = (gif[at + 3] & 1 == 1).then_some(gif[at + 6]);
                    }
                    at += 2;
                    while gif[at] != 0 {
                        at += 1 + gif[at] as usize;
                    }
                    at += 1;
                }
                0x2C => {
                    let (x0, y0, fw, fh) = (u16_at(at + 1), u16_at(at + 3), u16_at(at + 5), u16_at(at + 7));
                    assert!(x0 + fw <= w && y0 + fh <= h);
                    assert_eq!((gif[at + 9], gif[at + 10]), (0, 8));
                    at += 11;
                    let mut packed = Vec::new();
                    while gif[at] != 0 {
                        let n = gif[at] as usize;
                        packed.extend(&gif[at + 1..at + 1 + n]);
                        at += 1 + n;
                    }
                    at += 1;
                    let px = unpack(&packed);
                    assert_eq!(px.len(), fw * fh);
                    for (i, &p) in px.iter().enumerate().filter(|(_, p)| Some(**p) != clear) {
                        let to = ((y0 + i / fw) * w + x0 + i % fw) * 3;
                        canvas[to..to + 3].copy_from_slice(&palette[p as usize]);
                    }
                    frames.push((canvas.clone(), delay));
                }
                other => panic!("unknown block {other:#x} at {at}"),
            }
        }
        (w, h, frames)
    }

    fn unpack(data: &[u8]) -> Vec<u8> {
        let mut table: Vec<Vec<u8>> = Vec::new();
        let (mut width, mut bit) = (9usize, 0usize);
        let mut out = Vec::new();
        let mut last: Option<Vec<u8>> = None;
        loop {
            let code = (0..width).fold(0usize, |c, k| c | ((data[(bit + k) / 8] >> ((bit + k) % 8) & 1) as usize) << k);
            bit += width;
            if code == 256 {
                table = (0..=255u8).map(|b| vec![b]).chain([vec![], vec![]]).collect();
                (width, last) = (9, None);
                continue;
            }
            if code == 257 {
                return out;
            }
            let s = match (table.get(code), &last) {
                (Some(s), _) => s.clone(),
                (None, Some(l)) => { assert_eq!(code, table.len()); let mut s = l.clone(); s.push(l[0]); s }
                (None, None) => panic!("a code before its string"),
            };
            out.extend(&s);
            if let Some(mut l) = last.take().filter(|_| table.len() < 4096) {
                l.push(s[0]);
                table.push(l);
                if table.len() == 1 << width && width < 12 {
                    width += 1;
                }
            }
            last = Some(s);
        }
    }

    fn shapes(w: usize, h: usize, n: usize) -> Vec<Vec<u8>> {
        (0..n)
            .map(|t| {
                (0..w * h)
                    .flat_map(|i| {
                        let (x, y) = (i % w, i / w);
                        let inside = (x as i32 - 20 - 4 * t as i32).pow(2) + (y as i32 - 30).pow(2) < 150;
                        if inside { [200, 40, (x * 7 + y * 13) as u8] } else { [(x * 255 / w) as u8, 128, (y * 255 / h) as u8] }
                    })
                    .collect()
            })
            .collect()
    }

    fn encode(w: usize, h: usize, frames: &[Vec<u8>], delays: &[u16]) -> Result<Vec<u8>, String> {
        super::film(w, h, delays, |i| Ok(frames[i].clone()))
    }

    #[test]
    fn a_film_comes_back_as_it_was() {
        let (w, h) = (97, 61);
        let frames = shapes(w, h, 9);
        let gif = encode(w, h, &frames, &[4, 4, 4, 4, 4, 4, 4, 4, 100]).unwrap();
        let (gw, gh, back) = decode(&gif);
        assert_eq!((gw, gh, back.len(), back[8].1), (w, h, 9, 100));
        for (a, (b, _)) in frames.iter().zip(&back) {
            let off: Vec<i32> = a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).abs()).collect();
            let mean = off.iter().sum::<i32>() as f64 / off.len() as f64;
            assert!(mean < 9.0, "colours are {mean} levels off");
        }
        // More frames than are looked at for colours, and more than are drawn at once.
        let long = shapes(40, 30, 61);
        let back = decode(&encode(40, 30, &long, &[4; 61]).unwrap()).2;
        assert_eq!(back.len(), 61);
        assert!(long.iter().zip(&back).all(|(a, (b, _))| a.iter().zip(b).all(|(x, y)| (*x as i32 - *y as i32).abs() < 60)));
        // Only what moves is written again.
        let first = encode(w, h, &frames[..1], &[4]).unwrap().len() - 800;
        assert!(gif.len() - 800 < first * 5, "{} bytes for nine frames, {first} for one", gif.len());
    }

    #[test]
    fn long_and_empty_runs_survive_the_code_table() {
        // Noise fills the table of 4096 strings many times over; a still film has empty frames.
        let mut seed = 7u32;
        let noise: Vec<u8> = (0..300 * 200 * 3).map(|_| { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (seed >> 24) as u8 }).collect();
        let gif = encode(300, 200, &[noise.clone(), noise], &[10, 10]).unwrap();
        let (_, _, back) = decode(&gif);
        assert_eq!(back.len(), 2);
        assert!(back[0].0 == back[1].0);
        assert!(encode(4, 4, &[vec![0; 5]], &[1]).is_err());
        // Few colours are kept exactly but for the dither.
        let flat = encode(16, 16, &[vec![90; 768]], &[1]).unwrap();
        assert!(decode(&flat).2[0].0.iter().all(|v| *v == 90));
    }
}
