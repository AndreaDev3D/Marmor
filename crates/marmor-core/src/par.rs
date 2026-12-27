//! Work spread over the cores. Results always come back in the order of the work, so nothing a
//! caller sees depends on how many cores there are.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

/// Run `work(i)` for `0..n` on every core (one after the other on WASM).
pub(crate) fn each<T: Send>(n: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    #[cfg(not(target_arch = "wasm32"))]
    if n > 1 {
        use rayon::prelude::*;
        return (0..n).into_par_iter().with_max_len(1).map(&work).collect();
    }
    (0..n).map(work).collect()
}

/// Run `work` on `0..n` in runs of `grain`: a run should take a good part of a millisecond, or
/// handing it out costs more than it saves.
pub(crate) fn runs<T: Send>(n: usize, grain: usize, work: impl Fn(Range<usize>) -> T + Sync) -> Vec<T> {
    each(n.div_ceil(grain.max(1)), |k| work(k * grain..((k + 1) * grain).min(n)))
}

/// A search in [`runs`] that ends at the first find, or when the runs up to there have done more
/// than `budget` units of work. A run stops early only where it no longer counts: past a find, or
/// when it and the runs before it are over the budget. So the outcome, read in the order of the
/// runs, is the one of a single core, without every run spending the whole budget by itself.
pub(crate) struct Search {
    done: Vec<AtomicU64>,
    found: AtomicUsize,
    budget: u64,
}

impl Search {
    /// Units of work between two looks at what the other runs have done.
    const STEP: u64 = 50_000;

    pub(crate) fn new(n: usize, grain: usize, budget: u64) -> Search {
        Search { done: (0..n.div_ceil(grain.max(1))).map(|_| AtomicU64::new(0)).collect(), found: AtomicUsize::new(usize::MAX), budget }
    }

    /// Whether run `k`, with `work` units done, still counts.
    fn counts(&self, k: usize, work: u64) -> bool {
        self.done[k].store(work, Relaxed);
        k <= self.found.load(Relaxed) && self.done[..=k].iter().fold(0u64, |s, d| s.saturating_add(d.load(Relaxed))) <= self.budget
    }

    /// Go through `items` as run `k`. `look` returns the work an item took and what it found.
    pub(crate) fn run<T>(&self, k: usize, items: Range<usize>, mut look: impl FnMut(usize) -> (u64, Option<T>)) -> (u64, Option<T>) {
        let (mut work, mut next) = (0u64, 0u64);
        for i in items {
            if work >= next {
                if !self.counts(k, work) {
                    return (work, None);
                }
                next = work + Self::STEP;
            }
            let (w, find) = look(i);
            work = work.saturating_add(w);
            if find.is_some() {
                self.found.fetch_min(k, Relaxed);
                return (work, find);
            }
        }
        self.done[k].store(work, Relaxed);
        (work, None)
    }
}

/// Sort on every core. Equal entries must be the same in every way: their order is not kept.
pub(crate) fn sort<T: Ord + Send>(v: &mut [T]) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        v.par_sort_unstable();
    }
    #[cfg(target_arch = "wasm32")]
    v.sort_unstable();
}

/// Two pieces of work, side by side when `worth`.
pub(crate) fn both<A: Send, B: Send>(worth: bool, a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B + Send) -> (A, B) {
    #[cfg(not(target_arch = "wasm32"))]
    if worth {
        return rayon::join(a, b);
    }
    let _ = worth;
    let a = a();
    (a, b())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_keep_the_order_of_the_work() {
        assert_eq!(each(1000, |i| i * 2), (0..1000).map(|i| i * 2).collect::<Vec<_>>());
        let r = runs(1001, 10, |r| r.sum::<usize>());
        assert_eq!((r.len(), r.iter().sum::<usize>()), (101, 1000 * 1001 / 2));
        assert!(each(0, |i| i).is_empty() && runs(0, 5, |r| r.len()).is_empty());
        assert_eq!(both(true, || 1, || "b"), (1, "b"));
        let mut v: Vec<u32> = (0..5000).map(|i| i * 7919 % 5003).collect();
        sort(&mut v);
        assert!(v.windows(2).all(|w| w[0] <= w[1]));
    }

    /// Every budget and every place of the finds gives what one core gives, item after item.
    #[test]
    fn a_search_on_every_core_ends_where_one_core_ends() {
        let (n, grain) = (4000, 100);
        for (heavy, finds) in [(30_000u64, vec![]), (30_000, vec![1777, 3900]), (7, vec![250, 251]), (90_000, vec![0])] {
            for budget in [0, 5, 1000, 3_000_000, 53_400_000, u64::MAX] {
                let item = |i: usize| (heavy + i as u64 % 3, finds.contains(&i).then_some(i));
                let search = Search::new(n, grain, budget);
                let mut got = (0u64, None);
                for (w, f) in runs(n, grain, |r| search.run(r.start / grain, r, item)) {
                    got = (got.0 + w, f);
                    if got.0 > budget || f.is_some() {
                        break;
                    }
                }
                let mut one = (0u64, None);
                for i in 0..n {
                    let (w, f) = item(i);
                    one = (one.0 + w, f);
                    if one.0 > budget || f.is_some() {
                        break;
                    }
                }
                assert_eq!(got.0 > budget, one.0 > budget, "{heavy} {finds:?} {budget}");
                if one.0 <= budget {
                    assert_eq!(got, one, "{heavy} {finds:?} {budget}");
                }
            }
        }
    }
}
