//! Freehold: names Material writes move to Freehold's and the old app's are still read. A file takes
//! the new name only when a person saves it; the old file is left as it was. `.sbs` (the default
//! save) and `.mcmat` (the portable material, the user's choice 2026-11-15) are unchanged.
//!
//! - `.mcraft` -> `.free-material` (the package archive), gate `extension:mcraft`;
//! - the .sbs option names `materialcraft.previewImage.*` / `materialcraft.previewLinear.*` ->
//!   `freehold-material.*`, gate `sbs:materialcraft.preview`;
//! - the cached function-instance interface `<materialcraftInterface>` ->
//!   `<freeholdMaterialInterface>`, gate `sbs:materialcraftInterface`.
//!
//! Each read of an old name asks `materialcraft_core::reads_old`; in a debug build
//! `FH_PROOF_OFF=<gate>` turns that one read off, and these tests then fail (the read-old proofs).
//! Written by brandkit.

use materialcraft_engine::core::{FunctionGraph, Graph, GraphInstance, GraphPort, Package};
use materialcraft_engine::formats::sbs::{read_sbs, write_sbs};
use materialcraft_engine::{execute, sample_session};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("freehold-material-names-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn path_of(v: &Value) -> String {
    v["path"].as_str().unwrap().to_string()
}

#[test]
fn the_archive_extension_is_freeholds_and_the_old_one_is_known() {
    assert_eq!(materialcraft_engine::formats::project::EXT, "free-material");
    assert_eq!(materialcraft_engine::formats::project::OLD_EXT, "mcraft");
    assert_eq!(materialcraft_engine::formats::material::MATERIAL_EXT, "mcmat", "the portable material keeps its extension");
    assert!(materialcraft_engine::file_cmds::is_mcraft("a.free-material"));
    assert!(materialcraft_engine::file_cmds::is_mcraft("a.MCRAFT"));
    assert!(!materialcraft_engine::file_cmds::is_mcraft("a.sbs"));
}

#[test]
fn an_old_archive_opens_and_saving_it_again_writes_the_new_name_beside_it() {
    let d = dir("old");
    let old = d.join("Old Surface.mcraft");
    let mut s = sample_session();
    execute(&mut s, "file.new", &json!({"template": "empty", "name": "Old"})).unwrap();
    // A typed old name is kept: an archive under the old app's extension.
    let written = path_of(&execute(&mut s, "file.saveAs", &json!({"path": old.to_str().unwrap()})).unwrap());
    assert!(written.ends_with("Old Surface.mcraft"), "{written}");
    let before = std::fs::read(&old).unwrap();

    let mut s = sample_session();
    execute(&mut s, "file.open", &json!({"path": old.to_str().unwrap()})).unwrap();
    let saved = path_of(&execute(&mut s, "file.save", &json!({})).unwrap());
    let new = d.join("Old Surface.free-material");
    assert!(saved.ends_with("Old Surface.free-material"), "{saved}");
    assert!(new.is_file());
    assert!(materialcraft_engine::formats::project::is_archive(&std::fs::read(&new).unwrap()), "the new file is the same archive format");
    assert_eq!(std::fs::read(&old).unwrap(), before, "the old file is untouched");

    let mut s = sample_session();
    execute(&mut s, "file.open", &json!({"path": new.to_str().unwrap()})).unwrap();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_new_package_saves_under_the_new_extension_only() {
    let d = dir("new");
    let mut s = sample_session();
    execute(&mut s, "file.new", &json!({"template": "empty", "name": "Fresh"})).unwrap();
    let saved = path_of(&execute(&mut s, "file.saveAs", &json!({"path": d.join("Fresh.free-material").to_str().unwrap()})).unwrap());
    let bytes = std::fs::read(&saved).unwrap();
    for old in ["materialcraft.preview", "materialcraftInterface"] {
        assert!(!bytes.windows(old.len()).any(|w| w == old.as_bytes()), "{old} in a new archive");
    }
    let _ = std::fs::remove_dir_all(&d);
}

fn bound_package() -> Package {
    let mut graph = Graph::new("bound");
    graph.input_images.insert("base".into(), "resources/base.png".into());
    graph.input_images.insert("normal".into(), "resources/normal.png".into());
    graph.input_images_linear.insert("normal".into());
    let mut p = Package::new("bound");
    p.graphs.push(graph);
    p
}

#[test]
fn preview_bindings_save_under_freeholds_option_names_and_old_ones_load() {
    let xml = String::from_utf8(write_sbs(&bound_package()).unwrap()).unwrap();
    assert!(xml.contains("freehold-material.previewImage.base") && xml.contains("freehold-material.previewLinear.normal"), "{xml}");
    assert!(!xml.contains("materialcraft.preview"), "{xml}");
    let check = |xml: &str| {
        let pkg = read_sbs(xml.as_bytes(), "bound.sbs", &|_| None).unwrap().pkg;
        let g = &pkg.graphs[0];
        assert_eq!(g.input_images.get("base").map(String::as_str), Some("resources/base.png"));
        assert_eq!(g.input_images.get("normal").map(String::as_str), Some("resources/normal.png"));
        assert!(g.input_images_linear.contains("normal"));
    };
    check(&xml);
    // A package the old app saved.
    check(&xml.replace("freehold-material.preview", "materialcraft.preview"));
}

fn function_package() -> Package {
    let mut callee = Graph::new("callee");
    let mut body = FunctionGraph::default();
    body.output = Some(body.add_constant(materialcraft_engine::core::Value::Float(0.5)));
    callee.function = Some(body);
    let mut caller = Graph::new("caller");
    let mut f = FunctionGraph::default();
    let call = f.add("instance", &[], None);
    if let Some(node) = f.nodes.iter_mut().find(|node| node.id == call) {
        node.instance = Some(GraphInstance {
            label: String::new(),
            package: String::new(),
            graph: "elsewhere".into(),
            inputs: vec![GraphPort { identifier: "amount".into(), type_code: 256 }],
            outputs: Vec::new(),
            defaults: BTreeMap::new(),
        });
        node.inputs = vec![None];
    }
    f.output = Some(call);
    caller.function = Some(f);
    let mut p = Package::new("functions");
    p.graphs.push(callee);
    p.graphs.push(caller);
    p
}

fn cached_ports(pkg: &Package) -> Vec<String> {
    pkg.graphs
        .iter()
        .filter_map(|g| g.function.as_ref())
        .flat_map(|f| f.nodes.iter())
        .filter_map(|n| n.instance.as_ref())
        .flat_map(|i| i.inputs.iter().map(|p| p.identifier.clone()))
        .collect()
}

#[test]
fn a_function_instances_cached_interface_saves_under_freeholds_element_and_the_old_one_loads() {
    let xml = String::from_utf8(write_sbs(&function_package()).unwrap()).unwrap();
    assert!(xml.contains("<freeholdMaterialInterface>"), "{xml}");
    assert!(!xml.contains("materialcraftInterface"), "{xml}");
    let new = read_sbs(xml.as_bytes(), "functions.sbs", &|_| None).unwrap().pkg;
    assert_eq!(cached_ports(&new), ["amount"]);
    let old = xml.replace("freeholdMaterialInterface", "materialcraftInterface");
    let old = read_sbs(old.as_bytes(), "functions.sbs", &|_| None).unwrap().pkg;
    assert_eq!(cached_ports(&old), ["amount"], "a package the old app saved keeps its cached interface");
}
