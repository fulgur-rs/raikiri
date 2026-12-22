//! Horizontal flows with alternating page widths. A group is one body
//! child and all of its descendants. Never cut through a formatting context.
//! Build the group boundaries once, then visit only the groups in a window.

use super::*;
use raikiri_style::property::{
    BreakBetween, DisplayValue, OverflowValue, PositionValue, WritingMode,
};

const MIN_WINDOW: usize = 4;

struct Groups {
    run_head: Vec<usize>,
    shell: [usize; 3],
    nodes: Vec<usize>,
    starts: Vec<usize>,
    group: Vec<usize>,
}

impl Groups {
    fn collect(dom: &Document, cascade: &CascadeResult) -> Option<Self> {
        let root = dom.document_element_index()?;
        let body = raikiri_dom::paint_rules::find_paint_root(dom).filter(|&id| {
            dom.parent_of(id) == Some(root)
                && dom.get_node(id).and_then(|node| node.tag_name()) == Some("body")
        })?;
        let children = &dom.get_node(body)?.children;
        if children.len() < 3
            || dom.has_window_ids()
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
                || style.overflow.x != OverflowValue::Visible
                || style.overflow.y != OverflowValue::Visible
                || left_out::has_content_width(style)
                || style.break_inside != raikiri_style::property::BreakInside::Auto
            {
                return None;
            }
        }
        let mut groups = Self {
            shell: [0, root, body],
            run_head: Vec::new(),
            nodes: Vec::new(),
            starts: Vec::new(),
            group: vec![usize::MAX; dom.node_count()],
        };
        let mut stack = Vec::new();
        let mut keep_next = false;
        for &child in children {
            let node = dom.get_node(child)?;
            if cascade.computed[child].display == DisplayValue::None
                || (cascade.computed[body].effective_white_space_collapse
                    == raikiri_style::property::WhiteSpaceCollapse::Collapse
                    && node.text_content().is_some_and(|text| {
                        text.chars()
                            .all(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r'))
                    }))
            {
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
            // A float cannot intrude on another group when the group
            // establishes its own formatting context. Keep its complete
            // subtree, including hidden flex and grid items.
            let isolated = matches!(
                cascade.computed[child].display,
                DisplayValue::FlowRoot | DisplayValue::Flex | DisplayValue::Grid
            );
            let ordinal = groups.starts.len();
            let style = &cascade.computed[child];
            let head = if ordinal > 0 && (keep_next || avoids_page(style.break_before)) {
                groups.run_head[ordinal - 1]
            } else {
                ordinal
            };
            // Bound the extra lookahead to less than one minimum window.
            // Long runs can change how the paginator relaxes avoidance.
            if ordinal - head >= MIN_WINDOW {
                return None;
            }
            groups.run_head.push(head);
            keep_next = avoids_page(style.break_after);
            groups.starts.push(groups.nodes.len());
            stack.push(child);
            while let Some(id) = stack.pop() {
                if cascade.computed[id].float != FloatValue::None && (!isolated || id == child) {
                    return None;
                }
                let n = dom.get_node(id)?;
                if matches!(
                    n.tag_name(),
                    Some("svg" | "canvas" | "input" | "textarea" | "select" | "template" | "table")
                ) {
                    return None;
                }
                groups.group[id] = ordinal;
                groups.nodes.push(id);
                stack.extend(n.children.iter().rev().copied());
            }
        }
        Some(groups)
    }

    // A group beyond a potential guard must not paint on a page
    // before that guard starts. Check the full projection once, then only
    // the retained projections as their widths change.
    fn paints_in_order(&self, doc: &Document, pages: &[PageSlice]) -> bool {
        let mut painted = None;
        for page in pages {
            let previous = painted;
            let group_of = |id| {
                let owner = generated_origin(id).map_or(id, |(node, _)| node);
                let source = doc.source_node_index(owner)?;
                let group = self.group[source];
                self.starts
                    .get(group)
                    .map(|&start| (group, self.nodes[start] == source && owner == id))
            };
            for fragment in doc.page_fragments(page.page_index) {
                if let Some((group, root)) = group_of(fragment.node().0 as usize) {
                    if root && fragment.is_first_fragment() == Some(true) && previous > Some(group)
                    {
                        return false;
                    }
                    painted = painted.max(Some(group));
                }
            }
            for id in doc.page_text_roots(page.page_index) {
                painted = painted.max(group_of(id).map(|(group, _)| group));
            }
        }
        true
    }

    fn window(&self, start: usize, mut end: usize) -> (Vec<usize>, Option<usize>) {
        // Keep the final run intact. Its first box must be far enough
        // away even if the entire run moves to the following page.
        while end < self.starts.len() && self.run_head[end] < end {
            end += 1;
        }
        let lo = self.starts[start];
        let hi = self.starts.get(end).copied().unwrap_or(self.nodes.len());
        let mut ids = self.shell.to_vec();
        ids.extend_from_slice(&self.nodes[lo..hi]);
        // The request holds at least MIN_WINDOW groups and no run is
        // longer, so the last run cannot start before the extracted range.
        let guard = (end < self.starts.len())
            .then(|| self.shell.len() + self.starts[self.run_head[end - 1]] - lo);
        (ids, guard)
    }
}

// Keep cancellation and layout failures distinct from unsupported windows.
pub(in crate::render) enum TrialError {
    Fallback,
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
            Self::Layout(error) => Err(error),
        }
    }
}

fn require(condition: bool) -> Result<(), TrialError> {
    condition.then_some(()).ok_or(Fallback)
}

type WindowCascade<'a> = dyn Fn(&PageSlice, &[usize]) -> CascadeResult + 'a;

pub(in crate::render) fn attempt(
    inputs: &ContinuationInputs<'_>,
    first: &Document,
    original: &CascadeResult,
    slices: &mut Vec<PageSlice>,
    geometries: &mut Vec<ResolvedPageGeometry>,
    cascade_for: &WindowCascade<'_>,
) -> Result<Vec<Continuation>, TrialError> {
    #[cfg(test)]
    if !LEAVE_CONTENT_OUT.with(std::cell::Cell::get) || !EXTRACT_WINDOWS.with(std::cell::Cell::get)
    {
        return Err(Fallback);
    }
    if slices.len() < 3 || !alternating(geometries) {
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
    require(groups.paints_in_order(first, slices))?;
    // A failed trial must not leave a truncated run for the full-size path.
    let mut trial = slices.clone();
    let mut sizes = geometries.clone();
    let mut copies: Vec<Continuation> = Vec::new();
    let mut page = 1;
    let initial_count = (groups.starts.len() / slices.len())
        .saturating_mul(3)
        .max(MIN_WINDOW);
    while page < trial.len() {
        let (doc, styles) = copies
            .last()
            .map_or((first, original), |copy| (&copy.document, &copy.cascade));
        let mut start = doc.page_start(styles, page as u32).ok_or(Fallback)?;
        let before = doc.page_content_before(styles, page as u32, start.token);
        // A preceding sibling could be absent from the extracted group.
        require(before.is_empty())?;
        let token = start
            .token
            .map_node(|id| doc.source_node_index(id))
            .ok_or(Fallback)?;
        let group = *groups.group.get(token.node()).ok_or(Fallback)?;
        require(group != usize::MAX)?;
        // A tall descendant can paint beyond its group's block. Do not
        // discard that group even if the break itself names the next one.
        let crossing = doc.crossing_boxes(page as u32);
        let omitted = |local: usize| {
            let owner = generated_origin(local).map_or(local, |(owner, _)| owner);
            doc.source_node_index(owner)
                .is_none_or(|source| groups.group[source] < group)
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
                            .starts
                            .get(groups.group[source])
                            .is_some_and(|&lo| groups.nodes[lo] == source)
                    })
                    && crossing.iter().any(|item| item.node == id);
                !continued
            }) || doc.page_text_roots(index as u32).any(omitted)
        }) {
            return Err(Fallback);
        }

        let mut count = initial_count;
        let (copy, pages, sizes_here) = loop {
            let end = group.saturating_add(count);
            let (ids, guard) = groups.window(group, end);
            let cascade = cascade_for(&trial[page], &ids);
            let mut document = inputs.pristine.extract_continuation(ids).ok_or(Fallback)?;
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
            let layout = Relayout::prepared(
                inputs,
                PageAxis::Y,
                &trial,
                &sizes,
                resume,
                document,
                cascade,
            );
            let (copy, pages) = layout.run().map_err(TrialError::Layout)?.ok_or(Fallback)?;
            check_floats(&copy.document, &copy.cascade)?;
            require(groups.paints_in_order(&copy.document, &pages))?;
            let resolved = (inputs.page_geometries)(&pages);
            require(alternating(&resolved))?;
            if let Some(guard) = guard {
                // The next break must precede the last retained run. Its
                // trailing margin and break-after can depend on a sibling.
                let boundary = pages.iter().position(|slice| {
                    copy.document
                        .page_fragments(slice.page_index)
                        .any(|f| f.node().0 as usize == guard)
                });
                if !matches!(boundary,Some(at) if at>=2) {
                    count = count.saturating_mul(2);
                    continue;
                }
            }
            #[cfg(test)]
            count_left_out(group > 0, guard.is_some());
            break (copy, pages, resolved);
        };
        trial.truncate(page);
        trial.extend(pages);
        sizes.truncate(page);
        sizes.extend(sizes_here);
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
