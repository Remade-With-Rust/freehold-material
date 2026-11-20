//! Freehold: every cook runs within a budget of time and memory, so code a document carries (the
//! function graphs of pixel processors, value processors, FX-maps and dynamic parameters) can't
//! keep the machine busy or fill its memory.
//!
//! The function interpreter has no file, network, process or host operation (its catalog is
//! closed; `freehold_function_sandbox` holds it), and each evaluation stops after 100,000 steps.
//! But a pixel processor runs one evaluation per pixel, up to 8192 x 8192 of them, and upstream
//! checked its cancel flag only between nodes. Here a cook (the outermost `materialcraft_eval::cook`
//! on a thread, with the graph instances inside it) gets one budget:
//! - **Time:** [`seconds`] of wall time from the start of the cook (100 s by default, below the
//!   120 s Freehold Texture gives a cook of a linked material, so Texture reports this budget's
//!   error rather than killing the program). Pixel processors check it every 64 pixels and
//!   FX-maps on every visit; no node starts once it is spent.
//! - **Memory:** [`memory_bytes`] for the images the cook's nodes produce (4 GiB by default). A
//!   node whose output (at 16 bytes a pixel, the most it can take) would pass it isn't cooked.
//! - **Cancel:** the app's cook thread hands its cancel flag to [`enter`], and the per-pixel loop
//!   checks it, so an edit stops a running pixel processor rather than waiting for it.
//!
//! A cook past its budget fails with an error that says so ("the graph exceeded its budget …").
//! The process is unharmed, and the next cook starts with a fresh budget.
//! `FREEHOLD_MATERIAL_COOK_SECONDS` and `FREEHOLD_MATERIAL_COOK_MEMORY_MB` change the defaults (a
//! person's choice for big exports); [`set_seconds`] and [`set_memory_bytes`] change them in process.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Seconds a cook may run by default.
pub const DEFAULT_SECONDS: u64 = 100;
/// Bytes of images a cook may produce by default (4 GiB: well under what this kind of machine has free,
/// so the budget is reached before the system pages hard).
pub const DEFAULT_MEMORY_BYTES: u64 = 4 << 30;
/// How every budget error starts, for callers that must fail rather than write a stopped cook's images.
pub const EXCEEDED: &str = "the graph exceeded its budget";
/// The most memory one pixel of a node's output can take (four 32-bit floats).
pub const BYTES_PER_PIXEL: u64 = 16;

static SECONDS: AtomicU64 = AtomicU64::new(0);
static MEMORY: AtomicU64 = AtomicU64::new(0);

fn from_env(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.trim().parse::<u64>().ok().filter(|v| *v > 0)
}

/// The time budget of a cook, in seconds.
pub fn seconds() -> u64 {
    match SECONDS.load(Ordering::Relaxed) {
        0 => from_env("FREEHOLD_MATERIAL_COOK_SECONDS").unwrap_or(DEFAULT_SECONDS),
        s => s,
    }
}

/// The memory budget of a cook, in bytes.
pub fn memory_bytes() -> u64 {
    match MEMORY.load(Ordering::Relaxed) {
        0 => from_env("FREEHOLD_MATERIAL_COOK_MEMORY_MB").map_or(DEFAULT_MEMORY_BYTES, |mb| mb.saturating_mul(1 << 20)),
        b => b,
    }
}

/// Sets the time budget of cooks that start from now on (0: back to the default).
pub fn set_seconds(seconds: u64) {
    SECONDS.store(seconds, Ordering::Relaxed);
}

/// Sets the memory budget of cooks that start from now on (0: back to the default).
pub fn set_memory_bytes(bytes: u64) {
    MEMORY.store(bytes, Ordering::Relaxed);
}

struct Inner {
    #[cfg(not(target_arch = "wasm32"))]
    deadline: std::time::Instant,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    seconds: u64,
    memory: u64,
    used: AtomicU64,
    cancel: Option<Arc<AtomicBool>>,
}

/// One cook's budget (cheap to clone; shared with the threads of a pixel processor).
#[derive(Clone)]
pub struct Budget(Arc<Inner>);

impl Budget {
    /// A budget starting now, with the current [`seconds`] and [`memory_bytes`].
    pub fn new(cancel: Option<Arc<AtomicBool>>) -> Self {
        let seconds = seconds();
        Budget(Arc::new(Inner {
            #[cfg(not(target_arch = "wasm32"))]
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(seconds),
            seconds,
            memory: memory_bytes(),
            used: AtomicU64::new(0),
            cancel,
        }))
    }

    /// Whether the cook may go on: not cancelled, and within its time.
    pub fn check(&self) -> Result<(), String> {
        if self.0.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("cancelled".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if std::time::Instant::now() >= self.0.deadline {
            return Err(format!("the graph exceeded its budget: it cooked for more than {} s, so it was stopped", self.0.seconds));
        }
        Ok(())
    }

    /// Whether a node of `w` x `h` pixels may start: [`Budget::check`], and room for its output.
    pub fn before_node(&self, w: u32, h: u32) -> Result<(), String> {
        self.check()?;
        let need = u64::from(w) * u64::from(h) * BYTES_PER_PIXEL;
        if self.0.used.load(Ordering::Relaxed).saturating_add(need) > self.0.memory {
            return Err(format!(
                "the graph exceeded its budget: its images would take more than {} MiB, so it was stopped (FREEHOLD_MATERIAL_COOK_MEMORY_MB allows more)",
                self.0.memory >> 20
            ));
        }
        Ok(())
    }

    /// Counts `bytes` of images a node produced.
    pub fn spent(&self, bytes: u64) {
        self.0.used.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Bytes of images counted so far.
    pub fn used(&self) -> u64 {
        self.0.used.load(Ordering::Relaxed)
    }

    /// Forgets what was counted after `mark` (a graph instance's inner images, dropped once it
    /// hands back its outputs).
    pub fn release_to(&self, mark: u64) {
        self.0.used.fetch_min(mark, Ordering::Relaxed);
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Budget>> = const { RefCell::new(None) };
}

/// The budget of the cook running on this thread, if any.
pub fn current() -> Option<Budget> {
    CURRENT.with(|c| c.borrow().clone())
}

/// [`Budget::check`] of the current cook (Ok outside a cook).
pub fn check_current() -> Result<(), String> {
    current().map_or(Ok(()), |b| b.check())
}

/// [`Budget::before_node`] of the current cook (Ok outside a cook).
pub fn before_node(w: u32, h: u32) -> Result<(), String> {
    current().map_or(Ok(()), |b| b.before_node(w, h))
}

/// [`Budget::spent`] of the current cook.
pub fn spent(bytes: u64) {
    if let Some(b) = current() {
        b.spent(bytes);
    }
}

/// [`Budget::used`] of the current cook (0 outside a cook).
pub fn used() -> u64 {
    current().map_or(0, |b| b.used())
}

/// [`Budget::release_to`] of the current cook.
pub fn release_to(mark: u64) {
    if let Some(b) = current() {
        b.release_to(mark);
    }
}

/// Holds a budget on this thread until dropped.
#[must_use = "the budget lasts while the scope is held"]
pub struct Scope {
    set: bool,
}

/// Starts a budget for the cook about to run on this thread, unless one is running (a graph
/// instance cooks within its parent's budget). `cancel` is checked inside pixel loops.
pub fn enter(cancel: Option<Arc<AtomicBool>>) -> Scope {
    CURRENT.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_some() {
            Scope { set: false }
        } else {
            *c = Some(Budget::new(cancel));
            Scope { set: true }
        }
    })
}

impl Drop for Scope {
    fn drop(&mut self) {
        if self.set {
            CURRENT.with(|c| *c.borrow_mut() = None);
        }
    }
}
