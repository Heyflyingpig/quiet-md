# pele-rs (vendored)

Quiet draws Mermaid code blocks with [pele-rs](https://github.com/nexmoe/pele-rs), a pure-Rust port of Obsidian's [Pele](https://github.com/obsidianmd/pele) Mermaid renderer with no runtime dependencies. See `src/mermaid.rs` in the app.

- Source: `crates/pele-rs/src` of nexmoe/pele-rs at commit `06674734b52c31275659d2a38bfadf621210eb98` (2026-11-05, version 0.6.0), copied unchanged. `upstream.json` records what that commit follows: Pele 1.13.0 (`3a2f075e`), Mermaid syntax 12.2.0, and fermaid 0.5.1, the port it grew from.
- Left out: the `tests` directory (68 MB of conformance fixtures replaying Pele's own test runs), the CLI, xtask and fuzz crates. `Cargo.toml` is a standalone copy of the upstream manifest with the workspace fields written out and the dev-dependencies removed; `[lib] test = false` because the in-source tests read those fixtures.
- Features: Quiet enables 13 diagram types (flowchart, sequence, class, state, ER, gantt, pie, mindmap, journey, timeline, gitGraph, quadrant, XY chart) in the root `Cargo.toml`, not the `scene` feature (usvg).
- Credits: Teng-Yi Tseng ([tenyi](https://github.com/tenyi)) wrote fermaid; [nexmoe](https://github.com/nexmoe) turned it into pele-rs and aligned it with Pele 1.13; Pele is by [kepano](https://github.com/kepano) (Obsidian); the syntax is Mermaid's (Knut Sveidqvist).
- License: MIT OR Apache-2.0 OR BSD-3-Clause OR 0BSD (`LICENSE*`), with the Pele and Mermaid MIT notices and provenance in `NOTICE`. Quiet uses it under MIT. The V8/fdlibm code in `NOTICE` belongs to the Venn diagram, which Quiet does not compile.

To update: copy `crates/pele-rs/src`, `upstream.json`, the license files and `NOTICE` from a newer commit, carry over any manifest changes by hand, update the commit here and `VERSION` in `src/mermaid.rs` (part of the diagram cache key), and run `cargo test --release mermaid`. Local changes, if any, are listed below.

## Local changes

- The flowchart's model can be read (`ParsedDiagram::flowchart`, `FlowchartModel` in `lib.rs`; `Parsed::flowchart` in `diagram.rs`; the flowchart's parsed model a struct instead of a closure in `diagrams/flowchart/mod.rs`): the board's Mermaid conversion (`crates/core/src/board/mermaid.rs`) reads it with the SVG, as mermaid-to-excalidraw reads Pele's JavaScript model. Nothing else changes; reapply after an update.
