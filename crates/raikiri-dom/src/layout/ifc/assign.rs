//! Choose the blocks laid out by the shodo inline engine.

mod screen;
mod text;
pub(crate) use screen::ScreenParagraphs;
pub(super) use screen::ScreenPass;
use text::{Pending, SingleText};

use super::boxes::IfcBoxKind;
use super::error::IfcError;
use super::first_letter::FloatedLetter;
use super::projection::{
    GeneratedCounters, ProjectedBuilder, ProjectedIfc, TextStyles, box_kind,
    has_line_making_generated_text, project_anonymous_cell_builder, project_ifc_builder_with,
    project_ifc_text_run_builder,
};
use super::root::{
    IfcBuildMode, IfcRoot, IfcState, ParagraphFonts, RetainedKey, RetainedParagraphs,
};
use super::style;
use crate::Document;
use crate::generated_content::{
    inside_marker_in_flow, is_page_flow_generated_text, marker_is_enabled,
};
use crate::layout::BoxParentScope;
use crate::layout::box_tree::BoxTree;
use crate::node::NodeFlags;
use raikiri_style::property::{ColumnCountValue, DisplayValue, PositionValue, WhiteSpaceCollapse};
use raikiri_style::{CascadeResult, ComputedColumnWidth, ListStyleType, PseudoElem, StyleNodeId};
use raikiri_traits::{LayoutError, NodeKind, QuirksMode};
use rayon::prelude::*;
use shodo::LayoutContext;
use std::collections::{HashMap, HashSet};

/// Whether `idx` generates a box of its own: any display other than `inline`,
/// `contents` and `none`, an absolutely positioned or fixed inline element
/// (blockified, CSS 2.1 9.7), a replaced element or form control (an
/// atomic inline), and an inline element that a flex or grid
/// container blockifies as its item (CSS Display 3, 2.7), and the document
/// element, whose principal box is blockified. The cascade leaves such elements
/// `inline`; only the taffy bridge maps them to blocks.
pub(crate) fn generates_own_box(doc: &Document, cascade: &CascadeResult, idx: usize) -> bool {
    generates_own_box_in(doc, BoxTree::for_cascade(doc, cascade), idx)
}

/// [`generates_own_box`] read from the box properties that layout stores on
/// the nodes of `doc`.
pub(crate) fn generates_own_layout_box(doc: &Document, idx: usize) -> bool {
    generates_own_box_in(doc, BoxTree::for_layout(doc), idx)
}

fn generates_own_box_in(doc: &Document, boxes: BoxTree<'_>, idx: usize) -> bool {
    let properties = boxes.identity(idx);
    // Ruby boxes are inline boxes here, as in the rest of the block layout.
    let display = if properties.display().is_inline_flow() {
        DisplayValue::Inline
    } else {
        properties.display()
    };
    match display {
        // CSS Display 3, 2.7 blockifies the document element, including
        // an inline or contents root, without blockifying the body.
        DisplayValue::Inline | DisplayValue::Contents if is_layout_root(doc, idx) => true,
        DisplayValue::Contents | DisplayValue::None => false,
        DisplayValue::Inline
            if matches!(
                properties.position(),
                PositionValue::Absolute | PositionValue::Fixed
            ) =>
        {
            true
        }
        // Replaced elements and form controls are atomic inlines: their box is
        // their own, and so is the content inside it (a button label, the
        // text of a textarea, the fallback content of an object).
        DisplayValue::Inline
            if doc.nodes[idx]
                .tag_name()
                .is_some_and(|tag| super::projection::REPLACED_BOX_TAGS.contains(&tag)) =>
        {
            true
        }
        // The contents of a flex or grid `details` other than its summary
        // sit in a block, where they are no items.
        DisplayValue::Inline => {
            boxes
                .parent(idx, BoxParentScope::LayoutRoot)
                .is_some_and(|parent| {
                    boxes.identity(parent).display().is_flex_or_grid_container()
                        && !crate::layout::page::in_details_content(doc, parent, idx)
                })
        }
        _ => true,
    }
}

/// Whether `idx` is the document element, blockified independently of its children.
pub(crate) fn is_layout_root(doc: &Document, idx: usize) -> bool {
    doc.parent_of(idx) == Some(doc.root)
        && super::super::initial_containing_block::root_element(doc) == Some(idx)
}

/// Whether `idx` is a box that lays its own inline content out in lines: a
/// block container (`block`, `flow-root`, `inline-block`, `list-item`, a
/// table cell), or a blockified inline flex or grid item. Flex and grid boxes
/// and tables lay
/// their children out by algorithms of their own. A table caption is a block
/// container (the table algorithm lays it out at the table's width). A
/// multicol container is a root like any block container: its lines are
/// split in columns.
pub(crate) fn can_be_ifc_root(doc: &Document, idx: usize) -> bool {
    can_be_ifc_root_in(doc, BoxTree::for_layout(doc), idx)
}

pub(crate) fn can_be_ifc_root_in(doc: &Document, boxes: BoxTree<'_>, idx: usize) -> bool {
    // Images and inline SVG lay their content out by other means: text
    // inside them (an SVG `<title>`) is not a paragraph of theirs. Form
    // controls and the other replaced elements lay their content (a label,
    // fallback content) out as a paragraph of their own.
    let node = &doc.nodes[idx];
    let tag = node.tag_name().unwrap_or("");
    if node.is_inline_svg_content()
        || node.is_inline_svg_root()
        || super::projection::ATOMIC_TAGS.contains(&tag)
    {
        return false;
    }
    if !generates_own_box_in(doc, boxes, idx) {
        return false;
    }
    match boxes.identity(idx).display() {
        display
            if display.is_inline_flow_box()
                || matches!(
                    display,
                    DisplayValue::Block
                        | DisplayValue::FlowRoot
                        | DisplayValue::ListItem
                        | DisplayValue::TableCell
                        | DisplayValue::TableCaption
                        | DisplayValue::BlockRuby
                ) =>
        {
            true
        }
        // A row or row group outside any table that no anonymous table wraps
        // (see `layout::table::anonymous`) is laid out as a block, so it lays
        // its own inline content out. Inside a table that content belongs to
        // anonymous cells instead.
        DisplayValue::TableRow
        | DisplayValue::TableRowGroup
        | DisplayValue::TableHeaderGroup
        | DisplayValue::TableFooterGroup => !doc.table_objects.lays_out_children(idx),
        // A contents document element still generates its principal box.
        DisplayValue::Contents => is_layout_root(doc, idx),
        _ => false,
    }
}

/// What the children of a block hold, as far as its lines are concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InlineContent {
    /// Something that makes a line (see [`needs_ifc_layout`]).
    Line,
    /// No such inline content, but a block-level child.
    Block,
    /// Nothing that makes a line, and no block-level child.
    Empty,
}

/// Whether a block qualifies for the IFC path. Inline content that makes a
/// line is text other than white space (generated text included), an atomic
/// inline, a `<br>`, or an inline element with an inline-side margin, border,
/// or padding (CSS 2.1, 9.4.2). A vertical block child with inline content can
/// also qualify its ancestor. Once selected, a vertical IFC root lays out its
/// ordinary block children on the physical block axis, including empty ones.
/// Page roots and multicol containers remain on their existing layout paths.
///
/// A list item whose outside marker is all it holds qualifies as well: the
/// marker sits on a line of the item, so the item is one line high (see
/// [`marker_holds_only_line`]).
fn needs_ifc_layout(
    doc: &Document,
    cascade: &CascadeResult,
    idx: usize,
    fonts: &shodo::font::FontCollection,
    counters: &GeneratedCounters,
) -> Result<bool, IfcError> {
    if has_line_making_generated_text(doc, cascade, idx, counters)? {
        return Ok(true);
    }
    // A margin alone may keep a paragraph out of lines, but the paragraph is
    // projected all the same, so it counts here.
    match inline_content(doc, cascade, idx, fonts, counters, true)? {
        InlineContent::Line => Ok(true),
        InlineContent::Block => Ok(false),
        InlineContent::Empty => Ok(has_outside_marker_box(doc, cascade, idx)),
    }
}

/// Whether the outside marker of the list item `idx` is the only thing on its
/// first line, so that the line must be made for the marker: the item holds
/// no inline content that makes a line and no block-level child, and its
/// marker is a box of its own placed outside the item's content (CSS Lists 3,
/// 3.1). An empty list item is one line high then, whatever it holds besides
/// the marker (white space, an empty inline element, a float or an absolutely
/// positioned box).
pub(super) fn marker_holds_only_line(
    doc: &Document,
    cascade: &CascadeResult,
    idx: usize,
    fonts: &shodo::font::FontCollection,
    counters: &GeneratedCounters,
) -> Result<bool, IfcError> {
    if !is_outside_marker_item(cascade, idx)
        || [PseudoElem::Before, PseudoElem::After]
            .into_iter()
            .any(|pseudo| is_page_flow_generated_text(cascade, idx, pseudo))
    {
        return Ok(false);
    }
    // In quirks mode and limited-quirks mode a margin along the line alone
    // does not make an inline box a line (Quirks Mode Standard, 3.3), so an
    // item holding only such a box still gets the line of its marker.
    let margins_count = !matches!(
        doc.quirks_mode(),
        QuirksMode::Quirks | QuirksMode::LimitedQuirks
    );
    Ok(
        inline_content(doc, cascade, idx, fonts, counters, margins_count)? == InlineContent::Empty
            && has_outside_marker_box(doc, cascade, idx),
    )
}

/// Whether `idx` is a list item whose marker, if it has one, is outside.
fn is_outside_marker_item(cascade: &CascadeResult, idx: usize) -> bool {
    marker_is_enabled(cascade, idx) && !inside_marker_in_flow(cascade, idx)
}

/// Whether the list item `idx` has an outside marker box: `::marker` content,
/// an image, or a `list-style-type` other than `none`. The text of the box may
/// be empty, as in `list-style-type: ""`; `list-style-type: none` and
/// `::marker { content: none }` leave no box. This follows the rules by which
/// the marker is resolved for painting (`marker_render_info`), without the
/// counters that its text needs.
fn has_outside_marker_box(doc: &Document, cascade: &CascadeResult, idx: usize) -> bool {
    is_outside_marker_item(cascade, idx)
        && (cascade
            .pseudo
            .get(&(StyleNodeId::new(idx as u64), PseudoElem::Marker))
            .is_some_and(|marker| !marker.content.is_empty())
            || !matches!(cascade.computed[idx].list_style_type, ListStyleType::None)
            || doc.list_marker_image_size(idx).is_some())
}

/// What the children of `idx` hold: the first thing that makes a line, else a
/// block-level child, else nothing (see [`InlineContent`]). `margins_count`
/// tells whether an inline element with a margin along the line and no border
/// or padding makes a line.
fn inline_content(
    doc: &Document,
    cascade: &CascadeResult,
    idx: usize,
    fonts: &shodo::font::FontCollection,
    counters: &GeneratedCounters,
    margins_count: bool,
) -> Result<InlineContent, IfcError> {
    let cv = &cascade.computed[idx];
    let vertical_block_children = cv.cssom_writing_mode.is_vertical()
        && !is_layout_root(doc, idx)
        && matches!(cv.column_count, ColumnCountValue::Auto)
        && matches!(cv.column_width, ComputedColumnWidth::Auto);
    let mut block = false;
    let mut stack = doc.nodes[idx].children.clone();
    while let Some(id) = stack.pop() {
        let node = &doc.nodes[id];
        if !node.is_in_document() {
            continue;
        }
        match node.kind() {
            NodeKind::Text if text_makes_a_line(doc, cascade, id) => {
                return Ok(InlineContent::Line);
            }
            NodeKind::Element => match box_kind(cascade, doc, id) {
                Some(IfcBoxKind::Atomic) => return Ok(InlineContent::Line),
                Some(IfcBoxKind::Block) => {
                    block = true;
                    // The text of a row or cell that an anonymous table wraps
                    // belongs to the lines of its cell, not to this container,
                    // which lays the table out like any other block child.
                    if vertical_block_children && doc.anonymous_table_of(id).is_none() {
                        if has_line_making_generated_text(doc, cascade, id, counters)? {
                            return Ok(InlineContent::Line);
                        }
                        stack.extend(node.children.iter().copied());
                    }
                }
                Some(_) => {}
                None => {
                    let cv = &cascade.computed[id];
                    if doc.nodes[id].display() == DisplayValue::None
                        || node.is_unrendered_html_element()
                        || node.is_inline_svg_content()
                    {
                        continue;
                    }
                    // A blank inline `::before` or `::after` alone makes a
                    // phantom line, as an empty inline element does.
                    if has_line_making_generated_text(doc, cascade, id, counters)? {
                        return Ok(InlineContent::Line);
                    }
                    if doc.nodes[id].display().is_inline_flow() {
                        if node.tag_name() == Some("br") {
                            return Ok(InlineContent::Line);
                        }
                        // An edge the engine cannot map yet keeps the
                        // paragraph out at projection; counting it here only
                        // lets projection decide.
                        let edged =
                            style::inline_edges(cv, id, fonts).map_or(true, |(e, percents)| {
                                let percent = |sides: shodo::node::Sides| {
                                    sides.inline_start != 0.0 || sides.inline_end != 0.0
                                };
                                let along = |sides: shodo::node::Sides| {
                                    sides.inline_start + sides.inline_end
                                };
                                let sized = if margins_count {
                                    e.inline_start_total() + e.inline_end_total()
                                } else {
                                    along(e.border) + along(e.padding)
                                };
                                let (comparison_margin, comparison_padding) =
                                    style::ComparisonEdges::of(cv, (true, true))
                                        .map_or((false, false), |c| c.on_inline_sides());
                                sized != 0.0
                                    || (margins_count
                                        && (percent(percents.margin) || comparison_margin))
                                    || percent(percents.padding)
                                    || comparison_padding
                            });
                        if edged {
                            return Ok(InlineContent::Line);
                        }
                    }
                    stack.extend(node.children.iter().copied());
                }
            },
            _ => {}
        }
    }
    Ok(if block {
        InlineContent::Block
    } else {
        InlineContent::Empty
    })
}

/// A paragraph the walk accepted, waiting to be shaped.
struct Candidate<'a> {
    idx: usize,
    projected: Pending<'a>,
}

/// What a projection or shaping error of the paragraph `root` means for the
/// layout: there is no other path to lay a paragraph out, so a limit and a
/// refusal both fail it.
fn projection_error(root: usize, error: IfcError) -> LayoutError {
    match error {
        IfcError::Limit(limit) => LayoutError::IfcLimitExceeded {
            node: root,
            limit: limit.to_string(),
        },
        IfcError::Unsupported { node, reason } => LayoutError::IfcUnsupported { node, reason },
        IfcError::CounterSnapshots(error) => LayoutError::CounterSnapshotLimitExceeded {
            limit: error.limit,
            actual: error.actual,
        },
        IfcError::InvalidNode(node) => LayoutError::IfcUnsupported {
            node,
            reason: "the node is not in the document",
        },
    }
}

fn build_error(root: usize, error: IfcError) -> LayoutError {
    match error {
        IfcError::Limit(limit) => LayoutError::IfcLimitExceeded {
            node: root,
            limit: limit.to_string(),
        },
        IfcError::CounterSnapshots(error) => LayoutError::CounterSnapshotLimitExceeded {
            limit: error.limit,
            actual: error.actual,
        },
        other => LayoutError::Internal {
            message: other.to_string(),
        },
    }
}

/// Clear every IFC mark, then mark the eligible roots and their subtrees.
///
/// Runs in three steps: a walk over the document that decides which blocks
/// are paragraph roots and fills their builders, the shaping of those
/// builders, which touches neither the document nor the cascade, and the
/// writing of the shaped paragraphs and marks back, in document order.
///
/// # Errors
/// [`LayoutError::IfcLimitExceeded`] when a paragraph exceeds a limit of the
/// engine, and [`LayoutError::IfcUnsupported`] for a paragraph the engine
/// refuses. [`LayoutError::Internal`] if a table exceeds the native grid's
/// supported row or column bounds. Nothing is marked then.
pub(crate) fn assign_ifc_roots(
    doc: &mut Document,
    cascade: &CascadeResult,
) -> Result<(), LayoutError> {
    let mut has_table_boxes = false;
    for node in &mut doc.nodes {
        has_table_boxes |= crate::layout::dispatch::is_table_box(node.display());
        node.flags
            .remove(NodeFlags::IS_IFC_ROOT | NodeFlags::IN_IFC_SUBTREE);
        if let Some(state) = node.written_state() {
            state.ifc = None;
        }
    }
    crate::layout::table::anonymous::prepare(doc, cascade, has_table_boxes)?;
    // Take the engine state out so the walk can borrow the document.
    let Some(mut state) = doc.ifc.take() else {
        return Ok(());
    };
    // The roots are rebuilt on every pass, so a cached layout would skip the
    // measure callback that fills their lines.
    doc.layout_dirty = true;
    let key = RetainedKey::new(doc, cascade, &state);
    // The previous roots have been cleared. A new face could arrive between
    // font selection and the generation stamp on any individual paragraph.
    state.assigned_fonts = Some(key.fonts);
    let shared = state
        .window_paragraphs
        .take()
        .filter(|window| window.key == key)
        .map(|window| window.paragraphs)
        .unwrap_or_default();
    if state.retained.as_ref().is_some_and(|retained| {
        retained.key == key && retained.target_values.as_ref() == doc.shared_target_values()
    }) {
        // Changing only the page size lets us break lines from the same paragraphs.
        // A document that does not retain paragraphs consumes them once.
        let roots = if state.retain_paragraphs {
            state
                .retained
                .as_ref()
                .map(|retained| retained.roots.clone())
        } else {
            state.retained.take().map(|retained| retained.roots)
        }
        .unwrap_or_default();
        state.last_build = Some(IfcBuildMode::Retained);
        doc.ifc = Some(state);
        write_roots(doc, cascade, roots);
        return check_text_in_paragraphs(doc);
    }
    state.retained = None;
    // One set of counters serves the whole pass: the document does not
    // change while its paragraphs are collected.
    let counters = GeneratedCounters::default();
    let single_text = text::can_project(cascade);
    let mut screen = state.screen.as_mut().and_then(|previous| {
        previous.begin(
            &state.fonts,
            single_text && shared.is_empty() && doc.continuation_break.is_none(),
        )
    });
    let collected = collect_candidates(
        doc,
        cascade,
        &state,
        &counters,
        single_text,
        screen.as_mut(),
    );
    // Unmatched paragraphs can be freed before shaping the changed text.
    let inputs = screen.map(|pass| pass.inputs);
    let built = collected.and_then(|mut candidates| {
        candidates.extend(collect_text_candidates(doc, cascade, &state)?);
        // The float of a floated `::first-letter` lays out the letter that
        // its paragraph, projected above, took out of its lines.
        let letters: HashMap<usize, FloatedLetter> = candidates
            .iter_mut()
            .filter_map(|candidate| candidate.projected.floated_letter.take())
            .map(|letter| (letter.key, letter))
            .collect();
        for (index, cell) in doc.table_objects.cells.iter().enumerate() {
            let key = doc.nodes.anonymous_cell_key(index);
            let projected = project_anonymous_cell_builder(
                doc,
                cascade,
                cell.owner,
                &cell.content,
                letters.get(&key),
                &state.fonts,
                &state.limits,
                &counters,
            )
            .map_err(|error| projection_error(cell.owner, error))?;
            candidates.push(Candidate {
                idx: key,
                projected: projected.into(),
            });
        }
        candidates.sort_by_key(|candidate| candidate.idx);
        build_all(&mut state, candidates, &shared)
    });
    let roots = built.map(|mut built| {
        // Both Rayon and sequential builds return in source order. Reused
        // paragraphs did not invoke the shaper in this pass.
        #[cfg(feature = "rendering-diagnostics")]
        crate::rendering_diagnostics::record(|work| {
            let mut count = |paragraph: &shodo::Paragraph| {
                work.paragraphs += 1;
                work.shaped_chars += paragraph.text().chars().count() as u64;
            };
            for (idx, projected) in &built {
                if shared.get(*idx).is_some_and(Option::is_some) {
                    continue;
                }
                count(&projected.paragraph);
                if let Some(apart) = &projected.block_intrinsics {
                    count(&apart.paragraph);
                    for content in &apart.contents {
                        count(&content.paragraph);
                    }
                }
            }
        });
        if let Some(inputs) = inputs {
            state.screen = Some(inputs.finish(&mut built, &state.fonts));
        }
        built
            .into_iter()
            .map(|(idx, projected)| (idx, IfcRoot::new(projected)))
            .collect::<Vec<_>>()
    });
    if state.retain_paragraphs
        && let Ok(roots) = &roots
    {
        state.retained = Some(RetainedParagraphs {
            key,
            target_values: doc.shared_target_values().cloned(),
            roots: roots.clone(),
        });
    }
    doc.ifc = Some(state);
    write_roots(doc, cascade, roots?);
    check_text_in_paragraphs(doc)
}

/// Refuse a document with text that no paragraph lays out.
fn check_text_in_paragraphs(doc: &Document) -> Result<(), LayoutError> {
    match text_outside_paragraphs(doc) {
        Some(node) => Err(LayoutError::IfcUnsupported {
            node,
            reason: "text outside any paragraph",
        }),
        None => Ok(()),
    }
}

/// The first rendered text node with more than collapsible white space that
/// no paragraph lays out: it would be neither measured nor drawn. Text of
/// unrendered hidden elements (`head`, `script`, `template`, ...), of elements
/// that do not generate boxes (`display: none` on an ancestor), of table
/// columns and column groups, whose content is not rendered (CSS 2.1
/// §17.2), and SVG content (drawn by the SVG renderer) is not text of the
/// document flow.
fn text_outside_paragraphs(doc: &Document) -> Option<usize> {
    (0..doc.nodes.len()).find(|&idx| {
        let node = &doc.nodes[idx];
        if node.kind() != NodeKind::Text
            || !node.is_in_document()
            || node.display() == DisplayValue::None
            || node.is_inline_svg_content()
            || node
                .flags
                .intersects(NodeFlags::IS_IFC_ROOT | NodeFlags::IN_IFC_SUBTREE)
            || node.text_content().is_none_or(|text| {
                text.chars()
                    .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{000c}'))
            })
        {
            return false;
        }
        !doc.ancestors(idx).any(|id| {
            let element = &doc.nodes[id];
            element.kind() == NodeKind::Element
                && (element.is_unrendered_html_element()
                    || matches!(
                        doc.nodes[id].display(),
                        DisplayValue::None
                            | DisplayValue::TableColumn
                            | DisplayValue::TableColumnGroup
                    ))
        })
    })
}

/// Walk the document in index order and return the eligible paragraphs, in
/// ascending index order, with their shaping inputs.
///
/// The content of an accepted paragraph is taken here, before it is shaped:
/// that content is text and inline elements, none of which can be a root,
/// while the inside of its boxes is not taken and may hold roots of its own.
/// So a paragraph that later fails to shape changes no other paragraph's
/// eligibility.
fn collect_candidates<'a>(
    doc: &'a Document,
    cascade: &CascadeResult,
    state: &IfcState,
    counters: &GeneratedCounters,
    single_text: bool,
    mut screen: Option<&mut ScreenPass>,
) -> Result<Vec<Candidate<'a>>, LayoutError> {
    let mut candidates = Vec::new();
    layout_phase!(collect);
    let mut styles = TextStyles::default();
    // Elements inside a `display: none` subtree generate no boxes, so their
    // paragraphs would be shaped for nothing.
    let mut stack = Vec::new();
    let mut taken = inside_hidden_subtrees(doc);
    for idx in 0..doc.nodes.len() {
        let node = &doc.nodes[idx];
        // A root is any box that lays its own inline content out, whatever
        // its parent's layout: a block child of another paragraph is a box of
        // that paragraph and the root of its own content. Inline content of a
        // paragraph never qualifies, so `taken` only saves the work.
        if node.kind() != NodeKind::Element
            || !node.is_in_document()
            || taken[idx]
            || !can_be_ifc_root(doc, idx)
        {
            continue;
        }
        if single_text && let Some(source) = SingleText::find(doc, cascade, idx) {
            if let Some(projected) = source
                .project(
                    doc,
                    cascade,
                    &state.fonts,
                    &state.limits,
                    &mut styles,
                    screen.as_deref_mut(),
                )
                .map_err(|error| projection_error(idx, error))?
            {
                candidates.push(Candidate { idx, projected });
            }
            // The only descendant is a text leaf, never another root.
            continue;
        }
        if !needs_ifc_layout(doc, cascade, idx, &state.fonts, counters)
            .map_err(|error| projection_error(idx, error))?
        {
            continue;
        }
        // From here on the box is a paragraph: anything that keeps it from
        // the engine is a refusal. A fixed box is a paragraph like any other:
        // taffy sizes it against its parent on either path.
        let projected = match project_ifc_builder_with(
            doc,
            cascade,
            idx,
            &state.fonts,
            &state.limits,
            counters,
            screen.as_deref_mut(),
        ) {
            Ok(projected) => projected,
            Err(error) => return Err(projection_error(idx, error)),
        };
        let projected_box_nodes = projected
            .meta
            .boxes
            .iter()
            .flat_map(|box_| {
                #[cfg(test)]
                crate::layout::test_support::IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS
                    .with(|steps| steps.set(steps.get() + 1));
                doc.box_with_table_parts(box_.node)
            })
            .collect::<HashSet<_>>();
        stack.extend_from_slice(&node.children);
        while let Some(id) = stack.pop() {
            #[cfg(test)]
            crate::layout::test_support::IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS
                .with(|steps| steps.set(steps.get() + 1));
            if projected_box_nodes.contains(&id) {
                continue;
            }
            taken[id] = true;
            stack.extend(doc.nodes[id].children.iter().copied());
        }
        taken[idx] = true;
        if let Some(pass) = screen.as_mut()
            && let Some(paragraph) = pass.inline_match.take()
        {
            pass.inputs
                .reused
                .push((idx, projected.with_paragraph(paragraph)));
        } else {
            candidates.push(Candidate {
                idx,
                projected: projected.into(),
            });
        }
    }
    Ok(candidates)
}

/// Which nodes are descendants of an element with `display: none`.
pub(crate) fn inside_hidden_subtrees(doc: &Document) -> Vec<bool> {
    let mut inside = vec![false; doc.nodes.len()];
    let mut stack = vec![(doc.root, false)];
    while let Some((id, hidden)) = stack.pop() {
        inside[id] = hidden;
        let hides = doc.nodes[id].kind() == NodeKind::Element
            && doc.nodes[id].display() == DisplayValue::None;
        stack.extend(
            doc.nodes[id]
                .children
                .iter()
                .map(|&child| (child, hidden || hides)),
        );
    }
    inside
}

/// Whether the text node `id` puts something on a line: a character other
/// than white space, or white space its `white-space-collapse` value keeps
/// (CSS Text 3, 4.1). Collapsible white space alone is removed, and a
/// whitespace-only run between blocks generates no anonymous block box (CSS
/// 2.1, 9.2.1.1 and 16.6.1). Preserved white space forms a line box that is
/// not zero-height (CSS 2.1, 9.4.2): any white space under `preserve`,
/// `preserve-spaces` and `break-spaces`, and a segment break under
/// `preserve-breaks`.
pub(crate) fn text_makes_a_line(doc: &Document, cascade: &CascadeResult, id: usize) -> bool {
    // Text the cascade hides (a closed `details` hides all but its summary)
    // makes no line, as text under a `display: none` element makes none.
    if cascade.computed[id].display == DisplayValue::None {
        return false;
    }
    let Some(text) = doc.nodes[id].text_content() else {
        return false; // cov:ignore: callers pass text nodes, which always hold character data.
    };
    if text.chars().any(|c| !is_css_whitespace(c)) {
        return true;
    }
    if text.is_empty() {
        return false;
    }
    match cascade.computed[id].effective_white_space_collapse {
        WhiteSpaceCollapse::Collapse | WhiteSpaceCollapse::Discard => false,
        WhiteSpaceCollapse::PreserveBreaks => text.contains(['\n', '\r']),
        // `preserve`, `preserve-spaces` and `break-spaces`.
        _ => true,
    }
}

pub(super) fn is_css_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{000c}')
}

/// Whether `text` holds more than collapsible white space, so that a run of
/// text it belongs to is laid out as an anonymous flex or grid item (CSS
/// Flexbox 1, 4; CSS Grid 1, 6). The white-space test matches the item
/// collection of the taffy tree.
fn text_holds_more_than_white_space(doc: &Document, text: usize) -> bool {
    doc.nodes[text].text_content().is_some_and(|text| {
        !text
            .chars()
            .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{000c}'))
    })
}

/// An anonymous flex or grid item made of text: the text nodes of a run, in
/// order, and the first of them that holds more than collapsible white space.
/// That node is the root of the item's paragraph, which keeps it in the
/// sequence of boxes that taffy lays out.
struct TextRun {
    root: usize,
    members: Vec<usize>,
}

/// The item of the flex or grid container `container` when it has only one:
/// an element that generates a box, with no anonymous text item and no
/// `::before` or `::after` box beside it. Items are collected as for the
/// taffy tree, through `display: contents` children.
pub(crate) fn only_item(doc: &Document, container: usize) -> Option<usize> {
    if doc.nodes[container].has_before_or_after_content
        || !anonymous_text_runs(doc, container).is_empty()
    {
        return None;
    }
    let mut items = doc
        .children_through_contents(container)
        .into_iter()
        .filter(|&child| {
            let node = &doc.nodes[child];
            node.is_in_document()
                && node.kind() == NodeKind::Element
                && node.display() != DisplayValue::None
                && !node.is_unrendered_html_element()
        });
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

/// The runs of text that the flex or grid container `container` wraps in
/// anonymous items.
///
/// A run is a sequence of text nodes that no box separates (CSS Flexbox 1, 4;
/// CSS Grid 1, 6). The text of a `display: contents` child counts as the
/// container's own text, since the element generates no box (CSS Display 3,
/// 2.5), so a run can take in text nodes that are not siblings. An element
/// that generates no box, a comment and a node outside the document do not
/// split a run. A run of collapsible white space alone makes no item.
fn anonymous_text_runs(doc: &Document, container: usize) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let mut members: Vec<usize> = Vec::new();
    let mut close = |members: &mut Vec<usize>| {
        let root = members
            .iter()
            .copied()
            .find(|&text| text_holds_more_than_white_space(doc, text));
        match root {
            Some(root) => runs.push(TextRun {
                root,
                members: std::mem::take(members),
            }),
            None => members.clear(),
        }
    };
    // The text of a `details` outside its first summary is laid out by
    // another item than the text of the summary, so a run ends where the
    // text moves between them.
    let mut in_details_content = None;
    for child in doc.children_through_contents(container) {
        let node = &doc.nodes[child];
        if !node.is_in_document() {
            continue;
        }
        match node.kind() {
            NodeKind::Text if node.display() != DisplayValue::None => {
                let side = crate::layout::page::in_details_content(doc, container, child);
                if in_details_content.replace(side) != Some(side) {
                    close(&mut members);
                }
                members.push(child);
            }
            NodeKind::Element
                if node.display() != DisplayValue::None && !node.is_unrendered_html_element() =>
            {
                close(&mut members);
            }
            _ => {}
        }
    }
    close(&mut members);
    runs
}

/// The anonymous flex and grid items made of text, which can be laid out as
/// paragraphs of their own, with their builders. The root text node of an
/// item is the root of its paragraph; it has no boxes, so only the checks on
/// its style and its ancestors apply.
fn collect_text_candidates(
    doc: &Document,
    cascade: &CascadeResult,
    state: &IfcState,
) -> Result<Vec<Candidate<'static>>, LayoutError> {
    let mut candidates = Vec::new();
    // Elements inside a `display: none` subtree generate no boxes, so their
    // items would be shaped for nothing.
    let hidden = inside_hidden_subtrees(doc);
    for (container, &in_hidden_subtree) in hidden.iter().enumerate() {
        let node = &doc.nodes[container];
        if node.kind() != NodeKind::Element
            || !node.is_in_document()
            || in_hidden_subtree
            || !node.display().is_flex_or_grid_container()
        {
            continue;
        }
        for TextRun { root, members } in anonymous_text_runs(doc, container) {
            // The text of a `details` outside its summary is in the lines of
            // the block around its contents.
            if crate::layout::page::in_details_content(doc, container, root) {
                continue;
            }
            match project_ifc_text_run_builder(
                doc,
                cascade,
                container,
                root,
                &members,
                &state.fonts,
                &state.limits,
            ) {
                Ok(projected) => candidates.push(Candidate {
                    idx: root,
                    projected: projected.into(),
                }),
                Err(error) => return Err(projection_error(root, error)),
            }
        }
    }
    Ok(candidates)
}

impl RetainedKey {
    pub(crate) fn for_window(
        doc: &Document,
        cascade: &CascadeResult,
        source: &Document,
    ) -> Option<Self> {
        let state = doc.ifc.as_ref()?;
        let origin = source.ifc.as_ref()?;
        let key = Self::new(doc, cascade, state);
        (origin.assigned_fonts == Some(key.fonts) && origin.limits == state.limits).then_some(key)
    }

    fn new(doc: &Document, cascade: &CascadeResult, state: &IfcState) -> Self {
        // Fonts can change without a DOM mutation or a new cascade.
        // Snapshot both layers before collecting or inheriting paragraphs.
        RetainedKey {
            element_generation: cascade.element_generation(),
            fonts: ParagraphFonts {
                layer: state.fonts.layer_handle().id(),
                generations: state.fonts.generations(),
            },
            node_count: doc.nodes.len(),
            continuation_break: doc.continuation_break,
            anonymous_cells: doc.table_objects.cells.len(),
            anonymous_tables: doc.table_objects.tables.len(),
        }
    }
}

/// Shape every candidate. A candidate over a limit of the engine fails the
/// layout (the first such candidate in document order is reported).
///
/// With enough candidates, and when the document allowed it, the candidates
/// are shaped on several threads: each worker owns a layout context (it is
/// `Send` but not `Sync`) and the font collection is shared by reference.
/// The result keeps the candidates' order either way.
fn build_all(
    state: &mut IfcState,
    candidates: Vec<Candidate<'_>>,
    shared: &[Option<shodo::Paragraph>],
) -> Result<Vec<(usize, ProjectedIfc)>, LayoutError> {
    let fonts = &state.fonts;
    let shape = |candidate: Candidate<'_>, cx: &mut LayoutContext| {
        let projected = candidate.projected;
        // Rebuild the local metadata and break lines at the new width.
        // Only the width-independent paragraph can cross layout passes.
        if let Some(Some(paragraph)) = shared.get(candidate.idx) {
            return Ok(projected.with_paragraph(paragraph.clone()));
        }
        layout_phase!(shape);
        projected.build(cx, fonts)
    };
    let built = |idx: usize, result: Result<ProjectedIfc, IfcError>| {
        result
            .map(|projected| (idx, projected))
            .map_err(|error| build_error(idx, error))
    };
    if !state.parallel_build || candidates.len() < state.parallel_threshold {
        state.last_build = Some(IfcBuildMode::Sequential);
        return candidates
            .into_iter()
            .map(|candidate| built(candidate.idx, shape(candidate, &mut state.layout_cx)))
            .collect();
    }
    state.last_build = Some(IfcBuildMode::Parallel);
    // Collected in order, so the reported error is the first in document
    // order whichever thread met it first.
    let min_len = super::min_job_len(candidates.len());
    candidates
        .into_par_iter()
        .with_min_len(min_len)
        .map_init(LayoutContext::new, |cx, candidate| {
            (candidate.idx, shape(candidate, cx))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|(idx, result)| built(idx, result))
        .collect()
}

/// Store each shaped paragraph on its root and mark the root's subtree.
fn write_roots(doc: &mut Document, cascade: &CascadeResult, built: Vec<(usize, IfcRoot)>) {
    layout_phase!(install);
    if let Some(crate::layout::table::WindowColumns::Measure(measurements)) = &doc.window_columns
        && let Some(store) = measurements.glyph_store.as_deref()
    {
        let mut cx = None;
        for (idx, root) in &built {
            let node = &doc.nodes[*idx];
            if let [child] = node.children.as_slice()
                && let Some(text) = doc.nodes[*child].text_content()
                && root.letter_styles.is_empty()
                && let Some(source) = doc.source_node_index(*idx)
            {
                crate::table_glyphs::capture(
                    store,
                    source,
                    text,
                    &root.paragraph,
                    &root.options,
                    || {
                        let values = root
                            .first_line_text_style(*idx)
                            .or_else(|| cascade.computed.get(*child))?;
                        crate::table_glyphs::TableGlyphStyle::from_computed(values)
                    },
                    &mut cx,
                );
            }
        }
    }
    let mut stack = Vec::new();
    for (idx, mut paragraph) in built {
        paragraph.legend = super::projection::paragraph_legend(cascade, doc, idx);
        // Boxes are laid out and painted as nodes of their own, so neither
        // they nor their content belong to the paragraph's subtree. The parts
        // of an anonymous table are the children of the root that its box
        // lays out.
        let boxes = paragraph
            .boxes
            .iter()
            .flat_map(|box_| {
                #[cfg(test)]
                crate::layout::test_support::IFC_ROOT_BOX_MEMBERSHIP_STEPS
                    .with(|steps| steps.set(steps.get() + 1));
                doc.box_with_table_parts(box_.node)
            })
            .collect::<HashSet<_>>();
        if let Some(letter) = paragraph.letter_styles.last() {
            doc.place_floated_letter(cascade, idx, &letter.computed);
        }
        let root = doc.table_layout_node_mut(idx);
        root.flags.insert(NodeFlags::IS_IFC_ROOT);
        let run_tail = paragraph.run_tail.clone();
        root.ifc = Some(Box::new(paragraph));
        // The rest of an anonymous item's run of text is not a child of the
        // root: the paragraph owns it all the same.
        for tail in run_tail {
            doc.nodes[tail].flags.insert(NodeFlags::IN_IFC_SUBTREE);
            doc.table_objects.paragraph_owner[tail] = Some(idx);
        }
        let root = doc.table_layout_node_mut(idx);
        stack.extend_from_slice(&root.children);
        while let Some(id) = stack.pop() {
            #[cfg(test)]
            crate::layout::test_support::IFC_ROOT_BOX_MEMBERSHIP_STEPS
                .with(|steps| steps.set(steps.get() + 1));
            if boxes.contains(&id) {
                continue;
            }
            doc.nodes[id].flags.insert(NodeFlags::IN_IFC_SUBTREE);
            if doc.is_anonymous_cell(idx) {
                doc.table_objects.paragraph_owner[id] = Some(idx);
            }
            stack.extend(doc.nodes[id].children.iter().copied());
        }
    }
}

#[cfg(test)]
mod tests;
