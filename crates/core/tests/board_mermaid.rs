//! `board::mermaid`: upstream `packages/excalidraw/mermaid.test.ts` @ 3a317b5
//! (`isMaybeMermaidDefinition`), and flowcharts converted to bound elements.

use fdl_core::board::binding::NO_BINDING_HOOKS;
use fdl_core::board::mermaid::{Parsed, is_maybe_mermaid_definition, parse_mermaid_to_excalidraw};
use fdl_core::board::text_measure::TestMeasure;
use fdl_core::board::transform::{TransformOpts, convert_to_excalidraw_elements};
use fdl_core::board::types::{Element, ElementType};
use std::rc::Rc;

#[test]
fn valid_definitions() {
    for t in ["flowchart", "flowchart LR", "flowchart LR\nola", "%%{}%%flowchart", "%%{}%% flowchart", "swimlane-beta LR\n  subgraph Customer"] { assert!(is_maybe_mermaid_definition(t), "{t:?}"); }
}

#[test]
fn skips_comments_directives_and_front_matter() {
    for t in ["%% model: x\n%% prompt: 54. A hackathon\ngantt\n  title A", "\n%%{init: {\n  'theme': 'dark'\n}}%%\n%% a\n\nsequenceDiagram",
        "---\ntitle: A\nconfig:\n  theme: dark\n---\nflowchart TD\n  A --> B", "---\r\ntitle: A\r\n---\r\npie"] { assert!(is_maybe_mermaid_definition(t), "{t:?}"); }
    for t in ["%% flowchart", "%% a\nnot a diagram", "---\nflowchart"] { assert!(!is_maybe_mermaid_definition(t), "{t:?}"); }
}

#[test]
fn many_unclosed_directives_in_linear_time() {
    let text = format!("{:x<50}\n", "%%{").repeat(20000);
    let t = std::time::Instant::now();
    assert!(!is_maybe_mermaid_definition(&text));
    assert!(t.elapsed().as_millis() < 500);
}

#[test]
fn not_definitions() {
    for t in ["graphs", "this flowchart", "this\nflowchart"] { assert!(!is_maybe_mermaid_definition(t), "{t:?}"); }
}

fn convert(def: &str) -> Vec<Element> {
    let Ok(Parsed::Elements(v)) = parse_mermaid_to_excalidraw(def, Rc::new(TestMeasure)) else { panic!("not elements") };
    convert_to_excalidraw_elements(&v, &TransformOpts { regenerate_ids: true, measure: &TestMeasure, hooks: &NO_BINDING_HOOKS }).unwrap()
}
fn of(els: &[Element], t: ElementType) -> Vec<&Element> { els.iter().filter(|e| e.ty() == t).collect() }

#[test]
fn flowchart_as_shapes_and_bound_arrows() {
    let els = convert("flowchart LR; A-->B; B-->C{ok?}");
    let (rects, diamonds, arrows) = (of(&els, ElementType::Rectangle), of(&els, ElementType::Diamond), of(&els, ElementType::Arrow));
    assert_eq!((rects.len(), diamonds.len(), arrows.len()), (2, 1, 2));
    let shapes: Vec<&str> = rects.iter().chain(&diamonds).map(|e| e.id.as_str()).collect();
    for a in &arrows {
        let l = a.linear().unwrap();
        let (s, e) = (l.start_binding.as_ref().unwrap(), l.end_binding.as_ref().unwrap());
        assert!(shapes.contains(&s.element_id.as_str()) && shapes.contains(&e.element_id.as_str()));
        // stepped: elbow arrows
        assert!(a.elbow().is_some());
    }
    // labels bound to their shapes, in order A, B, C
    let texts: Vec<&str> = of(&els, ElementType::Text).iter().map(|t| t.text().unwrap().text.as_str()).collect();
    assert_eq!(texts, ["A", "B", "ok?"]);
    for t in of(&els, ElementType::Text) { assert!(shapes.contains(&t.text().unwrap().container_id.as_deref().unwrap())); }
    // left to right
    let x = |id: &str| els.iter().find(|e| e.text().is_some_and(|t| t.text == id)).map(|e| e.x).unwrap();
    assert!(x("A") < x("B") && x("B") < x("ok?"));
}

#[test]
fn shapes_labels_and_subgraphs() {
    let els = convert("flowchart TD\n subgraph S [Group]\n A([Stadium]) -->|go| B((Circle))\n end\n B -.-> C[(Db)]\n");
    assert_eq!(of(&els, ElementType::Ellipse).len(), 1);
    let rects = of(&els, ElementType::Rectangle);
    // A, C, the box and its title band
    assert_eq!(rects.len(), 4);
    let texts: Vec<&str> = of(&els, ElementType::Text).iter().map(|t| t.text().unwrap().text.as_str()).collect();
    for want in ["Stadium", "Circle", "Db", "Group", "go"] { assert!(texts.contains(&want), "{want} in {texts:?}"); }
    let arrows = of(&els, ElementType::Arrow);
    assert_eq!(arrows.len(), 2);
    assert!(arrows.iter().any(|a| a.stroke_style.as_str() == "dashed"));
}

#[test]
fn other_types_as_a_picture() {
    let Ok(Parsed::Image { svg, width, height }) = parse_mermaid_to_excalidraw("sequenceDiagram\n A->>B: hi", Rc::new(TestMeasure)) else { panic!() };
    assert!(svg.starts_with("<svg") && !svg.contains("var(") && width > 0. && height > 0.);
}

#[test]
fn errors() {
    assert!(parse_mermaid_to_excalidraw("flowchart LR\n A -->", Rc::new(TestMeasure)).is_err());
}

