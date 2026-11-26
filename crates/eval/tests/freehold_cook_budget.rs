//! Freehold: a runaway graph stops within its cook's budget, and the next cook works. The code
//! is a function graph in a pixel processor (one evaluation per pixel, each within upstream's
//! 100,000-step budget, so only a budget for the whole cook stops it). See
//! `materialcraft_nodes::freehold_budget`.

use materialcraft_core::{FunctionGraph, Graph, NodeId, Package, Value};
use materialcraft_eval::{Cache, Cooked, Options, cook};
use materialcraft_nodes::freehold_budget;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The budgets are process-wide settings: one test at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn no_res(_: &str) -> Option<materialcraft_image::Image> {
    None
}

/// A function that loops `iterations` times per pixel and returns 0.0: each evaluation stays
/// within the interpreter's own step budget, so it finishes, slowly.
fn busy(iterations: i32) -> FunctionGraph {
    let mut f = FunctionGraph::default();
    let zero = f.add_constant(Value::Int(0));
    let never = f.add_constant(Value::Bool(false));
    let one = f.add_constant(Value::Int(1));
    let spin = f.add("while", &[zero, never, one], Some(Value::Int(iterations)));
    f.output = Some(f.add("tofloat", &[spin], None));
    f
}

/// A package with `count` pixel processors at 2^`log2` pixels a side, the i-th running
/// `busy(iterations + i)` (each node differs, so none is served from another's cache entry).
fn processors(log2: u32, count: usize, color: bool, iterations: i32) -> (Package, Vec<NodeId>) {
    let mut g = Graph::new("budget");
    g.size = [log2, log2];
    let ids = (0..count)
        .map(|i| {
            let id = g.add_node("pixel_processor", [i as f32 * 150.0, 0.0]);
            let node = g.node_mut(id).expect("the node just added");
            node.params.insert("function".into(), Value::Function(Box::new(busy(iterations + i as i32))));
            node.params.insert("color_mode".into(), Value::Bool(color));
            id
        })
        .collect();
    let mut p = Package::new("budget");
    p.graphs.push(g);
    (p, ids)
}

fn error_of(cooked: &Cooked, id: NodeId) -> Option<String> {
    cooked.nodes.get(&id).and_then(|r| r.error.clone())
}

/// A small, ordinary cook: every node cooks without an error.
fn an_ordinary_cook_works() {
    let (p, ids) = processors(6, 2, true, 3);
    let cooked = cook(&p, 0, &Options::new(&no_res), &Mutex::new(Cache::default()));
    for id in ids {
        assert_eq!(error_of(&cooked, id), None, "an ordinary cook after a stopped one");
    }
}

#[test]
fn an_endless_pixel_processor_stops_within_the_time_budget() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(freehold_budget::DEFAULT_SECONDS < 120, "below Freehold Texture's 120 s cook timeout");
    freehold_budget::set_seconds(3);
    // 8192 x 8192 pixels of 10,000 loop turns each: days of work without the budget.
    let (p, ids) = processors(13, 3, false, 10_000);
    let started = Instant::now();
    let cooked = cook(&p, 0, &Options::new(&no_res), &Mutex::new(Cache::default()));
    let took = started.elapsed();
    freehold_budget::set_seconds(0);
    assert!(took < Duration::from_secs(20), "stopped after {took:?}, budget 3 s");
    for id in &ids {
        let error = error_of(&cooked, *id).unwrap_or_default();
        assert!(error.contains("exceeded its budget"), "{id:?}: {error:?}");
    }
    an_ordinary_cook_works();
}

#[test]
fn the_apps_cancel_stops_a_running_pixel_processor() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    freehold_budget::set_seconds(600);
    let flag = std::sync::Arc::new(AtomicBool::new(false));
    let setter = flag.clone();
    let cancel_after = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        setter.store(true, Ordering::Relaxed);
    });
    let (p, ids) = processors(13, 1, false, 10_000);
    let started = Instant::now();
    let cooked = {
        let _budget = freehold_budget::enter(Some(flag));
        cook(&p, 0, &Options::new(&no_res), &Mutex::new(Cache::default()))
    };
    let took = started.elapsed();
    freehold_budget::set_seconds(0);
    let _ = cancel_after.join();
    assert!(took < Duration::from_secs(15), "stopped after {took:?}, cancelled after 1 s");
    assert!(error_of(&cooked, ids[0]).unwrap_or_default().contains("cancelled"));
    an_ordinary_cook_works();
}

#[test]
fn a_graph_asking_for_huge_images_stops_at_the_memory_budget() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // One node of 8192 x 8192 colour pixels takes 1 GiB: over a 512 MiB budget, it never starts.
    freehold_budget::set_memory_bytes(512 << 20);
    let (p, ids) = processors(13, 1, true, 1);
    let started = Instant::now();
    let cooked = cook(&p, 0, &Options::new(&no_res), &Mutex::new(Cache::default()));
    assert!(started.elapsed() < Duration::from_secs(5), "refused before decoding a pixel");
    let error = error_of(&cooked, ids[0]).unwrap_or_default();
    assert!(error.contains("exceeded its budget") && error.contains("512 MiB"), "{error:?}");

    // Many 2048 x 2048 colour nodes (64 MiB each) under 300 MiB: the first few cook, then the
    // budget refuses the rest; the cook's images stay within the budget.
    freehold_budget::set_memory_bytes(300 << 20);
    let (p, ids) = processors(11, 12, true, 1);
    let cooked = cook(&p, 0, &Options::new(&no_res), &Mutex::new(Cache::default()));
    freehold_budget::set_memory_bytes(0);
    let cooked_ok = ids.iter().filter(|id| error_of(&cooked, **id).is_none()).count();
    let refused = ids.iter().filter(|id| error_of(&cooked, **id).is_some_and(|e| e.contains("exceeded its budget"))).count();
    assert!(cooked_ok >= 1 && refused >= 1 && cooked_ok + refused == ids.len(), "{cooked_ok} cooked, {refused} refused");
    assert!(cooked_ok as u64 * (64 << 20) <= 300 << 20, "{cooked_ok} nodes of 64 MiB within 300 MiB");
    an_ordinary_cook_works();
}

/// At the default budget (4 GiB, no setting): eight 8192 x 8192 colour nodes (1 GiB each) would
/// take 8 GiB. Four cook, the other four are refused before a pixel is allocated, and the next cook
/// works. The process's images peak at the budget (the live check samples the machine's free
/// memory while this runs). It allocates the whole default budget (4 GiB), so it doesn't run in the full suite,
/// where other test binaries and other sessions share the machine: run it alone with `--ignored`.
#[test]
#[ignore = "allocates the default 4 GiB budget: run alone with --ignored (materialcraft2-tools/memprobe.ps1)"]
fn a_huge_graph_stops_at_the_default_memory_budget() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    freehold_budget::set_memory_bytes(0);
    assert_eq!(freehold_budget::memory_bytes(), freehold_budget::DEFAULT_MEMORY_BYTES, "no FREEHOLD_MATERIAL_COOK_MEMORY_MB here");
    assert_eq!(freehold_budget::DEFAULT_MEMORY_BYTES, 4 << 30);
    let (p, ids) = processors(13, 8, true, 1);
    let cooked = cook(&p, 0, &Options::new(&no_res), &Mutex::new(Cache::default()));
    let ok = ids.iter().filter(|id| error_of(&cooked, **id).is_none()).count();
    let refused: Vec<String> = ids.iter().filter_map(|id| error_of(&cooked, *id)).collect();
    assert_eq!(ok, 4, "{refused:?}");
    assert_eq!(refused.len(), 4);
    for e in &refused {
        assert!(e.contains("exceeded its budget") && e.contains("4096 MiB") && e.contains("FREEHOLD_MATERIAL_COOK_MEMORY_MB"), "{e}");
    }
    drop(cooked);
    an_ordinary_cook_works();
}

#[test]
fn every_cook_starts_with_a_fresh_budget() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(freehold_budget::current().is_none(), "no budget outside a cook");
    {
        let _scope = freehold_budget::enter(None);
        let outer = freehold_budget::current().expect("a budget inside the scope");
        outer.spent(5);
        {
            // A cook inside a cook (a graph instance) keeps its parent's budget.
            let _inner = freehold_budget::enter(None);
            assert_eq!(freehold_budget::used(), 5);
        }
        assert_eq!(freehold_budget::used(), 5);
    }
    assert!(freehold_budget::current().is_none(), "the budget ends with its cook");
    an_ordinary_cook_works();
}
