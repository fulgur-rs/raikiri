//! Content left out of a layout that resumes at a page start.
//!
//! A layout that resumes where a page begins in an earlier layout of the
//! same document does not need the content wholly before that point, and a
//! layout of a few pages does not need the content wholly after them. Both
//! lay that content out as `display: none` (see
//! [`raikiri_dom::Document::skip_layout`]). Leaving content out is only safe
//! where nothing that is laid out depends on how that content was laid out;
//! the functions here find such content, or refuse.

use raikiri_dom::{CanvasBoxUse, Document, canvas_background_owner, canvas_box_use};
use raikiri_style::computed::ComputedValues;
use raikiri_style::property::BackgroundImage;
use raikiri_style::property::{
    BreakInside, ContentComponent, DisplayValue, FloatValue, OverflowValue, PositionValue,
};
use raikiri_style::{CascadeResult, ComputedLengthPercentageOrAuto};
use raikiri_style::{PseudoElem, StyleNodeId};
use raikiri_traits::NodeKind;

/// Whether the document as a whole lets a layout leave content out: the
/// images of the canvas background are not tiled from the root element's
/// box, which a layout that leaves content out begins or ends elsewhere, and
/// no element is a running element or looks up the pages of other content
/// with `target-counter()`, `target-counters()` or `target-text()`.
pub(crate) fn may_leave_content_out(dom: &Document, cascade: &CascadeResult) -> bool {
    may_extract_content(dom, cascade)
        && !cascade
            .computed
            .iter()
            .any(|computed| !computed.running_templates.is_empty())
}

// Compact continuations resolve running elements against the original
// document. Other references to arbitrary nodes still require a full copy.
pub(super) fn may_extract_content(dom: &Document, cascade: &CascadeResult) -> bool {
    if canvas_box_use(dom, cascade) != CanvasBoxUse::None {
        return false;
    }
    let looks_up_targets = |computed: &ComputedValues| {
        computed.content.iter().any(|component| {
            matches!(
                component,
                ContentComponent::TargetCounter { .. }
                    | ContentComponent::TargetCounters { .. }
                    | ContentComponent::TargetText { .. }
            )
        })
    };
    !(cascade.computed.iter().any(looks_up_targets)
        || cascade
            .pseudo
            .values()
            .any(|computed| looks_up_targets(computed.as_ref())))
}

/// The elements wholly before `target` that a resumed layout can leave out:
/// the earlier element siblings of `target` and of each of its ancestors,
/// at every level where the child is a block-level box of a block container
/// in the normal flow. Returns `None` when an ancestor at such a level is
/// not one.
///
/// `layout` is the laid-out document `target`'s page comes from, which tells
/// the inline content of paragraphs apart from block-level boxes. Siblings
/// inside a paragraph are part of the paragraph's lines and are kept.
pub(crate) fn skipped_before(
    dom: &Document,
    layout: &Document,
    cascade: &CascadeResult,
    target: usize,
) -> Option<Vec<usize>> {
    let mut skipped = Vec::new();
    let mut child = target;
    for parent in dom.ancestors(target) {
        let inline_content = layout
            .get_node(layout.local_node_index(child)?)
            .is_some_and(|node| node.in_ifc_subtree());
        if !inline_content {
            if dom.get_node(parent)?.kind() == NodeKind::Element
                && !is_flow_block_container(cascade.computed.get(parent)?)
            {
                return None;
            }
            // Leaving content out shortens a box that holds it only when
            // its height follows its content. The layout sizes the body,
            // and the root above it, itself.
            if dom.get_node(parent)?.kind() == NodeKind::Element
                && !is_layout_root_or_above(dom, parent)
                && !has_content_height(cascade.computed.get(parent)?)
            {
                return None;
            }
            // A box sized by its content gets narrower without the content
            // left out, and so does everything laid out in it.
            if dom.get_node(parent)?.kind() == NodeKind::Element
                && has_content_width(cascade.computed.get(parent)?)
            {
                return None;
            }
            // A transform turns a box about an origin found from its whole
            // border box, which starts higher than a relayout begins it.
            if dom.get_node(parent)?.kind() == NodeKind::Element
                && !cascade.computed.get(parent)?.transform.is_empty()
            {
                return None;
            }
            // Generated text after the cut uses the original offset
            // of the text that precedes it inside this container.
            if cascade
                .pseudo
                .contains_key(&(StyleNodeId::new(parent as u64), PseudoElem::After))
            {
                return None;
            }
            let siblings = &dom.get_node(parent)?.children;
            for &sibling in siblings.iter().take_while(|&&sibling| sibling != child) {
                if is_shown_element(dom, cascade, sibling) {
                    skipped.push(sibling);
                }
            }
        }
        child = parent;
    }
    Some(skipped)
}

/// Whether an element with these computed values lays its children out as a
/// block container in the normal flow.
fn is_flow_block_container(computed: &ComputedValues) -> bool {
    // Alignment padding is shared by all lines under this ancestor.
    computed.text_group_align == raikiri_style::property::TextGroupAlign::None
        && matches!(
            (computed.display, computed.float, &computed.position),
            (
                DisplayValue::Block | DisplayValue::FlowRoot | DisplayValue::ListItem,
                FloatValue::None,
                PositionValue::Static | PositionValue::Relative,
            )
        )
}

/// Whether an element with these computed values takes the height of its
/// content.
fn has_content_height(computed: &ComputedValues) -> bool {
    let unset = |value: &ComputedLengthPercentageOrAuto| {
        matches!(value, ComputedLengthPercentageOrAuto::Auto)
            || matches!(value, ComputedLengthPercentageOrAuto::Px(px) if *px == 0.0)
    };
    matches!(computed.height, ComputedLengthPercentageOrAuto::Auto)
        && matches!(computed.max_height, ComputedLengthPercentageOrAuto::Auto)
        && unset(&computed.min_height)
}

/// Whether an element with these computed values takes a width, or a bound
/// on it, from its content (CSS Sizing 3 §3.1.1) rather than from its
/// containing block.
pub(super) fn has_content_width(computed: &ComputedValues) -> bool {
    computed.width.is_content_keyword()
        || computed.min_width.is_content_keyword()
        || computed.max_width.is_content_keyword()
}

/// Whether element `id` is the body or the root element above it.
fn is_layout_root_or_above(dom: &Document, id: usize) -> bool {
    is_body(dom, id) || !element_parent(dom, id)
}

/// Whether element `id` is a child of the root element.
fn is_body(dom: &Document, id: usize) -> bool {
    element_parent(dom, id)
        && dom
            .parent_of(id)
            .is_some_and(|parent| !element_parent(dom, parent))
}

/// Whether node `id` has an element parent.
fn element_parent(dom: &Document, id: usize) -> bool {
    dom.parent_of(id)
        .and_then(|parent| dom.get_node(parent))
        .is_some_and(|parent| parent.kind() == NodeKind::Element)
}

/// Which nodes are `roots` or inside the subtree of one of them.
pub(crate) fn inside_subtrees(dom: &Document, roots: &[usize]) -> Vec<bool> {
    let mut inside = vec![false; dom.node_count()];
    let mut stack = roots.to_vec();
    while let Some(id) = stack.pop() {
        if let Some(flag) = inside.get_mut(id) {
            *flag = true;
        }
        if let Some(node) = dom.get_node(id) {
            stack.extend(node.children.iter().copied());
        }
    }
    inside
}

/// The elements wholly after `cut` that a layout of the pages before it can
/// leave out: the later element siblings of `cut` and of each of its
/// ancestors, at every level where the child is a block-level box of a
/// block container in the normal flow. Returns `None` when an ancestor at
/// such a level is not one, or the content after `cut` could change how the
/// content before it is laid out.
///
/// Leaving that content out ends the ancestors of `cut` early, so only the
/// pages before the one where `cut` begins are laid out as they would be
/// with it. An ancestor must therefore not size or place anything before
/// `cut` from its whole extent: it is not sized by its content's width, not
/// transformed, not columns, not positioned (absolutely positioned boxes
/// inside it are placed from its whole box), does not clip its content,
/// paints no images over its box, and does not avoid breaks inside it, which
/// moves it whole to a page where it fits. The content left out holds no absolutely positioned or fixed box,
/// which can be placed on any page.
///
/// `layout` is a laid-out copy of the document, which tells the inline
/// content of paragraphs apart from block-level boxes.
pub(crate) fn skipped_after(
    dom: &Document,
    layout: &Document,
    cascade: &CascadeResult,
    cut: usize,
) -> Option<Vec<usize>> {
    let mut skipped = Vec::new();
    let mut child = cut;
    for parent in dom.ancestors(cut) {
        let inline_content = layout
            .get_node(child)
            .is_some_and(|node| node.in_ifc_subtree());
        if !inline_content {
            if dom.get_node(parent)?.kind() == NodeKind::Element {
                let computed = cascade.computed.get(parent)?;
                if !is_flow_block_container(computed)
                    || computed.position != PositionValue::Static
                    || has_content_width(computed)
                    || !computed.transform.is_empty()
                    || computed.asks_for_columns()
                    || computed.overflow.x != OverflowValue::Visible
                    || computed.overflow.y != OverflowValue::Visible
                    || computed.break_inside != BreakInside::Auto
                    || paints_images_over_its_box(computed)
                    // Truncation can move generated content and shorten
                    // a fragment that still intersects the resumed page.
                    || generated_boxes(cascade, parent).next().is_some()
                {
                    return None;
                }
            }
            let siblings = &dom.get_node(parent)?.children;
            let later = siblings
                .iter()
                .skip_while(|&&sibling| sibling != child)
                .skip(1);
            for &sibling in later {
                if is_shown_element(dom, cascade, sibling) {
                    skipped.push(sibling);
                }
            }
        }
        child = parent;
    }
    (!holds_out_of_flow_boxes(dom, cascade, &skipped, false)).then_some(skipped)
}

/// Whether element `id` is in the document and generates boxes.
fn is_shown_element(dom: &Document, cascade: &CascadeResult, id: usize) -> bool {
    dom.get_node(id)
        .is_some_and(|node| node.kind() == NodeKind::Element && node.is_in_document())
        && cascade
            .computed
            .get(id)
            .is_some_and(|computed| computed.display != DisplayValue::None)
}

/// Whether the subtrees of `roots` hold an absolutely positioned or fixed
/// box, or, with `floats`, a float, or a box with a negative block margin:
/// boxes that can reach pages away from the content around them, or pull
/// the content after them back over it.
pub(crate) fn holds_out_of_flow_boxes(
    dom: &Document,
    cascade: &CascadeResult,
    roots: &[usize],
    floats: bool,
) -> bool {
    let out_of_flow = |computed: &ComputedValues| {
        matches!(
            computed.position,
            PositionValue::Absolute | PositionValue::Fixed
        ) || (floats && computed.float != FloatValue::None)
            || !is_non_negative(&computed.margin.top)
            || !is_non_negative(&computed.margin.bottom)
    };
    let mut stack = roots.to_vec();
    while let Some(id) = stack.pop() {
        let computed = cascade.computed.get(id);
        if computed.is_some_and(|computed| computed.display == DisplayValue::None) {
            continue;
        }
        if computed.is_some_and(out_of_flow) || generated_boxes(cascade, id).any(out_of_flow) {
            return true;
        }
        if let Some(node) = dom.get_node(id) {
            stack.extend(node.children.iter().copied());
        }
    }
    false
}

/// Whether a margin is known not to be negative.
fn is_non_negative(margin: &ComputedLengthPercentageOrAuto) -> bool {
    match margin {
        ComputedLengthPercentageOrAuto::Px(value)
        | ComputedLengthPercentageOrAuto::Percent(value) => *value >= 0.0,
        ComputedLengthPercentageOrAuto::Auto => true,
        _ => false,
    }
}

/// The computed values of the `::before` and `::after` of element `id`.
fn generated_boxes(cascade: &CascadeResult, id: usize) -> impl Iterator<Item = &ComputedValues> {
    [PseudoElem::Before, PseudoElem::After]
        .into_iter()
        .filter_map(move |pseudo| cascade.pseudo.get(&(StyleNodeId::new(id as u64), pseudo)))
        .map(|computed| &**computed)
}

/// Whether the root element or the body paints its own box: a border, an
/// outline, a shadow or a background of its own, or a transform about its
/// box. Leaving the content before a page start out begins those boxes at
/// the start, where they would paint their top edge.
pub(crate) fn layout_roots_paint_their_box(dom: &Document, cascade: &CascadeResult) -> bool {
    let canvas = canvas_background_owner(dom, cascade);
    let root = dom.document_element_index();
    let body = raikiri_dom::paint_rules::find_paint_root(dom);
    [root, body]
        .into_iter()
        .flatten()
        .filter_map(|id| Some((id, cascade.computed.get(id)?)))
        .any(|(id, computed)| {
            let border = &computed.border;
            [&border.top, &border.right, &border.bottom, &border.left]
                .iter()
                .any(|side| side.width().px() > 0.0)
                || computed.border_image.source != BackgroundImage::None
                || computed.outline.width().px() > 0.0
                || !computed.box_shadow.is_empty()
                || !computed.transform.is_empty()
                || (Some(id) != canvas
                    && (computed.has_background_image() || computed.background_color.a != 0))
        })
}

/// Whether a box with these computed values paints images that are placed
/// or sized from its whole box: background images and a border image.
pub(crate) fn paints_images_over_its_box(computed: &ComputedValues) -> bool {
    computed.has_background_image() || computed.border_image.source != BackgroundImage::None
}

/// Whether an element in the document is absolutely positioned. Such a box
/// whose containing block is the initial one is placed from the first page
/// of a layout, which a layout that leaves the content before its start out
/// begins elsewhere.
pub(crate) fn has_absolute_boxes(dom: &Document, cascade: &CascadeResult) -> bool {
    let absolute = |computed: &ComputedValues| {
        computed.position == PositionValue::Absolute && computed.display != DisplayValue::None
    };
    (0..dom.node_count()).any(|id| {
        dom.get_node(id)
            .is_some_and(|node| node.kind() == NodeKind::Element && node.is_in_document())
            && (cascade.computed.get(id).is_some_and(absolute)
                || generated_boxes(cascade, id).any(absolute))
    })
}
