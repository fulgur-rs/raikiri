//! `text-box-trim` that a block container passes down to the lines of a
//! descendant (CSS Inline 3 §4.1): the first formatted line of a block
//! container whose first in-flow child is a block is that child's first
//! formatted line, and the same holds for the last line at the end.

use crate::Document;
use raikiri_style::property::{DisplayValue, FloatValue, PositionValue, TextBoxTrim, WritingMode};
use raikiri_style::{CascadeResult, ComputedValues, PseudoElem};
use raikiri_traits::NodeKind;

/// One block side, in the writing mode of the box that has it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Start,
    End,
}

/// The engine's trim of the block container `root`'s lines: its own
/// `text-box-trim`, with the sides its ancestors trim where `root`'s first
/// or last line is their first or last formatted line and no border or
/// padding lies between.
pub(crate) fn effective_trim(
    doc: &Document,
    cascade: &CascadeResult,
    root: usize,
    own: TextBoxTrim,
) -> shodo::style::TextBoxTrim {
    let (start, end) = inherited(doc, cascade, root);
    engine_trim(start || own.trims_start(), end || own.trims_end())
}

/// The engine's trim of the lines of a block `::before` (or `::after`) of
/// `element`: its own `text-box-trim`, with the start (or end) that
/// `element`'s lines take, since the box holds `element`'s first (or last)
/// formatted line, and the other side too when nothing else of `element`
/// makes a line. A border or padding of the box on a side stops the trim of
/// `element`'s there, as it does for a block child; `generated` is the
/// pseudo-element's style.
pub(crate) fn generated_block_trim(
    doc: &Document,
    cascade: &CascadeResult,
    element: usize,
    pseudo: PseudoElem,
    generated: &ComputedValues,
) -> shodo::style::TextBoxTrim {
    let cv = &cascade.computed[element];
    let (start, end) = inherited(doc, cascade, element);
    // The box holds the edge on its own side unless an inside marker's line
    // comes first, and on the far side when no child of `element` and no
    // generated line on that side comes between.
    let holds = |side: Side| {
        let own_side = match side {
            Side::Start => PseudoElem::Before,
            Side::End => PseudoElem::After,
        };
        if pseudo == own_side {
            return side == Side::End || !makes_marker_line(cascade, element);
        }
        (!generated_line(cascade, element, side)
            && !doc.nodes[element]
                .children
                .iter()
                .any(|&child| takes_space(doc, cascade, child)))
    };
    // `text-box-trim` applies to block containers: an element with no box,
    // or an inline one, passes on only what its ancestors trim.
    let element_trim = if is_block_container(cv) {
        cv.text_box_trim
    } else {
        TextBoxTrim::None
    };
    let start = (start || element_trim.trims_start())
        && holds(Side::Start)
        && !has_edge(generated, Side::Start);
    let end =
        (end || element_trim.trims_end()) && holds(Side::End) && !has_edge(generated, Side::End);
    let own = generated.text_box_trim;
    engine_trim(start || own.trims_start(), end || own.trims_end())
}

/// The engine's trim of the sides `start` and `end`.
pub(crate) fn engine_trim(start: bool, end: bool) -> shodo::style::TextBoxTrim {
    match (start, end) {
        (true, true) => shodo::style::TextBoxTrim::TrimBoth,
        (true, false) => shodo::style::TextBoxTrim::TrimStart,
        (false, true) => shodo::style::TextBoxTrim::TrimEnd,
        (false, false) => shodo::style::TextBoxTrim::None,
    }
}

/// The sides of `root`'s lines that its ancestors trim.
fn inherited(doc: &Document, cascade: &CascadeResult, root: usize) -> (bool, bool) {
    let mut trims = (false, false);
    // Most documents set no `text-box-trim` above a paragraph.
    let mut ancestor = doc.nodes[root].parent;
    let mut any = false;
    while let Some(id) = ancestor {
        any |= cascade.computed[id].text_box_trim != TextBoxTrim::None;
        ancestor = doc.nodes[id].parent;
    }
    if !any {
        return trims;
    }
    let (mut start, mut end) = (true, true);
    let mut node = root;
    while let Some(parent) = doc.nodes[node].parent {
        let cv = &cascade.computed[node];
        let parent_cv = &cascade.computed[parent];
        // A `display: contents` element has no box, and a block inside an
        // inline box sits in the inline's block container: both pass the
        // trim through (CSS Display 3 §2.5, CSS 2.1 §9.2.1.1).
        let transparent = is_transparent(cv);
        let in_flow = (is_in_flow_block(cv) || transparent)
            && (is_block_container(parent_cv) || is_transparent(parent_cv));
        start = start
            && in_flow
            && (transparent || !has_edge(cv, Side::Start))
            && is_edge_child(doc, cascade, parent, node, Side::Start);
        end = end
            && in_flow
            && (transparent || !has_edge(cv, Side::End))
            && is_edge_child(doc, cascade, parent, node, Side::End);
        if !start && !end {
            break;
        }
        if !is_transparent(parent_cv) {
            trims.0 |= start && parent_cv.text_box_trim.trims_start();
            trims.1 |= end && parent_cv.text_box_trim.trims_end();
        }
        node = parent;
    }
    trims
}

/// Whether `cv` styles an element that passes its block children to the
/// block container around it: one with no box, or an inline box.
fn is_transparent(cv: &ComputedValues) -> bool {
    matches!(cv.display, DisplayValue::Contents | DisplayValue::Inline)
}

/// Whether `cv` styles a block-level box in normal flow.
fn is_in_flow_block(cv: &ComputedValues) -> bool {
    matches!(
        cv.display,
        DisplayValue::Block | DisplayValue::FlowRoot | DisplayValue::ListItem
    ) && cv.float == FloatValue::None
        && !matches!(cv.position, PositionValue::Absolute | PositionValue::Fixed)
}

/// Whether `cv` styles a block container that lays its children out as
/// blocks.
fn is_block_container(cv: &ComputedValues) -> bool {
    matches!(
        cv.display,
        DisplayValue::Block
            | DisplayValue::FlowRoot
            | DisplayValue::ListItem
            | DisplayValue::InlineBlock
            | DisplayValue::TableCell
            | DisplayValue::TableCaption
    )
}

/// Whether the box `cv` styles has a border or padding on `side`.
fn has_edge(cv: &ComputedValues, side: Side) -> bool {
    let physical = |sides: [bool; 4]| {
        // Top, right, bottom and left; block-start is the top in horizontal
        // writing, the right in `*-rl` and the left in `*-lr`.
        let start = match cv.cssom_writing_mode {
            WritingMode::VerticalRl | WritingMode::SidewaysRl => 1,
            WritingMode::VerticalLr | WritingMode::SidewaysLr => 3,
            _ => 0,
        };
        let index = match side {
            Side::Start => start,
            Side::End => (start + 2) % 4,
        };
        sides[index]
    };
    let border = &cv.border;
    let padding = &cv.padding;
    let width = |b: &raikiri_style::resolve::ComputedBorder| b.width().px() != 0.0;
    let pad = |p: &raikiri_style::resolve::ComputedPadding| {
        p.resolve(1.0) != 0.0 || p.resolve(0.0) != 0.0
    };
    physical([
        width(&border.top) || pad(&padding.top),
        width(&border.right) || pad(&padding.right),
        width(&border.bottom) || pad(&padding.bottom),
        width(&border.left) || pad(&padding.left),
    ])
}

/// Whether `child` is the first (or last) box of `parent` with content: no
/// in-flow sibling or generated content comes before (or after) it.
fn is_edge_child(
    doc: &Document,
    cascade: &CascadeResult,
    parent: usize,
    child: usize,
    side: Side,
) -> bool {
    if generated_line(cascade, parent, side) {
        return false;
    }
    // From the side, the siblings up to `child`: the first one with content
    // usually ends the walk.
    let children = &doc.nodes[parent].children;
    let mut siblings: Box<dyn Iterator<Item = &usize>> = match side {
        Side::Start => Box::new(children.iter()),
        Side::End => Box::new(children.iter().rev()),
    };
    siblings
        .find(|&&id| id == child || takes_space(doc, cascade, id))
        .is_some_and(|&id| id == child)
}

/// Whether `parent` makes a line of generated content on `side` of its
/// children: its `::before` (or `::after`), or an inside marker.
fn generated_line(cascade: &CascadeResult, parent: usize, side: Side) -> bool {
    let pseudo = match side {
        Side::Start => PseudoElem::Before,
        Side::End => PseudoElem::After,
    };
    crate::generated_content::is_line_making_generated_text(cascade, parent, pseudo)
        || (side == Side::Start && makes_marker_line(cascade, parent))
}

/// Whether the inside marker of `item` shows something, and so makes a
/// line before its block children.
fn makes_marker_line(cascade: &CascadeResult, item: usize) -> bool {
    use crate::generated_content as generated;
    generated::inside_marker_in_flow(cascade, item)
        && (!matches!(
            cascade.computed[item].list_style_type,
            raikiri_style::ListStyleType::None
        ) || generated::is_line_making_generated_text(cascade, item, PseudoElem::Marker))
}

/// Whether the node `id` makes a box or a line in its parent's flow. The
/// children of a `display: contents` element are in that flow instead.
fn takes_space(doc: &Document, cascade: &CascadeResult, id: usize) -> bool {
    let node = &doc.nodes[id];
    match node.kind() {
        NodeKind::Text => super::assign::text_makes_a_line(doc, cascade, id),
        NodeKind::Element => {
            let cv = &cascade.computed[id];
            if cv.display == DisplayValue::Contents {
                return generated_line(cascade, id, Side::Start)
                    || generated_line(cascade, id, Side::End)
                    || node
                        .children
                        .iter()
                        .any(|&child| takes_space(doc, cascade, child));
            }
            cv.display != DisplayValue::None
                && !node.is_unrendered_html_element()
                && cv.float == FloatValue::None
                && !matches!(cv.position, PositionValue::Absolute | PositionValue::Fixed)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
