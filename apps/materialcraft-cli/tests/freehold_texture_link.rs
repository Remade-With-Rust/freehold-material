//! Freehold: Freehold Texture's linked materials cook through this program. Texture (its
//! `LinkJob::run`, Freehold Texture -1) starts `freehold-material-cli` (found next to it or through
//! `MATERIALCRAFT_CLI`, never on PATH) as
//!
//! ```text
//! freehold-material-cli run <dir>/source.mcraft file.exportMaterial
//!     {"path": "<dir>/out.mcmat", "size": <px>, "values": {<id>: <typed value>, ...},
//!      "inputs": {<identifier>: "<dir>/input<N>.png", ...}}
//! ```
//!
//! with stdin and stdout closed, stderr read for the message, no control token in the
//! environment, and a 120 s limit; it checks the exit status and reads `out.mcmat`. These tests
//! make that call exactly, on a package this program exported, and check the cooked material; and
//! show that a runaway graph comes back as this program's own budget error, well inside Texture's
//! limit, instead of being killed. Written by brandkit.

use materialcraft_engine::core::{ComponentUsage, FunctionGraph, Value as Param};
use materialcraft_engine::formats::material::read_material;
use materialcraft_engine::{execute, sample_session};
use serde_json::{Value, json};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn dir(name: &str) -> std::path::PathBuf {
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("freehold-material-link-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Texture's call: (exit success, stderr, time taken).
fn texture_cook(dir: &std::path::Path, package: &[u8], size: u32, values: Value, inputs: &[(&str, Vec<u8>)], env: &[(&str, &str)]) -> (bool, String, Duration) {
    let src = dir.join("source.mcraft");
    std::fs::write(&src, package).unwrap();
    let mut map = serde_json::Map::new();
    for (i, (id, png)) in inputs.iter().enumerate() {
        let p = dir.join(format!("input{i}.png"));
        std::fs::write(&p, png).unwrap();
        map.insert((*id).to_string(), json!(p.to_str().unwrap()));
    }
    let out = dir.join("out.mcmat");
    let params = json!({"path": out.to_str().unwrap(), "size": size, "values": values, "inputs": map});
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_freehold-material-cli"));
    cmd.arg("run").arg(&src).arg("file.exportMaterial").arg(params.to_string());
    cmd.env_remove("TEXTURECRAFT_CONTROL_TOKEN").env_remove("MATERIALCRAFT_CONTROL_TOKEN");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let started = Instant::now();
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            panic!("Texture would have stopped this cook at 120 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    (status.success(), reader.join().unwrap(), started.elapsed())
}

/// A package whose normal output is fed by `feed` (a node it adds, returning its id), as a `.mcmat`
/// this program exported (Texture keeps the package inside it as the link's source).
fn linked_material(feed: impl FnOnce(&mut materialcraft_engine::Session) -> u64) -> Vec<u8> {
    let mut s = sample_session();
    let source = feed(&mut s);
    let output = execute(&mut s, "graph.node.add", &json!({"def": "output", "params": {"usage": ComponentUsage::index("normal")}})).unwrap()["id"].as_u64().unwrap();
    execute(&mut s, "graph.connect", &json!({"from": source, "to": output})).unwrap();
    let d = dir("export");
    let path = d.join("first.mcmat");
    execute(&mut s, "file.exportMaterial", &json!({"path": path.to_str().unwrap(), "size": 16})).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_dir_all(&d);
    bytes
}

/// A colour input `normal` (a graph input Texture feeds with a baked mesh map).
fn colour_input(s: &mut materialcraft_engine::Session) -> u64 {
    execute(s, "graph.node.add", &json!({"def": "input_color", "params": {"identifier": "normal"}})).unwrap()["id"].as_u64().unwrap()
}

fn png(rgb: [u8; 3]) -> Vec<u8> {
    // A 4 x 4 picture of one colour, as Texture hands baked mesh maps over (16-bit PNG).
    let c = |v: u8| f32::from(v) / 255.0;
    let img = materialcraft_engine::image::Image::filled(4, 4, materialcraft_engine::image::Kind::Color, [c(rgb[0]), c(rgb[1]), c(rgb[2]), 1.0]);
    materialcraft_engine::formats::encode(&img, "png", materialcraft_engine::formats::Depth::U16, false).unwrap()
}

#[test]
fn a_cook_from_freehold_textures_call_writes_the_material_it_asked_for() {
    let mcmat = linked_material(colour_input);
    let (manifest, package) = read_material(&mcmat).unwrap();
    // Every parameter's value, by id, in the typed form the manifest gives (what Texture sends).
    let values: serde_json::Map<String, Value> = manifest.parameters.iter().map(|p| (p.param.id.clone(), serde_json::to_value(&p.value).unwrap())).collect();
    let d = dir("cook");
    let (ok, stderr, took) = texture_cook(&d, &package, 64, Value::Object(values), &[("normal", png([10, 200, 90]))], &[]);
    assert!(ok, "the cook failed: {stderr}");
    assert!(took < Duration::from_secs(120));
    let (cooked, source) = read_material(&std::fs::read(d.join("out.mcmat")).unwrap()).unwrap();
    assert_eq!(cooked.size, [64, 64], "the size Texture asked for");
    // Manifest version 2, as MaterialCraft writes it: Freehold Texture -2 reads it (Texture -1 read only 1).
    assert_eq!(cooked.version, 2);
    assert!(cooked.maps.iter().any(|m| m.usage == "normal"), "{:?}", cooked.maps);
    assert!(!source.is_empty(), "the source package travels with the material");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_runaway_graph_comes_back_as_a_budget_error_inside_textures_limit() {
    // A pixel processor of 10,000 loop turns a pixel feeding the normal output, at 4096 x 4096.
    let mut spin = FunctionGraph::default();
    let zero = spin.add_constant(Param::Int(0));
    let never = spin.add_constant(Param::Bool(false));
    let one = spin.add_constant(Param::Int(1));
    // Two loops of 100 turns, one inside the other (about 40,000 steps a pixel, inside the interpreter's
    // own budget): the package travels as SBS, which keeps 100-turn loops.
    let inner = spin.add("while", &[zero, never, one], Some(Param::Int(100)));
    let outer = spin.add("while", &[zero, never, inner], Some(Param::Int(100)));
    spin.output = Some(spin.add("tofloat", &[outer], None));
    let mcmat = linked_material(|s| {
        execute(s, "graph.node.add", &json!({"def": "pixel_processor", "params": {"color_mode": true, "function": Param::Function(Box::new(spin.clone()))}}))
            .unwrap()["id"]
            .as_u64()
            .unwrap()
    });
    let (_, package) = read_material(&mcmat).unwrap();
    let d = dir("runaway");
    let (ok, stderr, took) = texture_cook(&d, &package, 4096, json!({}), &[], &[("FREEHOLD_MATERIAL_COOK_SECONDS", "3")]);
    assert!(!ok, "a runaway cook must fail");
    assert!(stderr.contains("exceeded its budget"), "{stderr}");
    assert!(took < Duration::from_secs(60), "stopped after {took:?} with a 3 s budget");
    assert!(!d.join("out.mcmat").exists(), "no material from a stopped cook");
    let _ = std::fs::remove_dir_all(&d);
}
