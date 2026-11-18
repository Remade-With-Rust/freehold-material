//! Freehold: no absolute paths in the files a package is saved in (the user's rule). A referenced package inside
//! the package's folder is stored relative to it, one anywhere else by its file name; an old file with absolute
//! paths opens and loses them on the next save; a package that can't be found is located once (`file.locatePackage`)
//! and then stored by the same rule; the source package inside a `.mcmat` names no host path. Written by brandkit.

use materialcraft_engine::core::{Graph, GraphInstance, Package};
use materialcraft_engine::formats::sbs::write_sbs;
use materialcraft_engine::freehold_paths::{missing_packages, set_link_cache_file, stored};
use materialcraft_engine::{execute, sample_session};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The link cache is one setting for the process: one test at a time, each with its own cache file (never the
/// app-data one).
static SERIAL: Mutex<()> = Mutex::new(());

fn cache(file: &Path) {
    let _ = std::fs::remove_file(file);
    set_link_cache_file(Some(file.to_path_buf()));
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("freehold-material-paths-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A one-graph package `graph` (a library another package instances).
fn library(path: &Path, graph: &str) {
    let mut p = Package::new(graph);
    p.graphs.push(Graph::new(graph));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, write_sbs(&p).unwrap()).unwrap();
}

/// A package with a graph instancing graph `graph` of each `(package path as stored, graph)`.
fn main_package(references: &[(&str, &str)]) -> Vec<u8> {
    let mut g = Graph::new("main");
    for (i, (package, graph)) in references.iter().enumerate() {
        let id = g.add_node("graph_instance", [i as f32 * 150.0, 0.0]);
        g.node_mut(id).unwrap().instance = Some(GraphInstance {
            label: String::new(),
            package: (*package).to_string(),
            graph: (*graph).to_string(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            defaults: BTreeMap::new(),
        });
    }
    let mut p = Package::new("main");
    p.graphs.push(g);
    write_sbs(&p).unwrap()
}

fn dependency_files(xml: &str) -> Vec<String> {
    xml.split("<dependency><filename v=\"").skip(1).filter_map(|s| s.split('"').next()).map(str::to_string).collect()
}

fn no_host_path(xml: &str, d: &Path) {
    let folder = d.to_string_lossy().replace('\\', "/");
    for f in dependency_files(xml) {
        assert!(!f.contains(':') || f.contains("://") || f == "?himself", "a drive in {f}");
        assert!(!f.starts_with('/') && !f.starts_with('\\') && !f.contains(".."), "a host path in {f}");
    }
    assert!(!xml.replace('\\', "/").contains(&folder), "the test folder's path in the saved file");
    let user = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
    if user.len() > 2 {
        assert!(!xml.contains(&format!("\\{user}\\")) && !xml.contains(&format!("/{user}/")), "the user's name in the saved file");
    }
}

#[test]
fn the_rule() {
    let d = dir("rule");
    let owner = d.join("proj").join("main.sbs");
    std::fs::create_dir_all(owner.parent().unwrap()).unwrap();
    let inside = d.join("proj").join("libs").join("noise.sbs");
    let outside = d.join("elsewhere").join("far.sbs");
    library(&inside, "noise");
    library(&outside, "far");
    let o = owner.to_str().unwrap();
    assert_eq!(stored(Some(o), inside.to_str().unwrap()), "libs/noise.sbs");
    assert_eq!(stored(Some(o), outside.to_str().unwrap()), "far.sbs");
    assert_eq!(stored(None, inside.to_str().unwrap()), "noise.sbs");
    assert_eq!(stored(Some(o), "sbs://functions.sbs"), "sbs://functions.sbs");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_saved_package_names_inside_files_relatively_and_others_by_name_and_the_missing_one_is_located_once() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let d = dir("roundtrip");
    let author = d.join("author-link-cache.json");
    cache(&author);
    let proj = d.join("proj");
    let inside = proj.join("libs").join("noise.sbs");
    let outside = d.join("elsewhere").join("far.sbs");
    library(&inside, "noise");
    library(&outside, "far");
    let main = proj.join("main.sbs");
    // References as a person makes them: absolute paths in memory.
    std::fs::write(&main, main_package(&[(inside.to_str().unwrap(), "noise"), (outside.to_str().unwrap(), "far")])).unwrap();
    let mut s = sample_session();
    execute(&mut s, "file.open", &json!({"path": main.to_str().unwrap()})).unwrap();
    assert!(missing_packages(&s).is_empty(), "both load when opened");
    execute(&mut s, "file.save", &json!({})).unwrap();
    let xml = std::fs::read_to_string(&main).unwrap();
    let mut files = dependency_files(&xml);
    files.retain(|f| f != "?himself");
    files.sort();
    assert_eq!(files, ["far.sbs", "libs/noise.sbs"], "{xml}");
    no_host_path(&xml, &d);

    // The author's PC: reopened, both resolve silently (the outside one from this PC's link cache, which holds
    // the absolute path the file never does).
    let cached = std::fs::read_to_string(&author).unwrap();
    assert!(cached.contains("far.sbs") && cached.contains("elsewhere"), "{cached}");
    let mut s = sample_session();
    execute(&mut s, "file.open", &json!({"path": main.to_str().unwrap()})).unwrap();
    assert!(missing_packages(&s).is_empty(), "the author's PC resolves silently");

    // Another PC (a fresh cache): the inside one is found beside the package; the outside one isn't, and is asked
    // for once.
    let other = d.join("other-pc-link-cache.json");
    cache(&other);
    let mut s = sample_session();
    execute(&mut s, "file.open", &json!({"path": main.to_str().unwrap()})).unwrap();
    let missing = missing_packages(&s);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].ends_with("far.sbs"), "{missing:?}");
    let r = execute(&mut s, "file.locatePackage", &json!({"missing": missing[0], "path": outside.to_str().unwrap()})).unwrap();
    assert_eq!(r["unresolved"], json!([]), "{r}");
    assert!(missing_packages(&s).is_empty());
    execute(&mut s, "file.save", &json!({})).unwrap();
    let xml = std::fs::read_to_string(&main).unwrap();
    no_host_path(&xml, &d);
    assert!(dependency_files(&xml).iter().any(|f| f == "far.sbs"), "{xml}");
    // Answered once: the next open on that PC resolves silently.
    let mut s2 = sample_session();
    execute(&mut s2, "file.open", &json!({"path": main.to_str().unwrap()})).unwrap();
    assert!(missing_packages(&s2).is_empty(), "the answer was cached");
    set_link_cache_file(None);
    // A wrong answer is refused, and nothing else changes.
    assert!(execute(&mut s, "file.locatePackage", &json!({"missing": "nothing.sbs", "path": outside.to_str().unwrap()})).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_old_package_with_absolute_paths_opens_and_the_next_save_strips_them() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let d = dir("old");
    cache(&d.join("link-cache.json"));
    let proj = d.join("proj");
    let inside = proj.join("libs").join("noise.sbs");
    let outside = d.join("elsewhere").join("far.sbs");
    library(&inside, "noise");
    library(&outside, "far");
    let main = proj.join("old.sbs");
    let old = main_package(&[(inside.to_str().unwrap(), "noise"), (outside.to_str().unwrap(), "far")]);
    let old_xml = String::from_utf8(old.clone()).unwrap();
    assert!(dependency_files(&old_xml).iter().any(|f| Path::new(f).is_absolute()), "the old file holds absolute paths");
    std::fs::write(&main, &old).unwrap();
    let mut s = sample_session();
    execute(&mut s, "file.open", &json!({"path": main.to_str().unwrap()})).unwrap();
    assert!(missing_packages(&s).is_empty(), "the absolute paths are followed");
    execute(&mut s, "file.save", &json!({})).unwrap();
    let xml = std::fs::read_to_string(&main).unwrap();
    no_host_path(&xml, &d);
    let mut files = dependency_files(&xml);
    files.retain(|f| f != "?himself");
    files.sort();
    assert_eq!(files, ["far.sbs", "libs/noise.sbs"]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_portable_materials_source_names_no_host_path() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let d = dir("mcmat");
    cache(&d.join("link-cache.json"));
    let lib = d.join("libs").join("noise.sbs");
    library(&lib, "noise");
    let mut s = sample_session();
    let main = d.join("main.sbs");
    std::fs::write(&main, main_package(&[(lib.to_str().unwrap(), "noise")])).unwrap();
    execute(&mut s, "file.open", &json!({"path": main.to_str().unwrap()})).unwrap();
    let uniform = execute(&mut s, "graph.node.add", &json!({"def": "uniform"})).unwrap()["id"].as_u64().unwrap();
    let usage = materialcraft_engine::core::ComponentUsage::index("baseColor");
    let output = execute(&mut s, "graph.node.add", &json!({"def": "output", "params": {"usage": usage}})).unwrap()["id"].as_u64().unwrap();
    execute(&mut s, "graph.connect", &json!({"from": uniform, "to": output})).unwrap();
    let out = d.join("out.mcmat");
    execute(&mut s, "file.exportMaterial", &json!({"path": out.to_str().unwrap(), "size": 16})).unwrap();
    let (_, source) = materialcraft_engine::formats::material::read_material(&std::fs::read(&out).unwrap()).unwrap();
    let xml = String::from_utf8(source).unwrap();
    no_host_path(&xml, &d);
    assert!(dependency_files(&xml).iter().any(|f| f == "noise.sbs"), "{xml}");
    let _ = std::fs::remove_dir_all(&d);
}
