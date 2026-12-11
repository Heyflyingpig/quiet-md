//! Links to elements, after Excalidraw `element/src/elementLink.ts`,
//! `actions/actionElementLink.ts` (what can be linked) and the link targets of
//! `components/App.viewport.ts` (`getElementsFromId`) @ 3a317b5.
//!
//! Differs: upstream's links are the page's own URL with `?element=<id>`
//! (`defaultGetElementLinkFromSelection`); ours are the app's links
//! (`app_url`), which find the board in the library:
//! `quietmd://open?doc=<doc>&block=<ref>&element=<id>` for a board block of a
//! document, `quietmd://open?doc=<file>&element=<id>` for a standalone board
//! file (its one board). excalidraw.com's `?element=` links are still read:
//! they lead within the board they are in (`ElementLink::Web`).

use super::app_state::AppState;
use super::groups::{elements_are_in_same_group, is_element_in_group};
use super::types::Element;
use crate::app_url::Target;

/// `ELEMENT_LINK_KEY`: the query parameter naming the element.
pub const ELEMENT_LINK_KEY: &str = "element";

/// What a link to a selection names (`getLinkIdAndTypeFromSelection`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkId { Element(String), Group(String) }

impl LinkId {
    pub fn id(&self) -> &str { match self { LinkId::Element(s) | LinkId::Group(s) => s } }
}

/// `canCreateLinkFromElements`: one element, or several all in one group.
pub fn can_create_link_from_elements(selected: &[&Element]) -> bool {
    selected.len() == 1 || (selected.len() > 1 && elements_are_in_same_group(selected))
}

/// `getLinkIdAndTypeFromSelection`: the one element, else the selected group
/// (upstream takes the first key of `selectedGroupIds`, in insertion order;
/// ours are sorted, so the first one selected), else the first element's
/// innermost group.
pub fn get_link_id_and_type_from_selection(selected: &[&Element], a: &AppState) -> Option<LinkId> {
    if selected.is_empty() || !can_create_link_from_elements(selected) { return None; }
    if let [e] = selected { return Some(LinkId::Element(e.id.clone())); }
    let group = a.selected_group_ids.iter().find(|(_, on)| **on).map(|(g, _)| g.clone()).or_else(|| a.selected_group_ids.keys().next().cloned());
    group.or_else(|| selected[0].group_ids.first().cloned()).map(LinkId::Group)
}

/// Where a board is in the library: the document (or standalone board file)
/// and, for a document's board, its block's ref (`block_ref::pin`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardPlace { pub top: Option<String>, pub doc: String, pub block: Option<String> }

/// `defaultGetElementLinkFromSelection`, as the app's link: the board's place
/// and the element (or group) id.
pub fn element_link(place: &BoardPlace, id: &str) -> String {
    Target::Doc { top: place.top.clone(), doc: place.doc.clone(), block: place.block.clone(), comment: None, element: Some(id.to_string()) }.to_url()
}

/// A link to an element, as `parse_element_link` reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ElementLink {
    /// The app's: a board in the library, and the element (or group) id.
    Board { place: BoardPlace, element: String },
    /// A web page's `?element=<id>` (excalidraw.com's `parseElementLinkFromURL`):
    /// only the id; it leads within the board it is in.
    Web(String),
}

impl ElementLink {
    pub fn element(&self) -> &str { match self { ElementLink::Board { element, .. } | ElementLink::Web(element) => element } }
}

/// `isElementLink` + `parseElementLinkFromURL`: the element a link leads to,
/// if it is a link to one.
pub fn parse_element_link(url: &str) -> Option<ElementLink> {
    let url = url.trim();
    if let Ok(Target::Doc { top, doc, block, element: Some(element), .. }) = Target::parse(url) {
        return Some(ElementLink::Board { place: BoardPlace { top, doc, block }, element });
    }
    let (scheme, rest) = url.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) { return None; }
    let rest = rest.split_once('#').map_or(rest, |(r, _)| r);
    let (_, query) = rest.split_once('?')?;
    query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == ELEMENT_LINK_KEY)
        .and_then(|(_, v)| crate::app_url::decode(v)).filter(|v| !v.is_empty()).map(ElementLink::Web)
}

/// `isElementLink`, ours: the app's links to an element, and web `?element=` links.
pub fn is_element_link(url: &str) -> bool { parse_element_link(url).is_some() }

/// `getElementsFromId`: the element with that id, else the group's elements
/// (non-deleted ones in both cases).
pub fn get_elements_from_id<'a>(elements: &'a [Element], id: &str) -> Vec<&'a Element> {
    if let Some(e) = elements.iter().find(|e| e.id == id && !e.is_deleted) { return vec![e]; }
    elements.iter().filter(|e| !e.is_deleted && is_element_in_group(e, id)).collect()
}
