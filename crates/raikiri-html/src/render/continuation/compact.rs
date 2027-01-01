//! Horizontal flows with alternating page widths. Keep the shared chain
//! of block containers and restore ancestors at the resume token.
//! Never cut through a formatting context.
//! Build the group boundaries once, then visit only the groups in a window.

use super::*;
use raikiri_style::computed::ComputedValues;
use raikiri_style::property::{
    BreakBetween, DisplayValue, OverflowValue, PositionValue, WritingMode,
};
use raikiri_style::{PseudoElem, StyleNodeId};
use std::ops::Range;

const MIN_WINDOW: usize = 4;

// One complete subtree in the preorder array. A run joins groups
// whose shared page breaks must be avoided.
struct Group {
    nodes: Range<usize>,
    run_head: usize,
    keep_previous: bool,
}

struct Groups {
    // Only independent sibling paragraphs can stop partway through page two.
    simple_paragraphs: bool,
    shell: [usize; 3],
    nodes: Vec<usize>,
    units: Vec<Group>,
    // An indivisible subtree maps to one group. A split ancestor spans
    // all its groups. The shell and skipped nodes have no group.
    spans: Vec<Range<usize>>,
}

fn unsupported(tag: Option<&str>) -> bool {
    matches!(
        tag,
        Some("svg" | "canvas" | "input" | "textarea" | "select" | "template" | "table")
    )
}

// The box may span more pages than the window contains. Its full
// extent must not affect sizing, clipping or decorations on this page.
fn plain_block(c: &ComputedValues, initial: &ComputedValues) -> bool {
    c.display == DisplayValue::Block
        && c.float == FloatValue::None
        && c.overflow == initial.overflow
        && c.width == initial.width
        && c.min_width == initial.min_width
        && c.max_width == initial.max_width
        && c.height == initial.height
        && c.min_height == initial.min_height
        && c.max_height == initial.max_height
        && c.height_keyword.is_none()
        && c.min_block_size.is_none()
        && c.aspect_ratio == initial.aspect_ratio
        && c.break_inside == initial.break_inside
        && c.break_before == initial.break_before
        && c.break_after == initial.break_after
        && c.box_decoration_break == initial.box_decoration_break
        && c.border == initial.border
        && c.outline == initial.outline
        && c.background_color.a == 0
        && !left_out::paints_images_over_its_box(c)
        && c.box_shadow.is_empty()
        && c.opacity == initial.opacity
        && c.filter.is_empty()
        && c.backdrop_filter.is_empty()
        && c.clip_path == initial.clip_path
        && !c.has_mask_image()
        && c.contain == initial.contain
        && c.container_type == initial.container_type
        && c.mix_blend_mode == initial.mix_blend_mode
        && c.isolation == initial.isolation
        && c.align_content == initial.align_content
        && c.text_group_align == initial.text_group_align
        && c.clear == initial.clear
}

impl Groups {
    fn collect(dom: &Document, cascade: &CascadeResult) -> Option<Self> {
        let root = dom.document_element_index()?;
        let body = raikiri_dom::paint_rules::find_paint_root(dom).filter(|&id| {
            dom.parent_of(id) == Some(root)
                && dom.get_node(id).and_then(|node| node.tag_name()) == Some("body")
        })?;
        if dom.has_window_ids()
            || !left_out::may_extract_content(dom, cascade)
            || left_out::layout_roots_paint_their_box(dom, cascade)
            || left_out::holds_out_of_flow_boxes(dom, cascade, &[root], false)
            || cascade
                .page_values
                .iter()
                .any(|v| !matches!(v, PageValue::Auto))
        {
            return None;
        }
        // Only direct body children have indexed edges. Descendant and
        // pseudo-element constraints can propagate through their parents.
        let avoids_page = |edge| matches!(edge, BreakBetween::Avoid | BreakBetween::AvoidPage);
        let supported = |c: &raikiri_style::computed::ComputedValues, node: Option<usize>| {
            c.position == PositionValue::Static
                && c.transform.is_empty()
                && (!(avoids_page(c.break_before) || avoids_page(c.break_after))
                    || node.and_then(|id| dom.parent_of(id)) == Some(body))
                && !c.asks_for_columns()
                && c.writing_mode == WritingMode::HorizontalTb
                && matches!(
                    c.display,
                    DisplayValue::Block
                        | DisplayValue::Inline
                        | DisplayValue::None
                        | DisplayValue::ListItem
                        | DisplayValue::Grid
                        | DisplayValue::Flex
                        | DisplayValue::InlineBlock
                        | DisplayValue::FlowRoot
                )
        };
        if cascade
            .computed
            .iter()
            .enumerate()
            .any(|(id, style)| !supported(style, Some(id)))
            || cascade
                .pseudo
                .values()
                .any(|style| !supported(style, None) || style.float != FloatValue::None)
        {
            return None;
        }
        for id in [root, body] {
            let style = &cascade.computed[id];
            if style.float != FloatValue::None
                || style.display != DisplayValue::Block
                || style.text_group_align != raikiri_style::property::TextGroupAlign::None
                || style.overflow.x != OverflowValue::Visible
                || style.overflow.y != OverflowValue::Visible
                || left_out::has_content_width(style)
                || style.break_inside != raikiri_style::property::BreakInside::Auto
            {
                return None;
            }
        }
        let skipped = |parent: usize, child: usize| {
            let node = dom.get_node(child)?;
            Some(
                cascade.computed[child].display == DisplayValue::None
                    || (cascade.computed[parent].effective_white_space_collapse
                        == raikiri_style::property::WhiteSpaceCollapse::Collapse
                        && node.text_content().is_some_and(|text| {
                            text.chars()
                                .all(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r'))
                        })),
            )
        };
        let initial = ComputedValues::initial();
        let blocks = |parent: usize| {
            let mut children = Vec::new();
            for &child in &dom.get_node(parent)?.children {
                if skipped(parent, child)? {
                    continue;
                }
                if !matches!(
                    cascade.computed[child].display,
                    DisplayValue::Block
                        | DisplayValue::FlowRoot
                        | DisplayValue::ListItem
                        | DisplayValue::Grid
                        | DisplayValue::Flex
                ) {
                    return None;
                }
                children.push(child);
            }
            (!children.is_empty()).then_some(children)
        };
        let children = blocks(body)?;
        // Keep the original body-level units when an avoidance run
        // could bind the outer edge of a branch to its neighbour.
        let split = !children.iter().any(|&id| {
            let c = &cascade.computed[id];
            avoids_page(c.break_before) || avoids_page(c.break_after)
        });
        let mut groups = Self {
            simple_paragraphs: split && cascade.pseudo.is_empty(),
            shell: [0, root, body],
            nodes: Vec::new(),
            units: Vec::new(),
            spans: vec![usize::MAX..usize::MAX; dom.node_count()],
        };
        let mut stack = Vec::new();
        let mut keep_next = false;
        let mut offsets = Vec::new();
        let mut pending: Vec<_> = children.into_iter().rev().map(|id| (id, false)).collect();
        while let Some((child, exit)) = pending.pop() {
            if exit {
                if offsets.last() == Some(&child) {
                    offsets.pop();
                }
                groups.spans[child].end = groups.units.len();
                continue;
            }
            let style = &cascade.computed[child];
            if split
                && plain_block(style, &initial)
                && !unsupported(dom.get_node(child)?.tag_name())
                && ![
                    PseudoElem::Before,
                    PseudoElem::After,
                    PseudoElem::Marker,
                    PseudoElem::FirstLetter,
                    PseudoElem::FirstLine,
                ]
                .iter()
                .any(|&kind| {
                    cascade
                        .pseudo
                        .contains_key(&(StyleNodeId::new(child as u64), kind))
                })
                && let Some(kids) = blocks(child)
            {
                if style.margin.top != initial.margin.top
                    || style.padding.top != initial.padding.top
                {
                    offsets.push(child);
                }
                groups.spans[child].start = groups.units.len();
                groups.nodes.push(child);
                pending.push((child, true));
                pending.extend(kids.into_iter().rev().map(|id| (id, false)));
                continue;
            }
            // A float cannot intrude on another group when the group
            // establishes its own formatting context. Keep its complete
            // subtree, including hidden flex and grid items.
            let isolated = matches!(
                cascade.computed[child].display,
                DisplayValue::FlowRoot | DisplayValue::Flex | DisplayValue::Grid
            );
            if groups.simple_paragraphs {
                let node = dom.get_node(child)?;
                groups.simple_paragraphs = plain_block(style, &initial)
                    && style.margin == initial.margin
                    && style.padding == initial.padding
                    && !node.children.is_empty()
                    && node
                        .children
                        .iter()
                        .all(|&id| is_text_or_simple_inline(dom, cascade, id))
                    && groups.units.first().is_none_or(|first| {
                        dom.parent_of(groups.nodes[first.nodes.start]) == dom.parent_of(child)
                    });
            }
            let ordinal = groups.units.len();
            let head = if ordinal > 0 && (keep_next || avoids_page(style.break_before)) {
                groups.units[ordinal - 1].run_head
            } else {
                ordinal
            };
            // Bound the extra lookahead to less than one minimum window.
            // Long runs can change how the paginator relaxes avoidance.
            if ordinal - head >= MIN_WINDOW {
                return None;
            }
            // A child promoted to first can collapse its own top margin
            // through the parent or inherit an ancestor's top inset.
            // Keep its predecessor only within the affected branch.
            let keep_previous = offsets
                .first()
                .is_some_and(|&id| groups.spans[id].start < ordinal)
                || (style.margin.top != initial.margin.top
                    && groups.spans[dom.parent_of(child)?].start < ordinal);
            keep_next = avoids_page(style.break_after);
            let start = groups.nodes.len();
            stack.push(child);
            while let Some(id) = stack.pop() {
                if cascade.computed[id].float != FloatValue::None && (!isolated || id == child) {
                    return None;
                }
                let n = dom.get_node(id)?;
                if unsupported(n.tag_name()) {
                    return None;
                }
                groups.spans[id] = ordinal..ordinal + 1;
                groups.nodes.push(id);
                stack.extend(n.children.iter().rev().copied());
            }
            groups.units.push(Group {
                nodes: start..groups.nodes.len(),
                run_head: head,
                keep_previous,
            });
        }
        (groups.units.len() >= 3).then_some(groups)
    }

    // A group beyond a potential guard must not paint on a page
    // before that guard starts. Check the full projection once, then only
    // the retained projections as their widths change.
    // Track the last group on the pages used to estimate the next window.
    fn check_paint_order(
        &self,
        doc: &Document,
        pages: &[PageSlice],
    ) -> Result<Option<usize>, TrialError> {
        let mut last_group = None;
        let mut painted = None;
        for (index, page) in pages.iter().enumerate() {
            let previous = painted;
            let group_of = |id| {
                let owner = generated_origin(id).map_or(id, |(node, _)| node);
                let source = doc.source_node_index(owner)?;
                let group = self.spans[source].start;
                self.units
                    .get(group)
                    .map(|unit| (group, self.nodes[unit.nodes.start] == source && owner == id))
            };
            for fragment in doc.page_fragments(page.page_index) {
                if let Some((group, root)) = group_of(fragment.node().0 as usize) {
                    if root && fragment.is_first_fragment() == Some(true) && previous > Some(group)
                    {
                        return Err(Fallback);
                    }
                    painted = painted.max(Some(group));
                }
            }
            for id in doc.page_text_roots(page.page_index) {
                painted = painted.max(group_of(id).map(|(group, _)| group));
            }
            if index == usize::from(!self.simple_paragraphs) {
                last_group = painted;
            }
        }
        Ok(last_group)
    }

    fn window(
        &self,
        start: usize,
        mut end: usize,
        parent: impl Fn(usize) -> Option<usize>,
    ) -> (Vec<usize>, Option<usize>) {
        // Keep the final run intact. Its first box must be far enough
        // away even if the entire run moves to the following page.
        while end < self.units.len() && self.units[end].run_head < end {
            end += 1;
        }
        let lo = self.units[start].nodes.start;
        let hi = self.units[end.min(self.units.len()) - 1].nodes.end;
        // Preorder already includes branches opened within the window.
        // Restore only those opened before its first complete subtree.
        let mut ids = self.shell.to_vec();
        let mut next = parent(self.nodes[lo]);
        while let Some(id) = next {
            if self.shell.last() == Some(&id) {
                break;
            }
            ids.push(id);
            next = parent(id);
        }
        ids[self.shell.len()..].reverse();
        let prefix = ids.len();
        ids.extend_from_slice(&self.nodes[lo..hi]);
        // The request holds at least MIN_WINDOW groups and no run is
        // longer, so the last run cannot start before the extracted range.
        let guard = (end < self.units.len())
            .then(|| prefix + self.units[self.units[end - 1].run_head].nodes.start - lo);
        (ids, guard)
    }
}

// Keep cancellation and layout failures distinct from unsupported windows.
pub(in crate::render) enum TrialError {
    Fallback,
    #[cfg(feature = "rendering-diagnostics")]
    FallbackAfterLayout,
    Layout(LayoutError),
}

use TrialError::Fallback;

impl TrialError {
    pub(in crate::render) fn recover(
        self,
        full: impl FnOnce() -> Result<Vec<Continuation>, LayoutError>,
    ) -> Result<Vec<Continuation>, LayoutError> {
        match self {
            Self::Fallback => full(),
            #[cfg(feature = "rendering-diagnostics")]
            Self::FallbackAfterLayout => {
                crate::rendering_diagnostics::record(|work| work.retries.compact_fallback += 1);
                full()
            }
            Self::Layout(error) => Err(error),
        }
    }
}

fn require(condition: bool) -> Result<(), TrialError> {
    condition.then_some(()).ok_or(Fallback)
}

pub(in crate::render) type WindowCascade<'a> = dyn Fn(&PageSlice, &[usize]) -> CascadeResult + 'a;

#[cfg(not(feature = "rendering-diagnostics"))]
pub(in crate::render) use try_windows as attempt;

// Only an abandoned layout repeats work. Eligibility checks can also
// return Fallback, and a layout error must propagate without a retry.
#[cfg(feature = "rendering-diagnostics")]
pub(in crate::render) fn attempt(
    inputs: &ContinuationInputs<'_>,
    first: &Document,
    first_page: usize,
    original: &CascadeResult,
    slices: &mut Vec<PageSlice>,
    geometries: &mut Vec<ResolvedPageGeometry>,
    cascade_for: &WindowCascade<'_>,
) -> Result<Vec<Continuation>, TrialError> {
    let mut started = false;
    match try_windows(
        inputs,
        first,
        first_page,
        original,
        slices,
        geometries,
        cascade_for,
        &mut started,
    ) {
        Err(Fallback) if started => Err(TrialError::FallbackAfterLayout),
        result => result,
    }
}

#[cfg_attr(feature = "rendering-diagnostics", allow(clippy::too_many_arguments))]
pub(in crate::render) fn try_windows(
    inputs: &ContinuationInputs<'_>,
    first: &Document,
    first_page: usize,
    original: &CascadeResult,
    slices: &mut Vec<PageSlice>,
    geometries: &mut Vec<ResolvedPageGeometry>,
    cascade_for: &WindowCascade<'_>,
    #[cfg(feature = "rendering-diagnostics")] started: &mut bool,
) -> Result<Vec<Continuation>, TrialError> {
    #[cfg(test)]
    if !LEAVE_CONTENT_OUT.with(std::cell::Cell::get) || !EXTRACT_WINDOWS.with(std::cell::Cell::get)
    {
        return Err(Fallback);
    }
    if slices.len() - first_page < 3 || !alternating(&geometries[first_page..]) {
        return Err(Fallback);
    }
    let Some(groups) = Groups::collect(inputs.pristine, original) else {
        return Err(Fallback);
    };
    let floats = original
        .computed
        .iter()
        .any(|style| style.float != FloatValue::None);
    let check_floats = |doc: &Document, styles: &CascadeResult| {
        require(!floats || doc.pages_beside_ended_floats(styles).is_empty())
    };
    check_floats(first, original)?;
    groups.check_paint_order(first, &slices[first_page..])?;
    // A failed trial must not leave a truncated run for the full-size path.
    let mut trial = slices.clone();
    let mut sizes = geometries.clone();
    let mut copies: Vec<Continuation> = Vec::new();
    let mut page = first_page + 1;
    // For independent paragraphs, keep one page, a paragraph to start
    // the next page and a guard. Other groups still need two full pages.
    // Keep separate estimates because a narrower side can wrap more lines.
    let (lookahead, extra) = if groups.simple_paragraphs {
        (1, 2)
    } else {
        (2, 1)
    };
    let initial_count =
        (groups.units.len() * lookahead).div_ceil(slices.len() - first_page) + extra;
    let mut context = shodo::LayoutContext::new();
    let mut recent = [[0; 2]; 2];
    let mut covers_tail = false;
    let mut whole_blocks = !floats;
    while page < trial.len() {
        let (doc, styles) = copies
            .last()
            .map_or((first, original), |copy| (&copy.document, &copy.cascade));
        let Some(mut start) = doc.page_start(styles, page as u32) else {
            // The full pass also keeps the preceding layout for a final
            // page with no start. A window can do so only if it includes
            // the rest of the document and no split content was replayed.
            require(covers_tail && whole_blocks && page + 1 == trial.len())?;
            // Running elements force the full pass to keep the entire
            // document, including its root fragment counts. Use the same
            // omission rules here. The bridge also uses the writing modes
            // from before horizontal normalization to place those boxes.
            require(left_out::may_leave_content_out(inputs.pristine, original))?;
            require(
                original
                    .authored_writing_modes
                    .iter()
                    .flatten()
                    .all(|mode| *mode == WritingMode::HorizontalTb),
            )?;
            break;
        };
        let before = doc.page_content_before(styles, page as u32, start.token);
        // A preceding sibling could be absent from the extracted group.
        require(before.is_empty())?;
        let token = start
            .token
            .map_node(|id| doc.source_node_index(id))
            .ok_or(Fallback)?;
        let group = groups.spans.get(token.node()).ok_or(Fallback)?.start;
        require(group != usize::MAX)?;
        // A tall descendant can paint beyond its group's block. Do not
        // discard that group even if the break itself names the next one.
        let crossing = doc.crossing_boxes(page as u32);
        // Replaying a split box can shift the origin of its decorations.
        // Only the unpainted document shell may cross an earlier cut.
        whole_blocks = whole_blocks
            && matches!(token, PageStartToken::Node(_))
            && crossing.iter().all(|item| {
                doc.source_node_index(item.node.0 as usize)
                    .is_some_and(|id| groups.shell.contains(&id))
            });
        let omitted = |local: usize| {
            let owner = generated_origin(local).map_or(local, |(owner, _)| owner);
            doc.source_node_index(owner)
                .is_none_or(|source| groups.spans[source].end <= group)
        };
        if (page..trial.len()).any(|index| {
            doc.page_fragments(index as u32).any(|fragment| {
                let id = fragment.node();
                if !omitted(id.0 as usize) {
                    return false;
                }
                // Match the full path's exception for a crossing root
                // of a skipped subtree. Its descendants are still checked.
                let continued = index == page
                    && doc.source_node_index(id.0 as usize).is_some_and(|source| {
                        groups
                            .units
                            .get(groups.spans[source].start)
                            .is_some_and(|unit| groups.nodes[unit.nodes.start] == source)
                    })
                    && crossing.iter().any(|item| item.node == id);
                !continued
            }) || doc.page_text_roots(index as u32).any(omitted)
        }) {
            return Err(Fallback);
        }

        let history = &mut recent[page % 2];
        // A short window costs a second layout. Allow some headroom
        // when the number of groups fluctuates between successive windows.
        let mut count = match *history {
            [0, _] => initial_count,
            [last, 0] => last,
            [last, previous] => last.max(previous) + usize::from(last != previous),
        }
        .max(MIN_WINDOW);
        let (copy, pages, sizes_here) = loop {
            let end = group.saturating_add(count);
            let (ids, guard) = groups.window(
                group.saturating_sub(usize::from(groups.units[group].keep_previous)),
                end,
                |id| inputs.pristine.parent_of(id),
            );
            let cascade = cascade_for(&trial[page], &ids);
            let mut document = inputs.pristine.extract_continuation(ids).ok_or(Fallback)?;
            document.swap_continuation_context(&mut context);
            document.inherit_continuation_counters(&cascade, first, original);
            start.token = token
                .map_node(|id| document.local_node_index(id))
                .ok_or(Fallback)?;
            let earlier: Vec<_> = crossing
                .iter()
                .filter_map(|item| {
                    let mut item = *item;
                    let source = doc.source_node_index(item.node.0 as usize)?;
                    item.node = NodeId(document.local_node_index(source)? as u64);
                    Some(item)
                })
                .collect();
            let resume = RelayoutStart {
                page,
                start,
                earlier: Some(&earlier),
                content_before: Some(&before),
                left_out: &[],
            };
            let mut layout = Relayout::prepared(
                inputs,
                PageAxis::Y,
                &trial,
                &sizes,
                resume,
                document,
                cascade,
            );
            if let Some(previous) = copies.last() {
                layout.document.inherit_continuation_paragraphs(
                    &layout.cascade,
                    &previous.document,
                    &previous.cascade,
                );
            }
            // The lookahead bound applies to simple paragraphs. A larger
            // window without floats can still reuse complete paragraphs
            // after checking the text, styles and resume position.
            if groups.simple_paragraphs || !floats {
                layout
                    .document
                    .inherit_continuation_spans(&layout.cascade, first, original);
            }
            #[cfg(feature = "rendering-diagnostics")]
            {
                *started = true;
            }
            let RelaidOut {
                continuation: mut copy,
                pages,
                geometries: resolved,
                ..
            } = layout.run().map_err(TrialError::Layout)?.ok_or(Fallback)?;
            copy.document.swap_continuation_context(&mut context);
            check_floats(&copy.document, &copy.cascade)?;
            let last_group = groups.check_paint_order(&copy.document, &pages)?;
            require(alternating(&resolved))?;
            if let Some(guard) = guard {
                // An ancestor starting below the content edge exposes
                // its full content rectangle on this page. Finish that
                // branch before reporting its first fragment.
                let first_page = pages.first().ok_or(Fallback)?.page_index;
                let top = resolved.first().ok_or(Fallback)?.content_box.y;
                let needed = copy
                    .document
                    .page_fragments(first_page)
                    .filter(|f| f.is_first_fragment() == Some(true) && f.rect().y > top)
                    .filter_map(|f| copy.document.source_node_index(f.node().0 as usize))
                    .map(|id| groups.spans[id].end)
                    .filter(|&last| last != usize::MAX && last > end)
                    .max();
                if let Some(last) = needed {
                    #[cfg(feature = "rendering-diagnostics")]
                    crate::rendering_diagnostics::record(|work| work.retries.window_expansion += 1);
                    count = last - group;
                    continue;
                }
                // The next break must precede the last retained run. Its
                // trailing margin and break-after can depend on a sibling.
                // For independent paragraphs the guard can start on page
                // two if earlier content already occupies the top of that
                // page. No margin or avoidance run ties it to the break.
                let guard_is_clear = pages.iter().zip(&resolved).enumerate().find_map(
                    |(index, (slice, geometry))| {
                        copy.document
                            .page_fragments(slice.page_index)
                            .find(|f| f.node().0 as usize == guard)
                            .map(|f| {
                                index >= 2
                                    || (index == 1
                                        && groups.simple_paragraphs
                                        && f.rect().y > geometry.content_box.y + 0.01)
                            })
                    },
                );
                if guard_is_clear != Some(true) {
                    #[cfg(feature = "rendering-diagnostics")]
                    crate::rendering_diagnostics::record(|work| work.retries.window_expansion += 1);
                    count = count.saturating_mul(2);
                    continue;
                }
            }
            // This is only a hint. The guard check above still grows short
            // windows and keeps avoidance runs intact.
            if let Some(last) = last_group {
                *history = [last.saturating_sub(group) + 1 + extra, history[0]];
            }
            covers_tail = guard.is_none();
            #[cfg(test)]
            count_left_out(group > 0, guard.is_some());
            break (copy, pages, resolved);
        };
        trial.truncate(page);
        trial.extend(pages);
        sizes.truncate(page);
        sizes.extend(sizes_here);
        // The next break has been verified. Only the previous window's
        // first page can be published now, even if later windows retry.
        if let Some(previous) = copies.last_mut() {
            previous
                .document
                .finish_continuation_window(previous.first_page, &previous.cascade);
        }
        copies.push(copy);
        page += 1;
    }
    *slices = trial;
    *geometries = sizes;
    Ok(copies)
}

fn alternating(sizes: &[ResolvedPageGeometry]) -> bool {
    sizes
        .windows(2)
        .all(|pair| (pair[0].content_box.width - pair[1].content_box.width).abs() > WIDTH_TOLERANCE)
}

#[cfg(test)]
mod tests;
