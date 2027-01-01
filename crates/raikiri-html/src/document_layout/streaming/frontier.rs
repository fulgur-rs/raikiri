//! The stable frontier of a partly parsed document: the earliest node whose
//! layout may still change once more input arrives.
//!
//! Everything before the frontier in tree order lays out the same way
//! whatever input follows, so pages that end before it can be committed.
//! The frontier is the earliest of:
//!
//! - an open element whose layout depends on children that may not have
//!   arrived yet: tables (auto layout measures every row), flex and grid
//!   containers, multi-column containers (balancing measures all content),
//!   boxes with `break-inside: avoid*`, and shrink-to-fit or
//!   `min-content` wide boxes (floats and absolutely positioned boxes with
//!   an auto width), whose width comes from their widest content;
//! - an open element whose painting turns on its whole height: a
//!   `transform` that does more than translate, which turns the box about
//!   its transform origin, or a translation by a percentage of its height.
//!   A page that shows the start of such a box would otherwise be drawn
//!   with the height of the content that arrived so far;
//! - an open element with auto directionality (`dir=auto`, or `<bdi>`
//!   without a valid `dir`), whose direction comes from its first strong
//!   character, which may not have arrived yet, and which `:dir()` exposes
//!   to the styles of everything inside it;
//! - an open fixed positioned box, which holds everything: it repeats on
//!   every page;
//! - the outermost element of open foreign content such as SVG, which is
//!   laid out and painted as a whole;
//! - the start of the trailing inline run of the innermost open block
//!   container, because a paragraph's bidi direction, `text-wrap: balance`
//!   and orphans / widows depend on all of its lines. Inline-level boxes,
//!   floats, absolutely positioned boxes and boxes that generate no box of
//!   their own belong to the run around them rather than being block
//!   containers here, and an open box of the first kind above that belongs
//!   to a run holds from the start of that run, since its size reflows the
//!   lines before it;
//! - the document root, when the images of the canvas background fill or
//!   are placed in the root element's box along all the pages, which only
//!   the end of the input gives the height of;
//! - the document root, when a selector's result can change as later
//!   siblings or descendants arrive (see
//!   [`raikiri_style::RuleTree::has_forward_dependent_selectors`]); the
//!   style of an open ancestor such as `<body>` could still change.
//!
//! "Earliest" is in tree order: foster parenting can put an open element
//! before an open table.
//!
//! A frontier node joined to the content before it by `break-before:
//! avoid*` or `break-after: avoid*` moves back to that content, since the
//! page boundary between them is not final either. That includes content
//! before an ancestor the frontier node starts.

use raikiri_dom::{CanvasBoxUse, Document, canvas_box_use};
use raikiri_style::computed::ComputedValues;
use raikiri_style::property::{
    BreakBetween, BreakInside, ContentComponent, DisplayValue, FloatValue, PositionValue,
};
use raikiri_style::{CascadeResult, ComputedLengthPercentageOrAuto, ComputedTransformFunction};
use raikiri_traits::NodeKind;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::document_layout::DocumentLayout;

const XHTML: &str = "http://www.w3.org/1999/xhtml";

/// Where a partly parsed document stops being final.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Frontier {
    /// Everything parsed so far is final.
    End,
    /// This node and everything after it in tree order may still change.
    At(usize),
}

/// Find the stable frontier of `document`, a snapshot taken while the tree
/// builder held the element handles `traced` (see
/// [`crate::sink::traced_handles`]).
pub(crate) fn stable_frontier(
    document: &Document,
    cascade: &CascadeResult,
    traced: &[usize],
    forward_dependent_selectors: bool,
) -> Frontier {
    let root = document.root_index();
    if forward_dependent_selectors {
        return Frontier::At(root);
    }
    // The root's box, which the images of the canvas are sized and placed
    // by, ends where the content that arrived ends until the input ends.
    if canvas_box_use(document, cascade) == CanvasBoxUse::Extent {
        return Frontier::At(root);
    }
    let open: Vec<usize> = open_elements(document, traced)
        .into_iter()
        .filter(|&id| {
            document
                .get_node(id)
                .is_some_and(|node| node.kind() == NodeKind::Element && node.is_in_document())
        })
        .collect();
    // A fixed positioned box repeats on every page, the earlier ones too.
    if open.iter().any(|&id| {
        computed(cascade, id).is_some_and(|values| {
            values.position == PositionValue::Fixed && values.display != DisplayValue::None
        })
    }) {
        return Frontier::At(root);
    }
    let mut position = vec![usize::MAX; document.node_count()];
    for (index, id) in document.preorder(document.root_index()).enumerate() {
        position[id] = index;
    }

    let mut held = Vec::new();
    let mut run_starts = RunStarts::default();
    let mut hidden = FxHashSet::default();
    for &id in &open {
        // Parents precede their children in the trace. A hidden subtree
        // cannot contribute a named string even when a child is block.
        if document.parent_of(id).is_some_and(|p| hidden.contains(&p))
            || computed(cascade, id).is_some_and(|v| v.display == DisplayValue::None)
        {
            hidden.insert(id);
        }
        if !is_html_element_in_document(document, id) {
            // Foreign content such as SVG is laid out and painted as a
            // whole, from its outermost element.
            if document
                .parent_of(id)
                .is_none_or(|parent| is_html_element_in_document(document, parent))
            {
                held.push(run_starts.surrounding(document, cascade, &position, id));
            }
            continue;
        }
        // Placement can be stable while the assigned string still grows.
        // The string evaluator currently reads descendants for every
        // content() variant, including before, after and first-letter.
        let reads_descendants = computed(cascade, id).is_some_and(|values| {
            !matches!(values.display, DisplayValue::None | DisplayValue::Contents)
                && values.string_set.iter().any(|(_, parts)| {
                    parts
                        .iter()
                        .any(|part| matches!(part, ContentComponent::Content { .. }))
                })
        });
        if has_auto_direction(document, id)
            || (reads_descendants
                && !hidden.contains(&id)
                && !(has_tag(document, id, "head")
                    && open.iter().any(|&n| has_tag(document, n, "body"))))
        {
            held.push(id);
        }
        if awaits_summary(document, id) {
            held.push(run_starts.surrounding(document, cascade, &position, id));
        }
        if computed(cascade, id)
            .is_none_or(|values| needs_all_children(values) || paints_from_whole_height(values))
        {
            held.push(run_starts.surrounding(document, cascade, &position, id));
        }
    }
    // `open` lists each element after its parent, so one pass finds every
    // depth; walking the ancestors of each would be quadratic in a deep
    // chain of open elements.
    let mut depths = FxHashMap::default();
    let mut innermost_block = None;
    let mut innermost_depth = 0;
    for &id in &open {
        let depth = document
            .parent_of(id)
            .and_then(|parent| depths.get(&parent))
            .map_or(1, |depth| depth + 1);
        depths.insert(id, depth);
        if depth >= innermost_depth
            && is_html_element_in_document(document, id)
            && !joins_inline_run(document, cascade, id)
        {
            innermost_block = Some(id);
            innermost_depth = depth;
        }
    }
    held.extend(innermost_block.and_then(|block| trailing_inline_run(document, cascade, block)));
    match held.into_iter().min_by_key(|&id| position[id]) {
        Some(id) => Frontier::At(join_avoided_breaks(document, cascade, id)),
        None => Frontier::End,
    }
}

/// Where the inline content of open boxes starts, remembered per node so
/// that a deep chain of open inline boxes climbs each ancestor once.
#[derive(Default)]
struct RunStarts {
    /// For a node, the earliest trailing inline run start among the parents
    /// it climbs through (see [`Self::surrounding`]).
    above: FxHashMap<usize, Option<usize>>,
}

impl RunStarts {
    /// Where the inline content that `id` belongs to starts: `id` itself, or,
    /// when `id` sits in the inline formatting context of its parent (as an
    /// inline-level box, a float or an absolutely positioned box), the start
    /// of the trailing inline run around it, climbing through inline
    /// ancestors. A box there that changes size reflows the lines before it.
    fn surrounding(
        &mut self,
        document: &Document,
        cascade: &CascadeResult,
        position: &[usize],
        id: usize,
    ) -> usize {
        let root = document.root_index();
        let mut path = Vec::new();
        let mut current = id;
        let mut earliest = loop {
            if let Some(&known) = self.above.get(&current) {
                break known;
            }
            match document.parent_of(current) {
                Some(parent) if parent != root && joins_inline_run(document, cascade, current) => {
                    path.push((current, parent));
                    current = parent;
                }
                _ => {
                    self.above.insert(current, None);
                    break None;
                }
            }
        };
        for (node, parent) in path.into_iter().rev() {
            earliest = earlier(
                position,
                trailing_inline_run(document, cascade, parent),
                earliest,
            );
            self.above.insert(node, earliest);
        }
        earlier(position, Some(id), earliest).unwrap_or(id)
    }
}

/// Whichever of `a` and `b` comes first in tree order; `a` on a tie.
fn earlier(position: &[usize], a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(a), Some(b)) if position[b] < position[a] => Some(b),
        (Some(a), _) => Some(a),
        (None, b) => b,
    }
}

/// The HTML elements of `document` that may still receive children, given
/// the tree builder's handles `traced`.
pub(crate) fn open_html_elements(document: &Document, traced: &[usize]) -> Vec<usize> {
    open_elements(document, traced)
        .into_iter()
        .filter(|&id| is_html_element_in_document(document, id))
        .collect()
}

/// Narrow the tree builder's handles to the elements that may still receive
/// children.
///
/// The stack of open elements comes first in `traced` and every element on
/// it is a child of an element below it on the stack (or of the document),
/// so a handle is kept when its parent is the document or an element kept
/// before it. Stale entries of the list of active formatting elements are
/// usually children of an element that was closed and are dropped; the
/// rare one that survives is a closed element treated as open, which only
/// moves the frontier earlier. A closed `<head>` survives too, but it never
/// holds the frontier while `<body>` is open.
fn open_elements(document: &Document, traced: &[usize]) -> Vec<usize> {
    let root = document.root_index();
    let mut open: Vec<usize> = Vec::new();
    // The same ids as `open`, for the membership questions: a deep stack of
    // open elements asks one per handle.
    let mut kept: FxHashSet<usize> = FxHashSet::default();
    for &id in traced {
        if kept.contains(&id) {
            continue;
        }
        let parent = document.parent_of(id);
        if parent == Some(root) || parent.is_some_and(|parent| kept.contains(&parent)) {
            kept.insert(id);
            open.push(id);
        }
    }
    open
}

/// How many leading pages of `laid_out`, a layout of the snapshot
/// `document`, are final.
///
/// Content before the frontier is final, and so is everything up to the
/// last node, apart from one thing: content that arrives later can join the
/// last node with an avoided break. Each node of `held` is not final either,
/// nor anything after it. The earliest page holding content at or after any
/// of these points is not final, and neither is the page before it, whose
/// end break depends on what that content does. Every earlier page lies
/// wholly before all of them.
pub(crate) fn final_page_count(
    document: &Document,
    cascade: &CascadeResult,
    frontier: Frontier,
    held: &[usize],
    laid_out: &DocumentLayout,
) -> u32 {
    let order: Vec<usize> = document.preorder(document.root_index()).collect();
    let Some(&last) = order.last() else {
        return 0;
    };
    let mut position = vec![usize::MAX; document.node_count()];
    for (index, &id) in order.iter().enumerate() {
        position[id] = index;
    }
    let mut earliest_unstable = position[join_avoided_breaks(document, cascade, last)];
    if let Frontier::At(id) = frontier {
        earliest_unstable = earliest_unstable.min(position[id]);
    }
    for &id in held {
        if let Some(&index) = position.get(join_avoided_breaks(document, cascade, id)) {
            earliest_unstable = earliest_unstable.min(index);
        }
    }

    let page_count = laid_out.page_count();
    let mut first_page = vec![page_count; document.node_count()];
    for index in 0..page_count {
        for fragment in laid_out.page_at(index as usize).fragments() {
            let node = fragment.node().0 as usize;
            if let Some(page) = first_page.get_mut(node) {
                *page = (*page).min(index);
            }
        }
    }
    let unstable_page = order[earliest_unstable..]
        .iter()
        .map(|&id| first_page[id])
        .min()
        .unwrap_or(page_count);
    unstable_page.saturating_sub(1)
}

/// Every node reachable from the document root, in tree order.
fn computed(cascade: &CascadeResult, id: usize) -> Option<&ComputedValues> {
    cascade.computed.get(id)
}

fn is_html_element_in_document(document: &Document, id: usize) -> bool {
    document
        .get_node(id)
        .is_some_and(|node| node.kind() == NodeKind::Element && node.is_in_document())
        && document.element_namespace_uri(id) == Some(XHTML)
}

/// Whether the box's layout, including the position of its first children,
/// depends on children that come later.
fn needs_all_children(values: &ComputedValues) -> bool {
    has_intrinsic_width(values)
        || (values.display.is_flex_or_grid_container()
            || matches!(
                values.display,
                DisplayValue::Table | DisplayValue::InlineTable
            ))
        || values.asks_for_columns()
        || values.break_inside != BreakInside::Auto
}

/// Whether the painter needs the box's whole height to draw any part of it:
/// its `transform` resolves against the border box (CSS Transforms 1 §6),
/// whose height an open box does not know yet. A transform that only
/// translates by lengths, or by a percentage of the width, does not use it.
fn paints_from_whole_height(values: &ComputedValues) -> bool {
    values.transform.iter().any(|function| match function {
        ComputedTransformFunction::Translate(_, y) | ComputedTransformFunction::TranslateY(y) => {
            y.has_percent()
        }
        ComputedTransformFunction::TranslateX(_) => false,
        _ => true,
    })
}

/// Whether the box's width depends on the size of its content: a
/// `min-content`, `max-content` or `fit-content` width, or the shrink-to-fit
/// width of a float or an absolutely positioned box (CSS 2 §10.3.5,
/// §10.3.7). A later child with a wider unbreakable line can widen the box
/// and reflow every earlier line in it.
fn has_intrinsic_width(values: &ComputedValues) -> bool {
    match &values.width {
        ComputedLengthPercentageOrAuto::Auto => {
            values.float != FloatValue::None
                || matches!(
                    values.position,
                    PositionValue::Absolute | PositionValue::Fixed
                )
        }
        width => width.is_content_keyword(),
    }
}

fn has_tag(document: &Document, id: usize, name: &str) -> bool {
    document
        .get_node(id)
        .and_then(|node| node.tag_name())
        .is_some_and(|tag| tag.eq_ignore_ascii_case(name))
}

/// Whether the element's directionality is resolved from its text (HTML
/// §3.2.6.4): `dir=auto`, or a `<bdi>` whose `dir` is missing or invalid.
fn has_auto_direction(document: &Document, id: usize) -> bool {
    match document.element_attribute(id, "dir") {
        Some(value) if value.eq_ignore_ascii_case("auto") => true,
        Some(value) if value.eq_ignore_ascii_case("ltr") || value.eq_ignore_ascii_case("rtl") => {
            false
        }
        _ => document
            .get_node(id)
            .and_then(|node| node.tag_name())
            .is_some_and(|tag| tag.eq_ignore_ascii_case("bdi")),
    }
}

/// Whether `id` is a `<details>` that has no `summary` child yet. Its first
/// summary, when one arrives, takes the place of the default legend and is
/// laid out ahead of the children before it (HTML §15.5.4). A `details` that
/// generates no box needs no check here: it joins the trailing inline run of
/// its parent, which holds it anyway.
fn awaits_summary(document: &Document, id: usize) -> bool {
    let is_tag = |id: usize, tag: &str| {
        is_html_element_in_document(document, id)
            && document
                .get_node(id)
                .and_then(|node| node.tag_name())
                .is_some_and(|name| name.eq_ignore_ascii_case(tag))
    };
    is_tag(id, "details")
        && document
            .get_node(id)
            .is_some_and(|node| !node.children.iter().any(|&child| is_tag(child, "summary")))
}

/// Whether `id` can belong to the inline formatting context of its parent:
/// text, inline-level boxes, floats and absolutely positioned boxes (which
/// are blockified but still sit in the surrounding inline content), and
/// boxes that generate no box of their own.
fn joins_inline_run(document: &Document, cascade: &CascadeResult, id: usize) -> bool {
    let Some(node) = document.get_node(id) else {
        return false;
    };
    match node.kind() {
        NodeKind::Text => true,
        NodeKind::Element => computed(cascade, id).is_none_or(|values| {
            values.display.is_inline_level()
                || values.float != FloatValue::None
                || matches!(
                    values.position,
                    PositionValue::Absolute | PositionValue::Fixed
                )
                || matches!(values.display, DisplayValue::None | DisplayValue::Contents)
        }),
        _ => false,
    }
}

/// The first node of the run of inline content that ends `block`'s
/// children, if its last child is inline content.
fn trailing_inline_run(
    document: &Document,
    cascade: &CascadeResult,
    block: usize,
) -> Option<usize> {
    let children = &document.get_node(block)?.children;
    let mut start = None;
    for &child in children.iter().rev() {
        if !document
            .get_node(child)
            .is_some_and(|node| node.is_in_document())
        {
            continue;
        }
        if !joins_inline_run(document, cascade, child) {
            break;
        }
        start = Some(child);
    }
    start
}

fn avoids_break(value: BreakBetween) -> bool {
    matches!(
        value,
        BreakBetween::Avoid | BreakBetween::AvoidPage | BreakBetween::AvoidColumn
    )
}

/// Move `id` back over earlier content that it is joined to by an avoided
/// break. A node that starts its parent's content shares the break point
/// before the parent, so the search climbs through first children and a
/// `break-before` on any of them counts for that break point.
/// Each visited parent's prefix is scanned once and then consumed backward;
/// separate calls can revisit the same prefixes.
fn join_avoided_breaks(document: &Document, cascade: &CascadeResult, id: usize) -> usize {
    let mut result = id;
    let mut current = id;
    let mut avoid_before = false;
    let mut preceding = previous_element_siblings(document, current);
    loop {
        avoid_before |=
            computed(cascade, current).is_some_and(|values| avoids_break(values.break_before));
        match preceding.next() {
            Some(previous) => {
                let avoid_after = computed(cascade, previous)
                    .is_some_and(|values| avoids_break(values.break_after));
                if !(avoid_before || avoid_after) {
                    return result;
                }
                result = previous;
                current = previous;
                avoid_before = false;
            }
            None => match document.parent_of(current) {
                Some(parent) if parent != document.root_index() => {
                    current = parent;
                    preceding = previous_element_siblings(document, current);
                }
                _ => return result,
            },
        }
    }
}

fn previous_element_siblings(document: &Document, id: usize) -> impl Iterator<Item = usize> + '_ {
    let siblings = document
        .parent_of(id)
        .and_then(|parent| document.get_node(parent))
        .map(|node| node.children.as_slice())
        .unwrap_or(&[]);
    let position = siblings
        .iter()
        .position(|&sibling| {
            #[cfg(test)]
            tests::record_sibling_visit();
            sibling == id
        })
        .unwrap_or(0);
    siblings[..position]
        .iter()
        .rev()
        .copied()
        .filter(|&sibling| {
            #[cfg(test)]
            tests::record_sibling_visit();
            document
                .get_node(sibling)
                .is_some_and(|node| node.kind() == NodeKind::Element && node.is_in_document())
        })
}

#[cfg(test)]
mod tests;
