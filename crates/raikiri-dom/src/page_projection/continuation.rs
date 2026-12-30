//! Where a page's content begins in source order.
//!
//! The paginator lays the whole document out once at one inline size. When a
//! later page has a different content width, a caller lays a copy of the
//! document out again at that width and resumes from the source position at
//! which the page began in the first layout. This module finds that position
//! on a projected page, measures it in another layout, and prepares the
//! cascade of the relayout so that nothing before the position adds a break.

use super::records::{PageFragmentItem, PageFragmentKind};
use crate::Document;
use crate::layout::is_floating_box_for_pagination;
use raikiri_style::CascadeResult;
use raikiri_style::property::{BreakBetween, BreakInside, DisplayValue, PageValue, PositionValue};
use raikiri_traits::{NodeId, NodeKind};
use std::cell::OnceCell;

/// Prepare from the final layout, before publishing the page snapshot.
pub(super) fn prepare_lines(
    document: &Document,
    pages: &[super::records::PageFragment],
    work: &mut crate::layout::ProjectionWork<'_, '_>,
) -> Result<
    Option<std::sync::Arc<crate::layout::ifc::text_lines::TextLineIndex>>,
    raikiri_traits::LayoutError,
> {
    let mut lines = crate::layout::ifc::text_lines::TextLineIndex::default();
    for page in pages {
        for item in &page.items {
            work.check()?;
            if item.kind == PageFragmentKind::Text {
                lines.prepare_for(document, item.node_id.0 as usize, || work.check())?;
            }
        }
    }
    Ok((!lines.is_empty()).then(|| std::sync::Arc::new(lines)))
}

/// A box that crosses the start of a page: it began on an earlier page.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct CrossingBox {
    /// The box's node.
    pub node: NodeId,
    /// How many fragments the box has on the pages before the page.
    pub earlier_fragments: u32,
    /// Offset of the box's top from the page's content origin; negative,
    /// as the box began above the page.
    pub top: f32,
}

/// The first content of a page, in source order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PageStartToken {
    /// The page begins with the first fragment of this node: a block-level
    /// box, or a text node whose paragraph starts on the page.
    Node(usize),
    /// The page begins inside a paragraph, with the line whose first source
    /// text is byte `offset` of text node `text`.
    Line {
        /// Text node holding the first character of the line.
        text: usize,
        /// UTF-8 byte offset of that character within the text node.
        offset: u32,
    },
}

impl PageStartToken {
    /// Translate a page start between node arenas, preserving its line offset.
    #[doc(hidden)]
    pub fn map_node(self, map: impl FnOnce(usize) -> Option<usize>) -> Option<Self> {
        Some(match self {
            Self::Line { text, offset } => Self::Line {
                text: map(text)?,
                offset,
            },
            Self::Node(id) => Self::Node(map(id)?),
        })
    }

    /// The node the token belongs to.
    pub fn node(self) -> usize {
        match self {
            Self::Node(node) | Self::Line { text: node, .. } => node,
        }
    }
}

/// Where a page's content begins, and how far below the page's content
/// origin that content starts.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PageStart {
    /// The first content of the page.
    pub token: PageStartToken,
    /// Block offset of the token's top edge from the page's content origin,
    /// in CSS px. Non-zero when a repeated header or a preserved margin comes
    /// first.
    pub offset: f32,
}

/// The tree-order position of every node reachable from the document root,
/// indexed by node id; `u32::MAX` for the others.
fn tree_positions(document: &Document) -> Vec<u32> {
    let mut order = vec![u32::MAX; document.nodes.len()];
    for (position, id) in document.preorder(document.root).enumerate() {
        order[id] = u32::try_from(position).unwrap_or(u32::MAX);
    }
    order
}

/// Whether `node` or one of its ancestors is laid out outside the normal
/// flow, so its start does not mark where the flow of a page begins. A box
/// the painter moves down by a relative offset layout left to it, such as a
/// relatively positioned table cell, is printed on the pages its painted
/// position reaches, away from where layout put it in the flow.
fn outside_normal_flow(document: &Document, cascade: &CascadeResult, node: usize) -> bool {
    outside_flow(document, cascade, node, true)
}

/// Whether `node` is outside the normal flow of its page for a reason
/// other than a float around it, or, with `floats`, for any reason.
fn outside_flow(document: &Document, cascade: &CascadeResult, node: usize, floats: bool) -> bool {
    document.inclusive_ancestors(node).any(|id| {
        document.nodes[id].kind() == NodeKind::Element
            && cascade.computed.get(id).is_some_and(|_| {
                (floats && is_floating_box_for_pagination(document, cascade, id))
                    || matches!(
                        document.nodes[id].position(),
                        PositionValue::Absolute | PositionValue::Fixed | PositionValue::Running(_)
                    )
                    || crate::layout::painter_relative_shift_y(document, cascade, id) != 0.0
            })
    })
}

/// Whether `float` sits beside `rect` on the same page: they share some of
/// their height, and neither reaches across the other's side.
fn beside(rect: super::records::PageFragmentRect, float: super::records::PageFragmentRect) -> bool {
    let shares_height = rect.y < float.y + float.height && float.y < rect.y + rect.height;
    let apart = float.x + float.width <= rect.x || rect.x + rect.width <= float.x;
    shares_height && apart && float.width > 0.0 && float.height > 0.0
}

/// The first DOM text of paragraph line `line` of the inline formatting
/// root `root`, as a text node and a byte offset in it.
pub(crate) fn line_start(document: &Document, root: usize, line: usize) -> Option<(usize, u32)> {
    line_source(document, root, line).map(|(start, _)| start)
}

// Capture the original line position before pagination moved it across a break.
fn line_source(document: &Document, root: usize, line: usize) -> Option<((usize, u32), f32)> {
    let lines = document
        .ifc_layout_node(root)?
        .ifc
        .as_ref()?
        .lines
        .as_ref()?;
    let line = lines.lines.get(line)?;
    let (node, range) = line.owners().next()?;
    Some(((node.0 as usize, range.start), line.block_offset()))
}

/// A page start in page coordinates and, for text, in its original paragraph.
#[doc(hidden)]
pub struct PageTokenPosition {
    /// Distance from the page's content origin after pagination.
    pub page_offset: f32,
    /// Paragraph root and distance from its content top before pagination.
    pub paragraph: Option<(usize, f32)>,
}

impl Document {
    /// Carry shaping scratch space and font caches between windows of a
    /// single layout. The shaped paragraphs stay with their original nodes.
    #[doc(hidden)]
    pub fn swap_continuation_context(&mut self, context: &mut shodo::LayoutContext) {
        if let Some(state) = &mut self.ifc {
            std::mem::swap(context, &mut state.layout_cx);
        }
    }

    /// Seed the next layout with plain paragraphs from the preceding window
    /// of the same immutable document, font collection and element cascade.
    /// Call after preparing the resume token and before laying out the window.
    #[doc(hidden)]
    pub fn inherit_continuation_paragraphs(
        &mut self,
        cascade: &CascadeResult,
        previous: &Self,
        old: &CascadeResult,
    ) {
        use crate::layout::ifc::projection::language_of;
        use crate::layout::ifc::root::{RetainedKey, WindowParagraphs};
        let plain = |styles: &CascadeResult| {
            styles.pseudo.is_empty()
                && !styles.has_first_line_styles()
                && !styles.has_first_letter_styles()
        };
        if !plain(cascade) || !plain(old) {
            return;
        }
        let Some(state) = &self.ifc else { return };
        let key = RetainedKey::new(self, cascade, state);
        let mut shared = Vec::new();
        for id in 0..self.node_count().min(previous.node_count()) {
            let before = &previous.nodes[id];
            let Some(root) = &before.ifc else { continue };
            let [text] = before.children.as_slice() else {
                continue;
            };
            let text = *text;
            // Shodo stores the local text node and its byte offsets. Even
            // identical words cannot be shared across different owner IDs.
            if self.nodes[id].children != before.children
                || previous.nodes[text].kind() != NodeKind::Text
                || self.nodes[text].kind() != NodeKind::Text
                || self.nodes[text].text_content() != previous.nodes[text].text_content()
                || !std::ptr::eq(&cascade.computed[id], &old.computed[id])
                || cascade.computed[id].display != DisplayValue::Block
                || self
                    .continuation_break
                    .is_some_and(|(node, _)| node == text)
                || previous
                    .continuation_break
                    .is_some_and(|(node, _)| node == text)
                || !root.text_nowrap.contains_key(&(text as u64))
                || language_of(self, id) != language_of(previous, id)
                || root.paragraph.font_is_stale()
            {
                continue;
            }
            if shared.is_empty() {
                shared.resize(self.node_count(), None);
            }
            shared[id] = Some(root.paragraph.clone());
        }
        if let Some(state) = &mut self.ifc {
            state.window_paragraphs = (!shared.is_empty()).then_some(WindowParagraphs {
                key,
                paragraphs: shared,
            });
        }
    }

    /// Reuse complete paragraphs of text, spans and strong elements from the
    /// first layout of this immutable document. Both layouts must use the
    /// same fonts and limits.
    /// Call after setting the resume token and before laying out the window.
    #[doc(hidden)]
    pub fn inherit_continuation_spans(
        &mut self,
        cascade: &CascadeResult,
        first: &Self,
        original: &CascadeResult,
    ) {
        use crate::layout::ifc::root::{RetainedKey, WindowParagraphs};

        let Some(state) = &self.ifc else { return };
        if !self.is_continuation_window()
            || first.has_window_ids()
            || [cascade, original].iter().any(|styles| {
                !styles.pseudo.is_empty()
                    || styles.has_first_line_styles()
                    || styles.has_first_letter_styles()
            })
        {
            return;
        }
        let key = RetainedKey::new(self, cascade, state);
        let mut shared = self
            .ifc
            .as_mut()
            .and_then(|state| state.window_paragraphs.take())
            .filter(|window| window.key == key)
            .map(|window| window.paragraphs)
            .unwrap_or_default();
        for id in 0..self.node_count() {
            // A paragraph taken directly from the preceding window already
            // uses the right local node IDs.
            if self.nodes[id].children.is_empty()
                || shared.get(id).is_some_and(Option::is_some)
                || cascade.computed[id].display != DisplayValue::Block
            {
                continue;
            }
            let Some(source) = self.source_node_index(id) else {
                continue;
            };
            let Some(root) = first.get_node(source).and_then(|node| node.ifc.as_ref()) else {
                continue;
            };
            if !self.matches_inline_block(id, cascade, first, source, original) {
                continue;
            }
            let Some(paragraph) = root.paragraph.try_rebind_nodes(|node| {
                let local = self.local_node_index(usize::try_from(node.0).ok()?)?;
                Some(shodo::node::NodeId(local as u64))
            }) else {
                continue;
            };
            if shared.is_empty() {
                shared.resize(self.node_count(), None);
            }
            shared[id] = Some(paragraph);
        }
        if let Some(state) = &mut self.ifc {
            state.window_paragraphs = (!shared.is_empty()).then_some(WindowParagraphs {
                key,
                paragraphs: shared,
            });
        }
    }

    fn matches_inline_block(
        &self,
        id: usize,
        cascade: &CascadeResult,
        first: &Self,
        source: usize,
        original: &CascadeResult,
    ) -> bool {
        use crate::layout::ifc::projection::language_of;
        use raikiri_style::property::FloatValue;

        let children = &self.nodes[id].children;
        let before = &first.nodes[source].children;
        let same_style = |local: usize, old: usize| {
            std::ptr::eq(&cascade.computed[local], &original.computed[old])
                && language_of(self, local) == language_of(first, old)
        };
        let same_text = |local: usize, old: usize| {
            self.source_node_index(local) == Some(old)
                && self.nodes[local]
                    .text_content()
                    .is_some_and(|text| first.nodes[old].text_content() == Some(text))
        };
        // A resumed line may start partway through the first text node.
        // Source IDs alone cannot establish equal shaping input there.
        if self
            .continuation_break
            .is_some_and(|(node, _)| self.is_ancestor_or_self(id, node))
            || first
                .continuation_break
                .is_some_and(|(node, _)| first.is_ancestor_or_self(source, node))
            || children.len() != before.len()
            || !same_style(id, source)
        {
            return false;
        }
        if let [text] = children.as_slice() {
            return same_text(*text, before[0]);
        }
        let mut has_inline = false;
        for (&local, &old) in children.iter().zip(before) {
            if same_text(local, old) {
                continue;
            }
            let node = &self.nodes[local];
            let previous = &first.nodes[old];
            let style = &cascade.computed[local];
            if self.source_node_index(local) != Some(old)
                || !matches!(node.tag_name(), Some("span" | "strong"))
                || previous.tag_name() != node.tag_name()
                || style.display != DisplayValue::Inline
                || style.position != PositionValue::Static
                || style.float != FloatValue::None
                || !same_style(local, old)
                || !matches!((node.children.as_slice(), previous.children.as_slice()),
                    ([text], [old_text]) if same_text(*text, *old_text))
            {
                return false;
            }
            has_inline = true;
        }
        has_inline
    }

    /// The block boundary used to build a compact window, in local IDs.
    /// This survives retirement without consulting discarded line indices.
    #[doc(hidden)]
    pub fn window_block_start(&self) -> Option<PageStart> {
        let (node, offset) = self.continuation_margin?;
        Some(PageStart {
            token: PageStartToken::Node(node),
            offset,
        })
    }

    /// Retire a compact window once the following page has resumed.
    /// Only the first page and its saved block boundary may be read
    /// afterwards. Do not search for another break in the retired window.
    #[doc(hidden)]
    pub fn finish_continuation_window(&mut self, page: u32, cascade: &CascadeResult) {
        self.page_projection.continuation_lines = None;
        if !cascade.pseudo.is_empty() {
            return;
        }
        // Local IDs follow preorder. Keep the prefix through the last
        // placement, including text painting outside its box. A later
        // plain paragraph has no inline descendants or generated content
        // whose geometry could still be queried by the retained page.
        let last = self
            .page_fragments(page)
            .map(|fragment| fragment.node().0 as usize)
            .chain(self.page_text_roots(page))
            .max()
            .unwrap_or(0);
        for id in last.saturating_add(1)..self.node_count() {
            let node = &self.nodes[id];
            if node.ifc.is_some()
                && node.display() == DisplayValue::Block
                && let [child] = node.children.as_slice()
                && self.nodes[*child].kind() == NodeKind::Text
            {
                self.nodes[id].ifc = None;
            }
        }
    }

    /// Where projected page `page_index` begins in source order.
    ///
    /// Reads the projection of the most recent
    /// `Document::project_pages_with_control`. Repeated content, boxes
    /// outside the normal flow and inline-level boxes are skipped. Returns
    /// `None` when the page has no starting content this function can name,
    /// for example a page that only continues one tall box or float, or one
    /// that starts inside a multicolumn container.
    pub fn page_start(&self, cascade: &CascadeResult, page_index: u32) -> Option<PageStart> {
        self.first_page_start(cascade, [page_index])
            .map(|(_, start)| start)
    }

    /// The first of the projected pages `page_indices`, in the order given,
    /// whose start [`Document::page_start`] can name, with that start.
    ///
    /// Walks the document's source order once for all the pages.
    pub fn first_page_start(
        &self,
        cascade: &CascadeResult,
        page_indices: impl IntoIterator<Item = u32>,
    ) -> Option<(u32, PageStart)> {
        self.first_page_start_in_floats(cascade, page_indices, &[])
    }

    /// [`Document::first_page_start`], where a page of `in_floats` that
    /// holds nothing of the normal flow, only floats going on from an
    /// earlier page, starts in the first of those floats. Only a layout that
    /// keeps those floats whole, and leaves out the content before them,
    /// can resume there.
    pub fn first_page_start_in_floats(
        &self,
        cascade: &CascadeResult,
        page_indices: impl IntoIterator<Item = u32>,
        in_floats: &[u32],
    ) -> Option<(u32, PageStart)> {
        let order = tree_positions(self);
        // Negative margins can put many boxes above the page. Share the
        // lazy body lookup across candidates, pages and the float fallback.
        let body = OnceCell::new();
        page_indices.into_iter().find_map(|page_index| {
            let floats = in_floats.contains(&page_index);
            Some((
                page_index,
                self.page_start_in(cascade, page_index, &order, floats, &body)?,
            ))
        })
    }

    /// [`Document::page_start`], given the source order `order` of
    /// [`tree_positions`].
    fn page_start_in(
        &self,
        cascade: &CascadeResult,
        page_index: u32,
        order: &[u32],
        in_floats: bool,
        body: &OnceCell<Option<usize>>,
    ) -> Option<PageStart> {
        let page = self.page_projection.page(page_index)?;
        // Floats that began on an earlier page and go on on this one.
        let continued_floats: Vec<usize> = page
            .items
            .iter()
            .filter(|item| !item.is_repeat && item.fragment_index > 0)
            .map(|item| item.node_id.0 as usize)
            .filter(|&node| is_floating_box_for_pagination(self, cascade, node))
            .collect();
        let first_start = |in_flow: bool| {
            page.items
                .iter()
                .filter(|item| !item.is_repeat && !item.is_table_header_repeat)
                .filter_map(|item| Some((item, self.item_start(item, body)?)))
                .filter(|(item, _)| {
                    let node = item.node_id.0 as usize;
                    if in_flow {
                        !outside_normal_flow(self, cascade, node)
                    } else {
                        !outside_flow(self, cascade, node, false)
                            && self
                                .inclusive_ancestors(node)
                                .any(|id| continued_floats.contains(&id))
                    }
                })
                .min_by_key(|(item, _)| order[item.node_id.0 as usize])
                .map(|(_, start)| start)
        };
        // A page that holds nothing of the normal flow but floats going on
        // from an earlier page starts in the first of them.
        let mut start = match first_start(true) {
            Some(start) => start,
            None if in_floats => first_start(false)?,
            None => return None,
        };
        let in_floats = in_floats && outside_normal_flow(self, cascade, start.token.node());
        let target = start.token.node();
        // Columns are balanced over their whole container, so content
        // inside one cannot resume from a single page start.
        let in_columns = self
            .ancestors(target)
            .any(|id| self.nodes[id].multicol.is_some());
        // Generated `::after` text of a box that began on an earlier page and
        // ends in the flow before the token is content of the page that no
        // token names: a relayout from the token would leave it out.
        let generated_tail_before = page.items.iter().any(|item| {
            let node = item.node_id.0 as usize;
            !item.is_repeat
                && item.fragment_index > 0
                && !self.is_ancestor_or_self(node, target)
                && !outside_flow(self, cascade, node, !in_floats)
                && crate::generated_content::is_in_flow_generated_text(
                    cascade,
                    node,
                    raikiri_style::PseudoElem::After,
                )
        });
        if in_columns || generated_tail_before {
            return None;
        }
        // A line that the earlier layout let straddle the page's top edge
        // starts the resumed page at its top. Other space above the token is
        // reproduced only when it is a margin or a repeated header: the tail
        // of a box that started on an earlier page ends elsewhere in another
        // layout, so a page with such a tail starts at the token instead.
        start.offset = start.offset.max(0.0);
        let continues_above = page.items.iter().any(|item| {
            let node = item.node_id.0 as usize;
            !item.is_repeat
                && !item.is_table_header_repeat
                && item.fragment_index > 0
                && item.rect.y < start.offset
                && !self.is_ancestor_or_self(node, target)
                && !self.is_ancestor_or_self(target, node)
        });
        if continues_above {
            start.offset = 0.0;
        }
        Some(start)
    }

    /// The page start `item` names when it is the first content of its
    /// page: the first fragment of a block-level box, or a text line.
    fn item_start(
        &self,
        item: &PageFragmentItem,
        body: &OnceCell<Option<usize>>,
    ) -> Option<PageStart> {
        let node = item.node_id.0 as usize;
        match item.kind {
            PageFragmentKind::Box | PageFragmentKind::Replaced => {
                let block_level = !self.nodes[node].in_ifc_subtree() && node != self.root;
                // A narrower continuation can push a sliver of the body
                // onto a later page. When drop_uncrossed_body removed the
                // leading piece, that sliver is numbered zero even though
                // its flow origin precedes the page. Keep it for painting,
                // but never restart the document there. Use the same
                // tolerance as drop_uncrossed_body.
                if item.fragment_index == 0
                    && item.flow_box_y < -0.01
                    && self.earlier_fragments.is_some()
                    && *body.get_or_init(|| crate::layout::find_body(self)) == Some(node)
                {
                    return None;
                }
                (item.fragment_index == 0 && block_level).then_some(PageStart {
                    token: PageStartToken::Node(node),
                    offset: item.flow_box_y,
                })
            }
            PageFragmentKind::Text => {
                let lines = self
                    .page_projection
                    .continuation_lines
                    .as_deref()?
                    .get(node)?;
                let first = lines.lines.first()?;
                let line = lines.lines.get(item.line_range?.start as usize)?;
                let token = match line.line {
                    0 => PageStartToken::Node(node),
                    index => {
                        let (text, offset) = line_start(self, lines.root, index)?;
                        PageStartToken::Line { text, offset }
                    }
                };
                Some(PageStart {
                    token,
                    offset: item.flow_box_y + (line.top - first.top),
                })
            }
        }
    }

    /// The nodes whose content starts on projected page `page_index`, or
    /// continues onto it outside the normal flow, such as a float that
    /// starts on an earlier page, but come before `token` in source order,
    /// apart from the token's ancestors, in source order. `cascade` is the
    /// one the document was laid out with.
    ///
    /// A relayout that resumes at the token compares these with the earlier
    /// layout's, so that content the earlier layout ended before the page,
    /// such as a float hanging below its block, does not spill onto it.
    pub fn page_content_before(
        &self,
        cascade: &CascadeResult,
        page_index: u32,
        token: PageStartToken,
    ) -> Vec<usize> {
        let Some(page) = self.page_projection.page(page_index) else {
            return Vec::new();
        };
        let order = tree_positions(self);
        let target = token.node();
        let mut nodes: Vec<usize> = page
            .items
            .iter()
            .filter(|item| !item.is_repeat && !item.is_table_header_repeat)
            // An empty box shows nothing wherever it lands.
            .filter(|item| {
                item.rect.height > 0.0
                    && (item.fragment_index == 0
                        || outside_normal_flow(self, cascade, item.node_id.0 as usize))
            })
            .map(|item| item.node_id.0 as usize)
            .filter(|&node| order[node] < order[target] && !self.is_ancestor_or_self(node, target))
            .collect();
        nodes.sort_by_key(|&node| order[node]);
        nodes.dedup();
        nodes
    }

    /// Block offset of `token`'s top edge from the content origin of
    /// projected page `page_index`, or `None` when the page does not hold
    /// the token's start.
    ///
    /// A `Line` token is found only when a paragraph line starts at exactly
    /// its text position, which [`Document::set_continuation_break`] ensures.
    pub fn page_token_offset(&self, page_index: u32, token: PageStartToken) -> Option<f32> {
        self.page_token_position(page_index, token)
            .map(|p| p.page_offset)
    }

    /// Resolve both offsets while matching the same source position.
    #[doc(hidden)]
    pub fn page_token_position(
        &self,
        page_index: u32,
        token: PageStartToken,
    ) -> Option<PageTokenPosition> {
        let page = self.page_projection.page(page_index)?;
        let node = token.node();
        page.items
            .iter()
            .filter(|item| {
                item.node_id.0 as usize == node && !item.is_repeat && !item.is_table_header_repeat
            })
            .find_map(|item| match token {
                PageStartToken::Node(_) => {
                    (item.fragment_index == 0).then_some(PageTokenPosition {
                        page_offset: item.flow_box_y,
                        paragraph: None,
                    })
                }
                PageStartToken::Line { text, offset } => {
                    let range = item.line_range?;
                    let lines = self
                        .page_projection
                        .continuation_lines
                        .as_deref()?
                        .get(text)?;
                    let first = lines.lines.first()?;
                    lines
                        .lines
                        .get(range.start as usize..range.end as usize)?
                        .iter()
                        .find_map(|line| {
                            let (start, top) = line_source(self, lines.root, line.line)?;
                            (start == (text, offset)).then_some(PageTokenPosition {
                                page_offset: item.flow_box_y + (line.top - first.top),
                                paragraph: Some((lines.root, top)),
                            })
                        })
                }
            })
    }

    /// Insert a forced line break before byte `offset` of text node `text`
    /// in the next layout, or remove it with `None`.
    ///
    /// A relayout at another inline size uses this so that a paragraph that
    /// a page split in an earlier layout has a line starting at the same text.
    pub fn set_continuation_break(&mut self, at: Option<(usize, u32)>) {
        if self.continuation_break != at {
            self.continuation_break = at;
            self.layout_dirty = true;
        }
    }

    /// Record in the next layout that the box `at.0` starts a page `at.1`
    /// below its top edge, or clear it with `None`.
    ///
    /// A relayout at another inline size uses this so that a box that an
    /// earlier layout started a page after a forced break keeps the margin it
    /// kept there: the relayout breaks before the box without a forced break
    /// of its own, and an unforced break cuts the margin above a box.
    pub fn set_continuation_margin(&mut self, at: Option<(usize, f32)>) {
        if self.continuation_margin != at {
            self.continuation_margin = at;
            self.layout_dirty = true;
        }
    }

    /// Lay the elements `roots` and their subtrees out as if they had
    /// `display: none`, in `cascade`, while counters keep seeing them with
    /// their own display.
    ///
    /// A relayout that resumes at a page start uses this for the content
    /// wholly before the start, which an earlier layout already placed on
    /// finished pages: the relayout spends no layout on it, but the counters
    /// in effect after it, such as list item numbers, do not change. The
    /// shared counter snapshots therefore stay valid. A layout of a few
    /// pages uses it for the content wholly after them as well.
    ///
    /// Elements that shared their computed values before share the hidden
    /// values after, so hiding many elements costs a copy per distinct value.
    pub fn skip_layout(&mut self, cascade: &mut CascadeResult, roots: &[usize]) {
        let mut hidden = Vec::new();
        for &id in roots {
            if let Some(computed) = cascade.computed.get(id)
                && computed.display != DisplayValue::None
            {
                self.skipped_displays.insert(id, computed.display);
                hidden.push(id);
            }
        }
        if !hidden.is_empty() {
            cascade
                .computed
                .change_each(hidden, |computed| computed.display = DisplayValue::None);
            self.layout_dirty = true;
        }
    }

    /// Continue, in a relayout that resumes at a page start, the boxes that
    /// cross that start in an earlier layout, as [`Document::crossing_boxes`]
    /// lists them.
    ///
    /// The next projection numbers their fragments after those of the
    /// earlier pages and keeps the top the earlier layout gave them, which
    /// the content left out of the relayout would otherwise move. The body,
    /// which begins on the relayout's dropped first page, has no fragment on
    /// the resumed page unless it is listed.
    pub fn continue_fragments(&mut self, crossing: impl IntoIterator<Item = CrossingBox>) {
        self.earlier_fragments = Some(
            crossing
                .into_iter()
                .map(|crossing| (crossing.node, crossing))
                .collect(),
        );
    }

    /// Count, in the next projection, `count` more fragments for each box
    /// `node` after the projected pages, where another layout of the
    /// document goes on with it.
    ///
    /// A layout that keeps only the pages before a relayout at another page
    /// width uses this for the boxes the relayout continues, so their last
    /// fragment is the relayout's.
    pub fn continue_fragments_after(&mut self, later: impl IntoIterator<Item = (NodeId, u32)>) {
        self.later_fragments = later.into_iter().collect();
    }

    /// The boxes on projected page `page_index` that began on an earlier
    /// page, by node.
    pub fn crossing_boxes(&self, page_index: u32) -> Vec<CrossingBox> {
        // Fragments are numbered in page order, so a box's lowest-numbered
        // fragment on the page carries its count of earlier fragments. A box
        // that begins on the page, with several fragments there such as one
        // per column, has its first fragment among them.
        let mut lowest: std::collections::BTreeMap<NodeId, CrossingBox> = Default::default();
        let pages = self.page_projection.pages.iter();
        for item in pages
            .filter(|page| page.page_index == page_index)
            .flat_map(|page| &page.items)
            .filter(|item| !item.is_repeat && !item.is_table_header_repeat)
        {
            let candidate = CrossingBox {
                node: item.node_id,
                earlier_fragments: item.fragment_index,
                top: item.flow_box_y,
            };
            lowest
                .entry(item.node_id)
                .and_modify(|current| {
                    if candidate.earlier_fragments < current.earlier_fragments {
                        *current = candidate;
                    }
                })
                .or_insert(candidate);
        }
        lowest
            .into_values()
            .filter(|crossing| crossing.earlier_fragments > 0)
            .collect()
    }

    /// The projected pages whose content was placed beside a float that
    /// ends on an earlier page, in page order.
    ///
    /// A block-level box that establishes a formatting context keeps its
    /// border box clear of the floats beside it, so the paginated flow gives
    /// it one width for its whole height. A page that the box goes on to
    /// after the float's last page has no float there: Chromium lays the
    /// rest of the box out again at the width of that page. Each such box
    /// adds the first of its pages after the last page of a float it was
    /// placed beside. `cascade` is the one the document was laid out with.
    pub fn pages_beside_ended_floats(&self, cascade: &CascadeResult) -> Vec<u32> {
        use std::collections::{BTreeSet, HashMap};
        let mut floats: HashMap<u32, Vec<(usize, super::records::PageFragmentRect)>> =
            HashMap::new();
        let mut last_float_page: HashMap<usize, u32> = HashMap::new();
        let mut boxes: HashMap<usize, Vec<(u32, super::records::PageFragmentRect)>> =
            HashMap::new();
        for page in &self.page_projection.pages {
            for item in page
                .items
                .iter()
                .filter(|item| !item.is_repeat && !item.is_table_header_repeat)
                .filter(|item| item.kind == PageFragmentKind::Box)
            {
                let node = item.node_id.0 as usize;
                let floating = is_floating_box_for_pagination(self, cascade, node);
                if floating {
                    floats
                        .entry(page.page_index)
                        .or_default()
                        .push((node, item.rect));
                    let last = last_float_page.entry(node).or_insert(page.page_index);
                    *last = (*last).max(page.page_index);
                }
                if item.fragment_count > 1
                    && (floating || self.keeps_clear_of_floats(cascade, node))
                {
                    boxes
                        .entry(node)
                        .or_default()
                        .push((page.page_index, item.rect));
                }
            }
        }
        let order = tree_positions(self);
        let side = |node: usize| cascade.computed.get(node).map(|computed| computed.float);
        // A float is placed after the floats before it in source order on
        // its own side: only those move it.
        let moves = |float: usize, node: usize| {
            !is_floating_box_for_pagination(self, cascade, node)
                || (side(float) == side(node) && order[float] < order[node])
        };
        let mut pages = BTreeSet::new();
        for (&node, fragments) in &boxes {
            let beside_ended = fragments.iter().filter_map(|&(page, rect)| {
                floats
                    .get(&page)?
                    .iter()
                    .filter(|&&(float, float_rect)| {
                        beside(rect, float_rect)
                            && moves(float, node)
                            && self.formatting_root(cascade, float)
                                == self.formatting_root(cascade, node)
                    })
                    .map(|(float, _)| last_float_page[float])
                    .max()
            });
            for last in beside_ended {
                if let Some(&(page, _)) = fragments.iter().find(|&&(page, _)| page > last) {
                    pages.insert(page);
                }
            }
        }
        pages.into_iter().collect()
    }

    /// The nearest ancestor of `node` that holds the floats around it: the
    /// root, or a box that establishes a formatting context for its content,
    /// such as a float, a flex or grid item, or a scroll container.
    fn formatting_root(&self, cascade: &CascadeResult, node: usize) -> usize {
        let establishes = |id: usize| {
            let parent_lays_out_items = self.nodes[id].parent.is_some_and(|parent| {
                cascade
                    .computed
                    .get(parent)
                    .is_some_and(|computed| computed.display.is_flex_or_grid_container())
            });
            cascade.computed.get(id).is_some_and(|computed| {
                computed.float != raikiri_style::property::FloatValue::None
                    || crate::layout::ifc::generated_blocks::establishes_formatting_context(
                        computed,
                    )
            }) || parent_lays_out_items
        };
        self.ancestors(node)
            .find(|&id| id == self.root || establishes(id))
            .unwrap_or(self.root)
    }

    /// Whether `node` is a block-level box in the normal flow that keeps its
    /// border box clear of the floats beside it.
    fn keeps_clear_of_floats(&self, cascade: &CascadeResult, node: usize) -> bool {
        node != self.root
            && self.nodes[node].kind() == NodeKind::Element
            && !self.nodes[node].in_ifc_subtree()
            && cascade
                .computed
                .get(node)
                .is_some_and(crate::layout::ifc::generated_blocks::establishes_formatting_context)
            && !outside_normal_flow(self, cascade, node)
    }

    /// The display counters see for element `id` whose computed display is
    /// `display`: its own display when [`Document::skip_layout`] hid it.
    pub(crate) fn counter_display(&self, id: usize, display: DisplayValue) -> DisplayValue {
        self.skipped_displays.get(&id).copied().unwrap_or(display)
    }

    /// Keep the content before `token` from adding breaks of its own in a
    /// relayout that resumes at `token`.
    ///
    /// Boxes wholly before the token lose their forced breaks and page
    /// names, and the token and its ancestors lose break avoidance. The
    /// relayout then breaks exactly where it places the token's page. The
    /// paragraphs around the token keep their `orphans` and `widows` for the
    /// breaks after it, as the earlier layout did: no break falls between
    /// their lines at a `Node` token, and paged layout keeps no minimum of
    /// lines on either side of the break before the line of a `Line` token,
    /// which [`Document::set_continuation_break`] names.
    ///
    /// The dropped forced breaks and page names still give the boxes after
    /// them clearance past the floats before them in the next paged layouts
    /// of this document, as they did in the earlier layout: the floats that
    /// ended before the token's page then stay above the token, rather than
    /// running onto its page. A layout that also ignores the page names left
    /// after the token, to measure where the token falls, keeps their
    /// clearance the same way.
    pub fn prepare_continuation_cascade(
        &mut self,
        cascade: &mut CascadeResult,
        token: PageStartToken,
    ) {
        self.clearance_breaks = Some(ClearanceBreaks::of(cascade));
        let target = token.node();
        let order = tree_positions(self);
        let target_order = order[target];
        let mut ancestors = vec![false; self.nodes.len()];
        for id in self.inclusive_ancestors(target) {
            ancestors[id] = true;
        }
        let mut preceding = Vec::new();
        let mut path = Vec::new();
        for (id, computed) in cascade.computed.iter().enumerate() {
            if ancestors[id] {
                if computed.break_inside != BreakInside::Auto
                    || computed.break_before != BreakBetween::Auto
                {
                    path.push(id);
                }
            } else if order[id] < target_order {
                if computed.break_before != BreakBetween::Auto
                    || computed.break_after != BreakBetween::Auto
                {
                    preceding.push(id);
                }
                if let Some(page) = cascade.page_values.get_mut(id) {
                    *page = PageValue::Auto;
                }
            }
        }
        // Repeated paragraphs can share one computed style across thousands
        // of pages. Keep that sharing within each kind of edit.
        cascade.computed.change_each(path, |computed| {
            computed.break_inside = BreakInside::Auto;
            computed.break_before = BreakBetween::Auto;
        });
        cascade.computed.change_each(preceding, |computed| {
            computed.break_before = BreakBetween::Auto;
            computed.break_after = BreakBetween::Auto;
        });
    }
}

/// The page values and forced breaks of a cascade, which paged layout gives
/// clearance at forced page breaks by in place of those of a cascade that
/// has since dropped them.
#[derive(Clone, Debug)]
pub(crate) struct ClearanceBreaks {
    page_values: Vec<PageValue>,
    breaks: Vec<(BreakBetween, BreakBetween)>,
}

impl ClearanceBreaks {
    fn of(cascade: &CascadeResult) -> Self {
        Self {
            page_values: cascade.page_values.clone(),
            breaks: cascade
                .computed
                .iter()
                .map(|computed| (computed.break_before, computed.break_after))
                .collect(),
        }
    }

    /// `cascade` with these page values and forced breaks.
    pub(crate) fn applied_to(&self, cascade: &CascadeResult) -> CascadeResult {
        let mut cascade = cascade.clone();
        cascade.page_values.clone_from(&self.page_values);
        // Nodes may need different edges even if their current styles
        // match. Group the edits by the original pair before sharing copies.
        let mut groups: Vec<(_, Vec<usize>)> = Vec::new();
        for (id, (&edges, computed)) in self.breaks.iter().zip(cascade.computed.iter()).enumerate()
        {
            if edges == (computed.break_before, computed.break_after) {
                continue;
            }
            if let Some((_, nodes)) = groups.iter_mut().find(|(pair, _)| *pair == edges) {
                nodes.push(id);
            } else {
                groups.push((edges, vec![id]));
            }
        }
        for ((before, after), nodes) in groups {
            cascade.computed.change_each(nodes, |computed| {
                computed.break_before = before;
                computed.break_after = after;
            });
        }
        cascade
    }
}

#[cfg(test)]
mod tests;
