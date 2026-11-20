//! Freehold: a package a document refers to that isn't beside it or in this PC's link cache is asked for once when
//! a person opens the document in the app (from the app, or by starting the app with it, as a double-click does),
//! the answer is used and cached, and the author's own PC never asks. Agents never ask: the control channel opens
//! the same document without a dialog and is refused `file.locatePackage`, and a scripted launch isn't asked
//! about its document. The native dialogs are answered by the test, as in native_dialogs.test.rs. Written by
//! brandkit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use craft_dialogs::{Answer, Request};
use materialcraft_engine::core::{Graph, GraphInstance, Package};
use materialcraft_engine::formats::sbs::write_sbs;
use materialcraft_engine::freehold_paths::{missing_packages, set_link_cache_file};
use serde_json::json;

use crate::{MaterialCraftApp, UiState};

/// The link cache file is one setting for the process: these tests run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn one_at_a_time() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A folder with `elsewhere/far.sbs` (a library outside the document's folder) and `doc/main.sbs` instancing it,
/// saved by its author, whose link cache (`author.json`) learns where `far.sbs` is.
fn shared_document(name: &str) -> (PathBuf, String, PathBuf) {
    let dir = std::path::absolute(std::env::temp_dir().join(format!("fh-material-{name}-{}", std::process::id()))).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
    std::fs::create_dir_all(dir.join("doc")).unwrap();
    let far = dir.join("elsewhere").join("far.sbs");
    let mut library = Package::new("far");
    library.graphs.push(Graph::new("far"));
    std::fs::write(&far, write_sbs(&library).unwrap()).unwrap();
    let mut g = Graph::new("main");
    let id = g.add_node("graph_instance", [0.0, 0.0]);
    g.node_mut(id).unwrap().instance = Some(GraphInstance {
        label: String::new(),
        package: far.display().to_string(),
        graph: "far".into(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        defaults: BTreeMap::new(),
    });
    let mut main = Package::new("main");
    main.graphs.push(g);
    let doc = dir.join("doc").join("main.sbs").display().to_string();
    std::fs::write(&doc, write_sbs(&main).unwrap()).unwrap();
    set_link_cache_file(Some(dir.join("author.json")));
    let mut author = materialcraft_engine::sample_session();
    materialcraft_engine::execute(&mut author, "file.open", &json!({"path": doc})).unwrap();
    materialcraft_engine::execute(&mut author, "file.save", &json!({})).unwrap();
    assert!(!std::fs::read_to_string(&doc).unwrap().contains("elsewhere"), "saved by name only");
    (dir, doc, far)
}

fn app() -> MaterialCraftApp {
    MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default())
}

/// Every dialog is answered with `answer` and counted in `asked`.
fn answer_with(app: &mut MaterialCraftApp, asked: &Arc<AtomicUsize>, answer: Option<PathBuf>) {
    let asked = asked.clone();
    app.dialogs.set_override(Some(Box::new(move |_: &Request| {
        asked.fetch_add(1, Ordering::SeqCst);
        answer.clone().map_or(Answer::Cancelled, |path| Answer::Paths(vec![path]))
    })));
}

/// Shows the queued dialogs (the override answers them) and hands the answers to the app.
fn settle(app: &mut MaterialCraftApp) {
    for _ in 0..4 {
        app.dialogs.show_pending(None::<&eframe::Frame>);
        crate::native_dialogs::poll(app);
    }
}

fn open(app: &mut MaterialCraftApp, doc: &str) {
    crate::windows::open_path(app, doc);
    settle(app);
}

fn cached(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

#[test]
fn a_missing_package_is_asked_for_once_when_a_person_opens_the_document_and_the_answer_is_cached() {
    let _one = one_at_a_time();
    let (dir, doc, far) = shared_document("locate");
    let asked = Arc::new(AtomicUsize::new(0));
    let mut app = app();
    answer_with(&mut app, &asked, Some(far.clone()));

    // The author's PC: nothing is asked; the package is found through this PC's link cache.
    open(&mut app, &doc);
    assert_eq!(asked.load(Ordering::SeqCst), 0, "the author's PC never asks");
    assert!(missing_packages(&app.session).is_empty());

    // Another PC (its own, empty cache, its own app: opening a document the app already holds doesn't read it
    // again): asked once; the answer is used and cached.
    let other = dir.join("other.json");
    set_link_cache_file(Some(other.clone()));
    let mut app = self::app();
    answer_with(&mut app, &asked, Some(far.clone()));
    open(&mut app, &doc);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "asked once");
    assert!(missing_packages(&app.session).is_empty(), "the answer was used");
    assert!(cached(&other).contains("far.sbs"), "cached on this PC");
    let mut app = self::app();
    answer_with(&mut app, &asked, Some(far.clone()));
    open(&mut app, &doc);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "found from the cache from then on");
    assert!(missing_packages(&app.session).is_empty());

    // A cancelled dialog isn't asked again in this run.
    let copy = dir.join("doc").join("copy.sbs").display().to_string();
    std::fs::copy(&doc, &copy).unwrap();
    set_link_cache_file(Some(dir.join("third.json")));
    let mut app = self::app();
    answer_with(&mut app, &asked, None);
    open(&mut app, &copy);
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(missing_packages(&app.session).len(), 1);
    let mut app = self::app();
    answer_with(&mut app, &asked, None);
    open(&mut app, &copy);
    assert_eq!(missing_packages(&app.session).len(), 1, "still missing");
    assert_eq!(asked.load(Ordering::SeqCst), 2, "not asked again after a cancel");
    set_link_cache_file(None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A double-click (the app started with the document's path, as main.rs opens it) is a person opening it: the
/// app's first frames ask for the missing package once, and the answer is cached.
#[test]
fn the_app_started_with_a_document_asks_once_on_its_first_frames() {
    let _one = one_at_a_time();
    let (dir, doc, far) = shared_document("launch");
    let other = dir.join("other.json");
    set_link_cache_file(Some(other.clone()));
    // As main.rs's initial_session: the engine opens it before the window exists, and never asks.
    let mut session = materialcraft_engine::new_session();
    materialcraft_engine::file_cmds::open_file(&mut session, &doc).unwrap();
    assert_eq!(missing_packages(&session).len(), 1, "the open itself never asks");
    let path = session.path.clone().unwrap();
    let mut app = MaterialCraftApp::headless(session, UiState::default());
    let asked = Arc::new(AtomicUsize::new(0));
    answer_with(&mut app, &asked, Some(far.clone()));
    assert!(super::asks_at_launch(None, false), "a person's launch asks");
    super::ask_at_launch(&path);
    // The app's frames, as eframe runs them: step() (eframe's logic), then draw() and the dialogs (eframe's ui).
    // The first draw marks the fonts ready, and step() does nothing before that.
    let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 960.0)).build_ui_state(
        |ui, app: &mut MaterialCraftApp| {
            app.step(&ui.ctx().clone());
            app.draw(ui);
            app.dialogs.show_pending(None::<&eframe::Frame>);
        },
        app,
    );
    harness.run_steps(8);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "asked once on the first frames");
    assert!(missing_packages(&harness.state().session).is_empty(), "the answer was used");
    assert!(cached(&other).contains("far.sbs"), "cached on this PC");
    harness.run_steps(8);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "only once");
    set_link_cache_file(None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Agents never ask: the control channel opens the document without a dialog and can't locate the package, and
/// a scripted launch (`--control`, or throwaway preferences) isn't asked about the document it was started with.
#[test]
fn an_agent_never_asks_and_cant_locate_a_package() {
    let _one = one_at_a_time();
    let (dir, doc, far) = shared_document("agent");
    let fresh = dir.join("agent.json");
    set_link_cache_file(Some(fresh.clone()));
    let asked = Arc::new(AtomicUsize::new(0));
    let mut app = app();
    answer_with(&mut app, &asked, Some(far.clone()));
    let ctx = egui::Context::default();
    let r = crate::control::handle(&mut app, &ctx, "command.run", &json!({"id": "file.open", "params": {"path": doc}}));
    assert!(r.get("error").is_none(), "{r}");
    settle(&mut app);
    // The session holds the canonical path (`\\?\C:\...` on Windows).
    let held = app.session.path.as_deref().map(|p| std::fs::canonicalize(p).unwrap());
    assert_eq!(held, Some(std::fs::canonicalize(&doc).unwrap()), "the control channel opened it");
    assert_eq!(asked.load(Ordering::SeqCst), 0, "no dialog for an agent");
    let missing = missing_packages(&app.session);
    assert_eq!(missing.len(), 1);
    let r = crate::control::handle(&mut app, &ctx, "command.run", &json!({"id": "file.locatePackage", "params": {"missing": missing[0], "path": far.display().to_string()}}));
    assert!(r.get("error").is_some(), "an agent can't locate it: {r}");
    assert_eq!(missing_packages(&app.session).len(), 1);
    assert!(!fresh.exists(), "nothing was cached for the agent");

    // A scripted launch with the document: never asked.
    assert!(!super::asks_at_launch(Some(9000), false), "--control");
    assert!(!super::asks_at_launch(None, true), "MATERIALCRAFT_NO_PREFS");
    set_link_cache_file(None);
    let _ = std::fs::remove_dir_all(&dir);
}
