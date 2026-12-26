//! Work spread over the cores. Results always come back in the order of the work, so nothing a
//! caller sees depends on how many cores there are.

use std::ops::Range;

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
}
