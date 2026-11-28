[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![release](https://img.shields.io/github/v/tag/Remade-With-Rust/freehold-material)](https://github.com/Remade-With-Rust/freehold-material/tags)
[![pure Rust](https://img.shields.io/badge/pure-Rust-b7410e.svg)](#release-status)
[![remade with rust](https://img.shields.io/badge/remade--with--rust-portfolio-orange.svg)](https://github.com/remade-with-rust)

### In The Wild
> [MATA Network](https://mata.network) ships Freehold Material as part of its default creative toolkit, providing sovereign resources in a distributed cloud.

Freehold tools run locally and keep files on the user's machine: no account and no upload. Freehold Material runs as a desktop app, and an agent can drive it over its CLI and its MCP server.

MATA builds Freehold into its tooling. **Download:** Windows and Apple silicon Mac builds, with SHA-256 checksums, are on [mata.network/freehold/#material](https://mata.network/freehold/#material) and on this repo's [Releases](https://github.com/Remade-With-Rust/freehold-material/releases) page.

# Freehold Material

## Procedural, tileable materials.

Freehold Material builds procedural, tileable materials as node graphs, and imports Substance `.sbs` graphs. It is written in pure Rust. It saves `.free-material` and writes maps as PNG, TGA, TIFF or EXR, at 8 or 16 bits or half or full float.

## On Remade With Rust crates

Round -3 moved Material's JPEG decoder to strict `rusty_jpeg` 0.4.14 and its SVG import to `rusty_svgtree`. Old build against new, through Material's own decode, on every input below. **The trade-offs are in the table too.**

| component | replaced | gated on | result | trade-off |
|---|---|---|---|---|
| `rusty_jpeg` 0.4.14 (strict) | rusty_jpeg 0.4.8 | 549 clean JPEGs; 1,358 damaged copies; 2,387 clean and 10,584 damaged TIFFs | identical wherever the old build opened; every cut file identical; 2,387 clean TIFFs identical; 8-bit arithmetic JPEGs open; no file opens in old and fails in new | **damaged JPEGs still go to zune-jpeg**, the kept fallback: 47 bit-flipped files 0.4.8 decoded without noticing now go there. 28 damaged JPEG-in-TIFF copies decode differently, because rusty_tiff calls rusty_jpeg in recover mode and that can't be made strict. 12-bit JPEGs stay refused |
| `rusty_svgtree` 0.2.0, drawn by `rusty_raster` | resvg, usvg, tiny-skia | 928 real SVGs | 889 identical in float samples; none opens in only one build; gradients that inherit stops through `xlink:href` now draw as the file says | **36 SVGs with a width and no height now take their height from the viewBox aspect**, as browsers do (200 × 378 where resvg drew 200 × 115, letterboxed). A document embedding one gets the taller picture. SVG import has no file or network access |
| `rusty_xml` 0.10.6 | rusty_xml 0.10.2 | 14 SBS packages against roxmltree | 14 of 14 the same | — |

The lock loses resvg, usvg, tiny-skia, svgtypes, simplecss and roxmltree 0.21, among others.

## Release status

- **Early preview:** expect rough edges and keep copies of important files. Release builds are not code-signed yet, so Windows SmartScreen and macOS Gatekeeper warn on first launch.
- **Permissive licence:** MIT OR Apache-2.0.
- **Pure Rust:** the app, its CLI and every house crate in the table are written in Rust.
- **Signed releases:** every release is a signed `freehold-material-*` tag. This one is `freehold-material-v0.4.1-3`.
- **Built and tested:** `build-freehold -Test` on the tag's commit: 774 passed, 0 failed, 62 ignored.
- **Binary scan:** `scan-binary` found no third-party brand names or links in either program.
- **Supply chain:** `cargo audit` on this release: 634 crates, no vulnerability. `cargo deny` advisories, licences, sources and bans: ok.
- **Gated before it moved:** before each crate move, the old build and the new one ran side by side on the same files. Anything the new crate lost is in the table above, with the fallback that was kept or the reason none was.

## Drive it from an agent

Every Freehold CLI has the same shape:

```sh
freehold-material-cli commands [FILTER]            # every command, its id and its parameters
freehold-material-cli describe <command-id>        # one command's full parameter schema
freehold-material-cli run --in tiles.free-material --cmd '<command-id>={...}'
freehold-material-cli script steps.jsonl --in tiles.free-material --save tiles.free-material
freehold-material-cli mcp                          # MCP server on stdio, headless
```

Commands are the API: the menu items are thin wrappers over the same command ids. Read `commands` first rather than guessing ids. A headless session's work is lost when the process exits unless you save.

**MCP.** `freehold-material-cli mcp` serves 20 tools on stdio (package, graph, node, export and render, plus bridge-only UI tools), headless by default. `mcp --bridge <port> --token …` connects to the running app's loopback port. An agent's `command_run` is refused every `file.*` command and any parameter that holds a path. The server is named `freehold-material`.

## Build from a tag

Build from the latest `freehold-*` tag. Its `Cargo.toml` takes the craft-libs crates from folders beside it (the `[patch."https://github.com/storytold/craft-libs"]` section, and `[patch.crates-io]` for vendored crates): `../craft-libs-6e03f65` (tag `freehold-craft-libs-6e03f65-1`). Each is a tag of [freehold-craft-libs](https://github.com/Remade-With-Rust/freehold-craft-libs); check them out beside the tool before you build.

```sh
git clone https://github.com/Remade-With-Rust/freehold-material
git -C freehold-material checkout freehold-material-v0.4.1-3
git clone https://github.com/Remade-With-Rust/freehold-craft-libs craft-libs-6e03f65
git -C craft-libs-6e03f65 checkout freehold-craft-libs-6e03f65-1
cd freehold-material
cargo build --release --locked
```

Official releases also set the optional `CRAFT_FONTS_DIR` build input to a craft-fonts checkout; NOTICE lists the fonts that embeds. LICENSE-MIT, LICENSE-APACHE and NOTICE are on the tag.

## The Remade With Rust ecosystem

<!-- ORG BOILERPLATE — keep identical across repos -->

**Remade With Rust** is an initiative by **[Mata Network](https://www.mata.network/)**
to rebuild essential C and C++ tools in Rust — for the memory safety, the
predictable performance, and the freedom of a permissive license. Each project
keeps the wire protocols and file formats people already use, in Rust code
you can depend on.

We build the core in the open, test it against real files, and open-source it
so the community can extend it. No copyleft. No surprises. Just the tools we rely on, made faster and
safer.

| Project | What it is |
|---|---|
| 🎬 **[remade_ffmpeg_rs](https://github.com/Remade-With-Rust/remade_ffmpeg_rs)** | **Our FFmpeg alternative.** Drop-in `ffmpeg` and `ffprobe` binaries — demux → decode → filter → encode → mux, rebuilt as composable Rust crates with **zero GPL/LGPL**. Apache-2.0. `rusty_h264` is its H.264 codec. |
| 🧠 **[FFAI](https://github.com/Remade-With-Rust/FFAI)** | **Our sister project: media *for* AI.** "The AI media toolkit, remade with rust." Embedded ASR + TTS (**Mercury**), OCR (**Carmenta**) and vision-language captioning (**Argus**) behind an ffmpeg-style, swap-by-name architecture — no Python, no CUDA. MIT OR Apache-2.0. |
| 🌐 **[Mata Network](https://www.mata.network/)** | **The home page.** *"Stop sacrificing your privacy for convenience."* Sovereign, self-hostable privacy infrastructure — wallet & identity, password manager, contact manager, and a browser extension that stops information leaking as you browse. Remade With Rust is its open-source arm. |

→ All projects: **[github.com/Remade-With-Rust](https://github.com/Remade-With-Rust)**

<!-- /ORG BOILERPLATE -->

## License

MIT OR Apache-2.0, at your option ([LICENSE-MIT](https://github.com/Remade-With-Rust/freehold-material/blob/freehold-material-v0.4.1-3/LICENSE-MIT), [LICENSE-APACHE](https://github.com/Remade-With-Rust/freehold-material/blob/freehold-material-v0.4.1-3/LICENSE-APACHE)).

Copyright notices for all code in this app, including code it builds on, are kept unchanged in the licence files and [NOTICE](https://github.com/Remade-With-Rust/freehold-material/blob/freehold-material-v0.4.1-3/NOTICE) on every release tag. Other projects' names and logos were removed from this build.

Third-party material bundled with the program is listed in [NOTICE](NOTICE), with the per-item list in ATTRIBUTION.md. The licence files are on the tag.

## About Mata Network

Freehold Material is part of the [remade-with-rust](https://github.com/remade-with-rust)
portfolio from [Mata Network](https://www.mata.network/): the default creative
toolkit for MATA's sovereign, distributed cloud.
