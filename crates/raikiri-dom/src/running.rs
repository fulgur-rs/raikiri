//! Running elements (CSS GCPM 3 §1.2,
//! <https://www.w3.org/TR/css-gcpm-3/#running-elements>) and the string
//! values page-margin `string()` / `element()` references show.
//!
//! `position: running(<name>)` removes an element from the normal flow; its
//! computed `display` is `none` and the display it lays out with is kept on
//! its [`raikiri_style::computed::RunningTemplate`]. A margin box whose
//! `content` is `element(<name>, <keyword>?)` shows, on each page, one of the
//! elements of that name, chosen relative to the page:
//!
//! - [`RunningIndex`] records where each running element sits in the page
//!   sequence and answers the per-page selection.
//! - [`layout_running_element`] lays the chosen element out again, on its
//!   own, at the width the margin box gives it, as a one-page layout.
//! - [`element_string_value`] is the text an element contributes to a
//!   `string-set` `content()` value, and to a margin box that shows a
//!   running element as text.

use std::collections::HashMap;

use raikiri_style::computed::ComputedValues;
use raikiri_style::property::{
    BreakBetween, ContentComponent, DisplayValue, FloatValue, PositionValue, StringFetchMode,
};
use raikiri_style::{CascadeResult, CounterStyleRegistry, PageCascadeResult, PseudoElem};
use raikiri_traits::{LayoutError, NodeId, PageBox, PaintRect};
use smol_str::SmolStr;

use crate::document::Document;
use crate::generated_content::CounterSnapshotLookup;
use crate::generated_content::{
    content_components_to_text_with_quotes, element_counters, generated_node_id, generated_origin,
};
use crate::layout::{
    PageContentInsets, PageLayoutControl, PageMargins, PageSlice, layout_pages_with_options,
    page_content_insets_for_page, page_margins_for_page,
};
use crate::node::NodeData;

mod neighbors;
mod rendered_sources;
use neighbors::RenderedNeighbors;

/// Height of the page a running element is measured on. A running element
/// is not fragmented: everything it holds lands on this one page.
const MEASURE_HEIGHT: f32 = 1.0e6;

/// Where one running element sits in the page sequence.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placement {
    node: NodeId,
    /// The page the element is assigned on.
    page: u32,
    /// No rendered content of [`Self::page`] precedes the element.
    starts_page: bool,
}

/// The running elements and the `string-set` assignments of one document, by
/// name, in document order.
#[derive(Debug, Default)]
#[doc(hidden)]
pub struct RunningIndex {
    pools: HashMap<SmolStr, Pool>,
    /// The elements that assign each named string.
    strings: HashMap<SmolStr, Pool>,
}

/// The elements of one name, in document order.
#[derive(Debug, Default)]
struct Pool {
    placements: Vec<Placement>,
    /// The placements are on non-decreasing pages, as they usually are, so
    /// the elements of a page are found by binary search.
    by_page: bool,
}

/// Whether any element of `cascade` is a running element or sets a named
/// string.
fn has_placed_elements(cascade: &CascadeResult) -> bool {
    cascade
        .computed
        .iter()
        .any(|computed| !computed.running_templates.is_empty() || !computed.string_set.is_empty())
}

impl RunningIndex {
    /// Recover assignments on pages omitted from this projection. The two
    /// indexes must be snapshots of the same stream with stable source IDs.
    /// Return None if the confirmed assignments no longer form the same
    /// document-order prefix for each name. The caller must then paginate
    /// the full document before delivering any more pages.
    #[doc(hidden)]
    pub fn with_confirmed_prefix(mut self, previous: &Self, first_page: u32) -> Option<Self> {
        restore_pools(&mut self.pools, &previous.pools, first_page)?;
        restore_pools(&mut self.strings, &previous.strings, first_page)?;
        Some(self)
    }

    /// Index the running elements of `document`, laid out on `pages`.
    ///
    /// `pages` gives each laid-out page as the projected document that holds
    /// its fragments and the page's index. Node ids are those of
    /// `document`; a page may come from a re-laid-out copy that keeps them.
    /// A running element has no fragments of its own, so it is placed by the
    /// rendered content around it: on the first page of the next rendered
    /// node after it in document order, or, with nothing after it, on the
    /// last page of the content before it.
    pub fn build<'d>(
        document: &Document,
        cascade: &CascadeResult,
        pages: impl IntoIterator<Item = (&'d Document, u32)>,
    ) -> Self {
        Self::build_with_layouts(
            document,
            cascade,
            pages.into_iter().map(|(doc, page)| (doc, cascade, page)),
        )
    }

    /// Read each projection in its own node space and place assignments in
    /// the original document. Table windows use their own document as source.
    #[doc(hidden)]
    pub fn build_with_layouts<'d, 'c>(
        document: &Document,
        cascade: &CascadeResult,
        pages: impl IntoIterator<Item = (&'d Document, &'c CascadeResult, u32)>,
    ) -> Self {
        if !has_placed_elements(cascade) {
            return Self::default();
        }
        let mut rendered_pages = HashMap::<usize, (u32, u32)>::new();
        let mut record = |node: usize, page: u32| {
            rendered_pages
                .entry(node)
                .and_modify(|(first, last)| {
                    *first = (*first).min(page);
                    *last = (*last).max(page);
                })
                .or_insert((page, page));
        };
        // Page fragments are boxes and text nodes of the document; the
        // content of a `::before` or `::after` is found on the lines of the
        // page instead.
        let has_generated = cascade
            .pseudo
            .keys()
            .any(|(_, pseudo)| matches!(pseudo, PseudoElem::Before | PseudoElem::After));
        let mut excluded_by_layout = HashMap::new();
        for (projected, local, page) in pages {
            let excluded = excluded_by_layout
                .entry(std::ptr::from_ref(projected))
                .or_insert_with(|| rendered_sources::excluded_contents(projected, local));
            for fragment in projected.page_fragments(page) {
                if excluded.contains(&(fragment.node().0 as usize)) {
                    continue;
                }
                let id = fragment.node().0 as usize;
                if !projected.is_continuation_window() {
                    record(id, page);
                } else if let Some(source) = projected.source_node_index(id) {
                    record(source, page);
                }
            }
            if has_generated {
                for pseudo in projected.page_generated_sources(local, page) {
                    if !projected.is_continuation_window() {
                        record(pseudo, page);
                    } else if let Some(source) = projected.source_layout_index(pseudo) {
                        record(source, page);
                    }
                }
            }
        }
        Self::from_rendered_pages(document, cascade, &rendered_pages)
    }

    /// Index one unfragmented page after single-page layout.
    ///
    /// That layout has no page projection. Its rendered scene geometry supplies
    /// the preceding content needed to distinguish `start` from `first`.
    pub fn build_single_page(document: &Document, cascade: &CascadeResult) -> Self {
        if !has_placed_elements(cascade) {
            return Self::default();
        }
        let excluded = rendered_sources::excluded_contents(document, cascade);
        let rendered_pages = document
            .scene_geometry()
            .records()
            .iter()
            // Match the projected sources: collapsed whitespace is not content.
            .filter(|record| !excluded.contains(&record.node()))
            .filter(|record| match &document.nodes[record.node()].data {
                NodeData::Text(text) => !text.text_content.as_str().trim().is_empty(),
                _ => true,
            })
            .map(|record| (record.node(), (0, 0)))
            .collect();
        Self::from_rendered_pages(document, cascade, &rendered_pages)
    }

    /// Index the running elements and the named string assignments of
    /// `document`, given for each node that has fragments the first and last
    /// page they are on.
    ///
    /// An element that sets a named string is placed on the first page of its
    /// own content, since GCPM 3 §1.1.1 assigns the string when the element's
    /// box is created. An element that generates no box (`display: none`, or
    /// inside such an element, or `display: contents`) assigns nothing.
    fn from_rendered_pages(
        document: &Document,
        cascade: &CascadeResult,
        rendered_pages: &HashMap<usize, (u32, u32)>,
    ) -> Self {
        #[cfg(any(test, feature = "running-index-diagnostics"))]
        if crate::running_index_diagnostics::enabled() {
            return Self::from_rendered_pages_impl::<true>(document, cascade, rendered_pages);
        }
        Self::from_rendered_pages_impl::<false>(document, cascade, rendered_pages)
    }

    fn from_rendered_pages_impl<const COUNT: bool>(
        document: &Document,
        cascade: &CascadeResult,
        rendered_pages: &HashMap<usize, (u32, u32)>,
    ) -> Self {
        let mut work = crate::running_index_diagnostics::RunningIndexWork::default();
        let mut index = Self::default();
        let order = preorder(document, rendered_pages);
        let mut neighbors = RenderedNeighbors::new(&order, rendered_pages);
        // Positions before this one lie inside a `display: none` subtree.
        let mut hidden_until = 0;
        for (position, &(node, subtree_end)) in order.iter().enumerate() {
            // The content of a `::before` or `::after` is placed among the
            // nodes, as rendered content, but sets nothing.
            if generated_origin(node).is_some() {
                continue;
            }
            let computed = &cascade.computed[node];
            let in_hidden_subtree = position < hidden_until;
            if computed.display == DisplayValue::None {
                hidden_until = hidden_until.max(subtree_end);
            }
            let generates_box = !in_hidden_subtree
                && !matches!(
                    computed.display,
                    DisplayValue::None | DisplayValue::Contents
                );
            let template = computed.running_templates.first();
            let sets_strings = generates_box && !computed.string_set.is_empty();
            if template.is_none() && !sets_strings {
                continue;
            }
            let pages = neighbors.query::<COUNT>(position, subtree_end, sets_strings, &mut work);
            let next = pages.next;
            let previous = pages.previous;
            let place = |page: u32| Placement {
                node: NodeId(node as u64),
                page,
                starts_page: previous.is_none_or(|last| last < page),
            };
            if let Some(template) = template {
                let page = next.or(previous).unwrap_or(0);
                index
                    .pools
                    .entry(template.name.clone())
                    .or_default()
                    .placements
                    .push(place(page));
            }
            if sets_strings {
                let own = pages.own;
                let placement = place(own.or(next).or(previous).unwrap_or(0));
                for (name, _) in computed.string_set.iter() {
                    let pool = index.strings.entry(name.clone()).or_default();
                    // An element that sets a name twice assigns it once, with
                    // the later value.
                    if pool.placements.last() != Some(&placement) {
                        pool.placements.push(placement);
                    }
                }
            }
        }
        for pool in index.pools.values_mut().chain(index.strings.values_mut()) {
            pool.by_page = pool.placements.is_sorted_by_key(|placement| placement.page);
        }
        #[cfg(any(test, feature = "running-index-diagnostics"))]
        if COUNT {
            crate::running_index_diagnostics::record(work);
        }
        index
    }

    /// Every running element of the index, once each, in no particular
    /// order.
    pub fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.pools
            .values()
            .flat_map(|pool| pool.placements.iter().map(|placement| placement.node))
    }

    /// The running element `element(<name>, <fetch>)` shows on page `page`
    /// (CSS GCPM 3 §1.2.2, <https://www.w3.org/TR/css-gcpm-3/#element-syntax>).
    ///
    /// The keywords read the elements assigned on the page and the entry
    /// value, the last element assigned on an earlier page:
    /// - `first`: the first element assigned on the page, else the entry
    ///   value.
    /// - `start`: the first element assigned on the page when no content of
    ///   the page comes before it, else the entry value.
    /// - `last`: the last element assigned on the page, else the entry value.
    /// - `first-except`: nothing on a page that has an assignment, else the
    ///   entry value.
    pub fn select(&self, name: &str, fetch: StringFetchMode, page: u32) -> Option<NodeId> {
        self.pools.get(name)?.select(fetch, page)
    }

    /// The element whose `string-set` value `string(<name>, <fetch>)` shows
    /// on page `page` (CSS GCPM 3 §1.1.2,
    /// <https://www.w3.org/TR/css-gcpm-3/#string-function>).
    ///
    /// The keywords read the assignments of the name on the page and the
    /// entry value, the last assignment on an earlier page, as
    /// [`Self::select`] does for running elements. The text the element
    /// gives the string is [`string_set_text`].
    pub fn select_string(&self, name: &str, fetch: StringFetchMode, page: u32) -> Option<NodeId> {
        self.strings.get(name)?.select(fetch, page)
    }
}

// The suffix projection cannot see rendered neighbours on delivered
// pages. Keep the complete prefix for final page-count margin rebuilds.
// Placements on and after the resume page always come from the new layout.
fn restore_pools(
    current: &mut HashMap<SmolStr, Pool>,
    earlier: &HashMap<SmolStr, Pool>,
    first_page: u32,
) -> Option<()> {
    for (name, old) in earlier {
        let count = old
            .placements
            .iter()
            .take_while(|p| p.page < first_page)
            .count();
        // A page-order split through a noncontiguous history would change
        // the precedence of assignments in document order.
        if !old.by_page && old.placements[count..].iter().any(|p| p.page < first_page) {
            return None;
        }
        if count == 0 {
            continue;
        }
        let pool = current.get_mut(name)?;
        let prefix = pool.placements.get_mut(..count)?;
        for (now, saved) in prefix.iter_mut().zip(&old.placements) {
            if now.node != saved.node {
                return None;
            }
            *now = *saved;
        }
        pool.by_page = pool.placements.is_sorted_by_key(|p| p.page);
    }
    // A newly discovered assignment on an omitted page is ambiguous.
    for (name, pool) in current {
        for (i, placement) in pool.placements.iter().enumerate() {
            if placement.page < first_page && earlier.get(name)?.placements.get(i)? != placement {
                return None;
            }
        }
    }
    Some(())
}

impl Pool {
    /// The element of the pool that `fetch` picks on page `page`.
    fn select(&self, fetch: StringFetchMode, page: u32) -> Option<NodeId> {
        let Self {
            placements: pool,
            by_page,
        } = self;
        let (before, on_page) = if *by_page {
            let start = pool.partition_point(|placement| placement.page < page);
            let end = start + pool[start..].partition_point(|placement| placement.page == page);
            (&pool[..start], &pool[start..end])
        } else {
            (&pool[..], &pool[..])
        };
        let entry = before
            .iter()
            .rev()
            .find(|placement| placement.page < page)
            .map(|placement| placement.node);
        let mut on_page = on_page.iter().filter(|placement| placement.page == page);
        match fetch {
            StringFetchMode::Start => match on_page.next() {
                Some(first) if first.starts_page => Some(first.node),
                _ => entry,
            },
            StringFetchMode::Last => on_page
                .next_back()
                .map(|placement| placement.node)
                .or(entry),
            StringFetchMode::FirstExcept => match on_page.next() {
                Some(_) => None,
                None => entry,
            },
            // `first`, and any keyword added later, which the spec defaults
            // to `first`.
            _ => on_page.next().map(|placement| placement.node).or(entry),
        }
    }
}

/// In-document nodes in document order, each with the position just past
/// its subtree.
///
/// The `::before` and `::after` of an element that rendered something (it has
/// pages in `rendered_pages`) are entries of their own: the `::before` comes
/// right after the element and before its children, the `::after` after its
/// last child and before the element's subtree ends. They are not nodes of the
/// document; their ids are those of [`generated_node_id`].
fn preorder(
    document: &Document,
    rendered_pages: &HashMap<usize, (u32, u32)>,
) -> Vec<(usize, usize)> {
    let mut before = std::collections::HashSet::new();
    let mut after = std::collections::HashSet::new();
    for &key in rendered_pages.keys() {
        match generated_origin(key) {
            Some((owner, PseudoElem::Before)) => {
                before.insert(owner);
            }
            Some((owner, PseudoElem::After)) => {
                after.insert(owner);
            }
            _ => {}
        }
    }
    let mut order = Vec::new();
    // (node, index in `order` once entered); a node is closed after its
    // children by a second visit.
    let mut stack = vec![(document.root_index(), false)];
    let mut open = Vec::new();
    while let Some((id, closing)) = stack.pop() {
        if closing {
            let start = open.pop().unwrap_or_default();
            if after.contains(&id) {
                order.push((generated_node_id(id, PseudoElem::After), order.len() + 1));
            }
            let end = order.len();
            if let Some(entry) = order.get_mut(start) {
                *entry = (id, end);
            }
            continue;
        }
        let node = &document.nodes[id];
        if id != document.root_index() && !node.is_in_document() {
            continue;
        }
        open.push(order.len());
        order.push((id, order.len() + 1));
        if before.contains(&id) {
            order.push((generated_node_id(id, PseudoElem::Before), order.len() + 1));
        }
        stack.push((id, true));
        for &child in node.children.iter().rev() {
            stack.push((child, false));
        }
    }
    order
}

/// The page box of one page with its margins, padding and border resolved.
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(hidden)]
pub struct ResolvedPageGeometry {
    /// The page box.
    pub page_box: PageBox,
    /// The page margins.
    pub margins: PageMargins,
    /// The page box's border and padding, inside the margins.
    pub content_insets: PageContentInsets,
    /// The page area: the page box less its margins and content insets.
    pub content_box: PaintRect,
}

/// Resolve the margins and content insets `page` sets on `page_box`.
#[doc(hidden)]
pub fn resolve_page_geometry(page: &PageCascadeResult, page_box: PageBox) -> ResolvedPageGeometry {
    let margins = page_margins_for_page(page, page_box);
    let content_insets = page_content_insets_for_page(page, page_box);
    let content_box = PaintRect::new(
        margins.left + content_insets.left,
        margins.top + content_insets.top,
        content_insets.page_area_width(margins, page_box),
        content_insets.page_area_height(margins, page_box),
    );
    ResolvedPageGeometry {
        page_box,
        margins,
        content_insets,
        content_box,
    }
}

/// A running element laid out on its own by [`layout_running_element`].
///
/// [`Self::document`] is a copy of the source document that holds only the
/// element's subtree and its ancestors, numbered on its own, and laid out as
/// one page of [`Self::slice`]. The top-left content edge of the element's
/// containing block is the page origin `(0, 0)`.
#[derive(Debug)]
#[doc(hidden)]
pub struct RunningElementPage {
    /// For each node of [`Self::document`], the node of the source document
    /// it was copied from.
    pub source_nodes: Vec<usize>,
    /// The laid-out copy.
    pub document: Document,
    /// The copy's cascade.
    pub cascade: CascadeResult,
    /// The copy's one page.
    pub slice: PageSlice,
    /// The page: the containing block's width by [`Self::height`], with no
    /// page margins.
    pub geometry: ResolvedPageGeometry,
    /// Height from the containing block's top edge to the bottom margin edge
    /// of the element.
    pub height: f32,
}

/// The width a running element is laid out at for a requested `width`:
/// negative and non-finite widths lay out at 0.
#[doc(hidden)]
pub fn used_running_element_width(width: f32) -> f32 {
    if width.is_finite() && width > 0.0 {
        width
    } else {
        0.0
    }
}

/// Lay running element `node` of `source` out on its own at `width` CSS px,
/// clamped by [`used_running_element_width`].
///
/// `source` is the laid-out document: its replaced elements already carry
/// their resolved intrinsic sizes, so nothing is fetched again. Only the
/// element's subtree and its ancestors stay in the copy that is laid out;
/// the ancestors keep what they pass down by inheritance and lose their own
/// boxes, so the element's containing block is `width` wide. The element is
/// laid out with its own computed values, which it inherits from its place
/// in the document (CSS GCPM 3 §1.2.1). `None` when `node` is not a running
/// element.
#[doc(hidden)]
pub fn layout_running_element(
    source: &Document,
    cascade: &CascadeResult,
    node: NodeId,
    width: f32,
) -> Result<Option<RunningElementPage>, LayoutError> {
    let width = used_running_element_width(width);
    let index = node.0 as usize;
    let Some(template) = cascade
        .computed
        .get(index)
        .and_then(|computed| computed.running_templates.first())
    else {
        return Ok(None);
    };
    // The element's ancestors from the root down, then its subtree in
    // preorder, copied out of the document with the cascade renumbered to
    // match.
    let mut nodes: Vec<_> = source.ancestors(index).collect();
    nodes.reverse();
    let ancestor_count = nodes.len();
    let mut stack = vec![index];
    while let Some(id) = stack.pop() {
        nodes.push(id);
        if let Some(n) = source.get_node(id) {
            stack.extend(n.children.iter().rev().copied());
        }
    }
    let mut document = source.extract_nodes(&nodes);
    document.mark_in_document_flags();
    // The copy's root element and body hold only the element, so they are
    // as tall as it is, not the measuring page.
    document.skips_quirks_fill = true;
    let mut cascade = cascade.extract(&nodes);
    let index = ancestor_count;

    for ancestor in 0..index {
        // What the ancestor passes down by inheritance, without its own box.
        let mut boxless = ComputedValues::inherit_from(&cascade.computed[ancestor]);
        boxless.display = DisplayValue::Block;
        cascade.computed.set(ancestor, boxless);
    }
    {
        let element = &mut cascade.computed[index];
        element.display = template.display;
        element.running_templates.clear();
        element.position = PositionValue::Static;
        element.float = FloatValue::None;
        element.break_before = BreakBetween::Auto;
        element.break_after = BreakBetween::Auto;
    }
    // No @page margins: the containing block is the whole measuring page.
    // Replacing the page also gives the copy its own cascade generation, so
    // layout state cached against the source cascade is not reused.
    cascade.replace_page(PageCascadeResult::default());

    let mut page_box = PageBox::new();
    page_box.width = width;
    page_box.height = MEASURE_HEIGHT;
    let control = PageLayoutControl::new(Some(1));
    let slices = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box,
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&control),
            ..Default::default()
        },
    )?;
    let Some(slice) = slices.into_iter().next() else {
        return Ok(None); // cov:ignore: a document with a body always emits a page slice.
    };
    let measuring = resolve_page_geometry(&cascade.page, page_box);
    let pages = std::slice::from_ref(&slice);
    let geometries = [(
        measuring.page_box,
        measuring.margins,
        measuring.content_insets,
    )];
    document.project_pages_with_control(&cascade, page_box, pages, &geometries, &control)?;

    // Margin percentages refer to the containing block's width.
    let margin_bottom = crate::layout::used_computed_length_percentage_or_auto(
        &cascade.computed[index].margin.bottom,
        width,
    )
    .unwrap_or(0.0)
    .max(0.0);
    let height = document
        .page_fragments(0)
        .filter(|fragment| fragment.node().0 as usize >= index)
        .map(|fragment| {
            let rect = fragment.paint_rect();
            rect.y + rect.height
        })
        .fold(0.0_f32, f32::max)
        + margin_bottom;

    let mut used_box = PageBox::new();
    used_box.width = width;
    used_box.height = height;
    let geometry = resolve_page_geometry(&cascade.page, used_box);
    Ok(Some(RunningElementPage {
        source_nodes: nodes,
        document,
        cascade,
        slice,
        geometry,
        height,
    }))
}

/// The string value of element `idx`: the text that a bare `content()` or
/// `content(text)` in `string-set` assigns, and that a page-margin
/// `element()` shows as text.
///
/// Approximates CSS GCPM 3 §1.1.1.1's "the string value of the element,
/// determined as if `white-space: normal` had been set". The spec gives no
/// normative algorithm for "string value" beyond that sentence, so this
/// concatenates every descendant [`NodeData::Text`] node's character data
/// in document order (skipping any subtree with `IS_IN_DOCUMENT` cleared)
/// and collapses runs of [`is_css_document_white_space`] characters to a
/// single space with both ends trimmed.
///
/// Deliberately neither [`str::split_ascii_whitespace`] nor
/// [`str::split_whitespace`]: the former's Rust-defined ASCII whitespace set
/// additionally includes U+000C FORM FEED, and the latter's Unicode
/// `White_Space` set additionally includes U+00A0 NO-BREAK SPACE. CSS Text 3
/// §4.1 <https://www.w3.org/TR/css-text-3/#white-space-rules> scopes
/// `white-space: normal` collapsing to "spaces (U+0020), tabs (U+0009), and
/// segment breaks" only, and §4
/// <https://www.w3.org/TR/css-text-3/#white-space-processing> requires every
/// other control character — form feed included — to "be rendered as a
/// visible glyph", not collapsed or stripped. See
/// [`is_css_document_white_space`]'s doc for the full character set and its
/// citations.
///
/// Does not include generated content (`::before`/`::after`) — that's
/// `content(before)` / `content(after)`'s job.
///
/// The value keeps at most `MAX_GENERATED_TEXT_BYTES`, and the walk stops
/// once it is full.
#[doc(hidden)]
pub fn element_string_value(doc: &Document, idx: usize) -> String {
    element_string_text(doc, idx).0
}

/// The value of `element_string_value`, and whether the walk left text out
/// because the value was full.
#[doc(hidden)]
pub fn element_string_text(doc: &Document, idx: usize) -> (String, bool) {
    let mut value = String::new();
    // Whether white space separates the text taken so far from the next
    // character that is not white space.
    let mut space = false;
    let mut stack: Vec<usize> = vec![idx];
    while let Some(idx) = stack.pop() {
        // Subtrees out of the document add nothing.
        let Some(node) = doc.get_node(idx).filter(|node| node.is_in_document()) else {
            continue;
        };
        if let NodeData::Text(t) = &node.data {
            for character in t.text_content.as_str().chars() {
                if is_css_document_white_space(character) {
                    space = !value.is_empty();
                    continue;
                }
                let separator = usize::from(space);
                if value.len() + separator + character.len_utf8() > MAX_GENERATED_TEXT_BYTES {
                    return (value, true);
                }
                if space {
                    value.push(' ');
                    space = false;
                }
                value.push(character);
            }
        }
        // Reverse-push children so that the stack pops them in document
        // order; a stack rather than recursion keeps a deeply nested DOM
        // from exhausting the call stack.
        for &child in node.children.iter().rev() {
            stack.push(child);
        }
    }
    (value, false)
}

/// The most bytes of text that a named string, the text of a running
/// element, the generated text of a page-margin box and a consumer text
/// value keep. Content lists can repeat `content()`, `string()`,
/// `element()` and `attr()` without limit, and each repeat would copy the
/// whole referenced text again; the text beyond this is dropped.
#[doc(hidden)]
pub const MAX_GENERATED_TEXT_BYTES: usize = 4096;

/// Append `text` to `out` while `out` stays within `limit` bytes, cutting
/// `text` at a character boundary. Returns whether `out` has room left.
#[doc(hidden)]
pub fn push_capped(out: &mut String, text: &str, limit: usize) -> bool {
    let room = limit.saturating_sub(out.len());
    if text.len() <= room {
        out.push_str(text);
        return out.len() < limit;
    }
    let mut end = room;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    out.push_str(&text[..end]);
    false
}

/// The text that the `string-set` value `components` of element `idx` gives a
/// named string (CSS GCPM 3 §1.1.1 `<content-list>`,
/// <https://www.w3.org/TR/css-gcpm-3/#content-list>): its literals, its
/// `content()` as the element's string value, its attributes, and the values
/// of the counters in `counters` in the styles of `registry`. Other
/// components add nothing. The flag tells whether the value is full: an
/// item was cut or left out, or the value reached the limit, so text that
/// follows a reference to it must not fill the room.
pub(crate) fn string_set_value(
    doc: &Document,
    idx: usize,
    components: &[ContentComponent],
    counters: &impl CounterSnapshotLookup,
    registry: &CounterStyleRegistry,
) -> (String, bool) {
    let mut value = String::new();
    // Repeated `content()` items share one walk of the element.
    let mut element_value = None;
    for component in components {
        let room = match component {
            ContentComponent::Content { .. } => {
                let (text, cut) =
                    element_value.get_or_insert_with(|| element_string_text(doc, idx));
                // Text the walk left out ends the value, so it stays a prefix.
                push_capped(&mut value, text, MAX_GENERATED_TEXT_BYTES) && !*cut
            }
            _ => {
                let text = content_components_to_text_with_quotes::<&str, _>(
                    doc,
                    idx,
                    std::slice::from_ref(component),
                    &[],
                    false,
                    counters,
                    registry,
                )
                .unwrap_or_default();
                if matches!(
                    component,
                    ContentComponent::Counter { .. } | ContentComponent::Counters { .. }
                ) {
                    // A counter value is not cut: one that does not fit
                    // ends the value.
                    if value.len() + text.len() > MAX_GENERATED_TEXT_BYTES {
                        return (value, true);
                    }
                    value.push_str(&text);
                    value.len() < MAX_GENERATED_TEXT_BYTES
                } else {
                    push_capped(&mut value, &text, MAX_GENERATED_TEXT_BYTES)
                }
            }
        };
        if !room {
            return (value, true);
        }
    }
    (value, false)
}

/// The text element `idx` gives the named string `name`, and whether the
/// value is full, or `None` when it does not set that name. An element that
/// sets a name more than once gives the value of the last assignment.
pub(crate) fn string_set_text(
    doc: &Document,
    cascade: &CascadeResult,
    idx: usize,
    name: &str,
) -> Option<(String, bool)> {
    let (_, components) = cascade
        .computed
        .get(idx)?
        .string_set
        .iter()
        .rfind(|(set, _)| set == name)?;
    let snapshots = doc.shared_compact_counter_snapshots(cascade).ok();
    Some(string_set_value(
        doc,
        idx,
        components,
        &element_counters(snapshots.as_deref(), idx),
        &cascade.counter_styles,
    ))
}

/// The predicate behind [`element_string_value`]'s whitespace
/// collapsing: CSS Text 3's [document white space
/// characters](https://www.w3.org/TR/css-text-3/#white-space-rules) —
/// "spaces (U+0020), tabs (U+0009), and segment breaks" (§4.1) — plus
/// carriage return (U+000D), which §4
/// <https://www.w3.org/TR/css-text-3/#white-space-processing> states is
/// "treated identically to spaces (U+0020) in all respects", even though CR
/// is not itself a segment break (a segment break is line feed (U+000A) for
/// HTML-parsed content, per the same section).
///
/// CR-inclusion is not dead weight against some non-HTML-normalized
/// [`Document`]: an HTML parser folds a *literal* CR/CRLF byte in the source
/// to LF during input-stream preprocessing, but a numeric character
/// reference such as `&#x0D;` is decoded to U+000D during tokenization,
/// *after* that normalization step, so a real DOM text node produced by a
/// conformant parser can and does contain a literal U+000D. §4's own
/// closing sentence on this point: "the character is preserved — and the
/// above rule observable — when encoded using an escape sequence
/// (`&#x0d;`)."
///
/// **Deliberately excludes form feed (U+000C)**, unlike
/// [`char::is_ascii_whitespace`] / [`str::split_ascii_whitespace`]: §4's
/// control-character rule requires every Unicode category `Cc` control
/// character "other than tabs (U+0009), line feeds (U+000A), carriage
/// returns (U+000D) and sequences that form a segment break" — form feed
/// included — to "be rendered as a visible glyph", i.e. treated as ordinary
/// text, not collapsed or trimmed away.
fn is_css_document_white_space(c: char) -> bool {
    matches!(c, '\u{0020}' | '\u{0009}' | '\u{000A}' | '\u{000D}')
}

#[cfg(test)]
mod tests;
