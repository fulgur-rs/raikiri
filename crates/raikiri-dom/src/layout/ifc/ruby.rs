//! Ruby containers in an inline formatting context (CSS Ruby 1).
//!
//! A `display: ruby` element is handed to shodo as ruby segments: bases that
//! stay in the line and annotations that shodo places beside them. The
//! element's children are grouped into segments as CSS Ruby 1 §2.2 groups
//! them into anonymous boxes: a run of base-level content followed by a run
//! of annotation-level content forms one segment, consecutive `ruby-text`
//! boxes form one annotation level, and every `ruby-text-container` forms a
//! level of its own.
//!
//! A `ruby-text` box that is not a child of a ruby container or a
//! `ruby-text-container` is improperly contained: an anonymous ruby container
//! wraps each run of such boxes, giving every one an empty base of its own.
//!
//! Ruby content is inline-level: a block-level box in it is inlinized into an
//! atomic inline (CSS Ruby 1 §2.2), and a `ruby-base` or `ruby-base-container`
//! that is not a child of a ruby container or a base container is an inline
//! box.
//!
//! Inline and atomic `::before` and `::after` content takes part like the
//! content of its element: in a ruby base or annotation, or in an inline box
//! there, it is laid out with the rest of the box, and that of the ruby
//! container is base-level content of the container (CSS Ruby 1 §2.2). That
//! of a base or annotation container is content of the container, and one
//! with the `display` of the boxes of its ruby container, base container or
//! annotation container (`ruby-base` or `ruby-text`) is a base or an
//! annotation of its own.
//!
//! Content that this mapping does not cover yet (block-level generated
//! content, a `ruby-text-container` that is not a child of a ruby container,
//! atomic inlines in an inter-character annotation) leaves the container to
//! the ordinary inline path, which lays its bases and annotations out in the
//! line.

use super::assign::is_css_whitespace;
use super::boxes::{IfcBox, IfcBoxKind};
use super::error::IfcError;
use super::first_letter::FirstLetter;
use super::projection::{
    GeneratedCounters, GeneratedImages, anonymous_table_style, box_kind, push_generated,
    push_relative_offset, styled,
};
use super::style;
use crate::Document;
use crate::generated_content::{
    computed_for_id, generated_node_id, generated_origin, is_in_flow_generated_text,
};
use raikiri_style::property::{
    ContentComponent, DisplayValue, RubyPosition, TextWrapMode, Visibility, WhiteSpaceCollapse,
};
use raikiri_style::{CascadeResult, ComputedValues, PseudoElem};
use raikiri_traits::NodeKind;
use shodo::font::FontCollection;
use shodo::limits::Limits;
use shodo::node::{InlineEdges, NodeId, OutOfFlowKind, TextSource};
use shodo::style::InlineStyle;
use shodo::{ParagraphBuilder, RubyContent};
use std::borrow::Cow;
use std::collections::HashMap;

/// A ruby base or annotation: an element of its own, or an anonymous box
/// around a run of its parent's children.
#[derive(Debug)]
struct Part {
    /// The `ruby-base` or `ruby-text` element; `None` for an anonymous box.
    element: Option<usize>,
    /// The element whose style the box's text starts from: the element
    /// itself, or the parent of an anonymous box. A generated box starts
    /// from its own style, and this is its generated node id.
    style_owner: usize,
    /// The DOM children laid out in the box. The `::before` and `::after`
    /// of the ruby container stand among them by their generated node ids.
    children: Vec<usize>,
    /// White space between this box and the next one of its level: intra-
    /// level white space, which gets a column of its own (CSS Ruby 1 §2.3).
    tail: Vec<usize>,
    /// Floats and absolutely positioned boxes after this box in the source,
    /// before the next part: anchored at the end of its content, after its
    /// `::after`.
    anchors_after: Vec<usize>,
    /// The box is a `::before` or `::after` with `display: ruby-base` or
    /// `ruby-text`, whose generated node id is its only child. Like the box
    /// of an element, it keeps the white space at its edges, which is never
    /// intra-level white space, and it is an annotation of its own in its
    /// level.
    generated: bool,
}

impl Part {
    fn new(element: Option<usize>, style_owner: usize, children: Vec<usize>) -> Self {
        Self {
            element,
            style_owner,
            children,
            tail: Vec::new(),
            anchors_after: Vec::new(),
            generated: false,
        }
    }

    /// The part of the `::before` or `::after` with the generated node id
    /// `id`, whose text starts from the pseudo-element's own style.
    fn generated(id: usize) -> Self {
        Self {
            generated: true,
            ..Self::new(None, id, vec![id])
        }
    }
}

/// One level of annotations: a `ruby-text-container`, or the anonymous one
/// around consecutive `ruby-text` boxes.
#[derive(Debug)]
struct Level {
    container: Option<usize>,
    annotations: Vec<Part>,
}

mod containers;
pub(crate) use containers::{Owner as ContainerOwner, RubyContainers};

/// One ruby segment: bases and the annotation levels paired with them.
#[derive(Debug, Default)]
struct Segment {
    /// Text nodes of white space between this segment and the previous one,
    /// laid out in the line between the two (CSS Ruby 1 §2.3).
    gap: Vec<usize>,
    bases: Vec<Part>,
    levels: Vec<Level>,
}

/// How a ruby container is laid out.
#[derive(Debug)]
pub(super) struct Plan {
    segments: Vec<Segment>,
    /// Floats and absolutely positioned boxes inside the container, in
    /// source order, each with the index of the segment it is anchored
    /// before. They generate no ruby boxes, so one inside a segment is
    /// anchored after that segment; an index past the last segment anchors
    /// it at the end of the container.
    out_of_flow: Vec<(usize, usize)>,
    /// The `ruby-base-container` boxes of the container. They have no box in
    /// the paragraph, but their relative offsets move their bases.
    base_containers: Vec<usize>,
}

/// The paragraph data a ruby container adds to, besides the builder.
pub(super) struct Sink<'a> {
    pub(super) containers: &'a mut RubyContainers,
    pub(super) boxes: &'a mut Vec<IfcBox>,
    pub(super) text_nowrap: &'a mut HashMap<u64, bool>,
    pub(super) offsets: &'a mut Vec<(usize, (f32, f32))>,
    pub(super) percent_insets: &'a mut Vec<(usize, style::InlineRelativeInsets)>,
    pub(super) first_letter: &'a mut FirstLetter,
    pub(super) counters: &'a GeneratedCounters,
    pub(super) images: &'a mut GeneratedImages,
    /// The paragraph root's `direction` is `rtl`.
    pub(super) rtl: bool,
}

/// Whether `id` is the generated node id of a `::before` or `::after`, which
/// stands for the pseudo-element among the children of a ruby container.
fn is_generated(id: usize) -> bool {
    generated_origin(id).is_some()
}

/// Whether `id` is a text node of white space alone. Generated content is
/// never intra-level white space.
fn is_white_space_text(doc: &Document, id: usize) -> bool {
    if is_generated(id) {
        return false;
    }
    let node = &doc.nodes[id];
    node.kind() == NodeKind::Text
        && node
            .text_content()
            .is_some_and(|text| text.chars().all(is_css_whitespace))
}

/// Whether `id` takes no part in layout: a node outside the document, a
/// comment, white space that a run of table parts drops, or an element
/// that renders nothing.
fn is_skipped(doc: &Document, id: usize) -> bool {
    if is_generated(id) {
        return false;
    }
    let node = &doc.nodes[id];
    !node.is_in_document()
        || doc.is_white_space_beside_table_parts(id)
        || matches!(
            node.kind(),
            NodeKind::Comment | NodeKind::ProcessingInstruction
        )
        || (node.kind() == NodeKind::Element
            && (doc.nodes[id].display() == DisplayValue::None || node.is_unrendered_html_element()))
}

/// Whether `id` is a float or an absolutely positioned box.
fn is_out_of_flow(doc: &Document, cascade: &CascadeResult, id: usize) -> bool {
    !is_generated(id)
        && matches!(
            box_kind(cascade, doc, id),
            Some(IfcBoxKind::OutOfFlow | IfcBoxKind::Float)
        )
}

/// The `::before` and `::after` of `id` that have content in the line.
fn generated_content(cascade: &CascadeResult, id: usize) -> impl Iterator<Item = PseudoElem> + '_ {
    [PseudoElem::Before, PseudoElem::After]
        .into_iter()
        .filter(move |&pseudo| is_in_flow_generated_text(cascade, id, pseudo))
}

/// Whether `id` has `::before` or `::after` content in the line that is
/// neither an inline box nor an atomic inline: a ruby-internal box, which
/// takes a part of its own in the ruby rather than going with the content of
/// `id`, or a block-level box, which the ruby would inlinize (CSS Ruby 1
/// §2.2).
fn has_unplanned_generated_content(cascade: &CascadeResult, id: usize) -> bool {
    has_unplanned_generated_content_besides(cascade, id, &[])
}

/// As [`has_unplanned_generated_content`], except that `::before` and
/// `::after` content whose `display` is one of `parts` takes a ruby part of
/// its own: a ruby base or annotation of the ruby container, base container
/// or annotation container `id`.
fn has_unplanned_generated_content_besides(
    cascade: &CascadeResult,
    id: usize,
    parts: &[DisplayValue],
) -> bool {
    generated_content(cascade, id).any(|pseudo| {
        computed_for_id(cascade, generated_node_id(id, pseudo)).is_none_or(|cv| {
            cv.display != DisplayValue::Inline
                && !cv.display.is_atomic_inline_level()
                && !parts.contains(&cv.display)
        })
    })
}

/// The `display` of the generated box `id`: a `::before` or `::after` that
/// stands among the children of a ruby container by its generated node id.
fn generated_display(cascade: &CascadeResult, id: usize) -> Option<DisplayValue> {
    computed_for_id(cascade, id).map(|cv| cv.display)
}

/// How deeply the content of a ruby container may nest elements and ruby
/// containers before the container is left to the ordinary inline path.
const MAX_DEPTH: usize = 64;

/// Builds the segments of a ruby container.
struct Planner<'a> {
    doc: &'a Document,
    cascade: &'a CascadeResult,
    /// How deeply the container is nested in other ruby content.
    depth: usize,
    /// How many `display: contents` wrappers enclose the child being added.
    wrappers: usize,
    segments: Vec<Segment>,
    current: Segment,
    /// The current segment has annotations or a base container: base content
    /// starts the next one.
    annotated: bool,
    /// Base-level children not yet closed into an anonymous base.
    pending: Vec<usize>,
    /// The parent of the pending children.
    pending_owner: usize,
    /// White space after a base, kept when another base follows it.
    between: Vec<usize>,
    /// White space after the last annotation, before the next segment.
    gap: Vec<usize>,
    out_of_flow: Vec<(usize, usize)>,
    /// The `ruby-base-container` children, in order.
    base_containers: Vec<usize>,
    /// Floats and absolutely positioned boxes that are children of a base
    /// or annotation container, anchored after the segment they join.
    found: Vec<usize>,
}

impl Planner<'_> {
    /// Whether the content of `id` is plain inline content: text, inline
    /// boxes, ruby containers and improperly contained annotations, without
    /// generated content. Floats and absolutely positioned boxes are set
    /// aside.
    fn is_plain_inline(&mut self, id: usize) -> bool {
        self.is_plain_inline_at(id, 0)
    }

    fn is_plain_inline_at(&mut self, id: usize, depth: usize) -> bool {
        let (doc, cascade) = (self.doc, self.cascade);
        // The content is laid out recursively, so deeply nested content is
        // left to the ordinary inline path, which walks the tree iteratively.
        let nesting = self.depth + self.wrappers + depth;
        if nesting > MAX_DEPTH {
            return false;
        }
        if is_generated(id) || is_skipped(doc, id) || doc.nodes[id].kind() == NodeKind::Text {
            return true;
        }
        // A float or absolutely positioned box is anchored where it is in the
        // content of its base or annotation.
        if is_out_of_flow(doc, cascade, id) {
            return true;
        }
        // An atomic inline is one box in the line, whatever its content.
        let boxed = box_kind(cascade, doc, id);
        if boxed == Some(IfcBoxKind::Atomic) {
            return true;
        }
        if doc.nodes[id].kind() != NodeKind::Element
            || boxed.is_some()
            || has_unplanned_generated_content(cascade, id)
        {
            return false;
        }
        match doc.nodes[id].display() {
            // An element with `display: contents` generates no box: its
            // children take its place (CSS Display 3 §2.5). A ruby base or
            // base container that is not a child of a ruby container or a
            // base container is an inline box, as it is in the ordinary
            // inline path.
            DisplayValue::Inline
            | DisplayValue::Contents
            | DisplayValue::RubyBase
            | DisplayValue::RubyBaseContainer => doc.nodes[id]
                .children
                .iter()
                .all(|&child| self.is_plain_inline_at(child, depth + 1)),
            DisplayValue::Ruby => plan_at(doc, cascade, id, nesting + 1).is_some(),
            // An annotation outside a ruby container is wrapped in an
            // anonymous ruby container when it is laid out (CSS Ruby 1 §2.2).
            DisplayValue::RubyText => {
                let parent = doc.parent_of(id).unwrap_or(id);
                let children = &doc.nodes[id].children;
                // An atomic inline in an inter-character annotation is not
                // turned beside its base.
                let atomic_trouble =
                    holds_atomic(doc, cascade, &[id]) && is_inter_character(cascade, parent);
                !atomic_trouble
                    && children
                        .iter()
                        .all(|&child| self.is_plain_inline_at(child, depth + 1))
            }
            _ => false,
        }
    }

    /// Whether `id` is a ruby base or annotation element with plain content.
    fn is_plain_part(&mut self, id: usize) -> bool {
        box_kind(self.cascade, self.doc, id).is_none()
            && !has_unplanned_generated_content(self.cascade, id)
            && self.doc.nodes[id]
                .children
                .iter()
                .all(|&child| self.is_plain_inline_at(child, 1))
    }

    /// Close the pending children into an anonymous base. A run of white
    /// space alone generates no base: between two bases it stays in the line
    /// after the first, and between a base and its annotations it is
    /// discarded (CSS Ruby 1 §2.3).
    fn close_pending(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        if pending.is_empty() {
            return;
        }
        if pending.iter().all(|&id| is_white_space_text(self.doc, id)) {
            // White space after annotations never reaches this point: it is
            // collected as the gap before the next segment.
            if !self.current.bases.is_empty() {
                self.between.extend(pending);
            }
            return;
        }
        let part = Part::new(None, self.pending_owner, pending);
        self.push_base_part(part);
    }

    /// Base content after annotations starts a new segment.
    fn start_base(&mut self) {
        if self.annotated {
            let next = Segment {
                gap: std::mem::take(&mut self.gap),
                ..Segment::default()
            };
            self.segments
                .push(std::mem::replace(&mut self.current, next));
            self.annotated = false;
        }
    }

    fn push_base_part(&mut self, part: Part) {
        self.start_base();
        self.close_between(true);
        self.current.bases.push(part);
    }

    fn push_base(&mut self, element: usize) {
        let part = Part::new(
            Some(element),
            element,
            self.doc.nodes[element].children.clone(),
        );
        self.push_base_box(part);
    }

    /// Add the box of a `ruby-base` element or pseudo-element.
    fn push_base_box(&mut self, part: Part) {
        self.close_pending();
        self.push_base_part(part);
    }

    /// Start annotation-level content: white space before it is discarded.
    fn start_annotations(&mut self) {
        self.close_pending();
        self.close_between(false);
        self.gap.clear();
    }

    /// Close what is between the last base and what follows it: its white
    /// space stays in the line after the base when `keep_space` is set, and
    /// is discarded otherwise. Its floats and absolutely positioned boxes
    /// are anchored at the end of the base's content, the nearest place
    /// that is not between two parts of one ruby segment.
    fn close_between(&mut self, keep_space: bool) {
        let (doc, cascade) = (self.doc, self.cascade);
        let between = std::mem::take(&mut self.between);
        if let Some(previous) = self.current.bases.last_mut() {
            for id in between {
                if is_out_of_flow(doc, cascade, id) {
                    previous.anchors_after.push(id);
                } else if keep_space {
                    previous.tail.push(id);
                }
            }
        }
    }

    /// Hold the float or absolutely positioned box `id` at its place among
    /// base-level content: in the anonymous base around the content before
    /// it, or else at the end of the last base. Returns `false` when
    /// there is no base-level content before it.
    fn hold_between_bases(&mut self, id: usize) -> bool {
        if self.annotated {
            return false;
        }
        if self
            .pending
            .iter()
            .any(|&pending| !is_white_space_text(self.doc, pending))
        {
            self.pending.push(id);
            return true;
        }
        if self.current.bases.is_empty() {
            return false;
        }
        self.close_pending();
        self.between.push(id);
        true
    }

    fn push_annotation(&mut self, element: usize) {
        let part = Part::new(
            Some(element),
            element,
            self.doc.nodes[element].children.clone(),
        );
        self.push_annotation_box(part);
    }

    /// Add the box of a `ruby-text` element or pseudo-element.
    fn push_annotation_box(&mut self, part: Part) {
        let gap = std::mem::take(&mut self.gap);
        self.start_annotations();
        // Consecutive annotations outside a container share an anonymous one.
        match self.current.levels.last_mut() {
            Some(level) if self.annotated && level.container.is_none() => {
                if let Some(previous) = level.annotations.last_mut() {
                    previous.tail = gap;
                }
                level.annotations.push(part);
            }
            _ => self.current.levels.push(Level {
                container: None,
                annotations: vec![part],
            }),
        }
        self.annotated = true;
    }

    /// The annotations of the `ruby-text-container` `container`, or `None`
    /// when its content is not plain.
    fn container_annotations(&mut self, container: usize) -> Option<Vec<Part>> {
        let doc = self.doc;
        let mut annotations: Vec<Part> = Vec::new();
        let mut run: Vec<usize> = Vec::new();
        // White space alone between two annotations is intra-level white
        // space after the first; at the ends of the container it is dropped.
        let close = |run: &mut Vec<usize>, annotations: &mut Vec<Part>| {
            let run = std::mem::take(run);
            if run.iter().all(|&id| is_white_space_text(doc, id)) {
                if let Some(previous) = annotations.last_mut() {
                    previous.tail = run;
                }
            } else {
                annotations.push(Part::new(None, container, run));
            }
        };
        for child in flattened_children(doc, self.cascade, container) {
            if is_skipped(doc, child) {
                continue;
            }
            if is_out_of_flow(doc, self.cascade, child) {
                self.found.push(child);
                continue;
            }
            if is_generated(child)
                && generated_display(self.cascade, child) == Some(DisplayValue::RubyText)
            {
                close(&mut run, &mut annotations);
                annotations.push(Part::generated(child));
            } else if !is_generated(child)
                && doc.nodes[child].kind() == NodeKind::Element
                && self.doc.nodes[child].display() == DisplayValue::RubyText
            {
                if !self.is_plain_part(child) {
                    return None;
                }
                close(&mut run, &mut annotations);
                annotations.push(Part::new(
                    Some(child),
                    child,
                    doc.nodes[child].children.clone(),
                ));
            } else if self.is_plain_inline(child) {
                run.push(child);
            } else {
                return None;
            }
        }
        let trailing = std::mem::take(&mut run);
        if !trailing.iter().all(|&id| is_white_space_text(doc, id)) {
            annotations.push(Part::new(None, container, trailing));
        } else if let Some(last) = annotations.last_mut() {
            last.tail.clear();
        }
        Some(annotations)
    }

    /// Add the bases of the `ruby-base-container` `container`.
    fn push_base_container(&mut self, container: usize) -> Option<()> {
        self.close_pending();
        self.close_between(false);
        self.base_containers.push(container);
        // A base container is the whole base level of its segment (CSS Ruby
        // 1 §2.3.1): bases before it end their segment, and so does it.
        if !self.current.bases.is_empty() {
            self.annotated = true;
        }
        self.start_base();
        self.pending_owner = container;
        for base in flattened_children(self.doc, self.cascade, container) {
            if is_skipped(self.doc, base) {
                continue;
            }
            if is_out_of_flow(self.doc, self.cascade, base) {
                if !self.hold_between_bases(base) {
                    self.found.push(base);
                }
                continue;
            }
            if is_generated(base)
                && generated_display(self.cascade, base) == Some(DisplayValue::RubyBase)
            {
                self.push_base_box(Part::generated(base));
            } else if !is_generated(base)
                && self.doc.nodes[base].kind() == NodeKind::Element
                && self.doc.nodes[base].display() == DisplayValue::RubyBase
            {
                if !self.is_plain_part(base) {
                    return None;
                }
                self.push_base(base);
            } else if self.is_plain_inline(base) {
                self.pending.push(base);
            } else {
                return None;
            }
        }
        self.close_pending();
        self.close_between(false);
        self.annotated = true;
        Some(())
    }

    /// Add the child `child` of the ruby container `ruby`, and anchor what
    /// its content sets aside after the segment it joins.
    fn push_child(&mut self, ruby: usize, child: usize) -> Option<()> {
        self.push_child_content(ruby, child)?;
        let index = self.segments.len() + 1;
        let found = std::mem::take(&mut self.found);
        self.out_of_flow
            .extend(found.into_iter().map(|id| (index, id)));
        Some(())
    }

    fn push_child_content(&mut self, ruby: usize, child: usize) -> Option<()> {
        let (doc, cascade) = (self.doc, self.cascade);
        // The inline `::before` and `::after` of the container are base-level
        // content of it, like its text; one with `display: ruby-base` or
        // `ruby-text` is a base or an annotation of its own (CSS Ruby 1
        // §2.2).
        if is_generated(child) {
            match generated_display(cascade, child) {
                Some(DisplayValue::RubyBase) => self.push_base_box(Part::generated(child)),
                Some(DisplayValue::RubyText) => self.push_annotation_box(Part::generated(child)),
                _ => {
                    self.start_base();
                    self.pending.push(child);
                }
            }
            return Some(());
        }
        if is_skipped(doc, child) {
            return Some(());
        }
        if doc.nodes[child].kind() == NodeKind::Text {
            if self.annotated && is_white_space_text(doc, child) {
                self.gap.push(child);
            } else {
                if !is_white_space_text(doc, child) {
                    self.start_base();
                }
                self.pending.push(child);
            }
            return Some(());
        }
        // A positioned or floated box generates no ruby box, whatever its
        // display. It is anchored before the current segment until that
        // segment has content, and after it from then on.
        if is_out_of_flow(doc, cascade, child) {
            if self.hold_between_bases(child) {
                return Some(());
            }
            let started = !self.current.bases.is_empty()
                || !self.current.levels.is_empty()
                || self.pending.iter().any(|&id| !is_white_space_text(doc, id));
            let index = self.segments.len() + usize::from(started);
            self.out_of_flow.push((index, child));
            return Some(());
        }
        // A base or annotation container lays its own `::before` and
        // `::after` out among its children: inline ones as content, and
        // those with the display of its boxes as boxes of their own.
        let internal = |parts: &[DisplayValue]| {
            box_kind(cascade, doc, child).is_none()
                && !has_unplanned_generated_content_besides(cascade, child, parts)
        };
        // The children of an element with `display: contents` take its
        // place in the ruby container (CSS Display 3 §2.5), so they are
        // grouped as if they were children of the container, at any depth
        // of such wrappers.
        // The wrappers are walked recursively, so deeply nested ones leave
        // the container to the ordinary inline path.
        if is_contents_wrapper(doc, cascade, child) {
            if self.depth + self.wrappers >= MAX_DEPTH {
                return None;
            }
            self.wrappers += 1;
            for id in contents_of(doc, cascade, child) {
                self.push_child(ruby, id)?;
            }
            self.wrappers -= 1;
            return Some(());
        }
        match doc.nodes[child].display() {
            DisplayValue::RubyBase if self.is_plain_part(child) => self.push_base(child),
            DisplayValue::RubyText if self.is_plain_part(child) => self.push_annotation(child),
            DisplayValue::RubyTextContainer if internal(&[DisplayValue::RubyText]) => {
                let annotations = self.container_annotations(child)?;
                self.start_annotations();
                self.current.levels.push(Level {
                    container: Some(child),
                    annotations,
                });
                self.annotated = true;
            }
            DisplayValue::RubyBaseContainer if internal(&[DisplayValue::RubyBase]) => {
                self.push_base_container(child)?;
                self.pending_owner = ruby;
            }
            DisplayValue::RubyBase
            | DisplayValue::RubyText
            | DisplayValue::RubyTextContainer
            | DisplayValue::RubyBaseContainer => return None,
            _ if self.is_plain_inline(child) => {
                self.start_base();
                self.pending.push(child);
            }
            _ => return None,
        }
        Some(())
    }
}

/// The children of the ruby-internal container `container`, between its
/// `::before` and `::after`, with every `display: contents` element replaced
/// by its children (CSS Display 3 §2.5).
fn flattened_children(doc: &Document, cascade: &CascadeResult, container: usize) -> Vec<usize> {
    let mut children = Vec::new();
    let mut stack: Vec<usize> = contents_of(doc, cascade, container).rev().collect();
    while let Some(id) = stack.pop() {
        if is_contents_wrapper(doc, cascade, id) {
            stack.extend(contents_of(doc, cascade, id).rev());
        } else {
            children.push(id);
        }
    }
    children
}

/// `nodes` with every `display: contents` element replaced by its children.
fn flatten_contents<'a>(
    doc: &Document,
    cascade: &CascadeResult,
    nodes: &'a [usize],
) -> Cow<'a, [usize]> {
    if !nodes
        .iter()
        .any(|&id| is_contents_wrapper(doc, cascade, id))
    {
        return Cow::Borrowed(nodes);
    }
    let mut flat = Vec::with_capacity(nodes.len());
    let mut stack: Vec<usize> = nodes.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if is_contents_wrapper(doc, cascade, id) {
            stack.extend(contents_of(doc, cascade, id).rev());
        } else {
            flat.push(id);
        }
    }
    Cow::Owned(flat)
}

/// Whether `id` is an element with `display: contents` that its children
/// replace in a ruby container (CSS Display 3 §2.5), whatever they are.
fn is_contents_wrapper(doc: &Document, cascade: &CascadeResult, id: usize) -> bool {
    !is_generated(id)
        && doc.nodes[id].kind() == NodeKind::Element
        && doc.nodes[id].display() == DisplayValue::Contents
        && box_kind(cascade, doc, id).is_none()
        && !has_unplanned_generated_content(cascade, id)
}

/// The content that the `display: contents` element `id` puts in its place:
/// its children, between its inline `::before` and `::after`, which stand
/// for themselves by their generated node ids.
fn contents_of<'a>(
    doc: &'a Document,
    cascade: &'a CascadeResult,
    id: usize,
) -> impl DoubleEndedIterator<Item = usize> + 'a {
    let generated = move |pseudo| {
        is_in_flow_generated_text(cascade, id, pseudo).then(|| generated_node_id(id, pseudo))
    };
    generated(PseudoElem::Before)
        .into_iter()
        .chain(doc.nodes[id].children.iter().copied())
        .chain(generated(PseudoElem::After))
}

/// How the ruby container `ruby` is laid out, or `None` when its content is
/// not plain enough to hand to shodo.
pub(super) fn plan(doc: &Document, cascade: &CascadeResult, ruby: usize) -> Option<Plan> {
    plan_at(doc, cascade, ruby, 0)
}

fn plan_at(doc: &Document, cascade: &CascadeResult, ruby: usize, depth: usize) -> Option<Plan> {
    if has_unplanned_generated_content_besides(
        cascade,
        ruby,
        &[DisplayValue::RubyBase, DisplayValue::RubyText],
    ) || depth > MAX_DEPTH
    {
        return None;
    }
    let mut planner = Planner {
        doc,
        cascade,
        depth,
        wrappers: 0,
        segments: Vec::new(),
        current: Segment::default(),
        annotated: false,
        pending: Vec::new(),
        pending_owner: ruby,
        between: Vec::new(),
        gap: Vec::new(),
        out_of_flow: Vec::new(),
        base_containers: Vec::new(),
        found: Vec::new(),
    };
    // The container's own inline `::before` and `::after` are base-level
    // content around its children.
    for child in contents_of(doc, cascade, ruby) {
        planner.push_child(ruby, child)?;
    }
    planner.close_pending();
    planner.close_between(false);
    let mut segments = planner.segments;
    let current = planner.current;
    if !current.bases.is_empty() || !current.levels.is_empty() {
        segments.push(current);
    }
    // An inter-character annotation is turned beside its base, which an
    // atomic inline in it does not follow.
    let turned_atomic = segments.iter().any(|segment| {
        segment.levels.iter().any(|level| {
            is_inter_character(cascade, level.container.unwrap_or(ruby))
                && level.annotations.iter().any(|part| match part.element {
                    // The element's own generated content is in it.
                    Some(element) => holds_atomic(doc, cascade, &[element]),
                    None => holds_atomic(doc, cascade, &part.children),
                })
        })
    });
    if turned_atomic {
        return None;
    }
    Some(Plan {
        segments,
        out_of_flow: planner.out_of_flow,
        base_containers: planner.base_containers,
    })
}

/// The text nodes laid out in `nodes` and their descendants, in order.
fn texts(doc: &Document, cascade: &CascadeResult, nodes: &[usize]) -> Vec<usize> {
    let mut texts = Vec::new();
    let mut stack: Vec<usize> = nodes.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if is_generated(id) || is_skipped(doc, id) || is_out_of_flow(doc, cascade, id) {
            continue;
        }
        if doc.nodes[id].kind() == NodeKind::Text {
            texts.push(id);
        }
        // The text of an atomic inline belongs to a paragraph of its own.
        if !is_atomic(cascade, doc, id) {
            stack.extend(doc.nodes[id].children.iter().rev());
        }
    }
    texts
}

/// The texts at the start and the end of the content `nodes`, whose white
/// space is at an edge of the box. Generated content before the first text,
/// or after the last one, is the edge instead, and the white space next to
/// it stays: the `::before` and `::after` of the inline boxes in `nodes`
/// count as much as those standing in `nodes` by their generated ids.
fn edge_texts(
    doc: &Document,
    cascade: &CascadeResult,
    nodes: &[usize],
) -> (Option<usize>, Option<usize>) {
    let (mut first, mut last, mut started) = (None, None, false);
    // Iterative: the nesting is not bounded where this is asked.
    let mut stack: Vec<usize> = nodes.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if is_generated(id) {
            started = true;
            last = None;
            continue;
        }
        if is_skipped(doc, id) || is_out_of_flow(doc, cascade, id) || is_atomic(cascade, doc, id) {
            continue;
        }
        if doc.nodes[id].kind() == NodeKind::Text {
            if !started {
                first = Some(id);
            }
            started = true;
            last = Some(id);
            continue;
        }
        stack.extend(contents_of(doc, cascade, id).rev());
    }
    (first, last)
}

/// Whether the content of `nodes` holds an atomic inline in the line.
fn holds_atomic(doc: &Document, cascade: &CascadeResult, nodes: &[usize]) -> bool {
    // Iterative: the nesting is not bounded where this is asked.
    let mut stack = nodes.to_vec();
    while let Some(id) = stack.pop() {
        // A generated box is atomic, or holds an image, which is.
        if is_generated(id) {
            if computed_for_id(cascade, id)
                .is_some_and(|cv| cv.display.is_atomic_inline_level() || holds_image(cv))
            {
                return true;
            }
            continue;
        }
        let renders = !is_skipped(doc, id) && !is_out_of_flow(doc, cascade, id);
        if renders && is_atomic(cascade, doc, id) {
            return true;
        }
        if renders {
            stack.extend(contents_of(doc, cascade, id));
        }
    }
    false
}

/// Whether the `content` of a generated box holds an image.
fn holds_image(cv: &ComputedValues) -> bool {
    let image = |part: &ContentComponent| matches!(part, ContentComponent::Image { .. });
    cv.content.iter().any(image)
}

/// Whether the annotations that `owner` gives its `ruby-position` to are
/// placed between the characters of their base.
fn is_inter_character(cascade: &CascadeResult, owner: usize) -> bool {
    cascade.computed[owner].ruby_position == RubyPosition::InterCharacter
}

/// Whether `id` is an atomic inline.
fn is_atomic(cascade: &CascadeResult, doc: &Document, id: usize) -> bool {
    !is_generated(id) && box_kind(cascade, doc, id) == Some(IfcBoxKind::Atomic)
}

/// Whether text goes through the paragraph's `::first-letter`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Letter {
    /// Base text: the first letter of the paragraph may be in it.
    Base,
    /// Annotation text, which never holds the paragraph's first letter.
    Annotation,
}

/// Lays the content of ruby parts out in builders of their own.
struct Content<'a, 'b> {
    rtc_owner: Option<usize>,
    /// Content goes into the paragraph's own line, not into the content of
    /// a ruby base or annotation.
    in_line: bool,
    doc: &'a Document,
    cascade: &'a CascadeResult,
    fonts: &'a FontCollection,
    limits: &'a Limits,
    sink: &'a mut Sink<'b>,
    /// Floats and block-level absolutely positioned boxes in annotation
    /// content, anchored in the base-level line after their segment.
    hoisted: Vec<usize>,
}

impl Content<'_, '_> {
    /// Record the inline margins the element `id` is laid out with, for the
    /// box of a `::first-line` around it.
    fn note_margins(
        &mut self,
        id: usize,
        edges: &InlineEdges,
        percents: &shodo::node::InlineEdgePercents,
        comparison: Option<&style::ComparisonEdges>,
    ) {
        if let Some(first_line) = self.sink.first_letter.first_line.as_mut() {
            first_line.note_margins(id, edges, percents, comparison);
        }
    }

    /// The style the element `id` has on the first line, when a
    /// `::first-line` reaches it, recorded for the paint of the line. Values
    /// recorded before, for another part with the same element, are reused.
    fn first_line_style(&mut self, id: usize) -> Result<Option<InlineStyle>, IfcError> {
        let Some(first_line) = self.sink.first_letter.first_line.as_mut() else {
            return Ok(None);
        };
        let values = match first_line.noted_element(id) {
            Some(values) => values.clone(),
            None => {
                let Some(values) = first_line.element(self.doc, self.cascade, id) else {
                    return Ok(None);
                };
                first_line.note_element(id, values.clone());
                values
            }
        };
        styled(self.doc, self.cascade, &values, id, self.fonts).map(Some)
    }

    /// The style the `pseudo` of `element`, whose generated node id is `id`,
    /// has on the first line, when a `::first-line` reaches it, recorded for
    /// the paint of the line.
    fn generated_first_line_style(
        &mut self,
        id: usize,
        element: usize,
        pseudo: PseudoElem,
    ) -> Result<Option<InlineStyle>, IfcError> {
        let Some(first_line) = self.sink.first_letter.first_line.as_mut() else {
            return Ok(None);
        };
        let (doc, cascade, fonts) = (self.doc, self.cascade, self.fonts);
        first_line
            .generated(doc, cascade, element, pseudo)
            .map(|values| {
                first_line.note_generated(id, values.clone());
                styled(doc, cascade, &values, element, fonts)
            })
            .transpose()
    }

    /// Open the inline box of the element `id`, with `first`, the style it
    /// has on the first line when a `::first-line` reaches it.
    fn open_inline(
        &mut self,
        builder: &mut ParagraphBuilder,
        id: usize,
        (inline, first): (&InlineStyle, Option<&InlineStyle>),
        edges: InlineEdges,
        percents: shodo::node::InlineEdgePercents,
    ) {
        let comparison = style::ComparisonEdges::of(&self.cascade.computed[id], (true, true));
        self.note_margins(id, &edges, &percents, comparison.as_ref());
        match first {
            Some(first) => {
                builder.open_inline_with_first_line(NodeId(id as u64), inline, first, edges)
            }
            None => builder.open_inline(NodeId(id as u64), inline, edges),
        }
        .set_inline_edge_percents(percents);
        if let Some(comparison) = &comparison {
            builder.set_inline_edge_resolver(comparison.resolver());
        }
    }

    /// Record the line data of the element `id`: its relative offset and
    /// whether its content wraps.
    fn record_element(&mut self, id: usize) {
        let cv = &self.cascade.computed[id];
        push_relative_offset(
            self.sink.offsets,
            self.sink.percent_insets,
            id,
            cv,
            self.doc.nodes[id].box_properties(),
            self.sink.rtl,
        );
        self.sink.text_nowrap.insert(
            id as u64,
            cv.effective_text_wrap_mode == TextWrapMode::Nowrap,
        );
    }

    /// The style of a paragraph of ruby content whose text starts from the
    /// style of `owner`.
    fn paragraph(&mut self, owner: usize) -> Result<shodo::style::ParagraphStyle, IfcError> {
        // A generated box starts from its own style; its element stands for
        // it where the style refers to the document.
        let origin = generated_origin(owner);
        let element = origin.map_or(owner, |(element, _)| element);
        let cv = computed_for_id(self.cascade, owner).unwrap_or(&self.cascade.computed[element]);
        let root = styled(self.doc, self.cascade, cv, element, self.fonts)?; // cov:ignore: inline_style rejects only keywords added to its style enums after it was written.
        // On the first line the text starts from the values `owner` has
        // there (CSS Pseudo 4 §2.1.2).
        let first_line = match origin {
            Some((element, pseudo)) => self.generated_first_line_style(owner, element, pseudo)?,
            None => self.first_line_style(owner)?,
        };
        // The content's own `direction` and `unicode-bidi` give its base
        // direction.
        Ok(shodo::style::ParagraphStyle {
            direction: root.direction,
            unicode_bidi_plaintext: root.unicode_bidi == shodo::style::UnicodeBidi::Plaintext,
            root,
            first_line,
            ..shodo::style::ParagraphStyle::default()
        })
    }

    /// The content of `part`, and the node shodo gives its box. An anonymous
    /// box has no element: it takes the id of its first text, or else of
    /// `text`, the first text of its segment.
    fn part(
        &mut self,
        part: &Part,
        letter: Letter,
        text: usize,
        rtc_owner: Option<usize>,
    ) -> Result<(NodeId, RubyContent), IfcError> {
        let owner = part.style_owner;
        let paragraph = self.paragraph(owner)?;
        let mut builder = ParagraphBuilder::new(&paragraph, self.limits);
        if let Some(element) = part.element {
            self.record_element(element);
        }
        let first_text = texts(self.doc, self.cascade, &part.children)
            .first()
            .copied();
        // An anonymous box drops the white space at its edges: it is source
        // formatting around the ruby's children (CSS Ruby 1 §2.3).
        let ends = if part.element.is_none() && !part.generated {
            edge_texts(self.doc, self.cascade, &part.children)
        } else {
            (None, None)
        };
        let in_line = std::mem::replace(&mut self.in_line, false);
        let previous_owner = std::mem::replace(&mut self.rtc_owner, rtc_owner);
        let pushed = self.push_part_nodes(&mut builder, part, ends, letter);
        self.rtc_owner = previous_owner;
        self.in_line = in_line;
        pushed?;
        // A generated box is named after its pseudo-element.
        let node = part
            .element
            .or(part.generated.then_some(part.style_owner))
            .or(first_text)
            .unwrap_or(text);
        Ok((NodeId(node as u64), RubyContent::from_builder(builder)))
    }

    /// Push the content of `part`: its nodes, between the generated content
    /// of its element.
    fn push_part_nodes(
        &mut self,
        builder: &mut ParagraphBuilder,
        part: &Part,
        ends: (Option<usize>, Option<usize>),
        letter: Letter,
    ) -> Result<(), IfcError> {
        if let Some(element) = part.element {
            self.push_generated(builder, element, PseudoElem::Before, letter)?;
        }
        // The box of a generated part is the pseudo-element's own: its
        // content goes in without another inline box.
        self.sink.images.ruby_part = part.generated;
        let pushed = self.push_nodes(builder, &part.children, ends, letter);
        self.sink.images.ruby_part = false;
        pushed?;
        if let Some(element) = part.element {
            self.push_generated(builder, element, PseudoElem::After, letter)?;
        }
        for &id in &part.anchors_after {
            self.anchor_in(builder, id, letter);
        }
        Ok(())
    }

    /// Push the `pseudo` of `element`, when it has content in the line. Its
    /// text never holds the paragraph's first letter in an annotation.
    fn push_generated(
        &mut self,
        builder: &mut ParagraphBuilder,
        element: usize,
        pseudo: PseudoElem,
        letter: Letter,
    ) -> Result<(), IfcError> {
        if !is_in_flow_generated_text(self.cascade, element, pseudo) {
            return Ok(());
        }
        // The pseudo-element's box and text carry its generated id, which
        // names the container owning an annotation made only of it.
        self.sink
            .containers
            .source(generated_node_id(element, pseudo), self.rtc_owner);
        let (doc, cascade, fonts) = (self.doc, self.cascade, self.fonts);
        let Sink {
            first_letter,
            counters,
            text_nowrap,
            images,
            ..
        } = &mut *self.sink;
        let mut push = |first_letter: &mut FirstLetter| {
            push_generated(
                builder,
                doc,
                cascade,
                element,
                pseudo,
                fonts,
                counters,
                first_letter,
                text_nowrap,
                images,
            )
        };
        match letter {
            Letter::Base => push(first_letter),
            Letter::Annotation => first_letter.hold(push),
        }
    }

    /// Push the inline content `nodes`. White space that can collapse is
    /// removed at the start of the first text and at the end of the last
    /// one (`ends`), the edges of the box (CSS Ruby 1 §2.3).
    fn push_nodes(
        &mut self,
        builder: &mut ParagraphBuilder,
        nodes: &[usize],
        ends: (Option<usize>, Option<usize>),
        letter: Letter,
    ) -> Result<(), IfcError> {
        // An element with `display: contents` generates no box, so its
        // children are siblings of the nodes around it (CSS Display 3 §2.5).
        let nodes = flatten_contents(self.doc, self.cascade, nodes);
        let mut next = 0;
        while let Some(&id) = nodes.get(next) {
            next += 1;
            if let Some((element, pseudo)) = generated_origin(id) {
                self.push_generated(builder, element, pseudo, letter)?;
                continue;
            }
            if is_skipped(self.doc, id) {
                continue;
            }
            if is_out_of_flow(self.doc, self.cascade, id) {
                self.anchor_in(builder, id, letter);
                continue;
            }
            self.sink.containers.source(id, self.rtc_owner);
            let node = &self.doc.nodes[id];
            if node.kind() == NodeKind::Text {
                self.push_text(builder, id, ends, letter)?;
                continue;
            }
            let cv = &self.cascade.computed[id];
            if node.tag_name() == Some("br") {
                // A forced break in base text ends the first formatted line;
                // one in an annotation is on the annotation's own line.
                if letter == Letter::Base {
                    self.sink.first_letter.stop();
                }
                builder.push_forced_break(NodeId(id as u64));
                continue;
            }
            // The parts of an anonymous table are one inline-level table,
            // which the first stands for (CSS Ruby 1 §2.2).
            if let Some(table) = self.doc.anonymous_table_of(id) {
                if self
                    .doc
                    .anonymous_table_parts(table)
                    .and_then(<[usize]>::first)
                    == Some(&id)
                {
                    let style = anonymous_table_style(self.doc, self.cascade, table, self.fonts)?;
                    self.push_atomic(builder, table, style, letter)?;
                }
                continue;
            }
            if is_atomic(self.cascade, self.doc, id) {
                let cv = &self.cascade.computed[id];
                let style = styled(self.doc, self.cascade, cv, id, self.fonts)?;
                // The break opportunities around an atomic come from its
                // parent's style, not its own.
                let parent = &self.cascade.computed[self.doc.parent_of(id).unwrap_or(id)];
                let nowrap = parent.effective_text_wrap_mode == TextWrapMode::Nowrap;
                self.push_atomic(builder, id, (style, nowrap), letter)?;
                continue;
            }
            if node.display() == DisplayValue::Ruby
                && let Some(plan) = plan(self.doc, self.cascade, id)
            {
                self.ruby(builder, id, &plan, false, letter)?;
                continue;
            }
            if node.display() == DisplayValue::RubyText {
                let run = self.annotation_run(&nodes, &mut next, id);
                self.anonymous_ruby(builder, &run, letter)?;
                continue;
            }
            let (edges, edge_percents) = style::inline_edges(cv, id, self.fonts)?;
            let inline = styled(self.doc, self.cascade, cv, id, self.fonts)?;
            self.record_element(id);
            let first = self.first_line_style(id)?;
            self.open_inline(builder, id, (&inline, first.as_ref()), edges, edge_percents);
            self.push_generated(builder, id, PseudoElem::Before, letter)?;
            // A `<wbr>` is a break opportunity, as in the paragraph outside
            // the ruby.
            if node.tag_name() == Some("wbr") {
                builder.push_text(
                    TextSource::Generated {
                        node: NodeId(id as u64),
                    },
                    "\u{200B}",
                );
            }
            self.push_nodes(builder, &node.children, ends, letter)?;
            self.push_generated(builder, id, PseudoElem::After, letter)?;
            builder.close_inline();
        }
        Ok(())
    }

    /// Push the atomic inline `id` as a box of its own in the line, with
    /// `style`, and whether its parent keeps the line from breaking around
    /// it. The paragraph sizes it from its layout, as it does outside a ruby.
    fn push_atomic(
        &mut self,
        builder: &mut ParagraphBuilder,
        id: usize,
        (style, nowrap): (InlineStyle, bool),
        letter: Letter,
    ) -> Result<(), IfcError> {
        if letter == Letter::Base {
            self.sink.first_letter.stop();
        }
        self.sink.text_nowrap.insert(id as u64, nowrap);
        builder.push_atomic(NodeId(id as u64), &style, InlineEdges::default());
        self.sink.boxes.push(IfcBox {
            node: id,
            kind: IfcBoxKind::Atomic,
        });
        match builder.error() {
            Some(error) => Err(IfcError::Limit(error)),
            None => Ok(()),
        }
    }

    fn push_text(
        &mut self,
        builder: &mut ParagraphBuilder,
        id: usize,
        ends: (Option<usize>, Option<usize>),
        letter: Letter,
    ) -> Result<(), IfcError> {
        let text = self.doc.nodes[id].text_content().unwrap_or_default();
        let parent = self.doc.parent_of(id).unwrap_or(id);
        let parent_cv = &self.cascade.computed[parent];
        self.sink.text_nowrap.insert(
            id as u64,
            parent_cv.effective_text_wrap_mode == TextWrapMode::Nowrap,
        );
        let collapses = parent_cv.effective_white_space_collapse == WhiteSpaceCollapse::Collapse;
        let start = if collapses && ends.0 == Some(id) {
            text.len() - text.trim_start_matches(is_css_whitespace).len()
        } else {
            0
        };
        let end = if collapses && ends.1 == Some(id) {
            text.trim_end_matches(is_css_whitespace).len().max(start)
        } else {
            text.len()
        };
        if start == end {
            return Ok(());
        }
        // A line that an earlier layout started in this text starts at the
        // same byte again.
        if self.in_line
            && let Some(offset) = self
                .doc
                .continuation_break
                .filter(|&(node, _)| node == id)
                .map(|(_, offset)| offset as usize)
                .filter(|&offset| start <= offset && offset < end && text.is_char_boundary(offset))
        {
            if offset > start {
                self.push_text_range(builder, id, text, start..offset, letter)?;
            }
            self.sink.first_letter.stop();
            builder.push_forced_break(NodeId(id as u64));
            return self.push_text_range(builder, id, text, offset..end, letter);
        }
        self.push_text_range(builder, id, text, start..end, letter)
    }

    /// Push the bytes `range` of the text node `id`, whose text is `text`.
    fn push_text_range(
        &mut self,
        builder: &mut ParagraphBuilder,
        id: usize,
        text: &str,
        range: std::ops::Range<usize>,
        letter: Letter,
    ) -> Result<(), IfcError> {
        if let Some(first_line) = self.sink.first_letter.first_line.as_mut() {
            first_line.note_text(self.doc, self.cascade, id);
        }
        let parent_cv = &self.cascade.computed[self.doc.parent_of(id).unwrap_or(id)];
        let (start, end) = (range.start, range.end);
        let source = TextSource::Dom {
            node: NodeId(id as u64),
            offset: start as u32,
        };
        if letter == Letter::Base {
            self.sink.first_letter.push_with_counters(
                builder,
                self.doc,
                self.cascade,
                source,
                parent_cv,
                &text[start..end],
                self.fonts,
                self.sink.counters,
            )
        } else {
            builder.push_text(source, &text[start..end]);
            Ok(())
        }
    }

    /// Push the ruby container `ruby`, grouped into segments as `plan` says,
    /// with the boxes it sets aside anchored as the plan says.
    ///
    /// shodo gives every segment a container box of its own, without edges.
    /// The container's edges go on one inline box around all the segments,
    /// and each segment's box takes the id of a text of the segment, so the
    /// container's own box is the only one with its id. A container that is
    /// the paragraph's root (`root`) is a block box of its own and gets no
    /// inline box. Its base text is laid out as `letter` says: a ruby inside
    /// an annotation holds annotation text only.
    fn ruby(
        &mut self,
        builder: &mut ParagraphBuilder,
        ruby: usize,
        plan: &Plan,
        root: bool,
        letter: Letter,
    ) -> Result<(), IfcError> {
        if !root {
            self.sink.containers.wrapper(ruby);
        }
        let (segments, out_of_flow) = (&plan.segments, &plan.out_of_flow);
        let cv = &self.cascade.computed[ruby];
        let container = styled(self.doc, self.cascade, cv, ruby, self.fonts)?;
        let first_container = self.first_line_style(ruby)?;
        if !root {
            let (edges, edge_percents) = style::inline_edges(cv, ruby, self.fonts)?;
            self.record_element(ruby);
            self.open_inline(
                builder,
                ruby,
                (&container, first_container.as_ref()),
                edges,
                edge_percents,
            );
        }
        for &container in &plan.base_containers {
            self.record_element(container);
        }
        let mut anchors = out_of_flow.iter().peekable();
        for (index, segment) in segments.iter().enumerate() {
            while let Some(&(_, id)) = anchors.next_if(|&&(before, _)| before <= index) {
                self.anchor_in(builder, id, letter);
            }
            self.push_nodes(builder, &segment.gap, (None, None), letter)?;
            // A segment names its boxes without an element of their own
            // after its first text, or else after its first node; one without
            // any content draws nothing.
            let parts = || {
                segment
                    .bases
                    .iter()
                    .chain(segment.levels.iter().flat_map(|level| &level.annotations))
            };
            let Some(id) = parts()
                .find_map(|part| {
                    texts(self.doc, self.cascade, &part.children)
                        .first()
                        .copied()
                })
                .or_else(|| {
                    parts().find_map(|part| {
                        part.element.or_else(|| {
                            part.children.iter().copied().find(|&id| {
                                !is_skipped(self.doc, id) && !is_atomic(self.cascade, self.doc, id)
                            })
                        })
                    })
                })
                // A segment of atomic inlines alone is named after the first.
                .or_else(|| {
                    parts().find_map(|part| {
                        part.children
                            .iter()
                            .copied()
                            .find(|&id| !is_skipped(self.doc, id))
                    })
                })
            else {
                continue;
            };
            // A line that an earlier layout started at this segment starts
            // here again.
            if self.in_line && self.doc.continuation_break == Some((id, 0)) {
                self.sink.first_letter.stop();
                builder.push_forced_break(NodeId(id as u64));
            }
            if let Some(nested) = self.nested_pairing(segment) {
                self.paired_nested(builder, ruby, segment, &nested, id, letter)?;
                continue;
            }
            let spaces = intra_level_spaces(segment);
            let mut bases = Vec::with_capacity(segment.bases.len());
            for (index, part) in segment.bases.iter().enumerate() {
                let (node, content) = self.part(part, letter, id, self.rtc_owner)?;
                bases.push(shodo::RubyBase {
                    node,
                    content,
                    align: shodo::RubyAlign::SpaceAround,
                });
                if index + 1 < segment.bases.len() && spaces[index] {
                    let (node, content) = self.space(part, id, self.rtc_owner)?;
                    bases.push(shodo::RubyBase {
                        node,
                        content,
                        align: shodo::RubyAlign::SpaceAround,
                    });
                }
            }
            let mut levels = Vec::with_capacity(segment.levels.len());
            for level in &segment.levels {
                levels.push(self.level(ruby, level, &spaces, id, (!root).then_some(ruby))?);
            }
            // Automatic and whole-segment spans always validate, so only the
            // caller's item budget can reject the segment.
            push_segment(
                builder,
                id,
                (&container, first_container.as_ref()),
                (bases, levels),
                self.limits,
            )?;
            self.anchor_hoisted(builder, letter);
        }
        for &(_, id) in anchors {
            self.anchor_in(builder, id, letter);
        }
        if !root {
            builder.close_inline();
        }
        Ok(())
    }

    /// The ruby container nested in `segment` whose pairing the segment
    /// extends, with its plan: the segment's one base is an anonymous box
    /// around that container alone (white space that collapses at its edges
    /// aside), and each of the segment's annotation levels holds one
    /// annotation, which spans every base of the nested container (CSS Ruby
    /// 1 §2.4, nested ruby).
    ///
    /// The nested container's segments become columns of one segment, so
    /// that the outer annotations widen the columns they span and the inner
    /// annotations stay aligned in them. Only nested containers whose
    /// segments map onto columns one to one are paired this way: no white
    /// space between segments or between the boxes of a level, no base
    /// container or annotation container, and no more annotations in a level
    /// than bases. The nested container's inline box must take no space and
    /// keep its place, since the outer annotations sit inside it: no inline
    /// margin, border or padding, and no relative offset. Any other nested
    /// container stays one base of the outer segment.
    fn nested_pairing(&self, segment: &Segment) -> Option<(usize, Plan)> {
        let (doc, cascade) = (self.doc, self.cascade);
        let [base] = segment.bases.as_slice() else {
            return None;
        };
        if base.element.is_some()
            || base.generated
            || segment.levels.is_empty()
            || segment
                .levels
                .iter()
                .any(|level| level.annotations.len() != 1)
        {
            return None;
        }
        // A float or absolutely positioned box beside the nested container
        // is anchored in the content of the base, which pairing does not lay
        // out.
        if base
            .children
            .iter()
            .any(|&id| is_out_of_flow(doc, cascade, id))
        {
            return None;
        }
        let mut content = base
            .children
            .iter()
            .copied()
            .filter(|&id| !is_skipped(doc, id))
            // The base drops white space that collapses at its edges (CSS
            // Ruby 1 §2.3), so formatting around the nested container is not
            // content of the base.
            .filter(|&id| {
                !is_white_space_text(doc, id) || {
                    let parent = doc.parent_of(id).unwrap_or(id);
                    cascade.computed[parent].effective_white_space_collapse
                        != WhiteSpaceCollapse::Collapse
                }
            });
        let (Some(inner), None) = (content.next(), content.next()) else {
            return None;
        };
        if is_generated(inner)
            || doc.nodes[inner].kind() != NodeKind::Element
            || doc.nodes[inner].display() != DisplayValue::Ruby
        {
            return None;
        }
        let cv = &cascade.computed[inner];
        let flat = style::inline_edges(cv, inner, self.fonts).ok()? == Default::default()
            && style::ComparisonEdges::of(cv, (true, true)).is_none()
            && style::InlineRelativeInsets::of_box(cv, doc.nodes[inner].box_properties()).is_none();
        if !flat {
            return None;
        }
        let nested = plan(doc, cascade, inner)?;
        // The boxes the nested container anchors between its segments have
        // no place between the columns.
        let columns = nested.base_containers.is_empty()
            && nested.out_of_flow.is_empty()
            && nested.segments.iter().all(|inner| {
                inner.gap.is_empty()
                    && !inner.bases.is_empty()
                    && inner.bases.iter().all(|part| part.tail.is_empty())
                    && inner.levels.iter().all(|level| {
                        level.container.is_none()
                            && level.annotations.len() <= inner.bases.len()
                            && level.annotations.iter().all(|part| part.tail.is_empty())
                    })
            });
        columns.then_some((inner, nested))
    }

    /// Push `segment`, whose one base is the nested ruby container `inner`
    /// laid out as `plan` (see [`Self::nested_pairing`]), as one ruby: the
    /// bases of `inner` are its columns, the annotation levels of `inner`
    /// come first, closest to the bases, and the levels of `segment` follow,
    /// each spanning all the columns. `outer` is the ruby container of
    /// `segment`; `inner` keeps its inline box around the ruby, so the
    /// annotation containers of `segment` are recorded in it. `text` names the segment's boxes that
    /// have no element of their own.
    fn paired_nested(
        &mut self,
        builder: &mut ParagraphBuilder,
        outer: usize,
        segment: &Segment,
        (inner, plan): &(usize, Plan),
        text: usize,
        letter: Letter,
    ) -> Result<(), IfcError> {
        let inner = *inner;
        self.sink.containers.source(inner, self.rtc_owner);
        self.sink.containers.wrapper(inner);
        let cv = &self.cascade.computed[inner];
        let container = styled(self.doc, self.cascade, cv, inner, self.fonts)?;
        let first_container = self.first_line_style(inner)?;
        let (edges, edge_percents) = style::inline_edges(cv, inner, self.fonts)?;
        self.record_element(inner);
        self.open_inline(
            builder,
            inner,
            (&container, first_container.as_ref()),
            edges,
            edge_percents,
        );
        let mut bases = Vec::new();
        let mut inner_levels: Vec<Vec<shodo::RubyAnnotation>> = Vec::new();
        for inner_segment in &plan.segments {
            let start = bases.len();
            for part in &inner_segment.bases {
                let (node, content) = self.part(part, letter, text, self.rtc_owner)?;
                bases.push(shodo::RubyBase {
                    node,
                    content,
                    align: shodo::RubyAlign::SpaceAround,
                });
            }
            for (index, level) in inner_segment.levels.iter().enumerate() {
                if inner_levels.len() == index {
                    inner_levels.push(Vec::new());
                }
                for (offset, part) in level.annotations.iter().enumerate() {
                    let (node, content) = self.part(part, Letter::Annotation, text, None)?;
                    self.sink.containers.root(node.0 as usize, None, true);
                    inner_levels[index].push(shodo::RubyAnnotation {
                        node,
                        content,
                        span: shodo::RubySpan::Columns(start + offset..start + offset + 1),
                        visibility: part_visibility(self.cascade, part),
                    });
                }
            }
        }
        // The anonymous annotation containers of `inner` inherit
        // `ruby-position` from it (CSS Ruby 1 §4.1).
        let style = shodo::RubyStyle {
            position: position(self.cascade.computed[inner].ruby_position),
            ..shodo::RubyStyle::default()
        };
        let mut levels: Vec<shodo::RubyLevel> = inner_levels
            .into_iter()
            .map(|annotations| shodo::RubyLevel { annotations, style })
            .collect();
        for level in &segment.levels {
            let mut level = self.level(outer, level, &[], text, Some(inner))?;
            for annotation in &mut level.annotations {
                annotation.span = shodo::RubySpan::All;
            }
            levels.push(level);
        }
        // Each span is one column of a base or all of them, so only the
        // caller's item budget can reject the segment.
        let pushed = push_segment(
            builder,
            text,
            (&container, first_container.as_ref()),
            (bases, levels),
            self.limits,
        );
        builder.close_inline();
        self.anchor_hoisted(builder, letter);
        pushed
    }

    /// Anchor the float or absolutely positioned box `id` in `builder`,
    /// which takes content as `letter` says. An annotation's line places
    /// inline content only, so a float or a box that was block-level is set
    /// aside there, to the line of the bases.
    fn anchor_in(&mut self, builder: &mut ParagraphBuilder, id: usize, letter: Letter) {
        let inline_level = box_kind(self.cascade, self.doc, id) != Some(IfcBoxKind::Float)
            && self.doc.nodes[id].display().is_inline_level();
        if letter == Letter::Annotation && !inline_level {
            self.hoisted.push(id);
        } else {
            self.anchor(builder, id);
        }
    }

    /// Anchor the boxes set aside from annotation content, after the segment
    /// that held them, when `builder` takes base-level content (`letter`).
    fn anchor_hoisted(&mut self, builder: &mut ParagraphBuilder, letter: Letter) {
        if letter == Letter::Base {
            for id in std::mem::take(&mut self.hoisted) {
                self.anchor(builder, id);
            }
        }
    }

    /// `first`, an improperly contained annotation, and the annotations that
    /// follow it in `nodes` from `next` on, with nothing but white space and
    /// nodes that render nothing between them. Each comes with the white space
    /// between it and the next one: intra-level white space (CSS Ruby 1
    /// §2.3). `next` moves past the last annotation.
    fn annotation_run(
        &self,
        nodes: &[usize],
        next: &mut usize,
        first: usize,
    ) -> Vec<(usize, Vec<usize>)> {
        let mut run = vec![(first, Vec::new())];
        let mut look = *next;
        let mut white_space = Vec::new();
        while let Some(&id) = nodes.get(look) {
            look += 1;
            // Boxes that take no part in the line do not separate annotations.
            if is_skipped(self.doc, id) || is_out_of_flow(self.doc, self.cascade, id) {
                continue;
            }
            if is_white_space_text(self.doc, id) {
                white_space.push(id);
                continue;
            }
            if is_generated(id) || self.doc.nodes[id].display() != DisplayValue::RubyText {
                break;
            }
            if let Some(previous) = run.last_mut() {
                previous.1 = std::mem::take(&mut white_space);
            }
            run.push((id, Vec::new()));
            *next = look;
        }
        run
    }

    /// Push the improperly contained annotations `annotations`, each with the
    /// white space after it, in an anonymous ruby container: each is the
    /// annotation of an empty base of its own, and all share one level (CSS
    /// Ruby 1 §2.2). The container takes its style from the parent of the
    /// first annotation and has no box of its own.
    fn anonymous_ruby(
        &mut self,
        builder: &mut ParagraphBuilder,
        annotations: &[(usize, Vec<usize>)],
        letter: Letter,
    ) -> Result<(), IfcError> {
        let first = annotations[0].0;
        let owner = self.doc.parent_of(first).unwrap_or(first);
        let segment = Segment {
            gap: Vec::new(),
            bases: annotations
                .iter()
                .map(|_| Part::new(None, owner, Vec::new()))
                .collect(),
            levels: vec![Level {
                container: None,
                annotations: annotations
                    .iter()
                    .map(|(id, tail)| {
                        let mut part =
                            Part::new(Some(*id), *id, self.doc.nodes[*id].children.clone());
                        part.tail.clone_from(tail);
                        part
                    })
                    .collect(),
            }],
        };
        let plan = Plan {
            segments: vec![segment],
            out_of_flow: Vec::new(),
            base_containers: Vec::new(),
        };
        self.ruby(builder, owner, &plan, true, letter)
    }

    /// Anchor the float or absolutely positioned box `id` here in the line.
    fn anchor(&mut self, builder: &mut ParagraphBuilder, id: usize) {
        let float = box_kind(self.cascade, self.doc, id) == Some(IfcBoxKind::Float);
        builder.push_out_of_flow(
            NodeId(id as u64),
            if float {
                OutOfFlowKind::Float
            } else {
                OutOfFlowKind::Absolute
            },
        );
        self.sink.boxes.push(IfcBox {
            node: id,
            kind: if float {
                IfcBoxKind::Float
            } else {
                IfcBoxKind::OutOfFlow
            },
        });
    }

    /// The column of intra-level white space after `part`: its white space,
    /// or an empty box when only another level has white space there. An
    /// empty box takes the id of `text`, the segment's first text.
    fn space(
        &mut self,
        part: &Part,
        text: usize,
        rtc_owner: Option<usize>,
    ) -> Result<(NodeId, RubyContent), IfcError> {
        let owner = self.space_owner(part);
        let node = part.tail.first().copied().unwrap_or(text);
        let paragraph = self.paragraph(owner)?;
        let mut builder = ParagraphBuilder::new(&paragraph, self.limits);
        for &id in &part.tail {
            self.sink.containers.source(id, rtc_owner);
            if let Some(first_line) = self.sink.first_letter.first_line.as_mut() {
                first_line.note_text(self.doc, self.cascade, id);
            }
            let text = self.doc.nodes[id].text_content().unwrap_or_default();
            builder.push_text(
                TextSource::Dom {
                    node: NodeId(id as u64),
                    offset: 0,
                },
                text,
            );
        }
        Ok((NodeId(node as u64), RubyContent::from_builder(builder)))
    }

    /// The element whose style the white space after `part` takes. The white
    /// space is a sibling of the part: its style comes from their parent,
    /// not from the part.
    fn space_owner(&self, part: &Part) -> usize {
        part.tail
            .first()
            .or(part.element.as_ref())
            .and_then(|&id| self.doc.parent_of(id))
            .unwrap_or_else(|| {
                generated_origin(part.style_owner).map_or(part.style_owner, |(element, _)| element)
            })
    }

    /// The shodo level of the annotation level `level` of the ruby container
    /// `ruby`, with a column of white space after each annotation that
    /// `spaces` marks. `text` names its boxes that have no element of their
    /// own, and `wrapper` is the inline box the level's segment is laid out
    /// in, where an annotation container records its parent.
    fn level(
        &mut self,
        ruby: usize,
        level: &Level,
        spaces: &[bool],
        text: usize,
        wrapper: Option<usize>,
    ) -> Result<shodo::RubyLevel, IfcError> {
        if let Some(container) = level.container {
            self.record_element(container);
            self.sink.containers.container(container, wrapper);
        }
        // `ruby-position` applies to annotation containers; an anonymous one
        // around `ruby-text` boxes inherits from the ruby container (CSS
        // Ruby 1 §4.1).
        let style_owner = level.container.unwrap_or(ruby);
        // The anonymous annotation of a container that holds no annotation
        // box of its own spans the whole segment (CSS Ruby 1 §2.2).
        let spans_all = matches!(
            level.annotations.as_slice(),
            [part] if part.element.is_none() && !part.generated
        );
        let mut annotations = Vec::with_capacity(level.annotations.len());
        for (index, part) in level.annotations.iter().enumerate() {
            let (node, content) = self.part(part, Letter::Annotation, text, level.container)?;
            self.sink.containers.root(
                node.0 as usize,
                level.container,
                part.element.is_some() || part.generated,
            );
            annotations.push(shodo::RubyAnnotation {
                node,
                content,
                span: if spans_all {
                    shodo::RubySpan::All
                } else {
                    shodo::RubySpan::Auto
                },
                visibility: part_visibility(self.cascade, part),
            });
            if index + 1 < level.annotations.len() && spaces[index] {
                let (node, content) = self.space(part, text, level.container)?;
                self.sink
                    .containers
                    .root(node.0 as usize, level.container, false);
                let owner = self.space_owner(part);
                annotations.push(shodo::RubyAnnotation {
                    node,
                    content,
                    span: shodo::RubySpan::Auto,
                    visibility: visibility(self.cascade.computed[owner].visibility),
                });
            }
        }
        Ok(shodo::RubyLevel {
            annotations,
            style: shodo::RubyStyle {
                position: position(self.cascade.computed[style_owner].ruby_position),
                ..shodo::RubyStyle::default()
            },
        })
    }
}

/// Whether a segment has intra-level white space in any level after each
/// position of its longest level: there, every level gets a column of white
/// space, so that the boxes after it stay paired (CSS Ruby 1 §2.3, §2.4).
fn intra_level_spaces(segment: &Segment) -> Vec<bool> {
    let lists = || {
        std::iter::once(segment.bases.as_slice()).chain(
            segment
                .levels
                .iter()
                .map(|level| level.annotations.as_slice()),
        )
    };
    let mut spaces = vec![false; lists().map(<[Part]>::len).max().unwrap_or(0)];
    for list in lists() {
        for (index, part) in list.iter().enumerate() {
            if index + 1 < list.len() && !part.tail.is_empty() {
                spaces[index] = true;
            }
        }
    }
    spaces
}

/// Push the ruby segment of `bases` and `levels`, named `id`, into the line
/// with the style of its container, and the style that container has on the
/// first line when a `::first-line` reaches it. A segment whose spans do not
/// validate is dropped; one over the item budget fails the paragraph.
fn push_segment(
    builder: &mut ParagraphBuilder,
    id: usize,
    (container, first): (&InlineStyle, Option<&InlineStyle>),
    (bases, levels): (Vec<shodo::RubyBase>, Vec<shodo::RubyLevel>),
    limits: &Limits,
) -> Result<(), IfcError> {
    let value = match shodo::Ruby::with_limits(bases, levels, limits) {
        Err(shodo::RubyError::Limit(error)) => return Err(IfcError::Limit(error)),
        value => value.ok(),
    };
    let Some(value) = value else { return Ok(()) };
    match first {
        Some(first) => {
            builder.push_ruby_with_first_line(NodeId(id as u64), container, first, value);
        }
        None => {
            builder.push_ruby(NodeId(id as u64), container, value);
        }
    }
    Ok(())
}

/// shodo's side for the `ruby-position` of an annotation level.
fn position(position: RubyPosition) -> shodo::RubyPosition {
    match position {
        RubyPosition::Under => shodo::RubyPosition::Under,
        RubyPosition::InterCharacter => shodo::RubyPosition::InterCharacter,
        _ => shodo::RubyPosition::Over,
    }
}

/// shodo's visibility for the annotation `part`: that of its own box, which
/// is the pseudo-element's for a generated part.
fn part_visibility(cascade: &CascadeResult, part: &Part) -> shodo::RubyVisibility {
    computed_for_id(cascade, part.style_owner).map_or(shodo::RubyVisibility::Visible, |cv| {
        visibility(cv.visibility)
    })
}

/// shodo's visibility for an annotation of `visibility`.
fn visibility(visibility: Visibility) -> shodo::RubyVisibility {
    match visibility {
        Visibility::Hidden => shodo::RubyVisibility::Hidden,
        Visibility::Collapse => shodo::RubyVisibility::Collapse,
        _ => shodo::RubyVisibility::Visible,
    }
}

/// Push the ruby container `ruby`, laid out as `plan` says. `root` is set
/// when the container is the root of the paragraph.
///
/// # Errors
/// [`IfcError::Unsupported`] for a style the inline engine does not map, and
/// the errors of the paragraph's `::first-letter`.
#[allow(clippy::too_many_arguments)]
pub(super) fn push(
    builder: &mut ParagraphBuilder,
    doc: &Document,
    cascade: &CascadeResult,
    ruby: usize,
    plan: &Plan,
    fonts: &FontCollection,
    limits: &Limits,
    sink: &mut Sink<'_>,
    root: bool,
) -> Result<(), IfcError> {
    Content {
        rtc_owner: None,
        in_line: true,
        doc,
        cascade,
        fonts,
        limits,
        sink,
        hoisted: Vec::new(),
    }
    .ruby(builder, ruby, plan, root, Letter::Base)
}

#[cfg(test)]
mod tests;
