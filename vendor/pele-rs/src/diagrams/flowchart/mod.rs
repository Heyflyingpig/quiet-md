//! Flowcharts: `graph` / `flowchart`, nodes in every shape, edges, subgraphs, classes, styles
//! and click links.

#[cfg(test)]
mod compat;
// The swimlane diagram is a flowchart whose subgraphs are lanes, so it reads the flowchart's
// own model and parser rather than a second copy of them.
pub(crate) mod db;
pub(crate) mod graph;
mod lexer;
pub(crate) mod parser;
mod render;
mod shapes;

use crate::diagram::{Diagram, Input};
use crate::error::Error;
use crate::preprocess::Value;

pub(crate) struct Flowchart;

impl Diagram for Flowchart {
    fn math(&self) -> bool {
        true
    }

    fn parse(&self, input: &Input<'_>) -> Result<Box<dyn crate::diagram::Parsed>, Error> {
        let inherit_dir = match input.config.get("flowchart") {
            Some(Value::Map(flow)) => matches!(flow.get("inheritDir"), Some(Value::Bool(true))),
            _ => false,
        };
        let limits = &input.options.limits;
        let mut db = db::FlowDb::new(limits.max_edges, inherit_dir);
        if let Some(title) = input.title.filter(|t| !t.is_empty()) {
            db.title = Some(title.to_string());
        }
        parser::parse_flowchart(&input.source, &mut db, limits.max_depth)?;
        Ok(Box::new(Parsed(db)))
    }
}

/// A parsed flowchart: its model, drawn on demand (Quiet: local change, a struct rather than a
/// closure so the model can be read, see README.md).
struct Parsed(db::FlowDb);

impl crate::diagram::Parsed for Parsed {
    fn render(&self, input: &Input<'_>) -> Result<crate::diagram::Output, Error> {
        Ok(render::render_flowchart(&self.0, input))
    }

    fn flowchart(&self) -> Option<crate::FlowchartModel> {
        let label = |k: db::LabelType| match k {
            db::LabelType::Text => "text",
            db::LabelType::String => "string",
            db::LabelType::Markdown => "markdown",
        };
        let db = &self.0;
        Some(crate::FlowchartModel {
            nodes: db.nodes.iter().map(|n| crate::FlowchartNode {
                id: n.id.clone(),
                text: n.text.clone(),
                label_type: label(n.label_type),
                kind: n.kind.clone(),
            }).collect(),
            edges: db.edges.iter().map(|e| crate::FlowchartEdge {
                id: e.id.clone(),
                start: e.start.clone(),
                end: e.end.clone(),
                kind: e.kind.clone(),
                text: e.text.clone(),
                label_type: label(e.label_type),
                stroke: e.stroke.clone(),
                interpolate: e.interpolate.clone(),
            }).collect(),
            subgraphs: db.subgraphs.iter().map(|g| crate::FlowchartSubgraph {
                id: g.id.clone(),
                nodes: g.nodes.clone(),
                title: g.title.clone(),
                label_type: label(g.label_type),
            }).collect(),
            default_interpolate: db.default_interpolate.clone(),
        })
    }
}
