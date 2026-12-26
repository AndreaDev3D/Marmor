//! Where the time goes: named scopes, asked for with `marmor eval --timings`. Off by default, and
//! then a scope costs one atomic read.

use std::cell::RefCell;
use crate::hash::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ON: AtomicBool = AtomicBool::new(false);
static ROWS: Mutex<Option<HashMap<(Kind, String), Row>>> = Mutex::new(None);

thread_local! {
    /// Time spent in the scopes inside each open scope of this thread.
    static INSIDE: RefCell<Vec<Duration>> = const { RefCell::new(Vec::new()) };
}

/// What a scope stands for: rows of one kind are listed together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// A statement of the script.
    Statement,
    /// An operation, or a stage inside one.
    Op,
}

#[derive(Debug, Clone, Copy, Default)]
struct Row {
    count: usize,
    /// With the scopes inside.
    total: Duration,
    /// Without them.
    own: Duration,
}

/// Start to measure, from zero.
pub fn start() {
    *ROWS.lock().unwrap_or_else(|e| e.into_inner()) = Some(HashMap::default());
    ON.store(true, Ordering::Relaxed);
}

/// Measures until it is dropped.
pub struct Scope(Option<(Kind, String, Instant)>);

/// Measure from here to the end of the block. `label` is only built when someone asked.
pub fn scope(kind: Kind, label: impl FnOnce() -> String) -> Scope {
    if !ON.load(Ordering::Relaxed) {
        return Scope(None);
    }
    INSIDE.with(|s| s.borrow_mut().push(Duration::ZERO));
    Scope(Some((kind, label(), Instant::now())))
}

/// A stage of an operation.
pub fn stage(label: &'static str) -> Scope {
    scope(Kind::Op, || label.to_string())
}

impl Scope {
    /// End this scope and go on with the next stage.
    pub fn next(&mut self, label: &'static str) {
        self.end();
        *self = stage(label);
    }

    fn end(&mut self) {
        let Some((kind, label, from)) = self.0.take() else { return };
        let total = from.elapsed();
        let inside = INSIDE.with(|s| {
            let mut s = s.borrow_mut();
            let inside = s.pop().unwrap_or_default();
            if let Some(outer) = s.last_mut() {
                *outer += total;
            }
            inside
        });
        if let Some(rows) = ROWS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            let r = rows.entry((kind, label)).or_default();
            r.count += 1;
            r.total += total;
            r.own += total.saturating_sub(inside);
        }
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        self.end();
    }
}

/// The slowest statements and operations as text, and stop measuring. `None` when nothing ran.
pub fn report(most: usize) -> Option<String> {
    ON.store(false, Ordering::Relaxed);
    let rows = ROWS.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    let mut rows: Vec<((Kind, String), Row)> = rows.into_iter().collect();
    let secs = |d: Duration| d.as_secs_f64();
    let all: f64 = rows.iter().filter(|r| r.0 .0 == Kind::Statement).map(|r| secs(r.1.total)).sum();
    if all <= 0.0 {
        return None;
    }
    let time = |d: Duration| if secs(d) >= 1.0 { format!("{:.2} s", secs(d)) } else { format!("{:.1} ms", secs(d) * 1e3) };
    let mut out = format!("timings: {:.2} s in {} statement(s)", all, rows.iter().filter(|r| r.0 .0 == Kind::Statement).map(|r| r.1.count).sum::<usize>());
    for (kind, title) in [(Kind::Statement, "slowest statements"), (Kind::Op, "by operation, without the operations inside")] {
        let key = |r: &Row| if kind == Kind::Statement { r.total } else { r.own };
        rows.sort_by(|a, b| key(&b.1).cmp(&key(&a.1)).then_with(|| a.0.cmp(&b.0)));
        out.push_str(&format!("\n  {title}:"));
        for ((_, label), r) in rows.iter().filter(|r| r.0 .0 == kind).take(most) {
            let n = if r.count > 1 { format!(" ({}x)", r.count) } else { String::new() };
            out.push_str(&format!("\n    {:>9}  {:>4.1} %  {label}{n}", time(key(r)), secs(key(r)) * 100.0 / all));
        }
    }
    Some(out)
}
