//! Boards leaving and entering the library (P4 / P5 of docs/design/board-parity.md):
//! an excalidraw.com scene round trip, the canvas state a document's board keeps,
//! pictures inline as data URLs, board JSON pasted into a document, image export.

use fdl_core::board::types::FileData;
use fdl_core::whiteboard::{ApproxMeasure, Board, ImageExport, data_url_bytes};

const COM: &str = include_str!("fixtures/board/excalidraw-com.excalidraw");

/// What excalidraw.com writes (elbow arrows with fixed segments, embeds, iframes, a
/// magic frame, an SVG picture, locked groups) reads, and comes back out unchanged.
#[test]
fn excalidraw_com_scene_round_trips() {
    let b = Board::from_file(COM).unwrap();
    assert_eq!(b.elements.len(), 8);
    let elbow = &b.elements.iter().find(|e| e.id == "elbow").unwrap().kind;
    assert!(matches!(elbow, fdl_core::board::types::Kind::Arrow { elbow: Some(e), .. } if e.fixed_segments.as_ref().is_some_and(|s| s.len() == 1)), "{elbow:?}");
    assert!(b.elements.iter().any(|e| e.id == "yt" && e.link.as_deref() == Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ")));
    assert_eq!(b.app.locked_multi_selections, ["lockgrp".to_string()].into());
    assert!(b.app.grid_mode_enabled && b.app.view_background_color == "#fff9db");
    assert!(b.files["svgfile"].data_url.as_deref().is_some_and(|u| u.starts_with("data:image/svg+xml;base64,")));
    let out = b.file_json();
    assert!(out.contains("\"lockedMultiSelections\": {\n      \"lockgrp\": true\n    }"), "{out}");
    let again = Board::from_file(&out).unwrap();
    assert_eq!(again, b);
    assert_eq!(again.file_json(), out, "a second pass writes the same bytes");
    // and inside a document
    let doc = Board::from_scene(&b.scene_json(), 300.).unwrap();
    assert_eq!((&doc.elements, &doc.files, &doc.app), (&b.elements, &b.files, &b.app));
}

/// A document's board keeps the canvas color, the grid and locked groups (`"appState"`
/// after the files); a board as new as one writes none of it.
#[test]
fn a_documents_board_keeps_its_canvas() {
    let mut b = Board::default();
    assert_eq!(b.scene_json(), "{\"elements\":[],\"files\":{}}");
    b.app.view_background_color = "#e7f5ff".into();
    b.app.grid_mode_enabled = true;
    let s = b.scene_json();
    assert_eq!(s, "{\"elements\":[],\"files\":{},\n\"appState\":{\"gridSize\":20,\"gridStep\":5,\"gridModeEnabled\":true,\"viewBackgroundColor\":\"#e7f5ff\",\"lockedMultiSelections\":{}}}");
    assert_eq!(Board::from_scene(&s, 360.).unwrap(), b);
    // a scene from before (no appState) reads as a new board's canvas
    assert_eq!(Board::from_scene("{\"elements\":[],\"files\":{}}", 360.).unwrap().app, Default::default());
}

/// Pictures leave as data URLs read from `.assets` (a copy keeps the path beside it, an
/// export drops it); one that can't be read stays as it was.
#[test]
fn pictures_go_inline() {
    let dir = std::env::temp_dir().join(format!("fdl-board-inline-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".assets")).unwrap();
    std::fs::write(dir.join(".assets/p.png"), b"\x89PNGfake").unwrap();
    let mut b = Board::default();
    let file = |id: &str, path: &str| FileData { id: id.into(), mime_type: "image/png".into(), data_url: None, path: Some(path.into()), created: 1, last_retrieved: None, version: None, extra: Default::default() };
    b.files.insert("a".into(), file("a", ".assets/p.png"));
    b.files.insert("gone".into(), file("gone", ".assets/missing.png"));
    let copy = b.with_inline_files(&dir, true);
    assert_eq!(copy.files["a"].data_url.as_deref(), Some("data:image/png;base64,iVBOR2Zha2U="));
    assert_eq!(copy.files["a"].path.as_deref(), Some(".assets/p.png"));
    assert_eq!(copy.files["gone"], b.files["gone"]);
    let export = b.with_inline_files(&dir, false);
    assert!(export.files["a"].path.is_none() && export.files["a"].data_url.is_some());
    // the way back: a data URL's bytes and the extension `.assets` gives them
    assert_eq!(data_url_bytes("data:image/png;base64,iVBOR2Zha2U="), Some((b"\x89PNGfake".to_vec(), "png")));
    assert_eq!(data_url_bytes("data:image/svg+xml;base64,PHN2Zy8+").map(|(_, e)| e), Some("svg"));
    assert!(data_url_bytes("data:text/html;base64,PHN2Zy8+").is_none() && data_url_bytes("https://x/y.png").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Board JSON pasted into a document's body: a board copied from a board (ours or
/// excalidraw.com's clipboard), or a whole `.excalidraw`, with its canvas.
#[test]
fn board_json_pasted_into_a_document() {
    let clip = r#"{"type":"excalidraw/clipboard","elements":[{"id":"r","type":"rectangle","x":10,"y":20,"width":30,"height":40}],"files":{}}"#;
    let b = Board::from_clipboard(clip).unwrap();
    assert_eq!((b.elements.len(), b.elements[0].x), (1, 10.));
    assert_eq!(b.app, Default::default());
    let file = Board::from_clipboard(COM).unwrap();
    assert_eq!(file.app.view_background_color, "#fff9db");
    assert_eq!(file.files.len(), 2);
    for t in ["hello", "{\"a\":1}", "{\"type\":\"excalidraw/clipboard\",\"elements\":[]}", "{\"type\":\"excalidraw-api/clipboard\",\"elements\":[{\"type\":\"rectangle\"}]}", "[1,2]"] {
        assert!(Board::from_clipboard(t).is_none(), "{t}");
    }
}

/// The export dialog's SVG: background or not, dark, scale, the scene inside, one frame alone.
#[test]
fn image_export_options() {
    let b = Board::from_file(include_str!("fixtures/board/all-elements.excalidraw")).unwrap();
    let m = ApproxMeasure;
    let plain = b.export_svg(&m, &ImageExport::default());
    assert!(plain.contains(r##"fill="#f8f9fa""##) && plain.contains("<metadata></metadata>"));
    let clear = b.export_svg(&m, &ImageExport { background: false, ..Default::default() });
    assert!(!clear.contains(r#"<rect x="0" y="0""#), "no background rect");
    // dark: the canvas and the colors through applyDarkModeFilter
    let dark = b.export_svg(&m, &ImageExport { dark: true, ..Default::default() });
    assert!(!dark.contains(r##"fill="#f8f9fa""##) && !dark.contains(r##"stroke="#1e1e1e""##), "dark colors");
    // 2×: the size doubles, the viewBox stays
    let size = |s: &str| { let w: f64 = s.split("width=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap(); w };
    let two = b.export_svg(&m, &ImageExport { scale: 2., ..Default::default() });
    assert_eq!(size(&two), size(&plain) * 2.);
    assert_eq!(two.split("viewBox=\"").nth(1).unwrap().split('"').next(), plain.split("viewBox=\"").nth(1).unwrap().split('"').next());
    // the scene inside, read back as the same elements
    let embedded = b.export_svg(&m, &ImageExport { embed_scene: true, ..Default::default() });
    let back = fdl_core::board::restore::load_from_blob(embedded.as_bytes(), "image/svg+xml", "", None, None, &fdl_core::board::restore::RestoreOpts::load()).unwrap();
    assert_eq!(back.elements.len(), b.elements.len());
    // one frame: its bounds, no padding, no name
    let frame = b.elements.iter().find(|e| e.is_frame_like()).unwrap().clone();
    let alone = b.export_svg(&m, &ImageExport { frame: Some(frame.id.clone()), ..Default::default() });
    assert_eq!(size(&alone), frame.width);
    assert!(!alone.contains(frame.frame_name().unwrap_or("\u{0}")), "the frame's name isn't drawn");
}
