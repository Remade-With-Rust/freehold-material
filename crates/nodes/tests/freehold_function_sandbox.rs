//! Freehold: the function graphs a document carries (pixel and value processors, FX-map
//! parameters, dynamic parameters: code that runs when a package opens and cooks) can't reach
//! outside their cook. Each kind of access is tried from a graph and refused: files, the network,
//! other programs, the host's environment, other packages on disk, and pixels other than the
//! node's own inputs. The interpreter's only doors are its closed catalog of operations, the
//! variables its caller hands it, and the images of the node's own inputs.
//!
//! Runaway graphs (an endless loop, a huge allocation) are held by `materialcraft-eval`'s
//! `freehold_cook_budget` test; each evaluation's own step budget is upstream's
//! `loops_recompute_state_and_have_a_budget`.

use materialcraft_core::{FunctionGraph, GraphInstance, Package, Value};
use materialcraft_image::{Image, Kind};
use materialcraft_nodes::function::{EvaluationContext, EvaluationState, FUNCTIONS, FunctionScope, compile, resolve_instances};
use std::collections::BTreeMap;

/// Every operation the interpreter has, as reviewed for Freehold (2026-11-18): constants,
/// vectors and swizzles, variables (the caller's map only), two samplers of the node's own input
/// images, casts, arithmetic, logic, comparison, maths, a seeded random number and control flow.
/// None reads or writes a file, opens a socket, starts a program or asks the host anything.
const REVIEWED: &[&str] = &[
    "const_float1", "const_float2", "const_float3", "const_float4", "const_int1", "const_int2", "const_int3", "const_int4", "const_bool",
    "const_string", "vector2", "vector3", "vector4", "swizzle1", "swizzle2", "swizzle3", "swizzle4", "ivector2", "ivector3", "ivector4",
    "iswizzle1", "iswizzle2", "iswizzle3", "iswizzle4", "set", "get_float1", "get_float2", "get_float3", "get_float4", "get_integer1",
    "get_integer2", "get_integer3", "get_integer4", "get_bool", "get_string", "isdefined", "samplelum", "samplecol", "tofloat", "tofloat2",
    "tofloat3", "tofloat4", "toint1", "toint2", "toint3", "toint4", "add", "sub", "mul", "mulscalar", "div", "neg", "mod", "dot", "and",
    "or", "not", "eq", "noteq", "gt", "gteq", "lr", "lreq", "abs", "floor", "ceil", "cos", "sin", "tan", "atan2", "cartesian", "sqrt",
    "log", "exp", "log2", "pow2", "pow", "lerp", "min", "max", "rand", "sequence", "ifelse", "while", "passthrough",
];

fn run(graph: &FunctionGraph, images: &[Option<Image>], variables: &BTreeMap<String, Value>) -> Result<Value, String> {
    let context = EvaluationContext { scope: FunctionScope::PixelProcessor, position: [0.5; 2], size: [4.0; 2], images, tile: true, variables };
    compile(graph, 7)?.evaluate(&context, &mut EvaluationState::default())
}

#[test]
fn the_catalog_is_the_reviewed_one() {
    let ids: Vec<&str> = FUNCTIONS.iter().map(|definition| definition.id).collect();
    assert_eq!(ids, REVIEWED, "the function catalog changed: review each new operation for file, network, process or host access, then list it here");
}

#[test]
fn an_operation_that_would_reach_out_is_refused() {
    // Names a document could carry for files, the network, programs, the host, libraries and
    // other code; none is in the catalog, so none compiles.
    for op in [
        "file", "read_file", "write_file", "open", "load", "save", "import", "include", "resource", "bitmap", "url", "http", "fetch", "socket",
        "connect", "exec", "system", "shell", "spawn", "process", "env", "getenv", "setenv", "clipboard", "dll", "plugin", "script", "eval",
        "wgsl", "glsl", "shader",
    ] {
        let mut graph = FunctionGraph::default();
        let target = graph.add_constant(Value::Text("C:/Windows/win.ini".into()));
        let reach = graph.add(op, &[target], Some(Value::Text("https://example.org/".into())));
        graph.output = Some(graph.add("tofloat", &[reach], None));
        let error = run(&graph, &[], &BTreeMap::new()).expect_err(op);
        assert!(error.contains("unknown function"), "{op}: {error}");
    }
}

#[test]
fn variables_come_from_the_cook_never_the_hosts_environment() {
    let host = ["PATH", "Path", "TEMP", "TMP", "USERPROFILE", "HOME", "USERNAME", "APPDATA", "FREEHOLD_MATERIAL_COOK_SECONDS"];
    assert!(std::env::var_os("PATH").is_some(), "the test needs PATH set in the host environment");
    for name in host.iter().copied().chain(["$env", "%PATH%", "${PATH}", "$PATH"]) {
        let mut graph = FunctionGraph::default();
        graph.output = Some(graph.add("get_string", &[], Some(Value::Text(name.into()))));
        let error = run(&graph, &[], &BTreeMap::new()).expect_err(name);
        assert!(error.contains("undefined variable"), "{name}: {error}");

        let mut graph = FunctionGraph::default();
        graph.output = Some(graph.add("isdefined", &[], Some(Value::Text(name.into()))));
        assert_eq!(run(&graph, &[], &BTreeMap::new()).unwrap(), Value::Bool(false), "{name}");
    }
    // What the caller hands over is all a graph sees.
    let mut graph = FunctionGraph::default();
    graph.output = Some(graph.add("get_string", &[], Some(Value::Text("PATH".into()))));
    let given = BTreeMap::from([("PATH".to_string(), Value::Text("given".into()))]);
    assert_eq!(run(&graph, &[], &given).unwrap(), Value::Text("given".into()));
    // A graph can't write a system variable for others to read.
    let mut graph = FunctionGraph::default();
    let value = graph.add_constant(Value::Float(1.0));
    graph.output = Some(graph.add("set", &[value], Some(Value::Text("$time".into()))));
    assert!(run(&graph, &[], &BTreeMap::new()).is_err());
}

#[test]
fn samplers_read_only_the_nodes_own_inputs() {
    let image = Image::filled(2, 2, Kind::Color, [0.25, 0.5, 0.75, 1.0]);
    let sample = |index: i32, position: [f32; 2]| {
        let mut graph = FunctionGraph::default();
        let at = graph.add_constant(Value::Float2(position));
        graph.output = Some(graph.add("samplecol", &[at], Some(Value::Int2([index, 1]))));
        run(&graph, &[Some(image.clone())], &BTreeMap::new())
    };
    assert_eq!(sample(0, [0.5, 0.5]).unwrap(), Value::Float4([0.25, 0.5, 0.75, 1.0]));
    // Inputs that aren't there are black; nothing else is reached for.
    for index in [1, 7, 4096, i32::MAX] {
        assert_eq!(sample(index, [0.5, 0.5]).unwrap(), Value::Float4([0.0; 4]), "{index}");
    }
    assert!(sample(-1, [0.5, 0.5]).is_err());
    // Far outside the picture stays within it.
    for position in [[1.0e9, -1.0e9], [f32::MAX, f32::MIN], [-0.5, 2.5]] {
        assert!(sample(0, position).is_ok(), "{position:?}");
    }
}

#[test]
fn a_function_instance_calls_only_graphs_already_in_the_document() {
    // A call into another package names it; the interpreter never opens one. Resolution looks
    // only in packages the loader already holds, so a path on disk resolves to nothing.
    for package in ["C:/Windows/win.ini", "../../secret.sbs", "\\\\server\\share\\lib.sbs", "https://example.org/lib.sbs"] {
        let mut graph = FunctionGraph::default();
        let call = graph.add("instance", &[], None);
        if let Some(node) = graph.nodes.iter_mut().find(|node| node.id == call) {
            node.instance = Some(GraphInstance {
                label: String::new(),
                package: package.into(),
                graph: "lib".into(),
                inputs: Vec::new(),
                outputs: Vec::new(),
                defaults: BTreeMap::new(),
            });
        }
        graph.output = Some(call);
        resolve_instances(&mut graph, &Package::new("local"), &BTreeMap::new());
        let error = run(&graph, &[], &BTreeMap::new()).expect_err(package);
        assert!(error.to_lowercase().contains("missing source") || error.contains("unresolved"), "{package}: {error}");
    }
}
