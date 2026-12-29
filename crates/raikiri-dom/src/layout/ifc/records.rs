//! The layout of the inline elements of a paragraph: the bounding box of
//! each element's border boxes on its lines.

use super::boxes::{BoxEdges, commit_child_layout_with_edges};
use super::flow::FlowGeometry;
use super::inline_boxes::{BoxRect, InlineBoxPiece, forced_break_boxes, inline_box_pieces};
use super::root::IfcRoot;
use crate::Document;
use crate::layout::context::LayoutSession;
use crate::layout::protocol::LayoutOutput;
use raikiri_layout_geometry::{Point, Size};
use raikiri_traits::NodeKind;
use std::collections::{HashMap, HashSet};

fn union(a: BoxRect, b: BoxRect) -> BoxRect {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = (a.x + a.width).max(b.x + b.width);
    let y1 = (a.y + a.height).max(b.y + b.height);
    BoxRect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}

/// Every in-document element below `root` that is not one of the paragraph's
/// boxes (nor inside one), in document order.
fn inline_elements(tree: &Document, root: usize, ifc: &IfcRoot) -> Vec<usize> {
    // Index all boxes once, including floats, blocks and positioned boxes.
    let mut box_nodes = HashSet::with_capacity(ifc.boxes.len());
    for item in &ifc.boxes {
        #[cfg(test)]
        crate::layout::test_support::IFC_INLINE_ELEMENT_BOX_VISITS
            .with(|count| count.set(count.get() + 1));
        box_nodes.extend(tree.box_with_table_parts(item.node));
    }
    let is_box = |id| {
        #[cfg(test)]
        crate::layout::test_support::IFC_INLINE_ELEMENT_LOOKUPS
            .with(|count| count.set(count.get() + 1));
        box_nodes.contains(&id)
    };
    let mut out = Vec::new();
    let mut stack: Vec<usize> = tree.nodes[root].children.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let node = &tree.nodes[id];
        if !node.is_in_document() || node.kind() != NodeKind::Element || is_box(id) {
            continue;
        }
        out.push(id);
        stack.extend(node.children.iter().rev().copied());
    }
    out
}

/// Write the layout of every inline element of the paragraph rooted at `root`
/// from the pieces of its lines: the bounding box of the element's border
/// boxes, located relative to its DOM parent (or, for a child of the root, to
/// the root's border box). Elements without a piece get an empty layout.
///
/// The layout serves the readers that accumulate locations along the DOM
/// parents; painting reads the pieces of each line instead.
///
/// `edges_of` reads the border, padding and margin of an element against a
/// percentage basis, from whichever style source the caller has: the session's
/// prepared views while layout runs, the finished layout's records afterwards.
pub(crate) fn record_inline_boxes(
    tree: &mut LayoutSession<'_>,
    root: usize,
    ifc: &IfcRoot,
    lines: &[shodo::Line],
    geometry: &FlowGeometry,
    edges_of: impl Fn(&LayoutSession<'_>, usize, f32) -> BoxEdges,
) {
    // Only inline elements consume these bounds. A text-only paragraph
    // can skip collecting fragments for every line, even when it wraps.
    let elements = inline_elements(tree, root, ifc);
    if elements.is_empty() {
        return;
    }
    #[cfg(test)]
    crate::layout::test_support::INLINE_RECORD_LINES
        .with(|count| count.set(count.get() + lines.len()));
    let pieces = inline_box_pieces(
        lines,
        ifc.writing_mode,
        geometry.content_size,
        &ifc.ruby_containers,
        |_| None,
    );
    // Bounding box of each element's border boxes, in content-box coordinates.
    let mut boxes: HashMap<usize, BoxRect> = HashMap::new();
    for InlineBoxPiece {
        node, border_box, ..
    } in &pieces
    {
        boxes
            .entry(*node)
            .and_modify(|current| *current = union(*current, *border_box))
            .or_insert(*border_box);
    }
    // A `<br>` has no box on its line: it is placed where the line it ends is.
    for (node, rect) in forced_break_boxes(lines, ifc.writing_mode, geometry.content_size) {
        boxes.entry(node).or_insert(rect);
    }
    for element in elements {
        let rect = boxes.get(&element).copied();
        // The nearest ancestor with a box of its own: another inline element
        // of the paragraph, or the root.
        // The content of an anonymous cell sits in the cell's owner.
        let owner = tree.ifc_source_owner(root);
        let parent = tree
            .ancestors(element)
            .find(|&id| id == root || id == owner || boxes.contains_key(&id));
        let origin = match parent.and_then(|id| boxes.get(&id)) {
            Some(parent_box) => (parent_box.x, parent_box.y),
            // A child of the root sits in the root's content box, which starts
            // inside the root's border box by its physical left and top insets.
            None => (-geometry.insets.left, -geometry.insets.top),
        };
        let output = LayoutOutput::from_outer_size(Size {
            width: rect.map_or(0.0, |r| r.width),
            height: rect.map_or(0.0, |r| r.height),
        });
        // A relative offset moves the element and, through this location,
        // everything inside it; a child does not add its parent's offset.
        let own = ifc.relative_offset(element).unwrap_or((0.0, 0.0));
        let location = Point {
            x: rect.map_or(0.0, |r| r.x - origin.0) + own.0,
            y: rect.map_or(0.0, |r| r.y - origin.1) + own.1,
        };
        let edges = if ifc.ruby_containers.is_container(element) {
            BoxEdges::ZERO
        } else {
            edges_of(tree, element, geometry.content_size.width)
        };
        commit_child_layout_with_edges(tree, element, &output, location, edges);
    }
}

#[cfg(test)]
mod tests;
