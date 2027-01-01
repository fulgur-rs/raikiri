//! Source-preserving projection and retained paint for typographic letters.

use super::{error::IfcError, first_line::FirstLine, projection::styled, style};
use crate::document::ancestors::{AncestorCursor, ParentRelation};
use crate::layout::box_tree::BoxTree;
use crate::node::BoxPropertiesRef;
use crate::{Document, generated_content::generated_node_id};
use raikiri_style::property::{DisplayValue, FloatValue, PositionValue, WhiteSpaceCollapse};
use raikiri_style::{CascadeResult, ComputedValues, PseudoElem, StyleNodeId};
use raikiri_traits::NodeKind;
use rustc_hash::FxHashMap;
use shodo::{
    ParagraphBuilder,
    font::FontCollection,
    node::{NodeId, OutOfFlowKind, TextSource},
};
use std::{collections::VecDeque, ops::Range};

mod scan;

#[derive(Clone, Debug)]
pub(crate) struct LetterStyle {
    pub(crate) box_id: usize,
    pub(crate) parent_box: Option<usize>,
    pub(crate) source_owner: usize,
    pub(crate) source_container: Option<usize>,
    pub(crate) source_range: Option<Range<u32>>,
    pub(crate) computed: ComputedValues,
}

fn preserves_segment_breaks(computed: &ComputedValues) -> bool {
    !matches!(
        computed.effective_white_space_collapse,
        WhiteSpaceCollapse::Collapse
            | WhiteSpaceCollapse::Discard
            | WhiteSpaceCollapse::PreserveSpaces
    )
}

pub(crate) struct FirstLetter {
    origin: usize,
    origins: Vec<usize>,
    line_origins: Vec<usize>,
    pending: bool,
    continuation: VecDeque<(usize, Range<usize>)>,
    /// How many entries of `continuation` each container holds, so that
    /// whether one lies in another container is known without a scan.
    continuation_containers: FxHashMap<Option<usize>, usize>,
    started: bool,
    open_boxes: usize,
    text_limit: Option<u64>,
    item_limit: Option<u64>,
    checked_through: Option<usize>,
    /// Whether a generated block-level box has started in the paragraph.
    /// The engine counts only the lines before such a box's start token as
    /// the paragraph's first line.
    after_block_start: bool,
    pub(crate) styles: Vec<LetterStyle>,
    /// The `::first-line` styles that reach the paragraph's first line, if
    /// any.
    pub(crate) first_line: Option<FirstLine>,
    /// The letter taken out of the lines into the float of a floated
    /// `::first-letter`, once it is found (see [`FloatedLetter`]).
    pub(crate) floated: Option<FloatedLetter>,
}

/// The letter of a paragraph whose `::first-letter` floats, laid out in a
/// float of its own rather than on the paragraph's lines (CSS Pseudo 4
/// §2.2.3). The paragraph holds the float where the letter was; the
/// paragraph of the float holds the letter with its style.
#[derive(Clone, Debug)]
pub(crate) struct FloatedLetter {
    /// The layout key of the float.
    pub(crate) key: usize,
    /// The text node, or the generated text, that holds the letter.
    pub(crate) node: usize,
    /// The byte offset of the letter in the text of `node`.
    pub(crate) offset: u32,
    /// The letter, with the punctuation around it.
    pub(crate) text: String,
    /// The element whose style the letter's text takes its font settings
    /// and relative lengths from: the parent of `node`, or the element of
    /// generated text.
    pub(crate) context_node: usize,
    /// The styles of the letter's boxes, outermost first; the last is that
    /// of the floated `::first-letter`.
    pub(crate) styles: Vec<LetterStyle>,
    /// The lowest the baseline of the paragraph's first line may sit, when
    /// an initial letter rises above that line.
    pub(crate) first_baseline: Option<f32>,
}

impl FloatedLetter {
    /// Push the letter's text in the boxes of its `::first-letter` styles.
    /// The float and the block box it holds take the edges of the floated
    /// letter (see `push_floated_letter` in the projection), so its inline
    /// box keeps none of its own.
    pub(crate) fn push_into(
        &self,
        builder: &mut ParagraphBuilder,
        doc: &Document,
        cascade: &CascadeResult,
        fonts: &FontCollection,
    ) -> Result<(), IfcError> {
        let last = self.styles.len().saturating_sub(1);
        for (index, letter_style) in self.styles.iter().enumerate() {
            let computed = &letter_style.computed;
            let inline = styled(doc, cascade, computed, self.context_node, fonts)?;
            let (mut edges, mut edge_percents) =
                style::inline_edges(computed, self.context_node, fonts)?;
            if index == last {
                edges = Default::default();
                edge_percents = Default::default();
            }
            builder.open_inline(NodeId(letter_style.box_id as u64), &inline, edges);
            builder.set_inline_edge_percents(edge_percents);
        }
        builder.push_text(
            TextSource::Dom {
                node: NodeId(self.node as u64),
                offset: self.offset,
            },
            &self.text,
        );
        for _ in &self.styles {
            builder.close_inline();
        }
        builder.error().map(IfcError::Limit).map_or(Ok(()), Err)
    }
}

impl FirstLetter {
    #[cfg(test)]
    pub(crate) fn new(
        doc: &Document,
        cascade: &CascadeResult,
        origin: usize,
        limits: &shodo::limits::Limits,
    ) -> Self {
        Self::new_with_predecessors(doc, cascade, origin, limits, &PredecessorCache::default())
    }

    pub(crate) fn new_with_predecessors(
        doc: &Document,
        cascade: &CascadeResult,
        origin: usize,
        limits: &shodo::limits::Limits,
        predecessors: &PredecessorCache,
    ) -> Self {
        let (origins, line_origins) =
            if cascade.has_first_letter_styles() || cascade.has_first_line_styles() {
                typographic_origins_in(
                    doc,
                    cascade,
                    origin,
                    predecessors,
                    true,
                    BoxTree::for_layout(doc),
                )
            } else {
                (Vec::new(), Vec::new())
            };
        let first_line = FirstLine::new(doc, cascade, origin, &line_origins);
        Self {
            origin,
            pending: !origins.is_empty(),
            origins,
            line_origins,
            continuation: VecDeque::new(),
            continuation_containers: FxHashMap::default(),
            started: false,
            open_boxes: 0,
            text_limit: limits.max_text_bytes,
            item_limit: limits.max_items,
            checked_through: None,
            after_block_start: false,
            styles: Vec::new(),
            first_line,
            floated: None,
        }
    }

    /// Notes that a generated block-level box starts here: the first
    /// formatted line, if it comes later, is one of that box's lines or
    /// follows it.
    pub(crate) fn start_block(&mut self) {
        self.after_block_start = true;
    }

    /// Whether `element` is the paragraph's root and nothing comes before
    /// its `::after`: no generated box before its children, and children
    /// that are only white space that collapses away.
    pub(crate) fn opens_with(
        &self,
        doc: &Document,
        cascade: &CascadeResult,
        element: usize,
    ) -> bool {
        let collapse = cascade.computed[element].effective_white_space_collapse;
        element == self.origin
            && !crate::generated_content::has_page_flow_generated_prefix(cascade, element)
            && doc.nodes[element].children.iter().all(|&child| {
                let node = &doc.nodes[child];
                match node.kind() {
                    NodeKind::Text => node.text_content().is_some_and(|text| {
                        crate::generated_content::is_collapsed_white_space(text, collapse)
                    }),
                    NodeKind::Comment | NodeKind::ProcessingInstruction => true,
                    _ => false,
                }
            })
    }

    /// Run `push` with the letter held back: content it pushes, such as an
    /// annotation's, never holds the paragraph's first letter, and the letter
    /// stays pending for the content after it.
    pub(crate) fn hold<R>(&mut self, push: impl FnOnce(&mut Self) -> R) -> R {
        let pending = std::mem::replace(&mut self.pending, false);
        let result = push(self);
        self.pending = pending;
        result
    }

    /// Push `letter`, taken out of the lines of its paragraph, into the
    /// paragraph of its float (see [`FloatedLetter::push_into`]).
    pub(crate) fn push_floated(
        &mut self,
        builder: &mut ParagraphBuilder,
        doc: &Document,
        cascade: &CascadeResult,
        letter: &FloatedLetter,
        fonts: &FontCollection,
    ) -> Result<(), IfcError> {
        self.stop();
        letter.push_into(builder, doc, cascade, fonts)?;
        self.styles.extend(letter.styles.iter().cloned());
        Ok(())
    }

    pub(crate) fn stop(&mut self) {
        self.pending = false;
        self.continuation.clear();
        self.continuation_containers.clear();
    }

    fn queue_continuation(&mut self, doc: &Document, owner: usize, range: Range<usize>) {
        *self
            .continuation_containers
            .entry(container_of(doc, owner))
            .or_default() += 1;
        self.continuation.push_back((owner, range));
    }

    fn pop_continuation(&mut self, doc: &Document) -> Option<Range<usize>> {
        let (owner, range) = self.continuation.pop_front()?;
        let container = container_of(doc, owner);
        let count = self.continuation_containers.entry(container).or_default();
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.continuation_containers.remove(&container);
        }
        Some(range)
    }

    /// Whether a text still to take its part of the letter lies in a container
    /// other than the one of `owner`.
    fn continues_in_other_container(&self, doc: &Document, owner: usize) -> bool {
        let same = self
            .continuation_containers
            .get(&container_of(doc, owner))
            .copied()
            .unwrap_or(0);
        self.continuation.len() > same
    }

    fn adjacent_range(
        &mut self,
        doc: &Document,
        cascade: &CascadeResult,
        source: TextSource,
        text: &str,
        preserve_breaks: bool,
        counters: &super::projection::GeneratedCounters,
    ) -> Result<Option<Range<usize>>, IfcError> {
        // Follow the projected inline stream, rather than DOM siblinghood:
        // punctuation and graphemes can cross ordinary inline box boundaries.
        enum Visit {
            Enter(usize),
            Pseudo(usize, PseudoElem),
        }
        let mut stack = vec![Visit::Pseudo(self.origin, PseudoElem::After)];
        // Whether each ruby container met is planned as ruby, planned once.
        let mut planned = std::collections::HashMap::new();
        stack.extend(
            doc.get_node(self.origin)
                .into_iter()
                .flat_map(|node| node.children.iter().rev())
                .map(|&id| Visit::Enter(id)),
        );
        stack.push(Visit::Pseudo(self.origin, PseudoElem::Before));
        let owner = match source {
            TextSource::Dom { node, .. } | TextSource::Generated { node } => node.0 as usize,
        };
        let mut started = false;
        let mut joined = String::new();
        let mut scan = scan::LetterScan::new();
        let mut pieces = Vec::new();
        while let Some(visit) = stack.pop() {
            let (id, value, barrier, source_preserves_breaks) = match visit {
                Visit::Pseudo(id, pseudo) => {
                    if !crate::generated_content::is_in_flow_generated_text(cascade, id, pseudo) {
                        continue;
                    }
                    let Some((cv, value)) = crate::generated_content::generated_text_compact(
                        doc,
                        cascade,
                        id,
                        pseudo,
                        counters.get(doc, cascade)?,
                    ) else {
                        continue; // cov:ignore: in-flow generated text requires a retained pseudo style and nonempty content, so generated_text always returns Some.
                    };
                    // A generated annotation of a ruby laid out as ruby sits
                    // beside the base text too.
                    if cv.display == DisplayValue::RubyText
                        && is_planned_generated_annotation(doc, cascade, id, &mut planned)
                    {
                        continue;
                    }
                    if value.is_empty()
                        && (cv.display.is_inline_flow() || cv.display == DisplayValue::Contents)
                    {
                        continue;
                    }
                    (
                        generated_node_id(id, pseudo),
                        std::borrow::Cow::Owned(value),
                        !(cv.display.is_inline_flow() || cv.display == DisplayValue::Contents),
                        preserves_segment_breaks(cv),
                    )
                }
                Visit::Enter(id) => {
                    let node = doc.get_node(id).ok_or(IfcError::InvalidNode(id))?;
                    match node.kind() {
                        // Projection skips text a closed `details` hides.
                        NodeKind::Text if cascade.computed[id].display == DisplayValue::None => {
                            continue;
                        }
                        NodeKind::Text => (
                            id,
                            std::borrow::Cow::Borrowed(node.text_content().unwrap_or("")),
                            false,
                            preserves_segment_breaks(
                                &cascade.computed[doc.parent_of(id).unwrap_or(id)],
                            ),
                        ),
                        NodeKind::Element => {
                            if node.display() == DisplayValue::None
                                || node.is_unrendered_html_element()
                            {
                                continue;
                            }
                            // Ruby annotations sit beside the base text: the
                            // first letter continues in the base text after them.
                            // A ruby that falls back to inline layout keeps its
                            // annotations in the text stream.
                            if matches!(
                                node.display(),
                                DisplayValue::RubyText | DisplayValue::RubyTextContainer
                            ) && is_planned_annotation(doc, cascade, id, &mut planned)
                            {
                                continue;
                            }
                            if node.display() != DisplayValue::Contents {
                                match super::projection::box_kind(cascade, doc, id) {
                                    Some(
                                        super::boxes::IfcBoxKind::OutOfFlow
                                        | super::boxes::IfcBoxKind::Float,
                                    ) => continue,
                                    Some(_) => break,
                                    None => {}
                                }
                                if node.tag_name() == Some("br") || node.tag_name() == Some("wbr") {
                                    break;
                                }
                            }
                            stack.push(Visit::Pseudo(id, PseudoElem::After));
                            stack.extend(node.children.iter().rev().map(|&id| Visit::Enter(id)));
                            stack.push(Visit::Pseudo(id, PseudoElem::Before));
                            continue;
                        }
                        _ => continue,
                    }
                }
            };
            if !started {
                if id != owner {
                    if barrier {
                        break;
                    }
                    continue;
                }
                started = true;
            }
            // A later line or atomic box cannot complete this typographic unit.
            if barrier && id != owner {
                break;
            }
            let value = if id == owner { text } else { value.as_ref() };
            let length = joined.len().saturating_add(value.len()) as u64;
            if let Some(limit) = self.text_limit
                && length > limit
            {
                return Err(IfcError::Limit(shodo::limits::LimitExceeded {
                    kind: shodo::limits::LimitKind::TextBytes,
                    limit,
                    actual: length,
                }));
            }
            if id != owner
                && let Some(limit) = self.item_limit
                && pieces.len() as u64 > limit
            {
                return Err(IfcError::Limit(shodo::limits::LimitExceeded {
                    kind: shodo::limits::LimitKind::Items,
                    limit,
                    actual: pieces.len() as u64,
                }));
            }
            let start = joined.len();
            // Collapse only the scan copy, preserving every source byte offset.
            // Preserved segment breaks stay barriers even across owner changes.
            let preserve = if id == owner {
                preserve_breaks
            } else {
                source_preserves_breaks
            };
            joined.extend(value.chars().map(|ch| {
                if !preserve && matches!(ch, '\t' | '\n' | '\r') {
                    ' '
                } else {
                    ch
                }
            }));
            pieces.push((id, start..joined.len()));
            self.checked_through = Some(id);
            if barrier || scan.is_complete(&joined, start) {
                break;
            }
        }
        let Some(range) = shodo::first_letter_range(&joined, true) else {
            return Ok(None);
        };
        for (id, piece) in pieces.iter().skip(1) {
            if piece.start >= range.end {
                break;
            }
            self.queue_continuation(
                doc,
                *id,
                range.start.saturating_sub(piece.start).min(piece.len())
                    ..range.end.min(piece.end) - piece.start,
            );
        }
        Ok(Some(range.start.min(text.len())..range.end.min(text.len())))
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push(
        &mut self,
        builder: &mut ParagraphBuilder,
        doc: &Document,
        cascade: &CascadeResult,
        source: TextSource,
        parent: &ComputedValues,
        text: &str,
        fonts: &FontCollection,
    ) -> Result<(), IfcError> {
        self.push_with_counters(
            builder,
            doc,
            cascade,
            source,
            parent,
            text,
            fonts,
            &super::projection::GeneratedCounters::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_with_counters(
        &mut self,
        builder: &mut ParagraphBuilder,
        doc: &Document,
        cascade: &CascadeResult,
        source: TextSource,
        parent: &ComputedValues,
        text: &str,
        fonts: &FontCollection,
        counters: &super::projection::GeneratedCounters,
    ) -> Result<(), IfcError> {
        if let Some(error) = builder.error() {
            return Err(IfcError::Limit(error));
        }
        if self.origins.is_empty() {
            builder.push_text(source, text);
            return Ok(());
        }
        // Generated pseudo text has its own virtual text identity. Retain
        // byte offsets just as for DOM text so several generated owners and
        // an unselected remainder cannot share one typographic source ID.
        let (node, offset) = match source {
            TextSource::Dom { node, offset } => (node, offset),
            TextSource::Generated { node } => (node, 0),
        };
        let source = TextSource::Dom { node, offset };
        let lookahead = self.checked_through.is_none();
        if matches!(source, TextSource::Dom {node, ..} | TextSource::Generated {node} if self.checked_through == Some(node.0 as usize))
        {
            self.checked_through = None;
        }
        let preserve_breaks = preserves_segment_breaks(parent);
        let source_owner = match source {
            TextSource::Dom { node, .. } | TextSource::Generated { node } => node.0 as usize,
        };
        let selected = if self
            .continuation
            .front()
            .is_some_and(|(owner, _)| *owner == source_owner)
        {
            self.pop_continuation(doc)
        } else if self.pending && !text.is_empty() {
            let range = shodo::first_letter_range(text, preserve_breaks);
            if lookahead && range.as_ref().is_none_or(|range| range.end == text.len()) {
                self.adjacent_range(doc, cascade, source, text, preserve_breaks, counters)?
                    .or(range)
            } else {
                range
            }
        } else {
            None
        };
        if let Some(full_range) = selected {
            self.pending = false;
            let range = full_range.start.min(text.len())..full_range.end.min(text.len());
            if range.is_empty() {
                builder.push_text(source, text);
                return Ok(());
            }
            let offset_at = |index: usize| -> Result<u32, IfcError> {
                u32::try_from(index)
                    .ok()
                    .and_then(|index| offset.checked_add(index))
                    .ok_or(IfcError::Unsupported {
                        node: self.origin,
                        reason: "first-letter source offset exceeds shodo's address range",
                    })
            };
            let source_start = offset_at(range.start)?;
            let source_end = offset_at(range.end)?;
            builder.push_text(source, &text[..range.start]);
            let source_owner = match source {
                TextSource::Dom { node, .. } | TextSource::Generated { node } => node.0 as usize,
            };
            let (actual_parent, generated) =
                crate::generated_content::generated_origin(source_owner).map_or_else(
                    || (doc.parent_of(source_owner).unwrap_or(source_owner), None),
                    |(element, pseudo)| (element, Some(pseudo)),
                );
            let line_origins: Vec<_> = self
                .line_origins
                .iter()
                .map(|&id| StyleNodeId::new(id as u64))
                .collect();
            let mut resolved = cascade
                .first_letter_parent_with_first_lines(
                    doc,
                    StyleNodeId::new(self.origins[0] as u64),
                    &line_origins,
                    StyleNodeId::new(actual_parent as u64),
                    generated,
                )
                .unwrap_or_else(|| parent.clone());
            let context_node = crate::generated_content::generated_origin(source_owner)
                .map_or(source_owner, |(element, _)| element);
            let continuing_box = self.open_boxes > 0;
            // The letter of a paragraph whose innermost `::first-letter`
            // floats is taken out of the lines into the float made for it.
            // As in Chromium, a letter whose punctuation and letter lie in
            // different elements floats only its part in this text, and the
            // rest stays ordinary text. A floated letter split across texts
            // of one element stays on the line as an inline box.
            if !self.started
                && !continuing_box
                && !self
                    .continuation_containers
                    .contains_key(&container_of(doc, source_owner))
                && let Some(&letter_origin) = self.origins.last()
                && let Some(key) = doc.first_letter_float(letter_origin)
                && cascade
                    .pseudo
                    .get(&(
                        StyleNodeId::new(letter_origin as u64),
                        PseudoElem::FirstLetter,
                    ))
                    .is_some_and(|cv| floats(cv))
            {
                self.stop();
                let mut styles = Vec::with_capacity(self.origins.len());
                let mut box_id = 0;
                // Origins are kept only for blocks with `::first-letter`
                // styles, so each of them resolves.
                for &origin in &self.origins {
                    if let Some(cv) = cascade
                        .resolve_first_letter_style(StyleNodeId::new(origin as u64), &resolved)
                    {
                        let parent_box = (box_id != 0).then_some(box_id);
                        box_id = generated_node_id(origin, PseudoElem::FirstLetter);
                        styles.push(LetterStyle {
                            box_id,
                            parent_box,
                            source_owner,
                            source_container: None,
                            source_range: Some(source_start..source_end),
                            computed: cv.clone(),
                        });
                        resolved = cv;
                    }
                }
                // An initial letter floats at the start of the paragraph
                // at its own size (CSS Inline 3 §7).
                let mut first_baseline = None;
                if let Some(style) = styles.last_mut()
                    && style.computed.initial_letter.used().is_some()
                {
                    // Without the metrics to size it, the letter still
                    // floats, at its own size.
                    let root = &cascade.computed[self.origin];
                    super::initial_letter::float_at_start(&mut style.computed, root.direction);
                    let initial = super::initial_letter::initial_letter(
                        &style.computed,
                        root,
                        &text[range.clone()],
                        fonts,
                    );
                    first_baseline = initial.and_then(|initial| {
                        let mut computed: Vec<_> =
                            styles.iter_mut().map(|style| &mut style.computed).collect();
                        initial.apply(&mut computed);
                        initial.first_baseline
                    });
                }
                builder.push_out_of_flow(NodeId(key as u64), OutOfFlowKind::Float);
                self.floated = Some(FloatedLetter {
                    key,
                    node: source_owner,
                    offset: source_start,
                    text: text[range.clone()].to_owned(),
                    context_node,
                    styles,
                    first_baseline,
                });
                self.started = true;
                builder.push_text(
                    TextSource::Dom {
                        node,
                        offset: source_end,
                    },
                    &text[range.end..],
                );
                return Ok(());
            }
            let mut box_id = 0;
            for &origin in &self.origins {
                let Some(cv) =
                    cascade.resolve_first_letter_style(StyleNodeId::new(origin as u64), &resolved)
                else {
                    continue; // cov:ignore: origins are retained only for first-letter styles present in this immutable cascade.
                };
                let parent_box = (box_id != 0).then_some(box_id);
                box_id = generated_node_id(origin, PseudoElem::FirstLetter);
                let inline = styled(doc, cascade, &cv, context_node, fonts)?;
                let (mut edges, mut edge_percents) = style::inline_edges(&cv, context_node, fonts)?;
                let keeps_start = !self.started || continuing_box;
                let keeps_end = !self.continues_in_other_container(doc, source_owner);
                let comparison = style::ComparisonEdges::of(&cv, (keeps_start, keeps_end));
                if !keeps_start {
                    edges.margin.inline_start = 0.0;
                    edges.border.inline_start = 0.0;
                    edges.padding.inline_start = 0.0;
                    edge_percents.margin.inline_start = 0.0;
                    edge_percents.padding.inline_start = 0.0;
                }
                if !keeps_end {
                    edges.margin.inline_end = 0.0;
                    edges.border.inline_end = 0.0;
                    edges.padding.inline_end = 0.0;
                    edge_percents.margin.inline_end = 0.0;
                    edge_percents.padding.inline_end = 0.0;
                }
                if !continuing_box {
                    // Shodo shapes the retained range with its ordinary source style
                    // after the first line, even when punctuation wraps.
                    let ordinary = styled(doc, cascade, parent, context_node, fonts)?;
                    // First-line alternatives cover shaping and paint. Keep the
                    // existing box geometry until the paragraph is reprojected.
                    let mut normal = inline.clone();
                    normal.font_families = ordinary.font_families;
                    normal.font_size = ordinary.font_size;
                    normal.font_weight = ordinary.font_weight;
                    normal.font_width = ordinary.font_width;
                    normal.font_style = ordinary.font_style;
                    normal.font_variations = ordinary.font_variations;
                    normal.font_features = ordinary.font_features;
                    normal.font_kerning = ordinary.font_kerning;
                    normal.font_variant_ligatures = ordinary.font_variant_ligatures;
                    normal.font_variant_caps = ordinary.font_variant_caps;
                    normal.font_variant_numeric = ordinary.font_variant_numeric;
                    normal.font_variant_east_asian = ordinary.font_variant_east_asian;
                    normal.font_variant_position = ordinary.font_variant_position;
                    normal.font_variant_alternates = ordinary.font_variant_alternates;
                    normal.font_optical_sizing = ordinary.font_optical_sizing;
                    normal.font_synthesis = ordinary.font_synthesis;
                    normal.font_size_adjust = ordinary.font_size_adjust;
                    normal.lang = ordinary.lang;
                    normal.line_height = ordinary.line_height;
                    normal.letter_spacing = ordinary.letter_spacing;
                    normal.word_spacing = ordinary.word_spacing;
                    normal.word_spacing_percent = ordinary.word_spacing_percent;
                    normal.text_transform = ordinary.text_transform;
                    normal.word_space_transform = ordinary.word_space_transform;
                    normal.text_emphasis = ordinary.text_emphasis;
                    normal.paint = ordinary.paint;
                    // After a generated block's start token, the letter is on
                    // the first formatted line (CSS Pseudo 4 §2.4), and its box
                    // keeps its own style on every line it reaches.
                    if self.after_block_start {
                        normal = inline.clone();
                    }

                    builder.open_inline_with_first_line(
                        NodeId(box_id as u64),
                        &normal,
                        &inline,
                        edges,
                    );
                    builder.set_inline_edge_percents(edge_percents);
                    if let Some(comparison) = &comparison {
                        builder.set_inline_edge_resolver(comparison.resolver());
                    }
                    if let Some(first_line) = self.first_line.as_mut() {
                        first_line.note_margins(
                            box_id,
                            &edges,
                            &edge_percents,
                            comparison.as_ref(),
                        );
                    }
                    self.open_boxes += 1;
                }
                if let Some(error) = builder.error() {
                    return Err(IfcError::Limit(error));
                }
                let source_range = Some(source_start..source_end);
                self.styles.push(LetterStyle {
                    box_id,
                    parent_box,
                    source_owner,
                    source_container: crate::generated_content::generated_origin(source_owner)
                        .map_or_else(
                            || {
                                doc.ancestors(source_owner)
                                    .take_while(|&id| id != self.origin)
                                    .find(|&id| doc.nodes[id].display() != DisplayValue::Contents)
                            },
                            |_| Some(source_owner),
                        ),
                    source_range,
                    computed: cv.clone(),
                });
                resolved = cv;
            }
            let first_source = TextSource::Dom {
                node,
                offset: source_start,
            };
            // Source offsets refer to the original UTF-8 text, including
            // the unstyled whitespace preceding the typographic unit.
            builder.push_text(first_source, &text[range.clone()]);
            self.started = true;
            if self.continuation.front().is_none_or(|(owner, _)| {
                container_of(doc, *owner) != container_of(doc, source_owner)
            }) {
                for _ in 0..self.open_boxes {
                    builder.close_inline();
                }
                self.open_boxes = 0;
            }
            let rest_source = TextSource::Dom {
                node,
                offset: source_end,
            };
            builder.push_text(rest_source, &text[range.end..]);
            return Ok(());
        }
        if self.pending {
            // A preserved line break or punctuation-only first content has
            // no typographic unit. Collapsed whitespace can precede a later node.
            if text.chars().any(|ch| !ch.is_whitespace())
                || (preserve_breaks && text.contains(['\n', '\r']))
            {
                self.pending = false;
            }
        }
        builder.push_text(source, text);
        Ok(())
    }
}

#[cfg(test)]
mod tests;

/// The box that holds the text of `owner`: the element that is its parent, or
/// the generated text itself, which has no parent of its own.
fn container_of(doc: &Document, owner: usize) -> Option<usize> {
    #[cfg(test)]
    tests::CONTAINER_LOOKUPS.with(|count| count.set(count.get() + 1));
    crate::generated_content::generated_origin(owner)
        .map_or_else(|| doc.parent_of(owner), |_| Some(owner))
}

/// The blocks whose `::first-letter` and whose `::first-line` reach the
/// first formatted line of paragraph `origin`, outermost first: `origin`
/// itself, then each ancestor block whose first formatted line it is
/// (CSS Pseudo 4 §2.1.1 and §2.2.1). Without `ancestors`, the walk stops
/// at `origin`.
pub(crate) fn typographic_origins(
    doc: &Document,
    cascade: &CascadeResult,
    origin: usize,
    predecessors: &PredecessorCache,
    ancestors: bool,
) -> (Vec<usize>, Vec<usize>) {
    typographic_origins_in(
        doc,
        cascade,
        origin,
        predecessors,
        ancestors,
        BoxTree::for_cascade(doc, cascade),
    )
}

fn typographic_origins_in(
    doc: &Document,
    cascade: &CascadeResult,
    origin: usize,
    predecessors: &PredecessorCache,
    ancestors: bool,
    boxes: BoxTree<'_>,
) -> (Vec<usize>, Vec<usize>) {
    let mut origins = Vec::new();
    let mut line_origins = Vec::new();
    let mut walk = AncestorCursor::new(Some(origin), ParentRelation::Source);
    while let Some(id) = walk.current() {
        let cv = &cascade.computed[id];
        let properties = boxes.identity(id);
        let transparent = properties.display() == DisplayValue::Contents
            && !super::assign::is_layout_root(doc, id);
        if !transparent
            && (!(properties.display().is_inline_flow_box()
                || matches!(
                    properties.display(),
                    DisplayValue::Block
                        | DisplayValue::BlockRuby
                        | DisplayValue::FlowRoot
                        | DisplayValue::ListItem
                        | DisplayValue::TableCell
                        | DisplayValue::TableCaption
                        | DisplayValue::Contents
                ))
                || !super::assign::can_be_ifc_root_in(doc, boxes, id))
        {
            break;
        }
        if !transparent
            && cascade
                .pseudo
                .contains_key(&(StyleNodeId::new(id as u64), PseudoElem::FirstLine))
        {
            line_origins.push(id);
        }
        if !transparent
            && cascade
                .pseudo
                .contains_key(&(StyleNodeId::new(id as u64), PseudoElem::FirstLetter))
        {
            origins.push(id);
        }
        // Atomic/BFC roots do not contribute their text to an ancestor's
        // first formatted line. A first block child can contribute it.
        if !transparent
            && (matches!(
                properties.display(),
                DisplayValue::InlineBlock | DisplayValue::TableCell
            ) || outside_ancestor_line(cv, properties))
        {
            break;
        }
        if !ancestors {
            break;
        }
        walk.advance(doc);
        let Some(parent) = walk.current() else {
            break; // cov:ignore: eligible IFC element roots have a document parent; the document root is not a block-container cascade node.
        };
        if crate::generated_content::is_line_making_generated_text(
            cascade,
            parent,
            PseudoElem::Before,
        ) {
            break;
        }
        let blocked = predecessors.has_preceding(doc, cascade, boxes, id);
        if blocked {
            break;
        }
    }
    origins.reverse();
    line_origins.reverse();
    (origins, line_origins)
}

/// Immutable eligibility data shared by all roots in one projection pass.
/// Each source node and sibling edge takes bounded work, including transparent
/// subtrees; a wide comment prefix is never scanned again for another root.
#[derive(Default)]
pub(crate) struct PredecessorCache(std::cell::OnceCell<Vec<bool>>);

fn outside_ancestor_line(cv: &ComputedValues, properties: BoxPropertiesRef<'_>) -> bool {
    // Logical float sides remain in flow in the bridge and IFC projection.
    // Footnotes retain their separate ancestor-line eligibility boundary.
    matches!(
        cv.float,
        FloatValue::Left | FloatValue::Right | FloatValue::Footnote
    ) || matches!(
        properties.position(),
        PositionValue::Absolute | PositionValue::Fixed
    )
}

#[cfg(test)]
thread_local! {
    static PREDECESSOR_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl PredecessorCache {
    fn has_preceding(
        &self,
        doc: &Document,
        cascade: &CascadeResult,
        boxes: BoxTree<'_>,
        node: usize,
    ) -> bool {
        self.0.get_or_init(|| Self::build(doc, cascade, boxes))[node]
    }

    fn build(doc: &Document, cascade: &CascadeResult, boxes: BoxTree<'_>) -> Vec<bool> {
        let mut contributes = vec![false; doc.node_count()];
        let mut blocked = vec![false; doc.node_count()];
        let mut pending: Vec<_> = doc
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.parent.is_none())
            .map(|(id, _)| (id, false))
            .collect();
        while let Some((id, visited)) = pending.pop() {
            let node = &doc.nodes[id];
            if !visited {
                pending.push((id, true));
                pending.extend(node.children.iter().map(|&child| (child, false)));
                continue;
            }
            #[cfg(test)]
            PREDECESSOR_VISITS.with(|visits| visits.set(visits.get() + 1));
            let cv = &cascade.computed[id];
            let properties = boxes.identity(id);
            let child_contributes = || {
                node.children.iter().any(|&child| {
                    #[cfg(test)]
                    PREDECESSOR_VISITS.with(|visits| visits.set(visits.get() + 1));
                    contributes[child]
                })
            };
            contributes[id] = if properties.display() == DisplayValue::None
                || node.is_unrendered_html_element()
            {
                false
            } else if properties.display() == DisplayValue::Contents {
                [PseudoElem::Before, PseudoElem::After]
                    .iter()
                    .any(|&pseudo| {
                        crate::generated_content::is_line_making_generated_text(cascade, id, pseudo)
                    })
                    || child_contributes()
            } else if outside_ancestor_line(cv, properties) {
                false
            } else {
                match node.kind() {
                    NodeKind::Text => super::assign::text_makes_a_line(doc, cascade, id),
                    NodeKind::Element => {
                        super::projection::box_kind_in(cascade, doc, boxes, id).is_some()
                            || matches!(node.tag_name(), Some("br" | "wbr"))
                            || [PseudoElem::Before, PseudoElem::After]
                                .iter()
                                .any(|&pseudo| {
                                    crate::generated_content::is_line_making_generated_text(
                                        cascade, id, pseudo,
                                    )
                                })
                            || child_contributes()
                    }
                    _ => false,
                }
            };
            let mut preceding = false;
            for &child in &node.children {
                #[cfg(test)]
                PREDECESSOR_VISITS.with(|visits| visits.set(visits.get() + 1));
                blocked[child] = preceding;
                preceding |= contributes[child];
            }
        }
        blocked
    }
}

/// Whether the ruby annotation `id` is laid out beside its base, i.e. its
/// nearest ruby container is planned as ruby rather than projected inline.
/// Whether a `::before` or `::after` of `element` with `display: ruby-text`
/// is an annotation of a ruby laid out as ruby. Only a ruby container lays
/// such a pseudo-element out as an annotation: an annotation container is
/// skipped as a whole, and anywhere else the ruby is not laid out as ruby.
fn is_planned_generated_annotation(
    doc: &Document,
    cascade: &CascadeResult,
    element: usize,
    planned: &mut std::collections::HashMap<usize, bool>,
) -> bool {
    doc.nodes[element].display().is_ruby_container()
        && *planned
            .entry(element)
            .or_insert_with(|| super::ruby::plan(doc, cascade, element).is_some())
}

fn is_planned_annotation(
    doc: &Document,
    cascade: &CascadeResult,
    id: usize,
    planned: &mut std::collections::HashMap<usize, bool>,
) -> bool {
    doc.ancestors(id)
        .find(|&ancestor| doc.nodes[ancestor].display().is_ruby_container())
        .is_some_and(|ancestor| {
            *planned
                .entry(ancestor)
                .or_insert_with(|| super::ruby::plan(doc, cascade, ancestor).is_some())
        })
}

/// Whether a `::first-letter` with the style `cv` is taken out of its lines
/// as a float: a floated one, or an initial letter (CSS Inline 3 §7).
pub(crate) fn floats(cv: &raikiri_style::ComputedValues) -> bool {
    matches!(cv.float, FloatValue::Left | FloatValue::Right) || cv.initial_letter.used().is_some()
}
