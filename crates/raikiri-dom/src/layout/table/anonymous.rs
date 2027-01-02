//! Layout-only anonymous table boxes, without changing the source DOM:
//! cells that wrap loose content in tables, rows and row groups, and tables
//! that wrap the table parts (rows, row groups, cells, captions and columns)
//! outside any table.

use crate::Document;
use crate::node::arena::BoxKey;
use crate::node::{Node, NodeFlags};
use raikiri_layout_geometry::BoxLayout;
use raikiri_style::property::DisplayValue;
use raikiri_style::{CascadeResult, PseudoElem};
use raikiri_traits::LayoutError;
use raikiri_traits::NodeKind;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Content {
    Node(usize),
    Before(usize),
    After(usize),
    /// The floated `::first-letter` of the element, laid out in a box of
    /// its own (see [`first_letter_floats`]).
    FirstLetter(usize),
}

impl Content {
    /// The `::before` or `::after` of `owner` this content is, if it is one.
    pub(crate) fn generated_pseudo(self, owner: usize) -> Option<PseudoElem> {
        match self {
            Self::Before(id) if id == owner => Some(PseudoElem::Before),
            Self::After(id) if id == owner => Some(PseudoElem::After),
            _ => None,
        }
    }

    fn node(self) -> usize {
        match self {
            Self::Node(id) | Self::Before(id) | Self::After(id) | Self::FirstLetter(id) => id,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct AnonymousCell {
    pub(crate) owner: usize,
    pub(crate) content: Vec<Content>,
    /// `Some(pseudo)` when the box is no table cell but the flex or grid
    /// item of the `::before` or `::after` of `owner`, a flex or grid
    /// container (see [`generated_items`]).
    pub(crate) item: Option<PseudoElem>,
    /// Whether the box is no table cell but the block that holds the
    /// contents of `owner`, a flex or grid `details`, apart from its summary
    /// (see [`details_contents`]).
    pub(crate) details_content: bool,
}

/// An anonymous table around a run of rows and row groups whose parent is
/// a block container (CSS 2.1 §17.2.1 rule 3, CSS Tables 3 §3.9).
#[derive(Debug, Clone)]
pub(crate) struct AnonymousTable {
    /// The block container that holds the wrapped parts in the DOM.
    pub(crate) parent: usize,
    /// The wrapped rows and row groups, in document order.
    pub(crate) parts: Vec<usize>,
    /// The white space between and after `parts` in an inline-level run:
    /// it renders nothing, since the parts take it into the table or end
    /// the line content before it, as Chromium does.
    pub(crate) white_space: Vec<usize>,
    /// The used boxes of `parts` relative to the table, as table layout
    /// last placed them. Their stored boxes add the table's location, so
    /// boxes summed along DOM ancestors place them in the table.
    pub(crate) relative_parts: Vec<BoxLayout>,
}

#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub(crate) marker: usize,
    pub(crate) cells: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TableObjects {
    pub(crate) project_explicit_parts: bool,
    pub(crate) headers: super::headers::HeaderRepeats,
    pub(crate) cells: Vec<AnonymousCell>,
    /// The layout views of `cells`, moved into the node arena once built.
    cell_nodes: Vec<Node>,
    pub(crate) tables: Vec<AnonymousTable>,
    /// The anonymous table index of each wrapped row or row group.
    table_by_part: HashMap<usize, usize>,
    /// The white space that an inline-level run of parts drops.
    white_space_beside_parts: HashSet<usize>,
    cells_by_owner: HashMap<usize, Vec<usize>>,
    /// The layout keys of the flex or grid items of the `::before` and
    /// `::after` of each flex or grid container that has them.
    generated_items: HashMap<usize, [Option<usize>; 2]>,
    /// The layout key of the block that holds the contents of each flex or
    /// grid `details` apart from its summary (see [`details_contents`]).
    details_contents: HashMap<usize, usize>,
    /// The flex or grid items of each `details` in `details_contents`:
    /// its summary and the block around the rest, in `order`.
    details_items: HashMap<usize, Vec<usize>>,
    /// The layout keys of the atomic inline boxes of the `::before` and
    /// `::after` of each element that has them (see [`generated_atomics`]).
    generated_atomics: HashMap<usize, [Option<usize>; 2]>,
    /// The layout key of the float of the floated `::first-letter` of each
    /// element that has one (see [`first_letter_floats`]).
    first_letter_floats: HashMap<usize, usize>,
    /// The style of the letter each float of a floated `::first-letter`
    /// holds, by its layout key, as its paragraph resolved it (see
    /// [`Document::place_floated_letter`]).
    floated_letter_values: HashMap<usize, raikiri_style::ComputedValues>,
    /// The layout keys of the boxes of out-of-flow `::before` and `::after`
    /// boxes that were inline-level before they were blockified (see
    /// [`generated_items`]).
    inline_out_of_flow: HashSet<usize>,
    cell_by_content: HashMap<Content, usize>,
    content_by_owner: HashMap<usize, Vec<Content>>,
    overlay_contents_by_owner: HashMap<usize, Vec<usize>>,
    overlay_contents_owner: HashMap<usize, usize>,
    prototypes_by_owner: HashMap<usize, Node>,
    pub(crate) rows: HashMap<usize, Vec<Row>>,
    pub(crate) paragraph_owner: Vec<Option<usize>>,
    pub(crate) part_background_cells: HashMap<usize, Vec<raikiri_traits::PaintRect>>,
    pub(crate) materialized_parts: HashSet<usize>,
    /// The cells whose collapsed border line on the top (`.0`) or bottom
    /// (`.1`) a fragmentation break splits, found when pagination moved
    /// the rows (see [`super::row_moves::mark_split_lines`]).
    pub(crate) split_lines: HashMap<usize, (bool, bool)>,
    /// The first and the last row of each table with separated borders
    /// that pagination asked about, kept for one pagination pass.
    pub(crate) row_ends: std::cell::RefCell<HashMap<usize, Option<(usize, usize)>>>,
    // One answer per table for this pagination pass. A new row tree also
    // starts empty, so edits to a cell or row cannot reuse an old answer.
    pub(crate) has_row_spans: std::cell::RefCell<HashMap<usize, bool>>,
    /// How much of the border spacing below the last row of each table a
    /// page end cut off, which the table keeps out when its boxes grow over
    /// moved rows (see [`super::headers::finish_table_boxes`]).
    pub(crate) cut_bottom_spacing: HashMap<usize, f32>,
}

impl TableObjects {
    /// The block around the contents of each flex or grid `details`, by
    /// the `details` (see [`details_contents`]).
    pub(crate) fn details_contents(&self) -> &HashMap<usize, usize> {
        &self.details_contents
    }

    /// Replace the flex or grid items of the `details` in
    /// [`Self::details_contents`]; returns whether they changed.
    pub(crate) fn set_details_items(&mut self, items: HashMap<usize, Vec<usize>>) -> bool {
        let changed = self.details_items != items;
        self.details_items = items;
        changed
    }

    /// The flex or grid items of `details`, when it lays its contents out
    /// in a block of their own (see [`details_contents`]).
    pub(crate) fn details_items(&self, details: usize) -> Option<&[usize]> {
        self.details_items.get(&details).map(Vec::as_slice)
    }

    /// Whether a table lays out the children of `owner` as its rows or
    /// cells: `owner` is a table or one of its row groups or rows.
    pub(crate) fn lays_out_children(&self, owner: usize) -> bool {
        self.content_by_owner.contains_key(&owner)
    }

    /// The anonymous table index that wraps the source part `id`.
    pub(crate) fn table_of_part(&self, id: usize) -> Option<usize> {
        self.table_by_part.get(&id).copied()
    }
}

fn whitespace(doc: &Document, content: Content) -> bool {
    let Content::Node(id) = content else {
        return false;
    };
    doc.nodes[id].kind() == NodeKind::Text
        && doc.nodes[id].text_content().is_some_and(|text| {
            text.chars()
                .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{000c}'))
        })
}

fn children(
    doc: &Document,
    cascade: &CascadeResult,
    owner: usize,
    objects: &mut TableObjects,
) -> Vec<Content> {
    let mut out = Vec::new();
    let mut pending: Vec<_> = doc.nodes[owner]
        .children
        .iter()
        .rev()
        .map(|&id| Content::Node(id))
        .collect();
    // An anonymous table has no generated content of its own.
    let source = doc.is_source_node(owner);
    if source
        && crate::generated_content::is_in_flow_generated_text(cascade, owner, PseudoElem::After)
    {
        pending.insert(0, Content::After(owner));
    }
    if source
        && crate::generated_content::is_in_flow_generated_text(cascade, owner, PseudoElem::Before)
    {
        pending.push(Content::Before(owner));
    }
    while let Some(content) = pending.pop() {
        let Content::Node(id) = content else {
            out.push(content);
            continue;
        };
        let node = doc.ifc_layout_node(id).unwrap();
        if !node.is_in_document()
            || node.is_unrendered_html_element()
            || node.display() == DisplayValue::None
            || !matches!(node.kind(), NodeKind::Element | NodeKind::Text)
        {
            continue;
        }
        if node.display() == DisplayValue::Contents {
            let has_overlay = [PseudoElem::Before, PseudoElem::After]
                .into_iter()
                .any(|pseudo| {
                    cascade
                        .pseudo
                        .get(&(raikiri_style::StyleNodeId::new(id as u64), pseudo))
                        .is_some_and(|cv| {
                            cv.display != DisplayValue::None
                                && !cv.content.is_empty()
                                && !cv.content.iter().any(|part| {
                                    matches!(part, raikiri_style::property::ContentComponent::None)
                                })
                        })
                        && !crate::generated_content::is_in_flow_generated_text(cascade, id, pseudo)
                });
            if has_overlay {
                objects
                    .overlay_contents_by_owner
                    .entry(owner)
                    .or_default()
                    .push(id);
                objects.overlay_contents_owner.insert(id, owner);
            }
            if crate::generated_content::is_in_flow_generated_text(cascade, id, PseudoElem::After) {
                pending.push(Content::After(id));
            }
            pending.extend(
                node.children
                    .iter()
                    .rev()
                    .map(|&child| Content::Node(child)),
            );
            if crate::generated_content::is_in_flow_generated_text(cascade, id, PseudoElem::Before)
            {
                pending.push(Content::Before(id));
            }
        } else {
            out.push(content);
        }
    }
    out
}

/// Give each in-flow `::before` and `::after` of a flex or grid container a
/// layout-only box of its own among the container's items, each floated one
/// of a block container one among its children, and each absolutely
/// positioned or fixed one of either one among its children.
///
/// The generated box of a flex or grid container is a child of the
/// container like any other (CSS 2.1 §12.1), and so one of its items, which
/// is blockified (CSS Flexbox 1 §4, CSS Grid 1 §6, CSS Display 3 §2.7). The
/// layout-only box is the item: it takes the pseudo-element's item
/// properties, and its paragraph holds the pseudo-element as a block-level
/// box with the rest of its style (see `push_generated`). The box of an
/// out-of-flow pseudo-element likewise takes the properties that place it
/// against its containing block (CSS 2.1 §10.3.7, §10.6.4), and is laid
/// out like an absolutely positioned child of the element.
fn generated_items(doc: &Document, cascade: &CascadeResult, objects: &mut TableObjects) {
    let mut hidden = None;
    for owner in 0..doc.nodes.len() {
        let node = &doc.nodes[owner];
        // A replaced element draws no generated content, and nothing under
        // `display: none` is laid out.
        let flex_or_grid = node.display().is_flex_or_grid_container();
        if !node.is_in_document()
            || node.kind() != NodeKind::Element
            || !(flex_or_grid || holds_generated_floats(node.display()))
            || node.is_inline_svg_root()
            || node.is_unrendered_html_element()
            || crate::paint_rules::is_replaced_element(doc, owner)
            || hidden.get_or_insert_with(|| crate::layout::ifc::assign::inside_hidden_subtrees(doc))
                [owner]
        {
            continue;
        }
        let mut keys = [None, None];
        let mut in_columns = None;
        for (slot, pseudo) in [PseudoElem::Before, PseudoElem::After]
            .into_iter()
            .enumerate()
        {
            let out_of_flow =
                crate::generated_content::is_generated_out_of_flow(cascade, owner, pseudo);
            if !(if flex_or_grid {
                crate::generated_content::is_generated_item(cascade, owner, pseudo) || out_of_flow
            } else {
                (crate::generated_content::is_generated_float(cascade, owner, pseudo)
                    || out_of_flow)
                    && !*in_columns.get_or_insert_with(|| inside_columns(doc, cascade, owner))
            }) {
                continue;
            }
            // The item is no element of its owner's type, such as a button.
            let mut item = anonymous_prototype(doc, cascade, owner);
            item.data = Node::new_element("div".into(), None).data;
            item.set_display(DisplayValue::Block);
            item.children = Vec::new();
            let cv = &cascade.pseudo[&(raikiri_style::StyleNodeId::new(owner as u64), pseudo)];
            // The contents of a `display: contents` pseudo-element form an
            // anonymous item with the initial `order`, and `order` places no
            // float. An out-of-flow child of a flex or grid container is no
            // item, and paints as if its `order` were zero (CSS Flexbox 1
            // §4.1, CSS Grid 1 §9).
            if flex_or_grid && cv.display != DisplayValue::Contents && !out_of_flow {
                item.order = cv.order;
            }
            let index = objects.cells.len();
            let content = match pseudo {
                PseudoElem::Before => Content::Before(owner),
                _ => Content::After(owner),
            };
            objects.cell_by_content.insert(content, index);
            objects.cells.push(AnonymousCell {
                owner,
                content: vec![content],
                item: Some(pseudo),
                details_content: false,
            });
            let key = doc.nodes.anonymous_cell_key(index);
            if out_of_flow {
                // The box is out of flow wherever it sits; its static
                // position depends on the display it had before it was
                // blockified (CSS 2.1 §10.3.7).
                item.set_box_properties(DisplayValue::Block, cv.position.clone());
                if cv.display.is_inline_level() {
                    objects.inline_out_of_flow.insert(key);
                }
            }
            objects.cell_nodes.push(item);
            keys[slot] = Some(key);
        }
        if keys != [None, None] {
            objects.generated_items.insert(owner, keys);
        }
    }
}

/// Give each HTML `details` that is a flex or grid container a layout-only
/// block box around its contents other than its first summary.
///
/// HTML Living Standard §15.5.4: a `details` renders its first `summary` in
/// a slot of its own and the rest of its contents in a second slot, a block
/// (`::details-content`). The items of a flex or grid `details` are then the
/// summary, its own `::before` and `::after`, and that block, which lays the
/// rest of the contents out as any block container does.
fn details_contents(doc: &Document, cascade: &CascadeResult, objects: &mut TableObjects) {
    let mut hidden = None;
    for owner in 0..doc.nodes.len() {
        let node = &doc.nodes[owner];
        if !node.is_in_document()
            || !crate::layout::page::is_html_details(node)
            || !node.display().is_flex_or_grid_container()
            || hidden.get_or_insert_with(|| crate::layout::ifc::assign::inside_hidden_subtrees(doc))
                [owner]
        {
            continue;
        }
        let summary = crate::layout::page::first_summary(doc, owner);
        let in_summary = |content: &Content| {
            summary.is_some_and(|summary| {
                let id = content.node();
                id == summary || doc.ancestors(id).any(|ancestor| ancestor == summary)
            })
        };
        let (summary_contents, content): (Vec<Content>, Vec<Content>) =
            children(doc, cascade, owner, objects)
                .into_iter()
                .filter(|&content| content.generated_pseudo(owner).is_none())
                .partition(in_summary);
        // The summary paints before the block, which comes after it in
        // order-modified document order; the paint sort moves the items
        // whose own `order` is not the initial one.
        let all = summary_contents.iter().chain(&content).copied().collect();
        let key = anonymous_cell(doc, cascade, objects, owner, content);
        let index = objects.cells.len() - 1;
        objects.cells[index].details_content = true;
        let cell = &mut objects.cell_nodes[index];
        // The block is no element of its owner's type.
        cell.data = Node::new_element("div".into(), None).data;
        cell.set_display(DisplayValue::Block);
        cell.hides_empty_table_cell = false;
        // The contents keep their `order` to themselves: the block is an
        // item with the initial `order`.
        cell.order = 0;
        objects.content_by_owner.insert(owner, all);
        objects.details_contents.insert(owner, key);
    }
}

/// Give each in-flow `inline-block` `::before` and `::after` with content a
/// layout-only box of its own, laid out as an atomic inline of the
/// paragraph that holds the pseudo-element.
///
/// An atomic inline is a box whose content is laid out apart from the line
/// it sits on (CSS Display 3 §2.4): its `width`, `height` and `line-height`
/// size it like those of an `inline-block` element. The layout-only box
/// takes the pseudo-element's margins, border-box sizes and alignment, and
/// its paragraph holds the pseudo-element as a block-level box with the rest
/// of its style, as the box of a floated pseudo-element does (see
/// [`generated_items`]). An atomic box without content keeps no box of its
/// own here: the paragraph sizes it from its style alone.
fn generated_atomics(doc: &Document, cascade: &CascadeResult, objects: &mut TableObjects) {
    let mut hidden = None;
    for owner in 0..doc.nodes.len() {
        let node = &doc.nodes[owner];
        if !node.is_in_document()
            || node.kind() != NodeKind::Element
            || node.display().is_flex_or_grid_container()
            || node.is_inline_svg_root()
            || node.is_unrendered_html_element()
            || crate::paint_rules::is_replaced_element(doc, owner)
            || hidden.get_or_insert_with(|| crate::layout::ifc::assign::inside_hidden_subtrees(doc))
                [owner]
        {
            continue;
        }
        let mut vertical_lines = None;
        let mut keys = [None, None];
        for (slot, pseudo) in [PseudoElem::Before, PseudoElem::After]
            .into_iter()
            .enumerate()
        {
            let content = match pseudo {
                PseudoElem::Before => Content::Before(owner),
                _ => Content::After(owner),
            };
            // A pseudo-element that table fixup wrapped in an anonymous cell
            // is laid out in that cell. On vertical lines the box passes no percentage basis on to the
            // pseudo-element, which stays an inline box where it needs one.
            // The lines are those of the block container the owner's
            // paragraph is in.
            if objects.cell_by_content.contains_key(&content)
                || !crate::generated_content::is_generated_atomic(cascade, owner, pseudo)
                || (cascade
                    .pseudo
                    .get(&(raikiri_style::StyleNodeId::new(owner as u64), pseudo))
                    .is_some_and(|cv| crate::generated_content::box_follows_basis(cv))
                    && *vertical_lines.get_or_insert_with(|| {
                        doc.inclusive_ancestors(owner)
                            .find(|&id| doc.nodes[id].display() != DisplayValue::Inline)
                            .is_some_and(|id| doc.nodes[id].used_writing_mode.is_vertical())
                    }))
            {
                continue;
            }
            let mut item = anonymous_prototype(doc, cascade, owner);
            item.data = Node::new_element("div".into(), None).data;
            item.set_display(DisplayValue::InlineBlock);
            item.children = Vec::new();
            let index = objects.cells.len();
            objects.cell_by_content.insert(content, index);
            objects.cells.push(AnonymousCell {
                owner,
                content: vec![content],
                item: Some(pseudo),
                details_content: false,
            });
            objects.cell_nodes.push(item);
            keys[slot] = Some(doc.nodes.anonymous_cell_key(index));
        }
        if keys != [None, None] {
            objects.generated_atomics.insert(owner, keys);
        }
    }
}

/// Give each block container whose `::first-letter` floats a layout-only
/// box for that letter, laid out as a float of the paragraph that holds the
/// letter (CSS Pseudo 4 §2.2.3: a floated `::first-letter` is a float that
/// the rest of the first line and the lines after it flow around).
///
/// The box takes the letter's float placement, margins and border-box
/// sizes, as the box of a floated `::before` does (see
/// [`generated_items`]), and its paragraph holds the letter's text with the
/// rest of its style (see `FirstLetter::push_floated` in the inline
/// layout). A paragraph whose letter can not be taken out of its lines,
/// such as one whose letter spans several texts of one element, leaves the
/// box empty and out of every paragraph, and lays the letter out inline.
fn first_letter_floats(doc: &Document, cascade: &CascadeResult, objects: &mut TableObjects) {
    if !cascade.has_first_letter_styles() {
        return;
    }
    let mut hidden = None;
    for owner in 0..doc.nodes.len() {
        let node = &doc.nodes[owner];
        if !node.is_in_document()
            || node.kind() != NodeKind::Element
            // A box that may lay out lines of its own, such as an inline
            // element blockified as a flex or grid item or by absolute
            // positioning. The box of an inline element that is no
            // paragraph root stays unused and empty.
            || !(matches!(
                node.display(),
                DisplayValue::Block
                    | DisplayValue::FlowRoot
                    | DisplayValue::ListItem
                    | DisplayValue::InlineBlock
                    | DisplayValue::TableCell
                    | DisplayValue::TableCaption
            ) || crate::layout::ifc::assign::can_be_ifc_root(doc, owner))
            || node.is_inline_svg_root()
            || node.is_unrendered_html_element()
            || crate::paint_rules::is_replaced_element(doc, owner)
            || !cascade
                .pseudo
                .get(&(
                    raikiri_style::StyleNodeId::new(owner as u64),
                    PseudoElem::FirstLetter,
                ))
                .is_some_and(|cv| crate::layout::ifc::first_letter::floats(cv))
            || hidden.get_or_insert_with(|| crate::layout::ifc::assign::inside_hidden_subtrees(doc))
                [owner]
            || inside_columns(doc, cascade, owner)
        {
            continue;
        }
        let mut item = anonymous_prototype(doc, cascade, owner);
        item.data = Node::new_element("div".into(), None).data;
        item.set_display(DisplayValue::Block);
        item.children = Vec::new();
        let index = objects.cells.len();
        let content = Content::FirstLetter(owner);
        objects.cell_by_content.insert(content, index);
        objects.cells.push(AnonymousCell {
            owner,
            content: vec![content],
            item: Some(PseudoElem::FirstLetter),
            details_content: false,
        });
        objects.cell_nodes.push(item);
        objects
            .first_letter_floats
            .insert(owner, doc.nodes.anonymous_cell_key(index));
    }
}

/// Whether a box of layout `display` may have floated `::before` and
/// `::after` boxes: a block container, among its block-level children or in
/// its paragraph, or an inline element, in the paragraph it sits in.
fn holds_generated_floats(display: DisplayValue) -> bool {
    matches!(
        display,
        DisplayValue::Block
            | DisplayValue::FlowRoot
            | DisplayValue::ListItem
            | DisplayValue::InlineBlock
            | DisplayValue::TableCell
            | DisplayValue::TableCaption
            | DisplayValue::Inline
    )
}

/// Whether `owner` gives its floated and out-of-flow `::before` and
/// `::after` boxes of their own (see [`generated_items`]), as far as its
/// style goes. It reads the computed `display`, as images are prepared
/// before layout gives the boxes their used display.
pub(crate) fn lays_out_generated_floats(
    doc: &Document,
    cascade: &CascadeResult,
    owner: usize,
) -> bool {
    let node = &doc.nodes[owner];
    node.kind() == NodeKind::Element
        && cascade
            .computed
            .get(owner)
            .is_some_and(|cv| holds_generated_floats(cv.display))
        && !node.is_inline_svg_root()
        && !node.is_unrendered_html_element()
        && !crate::paint_rules::is_replaced_element(doc, owner)
        && !inside_columns(doc, cascade, owner)
}

/// Whether `owner` is a multi-column container or inside one. Columns place
/// the block-level boxes of their content by the source tree, which has no
/// box for a floated or out-of-flow `::before` or `::after`, so these keep
/// out of it.
fn inside_columns(doc: &Document, cascade: &CascadeResult, owner: usize) -> bool {
    std::iter::once(owner)
        .chain(doc.ancestors(owner))
        .filter_map(|id| cascade.computed.get(id))
        .any(|cv| cv.asks_for_columns())
}

/// The layout node that the anonymous cells in the source box `owner` are
/// copied from.
fn anonymous_prototype(doc: &Document, cascade: &CascadeResult, owner: usize) -> Node {
    let source = doc.ifc_layout_node(owner).unwrap();
    // Anonymous boxes have no source attributes, children or retained layout
    // payloads. Text/style projection reads the original owner instead.
    let mut node = Node::new_element(source.tag_name().unwrap_or("div").into(), None);
    if let crate::node::NodeData::Element(source_data) = &source.data {
        let target = node.data.as_element_mut().expect("element prototype");
        target.namespace = source_data.namespace.clone();
        target.prefix = source_data.prefix.clone();
    }
    // The cell's box sits in its owner's box, where its location is measured
    // from.
    node.parent = Some(owner);
    node.flags = source.flags;
    node.flags
        .remove(NodeFlags::IS_IFC_ROOT | NodeFlags::IN_IFC_SUBTREE);
    node.computed_border = Some(raikiri_style::ComputedValues::initial().border);
    node.set_display(DisplayValue::TableCell);
    let inherited = &cascade.computed[owner];
    node.border_collapse = inherited.border_collapse;
    node.border_spacing = inherited.border_spacing;
    node.caption_side = inherited.caption_side;
    node.authored_writing_mode = source.authored_writing_mode;
    node.used_writing_mode = source.used_writing_mode;
    node.under_vertical_writing = source.under_vertical_writing;
    node
}

fn anonymous_cell(
    doc: &Document,
    cascade: &CascadeResult,
    objects: &mut TableObjects,
    owner: usize,
    content: Vec<Content>,
) -> usize {
    let prototype = objects
        .prototypes_by_owner
        .entry(owner)
        .or_insert_with(|| anonymous_prototype(doc, cascade, owner));
    #[cfg(test)]
    tests::record_owner_clone(prototype);
    let mut node = prototype.clone();
    node.children = content
        .iter()
        .filter_map(|entry| match entry {
            Content::Node(id) => Some(*id),
            _ => None,
        })
        .collect();
    let visible_generated = content.iter().any(|entry| {
        let pseudo = match entry {
            Content::Node(_) | Content::FirstLetter(_) => return false,
            Content::Before(_) => PseudoElem::Before,
            Content::After(_) => PseudoElem::After,
        };
        cascade
            .pseudo
            .get(&(raikiri_style::StyleNodeId::new(entry.node() as u64), pseudo))
            .is_some_and(|cv| cv.visibility != raikiri_style::property::Visibility::Hidden)
    });
    node.hides_empty_table_cell =
        crate::paint_rules::hides_anonymous_table_cell(doc, cascade, owner, &node.children)
            && (cascade.computed[owner].visibility == raikiri_style::property::Visibility::Hidden
                || !visible_generated);
    let index = objects.cells.len();
    let key = doc.nodes.anonymous_cell_key(index);
    objects.cells_by_owner.entry(owner).or_default().push(index);
    for &entry in &content {
        objects.cell_by_content.insert(entry, index);
    }
    objects.cells.push(AnonymousCell {
        owner,
        content,
        item: None,
        details_content: false,
    });
    objects.cell_nodes.push(node);
    key
}

fn row(
    doc: &Document,
    cascade: &CascadeResult,
    objects: &mut TableObjects,
    owner: usize,
    ids: &[Content],
    marker: Option<usize>,
    row_count: &mut usize,
) -> Result<Row, LayoutError> {
    // Apply the native grid's exact row-index bound before allocating a
    // projected row or its anonymous cells.
    u16::try_from(*row_count).map_err(|_| super::table_column_error())?;
    *row_count += 1;
    let mut cells = Vec::new();
    let mut pending = Vec::new();
    let mut column = 0;
    let flush = |pending: &mut Vec<Content>,
                 cells: &mut Vec<usize>,
                 objects: &mut TableObjects,
                 column: &mut u16|
     -> Result<(), LayoutError> {
        // Inter-cell white space generates no anonymous cell. Keep white
        // space within an actual content run for the paragraph to collapse.
        if pending.iter().any(|&id| !whitespace(doc, id)) {
            *column = super::next_table_column(*column, 1)?;
            cells.push(anonymous_cell(
                doc,
                cascade,
                objects,
                owner,
                std::mem::take(pending),
            ));
        } else {
            pending.clear();
        }
        Ok(())
    };
    if marker.is_some() {
        objects.content_by_owner.insert(owner, ids.to_vec());
    }
    for &entry in ids {
        let id = entry.node();
        if matches!(entry, Content::Node(_)) && doc.nodes[id].display() == DisplayValue::TableCell {
            flush(&mut pending, &mut cells, objects, &mut column)?;
            column = super::next_table_column(column, super::get_colspan(doc, id))?;
            cells.push(id);
        } else {
            pending.push(entry);
        }
    }
    flush(&mut pending, &mut cells, objects, &mut column)?;
    Ok(Row {
        marker: marker.unwrap_or_else(|| cells.first().copied().unwrap_or(owner)),
        cells,
    })
}

fn rows(
    doc: &Document,
    cascade: &CascadeResult,
    objects: &mut TableObjects,
    owner: usize,
    reorder: bool,
    row_count: &mut usize,
) -> Result<Vec<Row>, LayoutError> {
    let ids = children(doc, cascade, owner, objects);
    objects.content_by_owner.insert(owner, ids.clone());
    let first_of = |display| {
        ids.iter()
            .copied()
            .find(|&id| matches!(id, Content::Node(_)) && doc.nodes[id.node()].display() == display)
    };
    let (first_head, first_foot) = if reorder {
        (
            first_of(DisplayValue::TableHeaderGroup),
            first_of(DisplayValue::TableFooterGroup),
        )
    } else {
        (None, None)
    };
    // Anonymous rows form in source order (CSS 2 §17.2.1), so bare cells on
    // either side of a row group stay in separate rows. The first header
    // group then moves to the top of the table and the first footer group to
    // the bottom (CSS 2 §17.2); everything else keeps its source order.
    let mut sections: Vec<(u8, Vec<Row>)> = Vec::new();
    let mut pending = Vec::new();
    let flush = |pending: &mut Vec<Content>,
                 sections: &mut Vec<(u8, Vec<Row>)>,
                 objects: &mut TableObjects,
                 row_count: &mut usize|
     -> Result<(), LayoutError> {
        if pending.iter().any(|&id| !whitespace(doc, id)) {
            let anonymous = row(doc, cascade, objects, owner, pending, None, row_count)?;
            sections.push((1, vec![anonymous]));
        }
        pending.clear();
        Ok(())
    };
    for entry in ids {
        let id = entry.node();
        if !matches!(entry, Content::Node(_)) {
            pending.push(entry);
            continue;
        }
        match doc.nodes[id].display() {
            DisplayValue::TableRow => {
                flush(&mut pending, &mut sections, objects, row_count)?;
                let content = children(doc, cascade, id, objects);
                let explicit = row(doc, cascade, objects, id, &content, Some(id), row_count)?;
                sections.push((1, vec![explicit]));
            }
            DisplayValue::TableRowGroup
            | DisplayValue::TableHeaderGroup
            | DisplayValue::TableFooterGroup => {
                flush(&mut pending, &mut sections, objects, row_count)?;
                let place = if Some(entry) == first_head {
                    0
                } else if Some(entry) == first_foot {
                    2
                } else {
                    1
                };
                let group = rows(doc, cascade, objects, id, false, row_count)?;
                sections.push((place, group));
            }
            DisplayValue::TableCaption
            | DisplayValue::TableColumn
            | DisplayValue::TableColumnGroup => {
                flush(&mut pending, &mut sections, objects, row_count)?;
            }
            _ => pending.push(entry),
        }
    }
    flush(&mut pending, &mut sections, objects, row_count)?;
    sections.sort_by_key(|&(place, _)| place);
    Ok(sections.into_iter().flat_map(|(_, rows)| rows).collect())
}

/// Whether a box of this display type only exists inside a table: a row, a
/// row group, a cell, a caption or a column (group). Outside a table, a run of
/// them gets an anonymous table around it (CSS 2.1 §17.2.1, CSS Tables 3
/// §3.9).
fn is_table_internal(display: DisplayValue) -> bool {
    matches!(
        display,
        DisplayValue::TableRow
            | DisplayValue::TableRowGroup
            | DisplayValue::TableHeaderGroup
            | DisplayValue::TableFooterGroup
            | DisplayValue::TableCell
            | DisplayValue::TableCaption
            | DisplayValue::TableColumn
            | DisplayValue::TableColumnGroup
    )
}

/// Whether `node` generates a `::before` or `::after` box.
fn generates_pseudo_box(cascade: &CascadeResult, node: usize) -> bool {
    [PseudoElem::Before, PseudoElem::After]
        .into_iter()
        .any(|pseudo| {
            cascade
                .pseudo
                .get(&(raikiri_style::StyleNodeId::new(node as u64), pseudo))
                .is_some_and(|cv| cv.display != DisplayValue::None && !cv.content.is_empty())
        })
}

/// The children of `parent` that stand in its box tree, with a
/// `display: contents` child replaced by its own children, at any depth.
/// `None` when such a child generates a `::before` or `::after` box, whose
/// inline content then sits among the children of `parent`.
fn flattened_children(
    doc: &Document,
    cascade: &CascadeResult,
    parent: usize,
) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    let mut pending: Vec<usize> = doc.nodes[parent].children.iter().rev().copied().collect();
    while let Some(id) = pending.pop() {
        #[cfg(test)]
        FLATTEN_VISITS.with(|visits| visits.set(visits.get() + 1));
        let node = doc.ifc_layout_node(id).unwrap();
        if node.is_in_document() && node.display() == DisplayValue::Contents {
            if generates_pseudo_box(cascade, id) {
                return None;
            }
            pending.extend(node.children.iter().rev().copied());
        } else {
            out.push(id);
        }
    }
    Some(out)
}

/// Whether `parent` is a block container in which a run of table parts can be
/// wrapped in an anonymous block-level table.
///
/// Inline content among the parts makes the parent a paragraph root, whose
/// projection places the table between the lines around it like any other
/// block-level child. A list item with an inside marker that has something to
/// draw keeps its rows as blocks: the marker is inline content on its first
/// line. So does a multicol container, since the column machinery walks the
/// source children of the container.
fn lays_out_block_level_boxes(doc: &Document, cascade: &CascadeResult, parent: usize) -> bool {
    let node = doc.ifc_layout_node(parent).unwrap();
    let cv = &cascade.computed[parent];
    matches!(
        node.display(),
        DisplayValue::Block
            | DisplayValue::FlowRoot
            | DisplayValue::InlineBlock
            | DisplayValue::TableCell
            | DisplayValue::TableCaption
            | DisplayValue::ListItem
    ) && !cv.asks_for_columns()
        && !crate::generated_content::is_in_flow_generated_text(cascade, parent, PseudoElem::Marker)
        && !node.is_inline_svg_root()
}

/// How many inline boxes around a box are looked through for
/// [`is_ruby_content`].
const MAX_RUBY_CONTENT_DEPTH: usize = 64;

/// Whether the children of `parent` are ruby content: `parent` is a ruby
/// container or a ruby internal box, or an inline box whose nearest ancestor
/// box that is not an inline box is one. A run of table parts there is
/// wrapped in an anonymous table that is inlinized (CSS Ruby 1 §2.2).
///
/// An element with `display: contents` generates no box, so it is looked
/// through. A replaced element, a form control or an SVG element is not an
/// inline box, even with `display: inline`: its content is not laid out in
/// the line. Neither is a multicol block ruby container, which keeps its
/// source children as they are for the columns (see
/// [`lays_out_block_level_boxes`]).
fn is_ruby_content(doc: &Document, cascade: &CascadeResult, parent: usize) -> bool {
    std::iter::successors(Some(parent), |&id| doc.parent_of(id))
        .take(MAX_RUBY_CONTENT_DEPTH)
        .find_map(|id| {
            let node = &doc.nodes[id];
            let tag = node.tag_name().unwrap_or_default();
            if node.kind() != NodeKind::Element
                || node.is_inline_svg_root()
                || node.is_inline_svg_content()
                || crate::layout::ifc::projection::ATOMIC_TAGS.contains(&tag)
                || crate::layout::ifc::projection::REPLACED_BOX_TAGS.contains(&tag)
            {
                return Some(false);
            }
            let cv = &cascade.computed[id];
            let single_column = !cv.asks_for_columns();
            match node.display() {
                display if display.is_ruby() => Some(single_column),
                DisplayValue::Inline | DisplayValue::Contents => None,
                _ => Some(false),
            }
        })
        .unwrap_or(false)
}

/// Whether no block-level child of `children` outside the table parts can
/// hold a line: no text that makes one, no inline-level box and no generated
/// content anywhere below it. A vertical container takes the lines of its
/// block children as its own and lays all its children out through the
/// inline engine then (see `inline_content` in `layout::ifc::assign`),
/// which does not place an anonymous table, so the table parts stay blocks.
fn blocks_beside_parts_hold_no_lines(
    doc: &Document,
    cascade: &CascadeResult,
    children: &[usize],
) -> bool {
    let mut pending: Vec<usize> = children
        .iter()
        .copied()
        .filter(|&child| !is_table_internal(doc.nodes[child].display()))
        .collect();
    while let Some(id) = pending.pop() {
        let node = doc.ifc_layout_node(id).unwrap();
        if !node.is_in_document() || node.is_unrendered_html_element() {
            continue;
        }
        if node.kind() == NodeKind::Text {
            if crate::layout::ifc::assign::text_makes_a_line(doc, cascade, id) {
                return false;
            }
            continue;
        }
        let display = node.display();
        if display == DisplayValue::None {
            continue;
        }
        if display.is_inline_level()
            || generates_pseudo_box(cascade, id)
            || crate::generated_content::is_in_flow_generated_text(cascade, id, PseudoElem::Marker)
        {
            return false;
        }
        pending.extend(node.children.iter().copied());
    }
    true
}

/// Whether `child`, which is no table part, ends a run of parts: text that
/// forms a line, or a box that generates one. White space and boxes that
/// generate nothing do not, so the parts around them stay one table.
fn ends_run(doc: &Document, cascade: &CascadeResult, child: usize) -> bool {
    let node = doc.ifc_layout_node(child).unwrap();
    match node.kind() {
        // Text that forms a line is content of the paragraph around the table,
        // so the parts on either side of it are two tables.
        NodeKind::Text => {
            node.is_in_document()
                && crate::layout::ifc::assign::text_makes_a_line(doc, cascade, child)
        }
        NodeKind::Element => {
            node.is_in_document()
                && !node.is_unrendered_html_element()
                && node.display() != DisplayValue::None
        }
        // Comments and the like are not in the document.
        _ => false,
    }
}

/// Group the table-internal boxes outside any table into the runs that one
/// anonymous table each wraps. White space and boxes that generate nothing
/// between two parts do not end a run, and a `display: contents` box is
/// looked through.
fn anonymous_table_runs(doc: &Document, cascade: &CascadeResult) -> Vec<AnonymousTable> {
    let mut tables = Vec::new();
    for parent in 0..doc.nodes.len() {
        let node = doc.ifc_layout_node(parent).unwrap();
        // Looking through `display: contents` boxes costs the size of what is
        // below them, so only a parent that can hold the run pays for it.
        if !node.is_in_document() || node.kind() != NodeKind::Element {
            continue;
        }
        // Only a parent with a table part among its children can hold a run
        // in ruby content, which is cheaper to rule out than the ancestors
        // are to walk. Parts that a `display: contents` box holds, or that
        // stand beside one, are left as they are there: the ruby layout
        // places the content of such a box as children of its own.
        let in_ruby = !lays_out_block_level_boxes(doc, cascade, parent);
        if in_ruby
            && (node.display() == DisplayValue::Contents
                || node
                    .children
                    .iter()
                    .any(|&child| doc.nodes[child].display() == DisplayValue::Contents)
                || !node
                    .children
                    .iter()
                    .any(|&child| is_table_internal(doc.nodes[child].display()))
                || !is_ruby_content(doc, cascade, parent))
        {
            continue;
        }
        let Some(children) = flattened_children(doc, cascade, parent) else {
            continue;
        };
        if !children
            .iter()
            .any(|&child| is_table_internal(doc.nodes[child].display()))
            || (!in_ruby
                && cascade.computed[parent].cssom_writing_mode.is_vertical()
                && !blocks_beside_parts_hold_no_lines(doc, cascade, &children))
        {
            continue;
        }
        let mut run = Vec::new();
        let mut white_space = Vec::new();
        for child in children {
            let child_node = doc.ifc_layout_node(child).unwrap();
            if child_node.kind() == NodeKind::Element
                && child_node.is_in_document()
                && is_table_internal(child_node.display())
            {
                run.push(child);
            } else if !run.is_empty() && ends_run(doc, cascade, child) {
                tables.push(AnonymousTable {
                    parent,
                    parts: std::mem::take(&mut run),
                    white_space: std::mem::take(&mut white_space),
                    relative_parts: Vec::new(),
                });
            } else if in_ruby && !run.is_empty() && child_node.kind() == NodeKind::Text {
                white_space.push(child);
            }
        }
        if !run.is_empty() {
            tables.push(AnonymousTable {
                parent,
                parts: run,
                white_space,
                relative_parts: Vec::new(),
            });
        }
    }
    tables
}

/// The layout view of the anonymous table in `parent` around `parts`. It
/// inherits its inherited table properties from `parent` and has initial
/// values for the rest.
fn anonymous_table_node(
    doc: &Document,
    cascade: &CascadeResult,
    parent: usize,
    parts: &[usize],
) -> Node {
    let source = doc.ifc_layout_node(parent).unwrap();
    let mut node = Node::new_element("div".into(), None);
    if let crate::node::NodeData::Element(source_data) = &source.data {
        let target = node.data.as_element_mut().expect("element prototype");
        target.namespace = source_data.namespace.clone();
    }
    node.parent = Some(parent);
    node.children = parts.to_vec();
    node.flags = NodeFlags::IS_IN_DOCUMENT | NodeFlags::IS_TABLE_ROOT;
    node.computed_border = Some(raikiri_style::ComputedValues::initial().border);
    // Ruby content is inline-level, so a table there is inlinized into an
    // inline-level table (CSS Ruby 1 §2.2).
    node.set_display(if !lays_out_block_level_boxes(doc, cascade, parent) {
        DisplayValue::InlineTable
    } else {
        DisplayValue::Table
    });
    let inherited = &cascade.computed[parent];
    node.border_collapse = inherited.border_collapse;
    node.border_spacing = inherited.border_spacing;
    node.caption_side = inherited.caption_side;
    node.authored_writing_mode = None;
    node.used_writing_mode = source.used_writing_mode;
    node.under_vertical_writing = source.under_vertical_writing;
    node
}

pub(crate) fn prepare(
    doc: &mut Document,
    cascade: &CascadeResult,
    has_table_boxes: bool,
) -> Result<(), LayoutError> {
    // Source parts may no longer contain anonymous cells on this pass. Their
    // previous parent-relative boxes must not shift ordinary table cells.
    for &id in &doc.table_objects.materialized_parts {
        doc.nodes[id].layout = BoxLayout::new();
    }
    // The items of the previous pass tell layout whether they changed (see
    // `layout::page::refresh_order_modified_children`).
    let details_items = std::mem::take(&mut doc.table_objects.details_items);
    // An unsuccessful rebuild must not expose cells from the previous pass.
    doc.table_objects = TableObjects::default();
    doc.set_anonymous_cells(Vec::new());
    // Even without table boxes the previous tables must be removed, and
    // the generated items, details contents and paragraph owners rebuilt.
    let tables = if has_table_boxes {
        anonymous_table_runs(doc, cascade)
    } else {
        #[cfg(test)]
        assert!(anonymous_table_runs(doc, cascade).is_empty());
        Vec::new()
    };
    let table_nodes = tables
        .iter()
        .map(|table| anonymous_table_node(doc, cascade, table.parent, &table.parts))
        .collect();
    // The tables are set first: their number fixes the keys of the cells.
    doc.set_anonymous_tables(table_nodes);
    let mut objects = TableObjects {
        paragraph_owner: vec![None; doc.nodes.len()],
        details_items,
        ..TableObjects::default()
    };
    for (index, table) in tables.iter().enumerate() {
        for &part in &table.parts {
            objects.table_by_part.insert(part, index);
        }
        objects
            .white_space_beside_parts
            .extend(table.white_space.iter().copied());
    }
    let table_keys = (0..tables.len()).map(|index| doc.nodes.anonymous_table_key(index));
    let source_tables = (0..doc.nodes.len()).filter(|&id| {
        doc.nodes[id].is_in_document()
            && matches!(
                doc.nodes[id].display(),
                DisplayValue::Table | DisplayValue::InlineTable
            )
    });
    let owners = if has_table_boxes {
        source_tables.chain(table_keys).collect::<Vec<_>>()
    } else {
        #[cfg(test)]
        assert_eq!(source_tables.count(), 0);
        Vec::new()
    };
    for id in owners {
        match rows(doc, cascade, &mut objects, id, true, &mut 0) {
            Ok(table_rows) => {
                objects.rows.insert(id, table_rows);
                objects.prototypes_by_owner.clear();
            }
            Err(error) => {
                doc.set_anonymous_tables(Vec::new());
                return Err(error);
            }
        }
    }
    generated_items(doc, cascade, &mut objects);
    generated_atomics(doc, cascade, &mut objects);
    first_letter_floats(doc, cascade, &mut objects);
    details_contents(doc, cascade, &mut objects);
    objects.tables = tables;
    doc.set_anonymous_cells(std::mem::take(&mut objects.cell_nodes));
    doc.table_objects = objects;
    for index in 0..doc.table_objects.tables.len() {
        let key = doc.nodes.anonymous_table_key(index);
        let owner = doc.table_objects.tables[index].parent;
        let facts = crate::layout::box_style_data::recipes::TableFacts::from_owner(
            doc, cascade, key, owner,
        );
        let recipe = crate::layout::box_style_data::recipes::anonymous_table(facts);
        doc.box_style_data
            .publish_recipe(BoxKey::AnonymousTable(index), recipe);
    }
    for index in 0..doc.table_objects.cells.len() {
        let key = doc.nodes.anonymous_cell_key(index);
        let cell = &doc.table_objects.cells[index];
        let (owner, item, details_content) = (cell.owner, cell.item, cell.details_content);
        let facts = crate::layout::box_style_data::recipes::TableFacts::from_owner(
            doc, cascade, key, owner,
        );
        let recipe = match item {
            Some(pseudo) => crate::layout::box_style_data::recipes::generated_item(
                facts,
                pseudo,
                &cascade.pseudo[&(raikiri_style::StyleNodeId::new(owner as u64), pseudo)],
                &cascade.computed[owner],
            ),
            None if details_content => {
                crate::layout::box_style_data::recipes::details_content(facts)
            }
            None => crate::layout::box_style_data::recipes::anonymous_cell(facts),
        };
        doc.box_style_data
            .publish_recipe(BoxKey::AnonymousCell(index), recipe);
    }
    Ok(())
}

impl Document {
    /// The layout view of an IFC root, including a layout-only anonymous cell.
    /// Internal paragraph keys are distinct from the source DOM node arena.
    #[doc(hidden)]
    pub fn ifc_layout_node(&self, key: usize) -> Option<&Node> {
        self.nodes.layout_node(key)
    }

    /// The layout view of the anonymous cell `key`, or `None` when `key`
    /// names a source node.
    #[doc(hidden)]
    pub fn anonymous_table_cell(&self, key: usize) -> Option<&Node> {
        self.is_anonymous_cell(key).then(|| &self.nodes[key])
    }

    /// What the anonymous cell `key` wraps, in document order: source boxes
    /// and the `::before` or `::after` of an element, or `None` when `key`
    /// names no anonymous cell.
    pub(crate) fn anonymous_cell_content(
        &self,
        key: usize,
    ) -> Option<impl Iterator<Item = (usize, Option<PseudoElem>)> + '_> {
        let Some(BoxKey::AnonymousCell(index)) = self.nodes.box_key(key) else {
            return None;
        };
        Some(
            self.table_objects.cells[index]
                .content
                .iter()
                .map(|content| match *content {
                    Content::Node(id) => (id, None),
                    Content::Before(id) => (id, Some(PseudoElem::Before)),
                    Content::After(id) => (id, Some(PseudoElem::After)),
                    Content::FirstLetter(id) => (id, Some(PseudoElem::FirstLetter)),
                }),
        )
    }

    /// The layout keys of the flex or grid items of the `::before` and the
    /// `::after` of the container `owner`, where it has them, or of the
    /// floated ones of the block container `owner`.
    ///
    /// A block container that lays out lines of its own (an IFC root) lays
    /// these floats out in its paragraph (see [`Self::generated_float`]).
    pub(crate) fn generated_items(&self, owner: usize) -> [Option<usize>; 2] {
        self.table_objects
            .generated_items
            .get(&owner)
            .copied()
            .unwrap_or_default()
    }

    /// The layout key of the float of the floated `pseudo` of `owner`, a
    /// block container that is no flex or grid container or an inline
    /// element, if it has one. Where `owner` lays out lines of its own, or
    /// sits in a paragraph, the float is a float of that paragraph.
    pub(crate) fn generated_float(&self, owner: usize, pseudo: PseudoElem) -> Option<usize> {
        let [before, after] = self.generated_items(owner);
        match pseudo {
            PseudoElem::Before => before,
            PseudoElem::After => after,
            _ => None,
        }
    }

    /// Place the float `key` of a floated `::first-letter`, if it is one,
    /// with `letter`, the letter's style as its paragraph resolved it: its
    /// margins and sizes take the font size of the letter's actual parent,
    /// which the style of the element's `::first-letter` does not know.
    pub(crate) fn place_floated_letter(
        &mut self,
        cascade: &CascadeResult,
        key: usize,
        letter: &raikiri_style::ComputedValues,
    ) {
        if let Some(BoxKey::AnonymousCell(index)) = self.nodes.box_key(key)
            && let [Content::FirstLetter(owner)] = self.table_objects.cells[index].content[..]
        {
            let facts = crate::layout::box_style_data::recipes::TableFacts::from_owner(
                self, cascade, key, owner,
            );
            let recipe = crate::layout::box_style_data::recipes::generated_item(
                facts,
                PseudoElem::FirstLetter,
                letter,
                &cascade.computed[owner],
            );
            self.box_style_data
                .publish_recipe(BoxKey::AnonymousCell(index), recipe);
            self.table_objects
                .floated_letter_values
                .insert(key, letter.clone());
        }
    }

    /// The style of the letter that the float of a floated `::first-letter`,
    /// the layout key `key`, holds, once its paragraph has placed it (see
    /// [`Self::place_floated_letter`]).
    pub(crate) fn floated_letter_values(
        &self,
        key: usize,
    ) -> Option<&raikiri_style::ComputedValues> {
        self.table_objects.floated_letter_values.get(&key)
    }

    /// The layout key of the float of the floated `::first-letter` of
    /// `owner`, if it has one (see [`first_letter_floats`]).
    pub(crate) fn first_letter_float(&self, owner: usize) -> Option<usize> {
        self.table_objects.first_letter_floats.get(&owner).copied()
    }

    /// The id of the `::before` or `::after` (see `generated_node_id`) whose
    /// atomic inline box is the layout key `key`, if it is one (see
    /// `generated_atomics`).
    #[doc(hidden)]
    pub fn generated_atomic_id(&self, key: usize) -> Option<usize> {
        let (owner, pseudo) = self.generated_box_origin(key)?;
        (self.generated_atomic(owner, pseudo) == Some(key))
            .then(|| crate::generated_content::generated_node_id(owner, pseudo))
    }

    /// The layout key of the atomic inline box of the `pseudo` of `owner`,
    /// if it has one (see `generated_atomics`).
    pub(crate) fn generated_atomic(&self, owner: usize, pseudo: PseudoElem) -> Option<usize> {
        let slot = [PseudoElem::Before, PseudoElem::After]
            .iter()
            .position(|&slot| slot == pseudo)?;
        self.table_objects.generated_atomics.get(&owner)?[slot]
    }

    /// The atomic inline boxes of `inline-block` `::before` and `::after`
    /// boxes among the boxes of the paragraph of `root` (see
    /// `generated_atomics`), with their layout keys. Each box is positioned
    /// against the border box of `root`. A box a `text-overflow` ellipsis
    /// removed from its line is left out.
    #[doc(hidden)]
    pub fn generated_atomic_nodes<'a>(
        &'a self,
        root: &Node,
    ) -> impl Iterator<Item = (usize, &'a Node)> + 'a {
        root.ifc_boxes()
            .into_iter()
            .filter(|&key| {
                self.is_generated_item(key)
                    && self.nodes[key].display() == DisplayValue::InlineBlock
                    && !self.nodes[key].is_hidden_by_text_overflow()
            })
            .map(|key| (key, &self.nodes[key]))
    }

    /// The layout key of the block around the contents of `details` other
    /// than its summary, when `details` is a flex or grid container (see
    /// [`details_contents`]).
    pub(crate) fn details_content(&self, details: usize) -> Option<usize> {
        self.table_objects.details_contents.get(&details).copied()
    }

    /// Whether `child`, a box that paints among the children of the flex or
    /// grid `details`, is laid out by the block around its contents: the
    /// block itself or a box in it, rather than the summary or the item of
    /// a `::before` or `::after`.
    pub(crate) fn paints_in_details_content(&self, details: usize, child: usize) -> bool {
        self.is_details_content(child)
            || (!self.generated_items(details).contains(&Some(child))
                && crate::layout::page::in_details_content(self, details, child))
    }

    /// Whether the layout key `key` is the block around the contents of a
    /// flex or grid `details` (see [`details_contents`]).
    pub(crate) fn is_details_content(&self, key: usize) -> bool {
        matches!(
            self.nodes.box_key(key),
            Some(BoxKey::AnonymousCell(index)) if self.table_objects.cells[index].details_content
        )
    }

    /// Whether `owner` has the layout-only box of a `::before` or an `::after`
    /// among its children (see [`Self::generated_items`]): a box without
    /// children of its own is no leaf then.
    pub(crate) fn has_generated_items(&self, owner: usize) -> bool {
        self.generated_items(owner) != [None, None]
    }

    /// Whether the anonymous cell that holds `content` is the layout-only box
    /// of a `::before` or an `::after` (see [`generated_items`]).
    pub(crate) fn is_generated_item_content(&self, content: &Content) -> bool {
        self.table_objects
            .cell_by_content
            .get(content)
            .is_some_and(|&index| self.table_objects.cells[index].item.is_some())
    }

    /// Whether the layout key `key` is the flex or grid item of a `::before`
    /// or an `::after`.
    pub(crate) fn is_generated_item(&self, key: usize) -> bool {
        matches!(
            self.nodes.box_key(key),
            Some(BoxKey::AnonymousCell(index)) if self.table_objects.cells[index].item.is_some()
        )
    }

    /// The layout-only boxes of the `::before` and the `::after` of `owner`
    /// (see [`Self::generated_items`]), with internal keys and their layout
    /// views: the flex or grid items of a flex or grid container, and the
    /// floats of a block container. Each box is positioned against the border
    /// box of `owner`. The floats of an inline element are those of the
    /// paragraph it sits in, and are left out here (see
    /// [`Self::generated_inline_float_nodes`]).
    #[doc(hidden)]
    pub fn generated_item_nodes(&self, owner: usize) -> impl Iterator<Item = (usize, &Node)> {
        let items = if self.nodes[owner].in_ifc_subtree() {
            [None, None]
        } else {
            self.generated_items(owner)
        };
        items
            .into_iter()
            .flatten()
            .map(|key| (key, &self.nodes[key]))
    }

    /// The floats of the floated `::before` and `::after` boxes of the
    /// inline elements in the paragraph of `root`, and that of a floated
    /// `::first-letter` it holds, with their layout keys.
    /// Each box is positioned against the border box of the element whose
    /// paragraph `root` is: `root` itself, or the owner of an anonymous cell.
    #[doc(hidden)]
    pub fn generated_inline_float_nodes<'a>(
        &'a self,
        root: &Node,
    ) -> impl Iterator<Item = (usize, &'a Node)> + 'a {
        root.ifc_boxes()
            .into_iter()
            .filter(|&key| {
                self.generated_box_origin(key)
                    .is_some_and(|(owner, pseudo)| {
                        (self.nodes[owner].in_ifc_subtree()
                            && self.generated_float(owner, pseudo) == Some(key))
                            || (pseudo == PseudoElem::FirstLetter
                                && self.first_letter_float(owner) == Some(key))
                    })
            })
            .map(|key| (key, &self.nodes[key]))
    }

    /// The element and the `::before` or `::after` whose layout-only box is
    /// the layout key `key`, if `key` is one (see `generated_items` and
    /// `generated_atomics`).
    #[doc(hidden)]
    pub fn generated_box_origin(&self, key: usize) -> Option<(usize, PseudoElem)> {
        let Some(BoxKey::AnonymousCell(index)) = self.nodes.box_key(key) else {
            return None;
        };
        let cell = &self.table_objects.cells[index];
        Some((cell.owner, cell.item?))
    }

    /// Whether the out-of-flow box with layout key `key` takes the static
    /// position of an inline-level box: it is one, or it is the box of an
    /// out-of-flow `::before` or `::after` that was inline-level before it
    /// was blockified (CSS 2.1 §10.3.7).
    pub(crate) fn has_inline_static_position(&self, key: usize) -> bool {
        self.nodes
            .get(key)
            .is_some_and(|node| node.display().is_inline_level())
            || self.table_objects.inline_out_of_flow.contains(&key)
    }

    /// The computed values the box with layout key `key` is laid out with:
    /// those of its source node, or of the `::before` or `::after` whose
    /// layout-only box it is (see [`Self::generated_item_values`]).
    pub(crate) fn layout_key_computed<'a>(
        &'a self,
        cascade: &'a CascadeResult,
        key: usize,
    ) -> &'a raikiri_style::ComputedValues {
        cascade
            .computed
            .get(key)
            .or_else(|| self.generated_item_values(key, cascade))
            .unwrap_or_else(|| &cascade.computed[key])
    }

    /// The computed values of the `::before` or `::after` whose flex or grid
    /// item is the layout key `key`, if `key` is one.
    pub(crate) fn generated_item_values<'a>(
        &self,
        key: usize,
        cascade: &'a CascadeResult,
    ) -> Option<&'a raikiri_style::ComputedValues> {
        let Some(BoxKey::AnonymousCell(index)) = self.nodes.box_key(key) else {
            return None;
        };
        let cell = &self.table_objects.cells[index];
        cascade
            .pseudo
            .get(&(
                raikiri_style::StyleNodeId::new(cell.owner as u64),
                cell.item?,
            ))
            .map(|values| &**values)
            .filter(|values| values.display != DisplayValue::Contents)
    }

    /// `children`, the children of `owner` that paint, with the flex or grid
    /// items of its `::before` and `::after` before and after them.
    #[doc(hidden)]
    pub fn with_generated_items(&self, owner: usize, mut children: Vec<usize>) -> Vec<usize> {
        let [before, after] = self.generated_items(owner);
        children.splice(0..0, before);
        children.extend(after);
        children
    }

    /// The layout key of the anonymous cell that wraps the source box `id`,
    /// if table fixup wrapped it in one.
    pub(crate) fn anonymous_cell_of(&self, id: usize) -> Option<usize> {
        if self.table_objects.cells.is_empty() {
            return None;
        }
        self.table_objects
            .cell_by_content
            .get(&Content::Node(id))
            .map(|&index| self.nodes.anonymous_cell_key(index))
    }

    pub(crate) fn table_layout_node_mut(&mut self, key: usize) -> &mut Node {
        &mut self.nodes[key]
    }

    /// Anonymous paragraphs owned by this source table or row, with internal keys.
    #[doc(hidden)]
    pub fn anonymous_table_cells(&self, owner: usize) -> impl Iterator<Item = (usize, &Node)> {
        self.table_objects
            .cells_by_owner
            .get(&owner)
            .into_iter()
            .flatten()
            .map(|&index| {
                #[cfg(test)]
                OWNER_CELL_VISITS.with(|visits| visits.set(visits.get() + 1));
                let key = self.nodes.anonymous_cell_key(index);
                (key, &self.nodes[key])
            })
    }

    /// The anonymous cells of `owner`, a table or a row group, that hold only
    /// its own `::before` or `::after` and take block space: each stands for
    /// an anonymous row of its own, which no source box of the row places.
    pub(crate) fn generated_row_cells(&self, owner: usize) -> Vec<usize> {
        if !matches!(
            self.nodes[owner].display(),
            DisplayValue::Table
                | DisplayValue::TableRowGroup
                | DisplayValue::TableHeaderGroup
                | DisplayValue::TableFooterGroup
        ) {
            return Vec::new();
        }
        self.table_objects
            .cells_by_owner
            .get(&owner)
            .into_iter()
            .flatten()
            .filter(|&&index| {
                let cell = &self.table_objects.cells[index];
                cell.item.is_none()
                    && !cell.content.is_empty()
                    && cell
                        .content
                        .iter()
                        .all(|content| content.generated_pseudo(owner).is_some())
            })
            .map(|&index| self.nodes.anonymous_cell_key(index))
            .filter(|&cell| self.nodes[cell].layout.size.height > 0.0)
            .collect()
    }

    /// Whether `node` is a row, a row group or a caption, a box that the rows
    /// of [`Self::generated_row_cells`] stack in order with. An out-of-flow
    /// box is blockified (CSS 2.1 §9.7) and stacks with none of them.
    pub(crate) fn stacks_with_generated_rows(&self, node: usize) -> bool {
        self.nodes[node].kind() == NodeKind::Element
            && matches!(
                self.nodes[node].display(),
                DisplayValue::TableRow
                    | DisplayValue::TableRowGroup
                    | DisplayValue::TableHeaderGroup
                    | DisplayValue::TableFooterGroup
                    | DisplayValue::TableCaption
            )
    }

    /// Source boxes beside anonymous paragraphs, followed by pseudo overlays.
    #[doc(hidden)]
    pub fn anonymous_table_paint_children(&self, owner: usize) -> Option<Vec<usize>> {
        self.anonymous_table_paint_sequence(owner).map(|items| {
            items
                .into_iter()
                .filter(|&key| !self.nodes.is_anonymous_cell(key))
                .collect()
        })
    }

    /// Reconstructed paragraph and source-box order, followed by pseudo overlays.
    #[doc(hidden)]
    pub fn anonymous_table_paint_sequence(&self, owner: usize) -> Option<Vec<usize>> {
        self.table_objects.cells_by_owner.get(&owner)?;
        let mut out = Vec::new();
        for &content in &self.table_objects.content_by_owner[&owner] {
            #[cfg(test)]
            OWNER_CELL_VISITS.with(|visits| visits.set(visits.get() + 1));
            if let Some(&index) = self.table_objects.cell_by_content.get(&content) {
                let key = self.nodes.anonymous_cell_key(index);
                let node = self.ifc_layout_node(key).unwrap();
                if self.table_objects.cells[index].content.first() == Some(&content) {
                    if node.is_ifc_root() {
                        out.push(key);
                        out.extend(node.ifc_boxes());
                    } else {
                        out.extend(node.children.iter().copied());
                    }
                }
            } else {
                out.push(content.node());
            }
        }
        // Flattened descendants already occur in the normal paint sequence.
        // Retain only the wrappers' overlay paint, outside cell shaping.
        out.extend(
            self.table_objects
                .overlay_contents_by_owner
                .get(&owner)
                .into_iter()
                .flatten(),
        );
        // The `::before` and `::after` of a flex or grid `details` are items
        // beside the block around its contents.
        if self.details_content(owner).is_some() {
            out = self.with_generated_items(owner, out);
        }
        Some(out)
    }

    /// Whether flattened contents are visited only for their pseudo overlays.
    #[doc(hidden)]
    pub fn anonymous_table_contents_paint_only(&self, id: usize) -> bool {
        self.table_objects
            .overlay_contents_owner
            .get(&id)
            .is_some_and(|owner| self.table_objects.cells_by_owner.contains_key(owner))
    }

    /// Whether this generated source was projected into an anonymous cell.
    #[doc(hidden)]
    pub fn anonymous_table_pseudo_is_projected(&self, id: usize, pseudo: PseudoElem) -> bool {
        let content = match pseudo {
            PseudoElem::Before => Content::Before(id),
            PseudoElem::After => Content::After(id),
            _ => return false,
        };
        self.table_objects
            .cell_by_content
            .get(&content)
            .is_some_and(|&index| {
                self.table_objects.cells[index].item.is_none()
                    || self
                        .generated_items(id)
                        .contains(&Some(self.nodes.anonymous_cell_key(index)))
            })
    }

    /// Cell areas of a source row or group, relative to its used box.
    /// Separated table backgrounds leave the spaces between cells uncovered.
    #[doc(hidden)]
    pub fn anonymous_table_part_background_cells(
        &self,
        owner: usize,
    ) -> Option<&[raikiri_traits::PaintRect]> {
        self.table_objects
            .part_background_cells
            .get(&owner)
            .map(Vec::as_slice)
    }

    /// Source owner of a paragraph, retaining real DOM ids for decorations.
    /// An anonymous table takes its parent, which it inherits from.
    #[doc(hidden)]
    pub fn ifc_source_owner(&self, key: usize) -> usize {
        match self.nodes.box_key(key) {
            Some(BoxKey::AnonymousCell(index)) => self.table_objects.cells[index].owner,
            Some(BoxKey::AnonymousTable(index)) => self.table_objects.tables[index].parent,
            _ => key,
        }
    }

    /// Whether a layout key names a layout-only anonymous table cell.
    pub(crate) fn is_anonymous_cell(&self, key: usize) -> bool {
        self.nodes.is_anonymous_cell(key)
    }

    /// Whether a layout key names a layout-only anonymous table.
    pub(crate) fn is_anonymous_table(&self, key: usize) -> bool {
        self.nodes.is_anonymous_table(key)
    }

    /// The layout key of the anonymous table that wraps the table part `id`
    /// outside a table, such as a row, a row group or a cell, if table fixup
    /// wrapped it in one.
    pub(crate) fn anonymous_table_of(&self, id: usize) -> Option<usize> {
        self.table_objects
            .table_of_part(id)
            .map(|index| self.nodes.anonymous_table_key(index))
    }

    /// Whether `id` is white space that a run of table parts in ruby content
    /// drops: it stands between two parts or after the last one, so it
    /// takes no part in the line around their inline-level table.
    pub(crate) fn is_white_space_beside_table_parts(&self, id: usize) -> bool {
        self.table_objects.white_space_beside_parts.contains(&id)
    }

    /// The table, block or inline, that the row `row` belongs to: the
    /// anonymous table that wraps the row or its row group, otherwise the
    /// nearest table among its ancestors.
    ///
    /// The anonymous table is not a DOM ancestor of the rows it wraps, so a
    /// walk up the DOM would go past it to a table around it, such as the one
    /// whose cell holds the rows. Only the row and its row groups can be
    /// wrapped parts of its table: a part further out, a cell, holds the row
    /// in a box of its own.
    pub(crate) fn table_of_row(&self, row: usize) -> Option<usize> {
        self.inclusive_ancestors(row).find_map(|id| {
            let display = self.nodes[id].display();
            if matches!(
                display,
                DisplayValue::TableRow
                    | DisplayValue::TableRowGroup
                    | DisplayValue::TableHeaderGroup
                    | DisplayValue::TableFooterGroup
            ) && let Some(table) = self.anonymous_table_of(id)
            {
                return Some(table);
            }
            (id != row && matches!(display, DisplayValue::Table | DisplayValue::InlineTable))
                .then_some(id)
        })
    }

    /// The box at which table structure ends above the parts of `table`:
    /// the table itself, or the parent of an anonymous table, which is not
    /// a DOM ancestor of the parts it wraps.
    pub(crate) fn table_parts_boundary(&self, table: usize) -> usize {
        match self.nodes.box_key(table) {
            Some(BoxKey::AnonymousTable(index)) => self.table_objects.tables[index].parent,
            _ => table,
        }
    }

    /// The rows and row groups that the anonymous table `table` wraps.
    pub(crate) fn anonymous_table_parts(&self, table: usize) -> Option<&[usize]> {
        match self.nodes.box_key(table) {
            Some(BoxKey::AnonymousTable(index)) => Some(&self.table_objects.tables[index].parts),
            _ => None,
        }
    }

    /// The box `node` of a paragraph and, when it is an anonymous table, the
    /// rows and row groups that its box lays out: they are children of the
    /// paragraph root, but belong to the table's box rather than to its lines.
    pub(crate) fn box_with_table_parts(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(node).chain(
            self.anonymous_table_parts(node)
                .unwrap_or_default()
                .iter()
                .copied(),
        )
    }

    /// The boxes that paragraph `root` lays out beside its lines, as source
    /// boxes: the rows and row groups of an anonymous table stand for the
    /// table, which is no source box and paints nothing of its own.
    #[doc(hidden)]
    pub fn ifc_source_boxes(&self, root: &Node) -> Vec<usize> {
        root.ifc_boxes()
            .into_iter()
            .flat_map(|box_| match self.anonymous_table_parts(box_) {
                Some(parts) => parts.to_vec(),
                None => vec![box_],
            })
            .collect()
    }

    /// Record the used boxes of an anonymous table's parts relative to the
    /// table, then store them as their parent sees them.
    pub(crate) fn place_anonymous_table_parts(&mut self, table: usize) {
        let Some(BoxKey::AnonymousTable(index)) = self.nodes.box_key(table) else {
            return;
        };
        let relative = self.table_objects.tables[index]
            .parts
            .iter()
            .map(|&part| self.nodes[part].layout)
            .collect();
        self.table_objects.tables[index].relative_parts = relative;
        self.offset_anonymous_table_parts(table);
    }

    /// Store the boxes of an anonymous table's parts relative to their
    /// parent: the box relative to the table plus the table's location.
    pub(crate) fn offset_anonymous_table_parts(&mut self, table: usize) {
        let Some(BoxKey::AnonymousTable(index)) = self.nodes.box_key(table) else {
            return;
        };
        let origin = self.nodes[table].layout.location;
        let anonymous = &self.table_objects.tables[index];
        for (&part, relative) in anonymous.parts.iter().zip(&anonymous.relative_parts) {
            let mut layout = *relative;
            layout.location.x += origin.x;
            layout.location.y += origin.y;
            self.nodes[part].layout = layout;
        }
    }

    /// Whether a layout key names a source DOM node.
    pub(crate) fn is_source_node(&self, key: usize) -> bool {
        matches!(self.nodes.box_key(key), Some(BoxKey::Source(_)))
    }
}

#[cfg(test)]
thread_local! {
    static FLATTEN_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OWNER_CELL_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OWNER_CLONE_ENTRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;
