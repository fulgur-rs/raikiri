//! The walk of one page's nodes in paint order. It keeps an explicit stack of
//! frames, like the painter's, so a deep DOM cannot overflow the call stack.

use super::{
    ClipKind, Frame, Layer, LayerClose, LinePart, PageItems, PaintEvent, ParagraphFrames,
    TextLines, list_paragraph, own_box_events, positioned_frame, pseudo_box, push_paragraph,
};
use crate::page_projection::paint_transform::{self, Motion, MotionCache};
use crate::page_projection::records::{PageFragmentItem, PageFragmentKind};
use crate::{Document, Fragment, Node, paint_rules};
use raikiri_style::property::DisplayValue;
use raikiri_style::{CascadeResult, ComputedValues, PseudoElem, StyleNodeId};
use raikiri_traits::{NodeId, NodeKind, PaintClip, PaintRect, PaintTransform};
use std::collections::HashSet;

mod negative_levels;

/// The state of the walk of one page.
pub(super) struct PaintWalk<'a, 'l> {
    document: &'a Document,
    order: paint_rules::DocumentOrder<'a>,
    cascade: &'a CascadeResult,
    items: &'l PageItems<'a>,
    lines: Option<&'l TextLines>,
    page_index: u32,
    /// The nodes that list something on the page, when the walk skips the
    /// others.
    entered: Option<HashSet<usize>>,
    events: Vec<PaintEvent<'a>>,
    /// Paragraph content that waits for the stacking contexts painted below
    /// it, by `Frame::HeldContent` index.
    held: Vec<Vec<PaintEvent<'a>>>,
    stack: Vec<Frame>,
    /// Each open layer collects the content that waits for its end.
    layers: Vec<Layer>,
    /// Whether each paragraph's content can leave its lines, found once for
    /// all its groups.
    paragraphs: paint_rules::LeavingParagraphs,
    motion: MotionCache,
    /// The transforms open around the current event, composed.
    spaces: Vec<PaintTransform>,
    negative_levels: paint_rules::NegativeLevels,
    negative_contexts: Vec<negative_levels::Context<'a>>,
    negative_boxes: Vec<negative_levels::BoxCapture>,
    scopes: Vec<Scope>,
    /// How many clips, transforms and opacity groups are open.
    open_scopes: usize,
    /// The overflow clips open around the events that follow, innermost
    /// last.
    open_overflow_clips: Vec<OpenOverflowClip>,
}

/// An overflow clip open around the events that follow.
#[derive(Clone, Copy)]
struct OpenOverflowClip {
    /// The block that clips.
    owner: usize,
    /// The depth of the open scopes and negative-level captures right after
    /// the clip opened (see [`PaintWalk::scope_depth`]).
    depth: (usize, usize),
    /// Where the event that reopened the clip around the content a layer
    /// handed on, or after a box that left it, is listed. Such a clip is
    /// dropped when nothing painted inside it, as the painter drops it.
    reopened_at: Option<usize>,
}

#[derive(Clone, Copy)]
enum Scope {
    Clip(PaintClip, ClipKind),
    Transform(PaintTransform),
    Opacity(f32),
}

impl Scope {
    fn open<'a>(self) -> PaintEvent<'a> {
        match self {
            Self::Clip(clip, kind) => PaintEvent::PushClip(clip, kind),
            Self::Transform(transform) => PaintEvent::PushTransform(transform),
            Self::Opacity(alpha) => PaintEvent::PushOpacity(alpha),
        }
    }

    fn close<'a>(self) -> PaintEvent<'a> {
        match self {
            Self::Clip(..) => PaintEvent::PopClip,
            Self::Transform(_) => PaintEvent::PopTransform,
            Self::Opacity(_) => PaintEvent::PopOpacity,
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl<'a, 'l> PaintWalk<'a, 'l> {
    /// A walk of the page of `items` that starts at the document element,
    /// `root`.
    pub(super) fn new(
        document: &'a Document,
        cascade: &'a CascadeResult,
        items: &'l PageItems<'a>,
        lines: Option<&'l TextLines>,
        page_index: u32,
        entered: Option<HashSet<usize>>,
        root: usize,
    ) -> Self {
        Self {
            document,
            order: paint_rules::DocumentOrder::new(document),
            cascade,
            items,
            lines,
            page_index,
            entered,
            events: Vec::new(),
            held: Vec::new(),
            stack: vec![Frame::EndDeferral, Frame::Visit(root)],
            layers: vec![Layer::new(true, LayerClose::Paint)],
            paragraphs: paint_rules::LeavingParagraphs::default(),
            motion: MotionCache::default(),
            spaces: vec![PaintTransform::IDENTITY],
            negative_levels: paint_rules::NegativeLevels::new(
                document,
                cascade,
                root,
                lines.is_some(),
            ),
            negative_contexts: Vec::new(),
            negative_boxes: Vec::new(),
            scopes: Vec::new(),
            open_scopes: 0,
            open_overflow_clips: Vec::new(),
        }
    }

    /// The events of the page, before the clips cut them.
    pub(super) fn run(mut self) -> Vec<PaintEvent<'a>> {
        while let Some(frame) = self.stack.pop() {
            self.step(frame);
        }
        self.events
    }

    fn step(&mut self, frame: Frame) {
        #[cfg(test)]
        if let Frame::Visit(_) = frame {
            VISITS.with(|visits| visits.set(visits.get() + 1));
        }
        if self.defers_box(frame)
            || self.defers_inline_group(frame)
            || self.closes_deferred_content(frame)
        {
            return;
        }
        match frame {
            Frame::EndNegative => self.end_negative_box(),
            Frame::EndNegativeContext(id) => self.end_negative_context(id),
            Frame::EndDeferral => self.end_deferral(),
            Frame::DeferredParagraph(key) => {
                if let Some(layer) = self.layers.last_mut() {
                    layer.pending.push(Frame::Paragraph(key));
                }
            }
            Frame::PushClip(owner) => {
                if let Some(entry) = self.items.overflow_clips.get(&NodeId::new(owner as u64)) {
                    let start = self.events.len();
                    self.push_scope(Scope::Clip(entry.clip, ClipKind::Overflow));
                    self.opened_overflow_clip(owner, Some(start));
                }
            }
            Frame::Content(node_id) => self.content(node_id),
            Frame::Paragraph(key) => self.paragraph(key),
            Frame::FirstLine(root) => self.first_line(root),
            Frame::InlineGroup(root, group, part) => self.inline_group(root, group, part),
            Frame::HeldContent(index) => self.events.append(&mut self.held[index]),
            Frame::PopClip => self.pop_scope(PaintEvent::PopClip),
            Frame::PopClipIfPainted(start) => {
                self.scopes.pop();
                self.closed_scope();
                if self.paints_since(start) {
                    self.events.push(PaintEvent::PopClip);
                } else {
                    self.events.truncate(start);
                }
            }
            Frame::PopOpacity => self.pop_scope(PaintEvent::PopOpacity),
            Frame::PopTransform => {
                self.pop_scope(PaintEvent::PopTransform);
                self.spaces.pop();
            }
            Frame::Visit(node_id) => self.visit(node_id),
        }
    }

    /// The transform around the current event.
    fn space(&self) -> PaintTransform {
        *self.spaces.last().unwrap_or(&PaintTransform::IDENTITY)
    }

    /// Open `transform` around the events listed until its frame pops.
    fn push_transform(&mut self, transform: PaintTransform) {
        let space = self.space();
        self.push_scope(Scope::Transform(transform));
        self.stack.push(Frame::PopTransform);
        self.spaces.push(space * transform);
    }

    /// Open an opacity group around the events listed until its frame pops.
    fn push_opacity(&mut self, alpha: f32) {
        self.push_scope(Scope::Opacity(alpha));
        self.stack.push(Frame::PopOpacity);
    }

    fn push_scope(&mut self, scope: Scope) {
        if !self.negative_levels.is_empty() {
            self.scopes.push(scope);
        }
        self.open_scopes += 1;
        self.events.push(scope.open());
    }

    fn pop_scope(&mut self, event: PaintEvent<'a>) {
        let close = self.scopes.pop().map_or(event, Scope::close);
        // A reopened clip that holds no paint is dropped.
        let reopened = self
            .open_overflow_clips
            .last()
            .filter(|open| open.depth.0 == self.open_scopes)
            .and_then(|open| open.reopened_at);
        match reopened {
            Some(start) if !self.paints_since(start) => self.events.truncate(start),
            _ => self.events.push(close),
        }
        self.closed_scope();
    }

    /// Whether the events listed from `start` on paint anything.
    fn paints_since(&self, start: usize) -> bool {
        self.events[start..].iter().copied().any(|event| {
            !matches!(
                event,
                PaintEvent::PushClip(..)
                    | PaintEvent::PopClip
                    | PaintEvent::PushOpacity(_)
                    | PaintEvent::PopOpacity
                    | PaintEvent::PushTransform(_)
                    | PaintEvent::PopTransform
            ) && !super::event_clips::hides_decoration(self.cascade, event)
        })
    }

    /// Note that the innermost open scope closed, with the overflow clip it
    /// may be.
    fn closed_scope(&mut self) {
        self.open_scopes = self.open_scopes.saturating_sub(1);
        while self
            .open_overflow_clips
            .last()
            .is_some_and(|open| open.depth.0 > self.open_scopes)
        {
            self.open_overflow_clips.pop();
        }
    }

    /// The depth of the open scopes and negative-level captures now. A clip
    /// opened at the current depth is the innermost scope.
    fn scope_depth(&self) -> (usize, usize) {
        (
            self.open_scopes,
            self.negative_contexts.len() + self.negative_boxes.len(),
        )
    }

    /// Note that the overflow clip of block `owner` opened, reopened by the
    /// event listed at `reopened_at`.
    fn opened_overflow_clip(&mut self, owner: usize, reopened_at: Option<usize>) {
        let depth = self.scope_depth();
        self.open_overflow_clips.push(OpenOverflowClip {
            owner,
            depth,
            reopened_at,
        });
    }

    /// Close the overflow clips that are open innermost around the box of
    /// element `node_id` and do not cut it, and push the frames that visit
    /// it and then reopen them. Return whether it closed any.
    ///
    /// An overflow clip does not cut a box whose containing block is outside
    /// the block that clips (CSS 2.1 §11.1.1). Such a box listed in place,
    /// as in the columns of a multi-column container, would otherwise be
    /// listed inside the clip.
    fn leave_escaped_clips(&mut self, node_id: usize) -> bool {
        let mut left = Vec::new();
        while let Some(&open) = self.open_overflow_clips.last()
            && open.depth == self.scope_depth()
            && paint_rules::escapes_overflow_clip(self.document, self.cascade, open.owner, node_id)
        {
            self.pop_scope(PaintEvent::PopClip);
            left.push(open.owner);
        }
        if left.is_empty() {
            return false;
        }
        self.stack.extend(left.into_iter().map(Frame::PushClip));
        self.stack.push(Frame::Visit(node_id));
        true
    }

    /// List the inline content of a paragraph between the frames around it.
    fn list_content(&mut self, content: Vec<PaintEvent<'a>>, own: usize, frames: ParagraphFrames) {
        list_paragraph(
            content,
            own,
            frames,
            &mut self.events,
            &mut self.held,
            &mut self.stack,
        );
    }

    /// Whether `frame` is a positioned box that waits for the end of its
    /// layer, after the backgrounds of the blocks that follow it. It is put
    /// aside then.
    fn defers_box(&mut self, frame: Frame) -> bool {
        // The box of a positioned `::before` or `::after` that is a child of
        // its element, rather than a box of its lines, waits like a
        // positioned element.
        if let Frame::Paragraph(key) | Frame::DeferredParagraph(key) = frame
            && let Some(layer) = self.layers.last_mut()
            && layer.allowed
            && !layer.flushing
            && paint_rules::defers_generated_box(self.document, self.cascade, key)
            && !paint_rules::generated_box_in_translucent_inline(self.document, self.cascade, key)
        {
            layer.positioned.push(Frame::Paragraph(key));
            return true;
        }
        if let Frame::Visit(node_id) = frame
            && let Some(layer) = self.layers.last_mut()
            && layer.allowed
            && !layer.flushing
            && paint_rules::defers_to_positioned_layer(
                self.document,
                self.cascade,
                node_id,
                &self.paragraphs,
            )
        {
            if paint_rules::leaves_paragraph_lines(
                self.document,
                self.cascade,
                node_id,
                &self.paragraphs,
            ) {
                paint_rules::insert_positioned_frame(
                    &mut self.order,
                    &mut layer.positioned,
                    frame,
                    positioned_frame,
                );
            } else {
                layer.positioned.push(frame);
            }
            return true;
        }
        false
    }

    /// Whether `frame` is the group of a positioned inline element that forms
    /// a stacking context in the paragraph's stacking context. It waits for
    /// the end of the layer too.
    fn defers_inline_group(&mut self, frame: Frame) -> bool {
        if let Frame::InlineGroup(root, group, _) = frame
            && let Some(layer) = self.layers.last_mut()
            && layer.allowed
            && !layer.flushing
            && paint_rules::leaves_paragraph_content(
                self.document,
                self.cascade,
                root,
                group,
                self.paragraphs.can_leave(self.document, self.cascade, root),
            )
        {
            paint_rules::insert_positioned_frame(
                &mut self.order,
                &mut layer.positioned,
                frame,
                positioned_frame,
            );
            return true;
        }
        false
    }

    /// Whether `frame` is a box that does not defer, such as a flex
    /// container, and so paints after the inline content deferred before it.
    /// That content is listed first, and the box is visited again after it.
    fn closes_deferred_content(&mut self, frame: Frame) -> bool {
        if let Frame::Visit(node_id) = frame
            && self
                .layers
                .last()
                .is_some_and(|layer| !layer.pending.is_empty())
            && paint_rules::closes_deferred_inline_content(self.document, self.cascade, node_id)
        {
            let pending = self
                .layers
                .last_mut()
                .map(|layer| std::mem::take(&mut layer.pending))
                .unwrap_or_default();
            self.stack.push(frame);
            self.stack.extend(pending.into_iter().rev());
            return true;
        }
        false
    }

    /// Close the layer on top: list what its blocks deferred, then drop it.
    fn end_deferral(&mut self) {
        let replay = self.layer_replay();
        if !replay.is_empty() {
            self.stack.push(Frame::EndDeferral);
            self.stack.extend(replay.into_iter().rev());
            return;
        }
        self.close_layer();
    }

    /// The frames the layer on top still has to list before it can close.
    fn layer_replay(&mut self) -> Vec<Frame> {
        let (document, cascade) = (self.document, self.cascade);
        self.layers
            .last_mut()
            .map(|layer| match layer.close {
                LayerClose::Merge(_) => Vec::new(),
                _ if !layer.pending.is_empty() => std::mem::take(&mut layer.pending),
                LayerClose::Paint => {
                    layer.flushing = true;
                    let positioned = std::mem::take(&mut layer.positioned);
                    layer
                        .queue
                        .get_or_insert_with(|| {
                            paint_rules::PositionedQueue::new(
                                document,
                                cascade,
                                positioned,
                                positioned_frame,
                            )
                        })
                        .next(Frame::PopClip)
                }
                LayerClose::Hoist => Vec::new(),
            })
            .unwrap_or_default()
    }

    /// Drop the layer on top, handing what it collected to the layer around
    /// it as its way of closing says.
    fn close_layer(&mut self) {
        let closed = self.layers.pop();
        let (Some(layer), Some(outer)) = (closed, self.layers.last_mut()) else {
            return;
        };
        match layer.close {
            LayerClose::Paint => {}
            LayerClose::Merge(owner) => {
                if !layer.pending.is_empty() {
                    outer.pending.push(Frame::PushClip(owner));
                    outer.pending.extend(layer.pending);
                    outer.pending.push(Frame::PopClip);
                }
                // The clip does not cut a box whose containing block is
                // outside the block.
                outer.positioned.extend(paint_rules::clip_contained_frames(
                    self.document,
                    self.cascade,
                    owner,
                    layer.positioned,
                    positioned_frame,
                    || Frame::PushClip(owner),
                    || Frame::PopClip,
                ));
            }
            // A box the enclosing layer lists at its end hands on its boxes
            // to wait with the boxes still to list.
            LayerClose::Hoist => match &mut outer.queue {
                Some(queue) => {
                    queue.hand_on(
                        self.document,
                        self.cascade,
                        layer.positioned,
                        positioned_frame,
                    );
                }
                None => outer.positioned.extend(layer.positioned),
            },
        }
    }

    // A single text child has no inline groups, boxes or ordering decisions.
    fn plain_text_child(&self, root: usize) -> Option<usize> {
        #[cfg(test)]
        if self.items.full_paragraph_listing {
            return None;
        }
        let node = self.document.get_node(root)?;
        let [child] = node.children.as_slice() else {
            return None;
        };
        let text = self.document.get_node(*child)?;
        let ifc = node.ifc.as_ref()?;
        // The IFC records first letters contributed by ancestor blocks too.
        let pseudo = &self.cascade.pseudo;
        let owner = StyleNodeId::new(root as u64);
        if !pseudo.is_empty()
            && (!ifc.letter_styles.is_empty()
                || pseudo.contains_key(&(owner, PseudoElem::Before))
                || pseudo.contains_key(&(owner, PseudoElem::After)))
        {
            return None;
        }
        (node.kind() == NodeKind::Element
            && node.display() == DisplayValue::Block
            && node.is_ifc_root()
            && ifc.boxes.is_empty()
            && text.kind() == NodeKind::Text
            && text.is_in_document()
            && !text.is_unrendered_html_element())
        .then_some(*child)
    }

    /// The inline content of paragraph root `node_id`.
    fn content(&mut self, node_id: usize) {
        let (document, cascade, lines) = (self.document, self.cascade, self.lines);
        // The supplied runs tell the first line apart; text fragments cover
        // all the lines of a text node.
        let first_line =
            lines.is_some() && paint_rules::first_line_opacity_layer(document, node_id).is_some();
        let part = if first_line {
            LinePart::Rest
        } else {
            LinePart::All
        };
        // List items with inside markers take the general path below.
        if !first_line && let Some(child) = self.plain_text_child(node_id) {
            if let Some(lines) = lines {
                lines.push_paragraph_lines(&mut self.events, node_id, LinePart::All);
            } else {
                self.items
                    .push_kind(&mut self.events, child, PageFragmentKind::Text);
            }
            return;
        }
        let mut content = Vec::new();
        // The marker is inside the first line.
        if !first_line {
            content.extend(self.inline_marker_image(node_id));
        }
        let (groups, boxes) = self.list_paragraph_content(&mut content, node_id, None, part);
        let mut frames =
            document.paragraph_frames(cascade, node_id, boxes, groups, part, first_line);
        // The blocks inside the paragraph paint above the content positioned
        // below them and below the rest of it.
        if document
            .paragraph_structure(cascade, node_id)
            .holds_negative
        {
            frames.blocks = self
                .page_blocks(node_id)
                .into_iter()
                .map(Frame::Visit)
                .collect();
        }
        self.list_content(content, 0, frames);
    }

    /// The raster marker of list item `root` when the page paints it with
    /// the item's lines, inside the first line.
    fn inline_marker_image(&self, root: usize) -> Option<PaintEvent<'a>> {
        self.document
            .has_inline_marker_image(self.cascade, self.page_index, root)
            .then_some(PaintEvent::MarkerImage(NodeId::new(root as u64)))
    }

    /// List the inline content of paragraph `root`, or of its inline opacity
    /// group `group`, on the lines of `part` into `content`. Returns the
    /// groups nested in it that list something and the boxes laid out beside
    /// those lines, for the frames around the content.
    fn list_paragraph_content(
        &self,
        content: &mut Vec<PaintEvent<'a>>,
        root: usize,
        group: Option<usize>,
        part: LinePart,
    ) -> (Vec<usize>, Vec<usize>) {
        let (document, items) = (self.document, self.items);
        let nested = push_paragraph(document, items, root, group, part, content);
        let nested = document.groups_with_content(items, root, nested, part);
        let boxes = document.ifc_boxes_in_group(self.cascade, root, group, part);
        (nested, boxes)
    }

    /// The paragraph of anonymous cell `key`.
    fn paragraph(&mut self, key: usize) {
        let (document, cascade, items) = (self.document, self.cascade, self.items);
        // The atomic box of an `inline-block` `::before` or `::after` turns
        // and composites its content by the pseudo-element's own transform
        // and opacity, about the box (CSS Transforms 1 §6).
        let pseudo = document
            .generated_box_origin(key)
            .filter(|_| document.nodes[key].display() == DisplayValue::InlineBlock)
            .map(|(owner, pseudo)| crate::generated_content::generated_node_id(owner, pseudo));
        let turned = pseudo.and_then(|id| paint_rules::pseudo_transform(cascade, id));
        if turned.is_some_and(paint_transform::is_singular) {
            return;
        }
        let turn = turned
            .zip(pseudo.and_then(|id| pseudo_box(items, key, id, LinePart::All)))
            .map(|(cv, (rect, edges))| paint_transform::box_transform(cv, rect, edges));
        let alpha = pseudo
            .and_then(|id| crate::generated_content::computed_for_id(cascade, id))
            .and_then(paint_rules::opacity_layer);
        if let Some(turn) = turn {
            self.push_transform(turn);
        }
        if let Some(alpha) = alpha {
            self.push_opacity(alpha);
        }
        let mut content = Vec::new();
        let groups = push_paragraph(document, items, key, None, LinePart::All, &mut content);
        let frames =
            document.paragraph_frames(cascade, key, Vec::new(), groups, LinePart::All, false);
        self.list_content(content, 0, frames);
    }

    /// The group of the translucent `::first-line` of paragraph `root`. It
    /// composites the first line's content: its text, inline boxes,
    /// generated content and atomic inlines, and the first-line parts of the
    /// groups on it. The other boxes laid out beside the lines stay with the
    /// rest.
    fn first_line(&mut self, root: usize) {
        let (document, cascade, items) = (self.document, self.cascade, self.items);
        let Some(alpha) = paint_rules::first_line_opacity_layer(document, root) else {
            return; // cov:ignore: the frame is listed only for a translucent first line
        };
        let mut content = Vec::from_iter(self.inline_marker_image(root));
        let part = LinePart::First;
        let (nested, boxes) = self.list_paragraph_content(&mut content, root, None, part);
        // A first line on another page lists nothing here.
        if content.is_empty()
            && nested.is_empty()
            && !boxes.iter().any(|id| items.by_node.contains_key(id))
        {
            return;
        }
        self.push_opacity(alpha);
        self.begin_first_line_negative_context(root);
        let frames = document.paragraph_frames(cascade, root, boxes, nested, part, false);
        self.list_content(content, 0, frames);
    }

    /// The opacity group `group` of paragraph `root`. It composites after
    /// the paragraph's own content, like other `z-index: auto` stacking
    /// contexts: its inline boxes and text, then its atomic inlines and
    /// floats, then the groups nested in it.
    fn inline_group(&mut self, root: usize, group: usize, part: LinePart) {
        self.begin_negative_group(group, matches!(part, LinePart::First));
        let (document, cascade, items) = (self.document, self.cascade, self.items);
        let alpha = self.group_opacity(root, group);
        // A `::before` or `::after` with a transform turns its group about
        // its own box (CSS Transforms 1 §6). A singular one paints nothing of
        // it (CSS Transforms 1 §5). Without a box on the page, such as an
        // empty one, its content is listed where layout put it, as its runs
        // are.
        let turned = paint_rules::pseudo_transform(cascade, group);
        if alpha.is_none()
            && turned.is_none()
            && !(paint_rules::negative_inline_group(document, cascade, root, group)
                || paint_rules::inline_stacking_group(document, cascade, root, group)
                || paint_rules::negative_pseudo_group(document, cascade, root, group)
                || paint_rules::pseudo_stacking_group(document, cascade, root, group))
            && !(part != LinePart::All
                && paint_rules::first_line_stacking_group(document, cascade, root, group))
        {
            return; // cov:ignore: groups are found by their opacity or transform
        }
        if turned.is_some_and(paint_transform::is_singular) {
            return;
        }
        let turn = turned
            .zip(pseudo_box(items, root, group, part))
            .map(|(cv, (rect, edges))| paint_transform::box_transform(cv, rect, edges));
        if let Some(turn) = turn {
            self.push_transform(turn);
        }
        if let Some(alpha) = alpha {
            self.push_opacity(alpha);
        }
        let mut content = Vec::new();
        let (nested, boxes) = self.list_paragraph_content(&mut content, root, Some(group), part);
        let frames = document.paragraph_frames(cascade, root, boxes, nested, part, false);
        // The group's own boxes are its background, below the stacking
        // contexts nested in it.
        let own = own_box_events(group, &content);
        if self.negative_levels.holds(group) {
            let rest = content.split_off(own);
            self.events.extend(content);
            self.begin_negative_context(group);
            self.list_content(rest, 0, frames);
        } else {
            self.list_content(content, own, frames);
        }
    }

    /// The opacity of inline group `group` of paragraph `root`, if it is
    /// below one.
    fn group_opacity(&self, root: usize, group: usize) -> Option<f32> {
        let letter = crate::generated_content::generated_origin(group)
            .is_some_and(|(_, pseudo)| pseudo == PseudoElem::FirstLetter);
        letter
            .then(|| self.items.letter_groups(root).opacity(group))
            .flatten()
            .or_else(|| {
                crate::generated_content::computed_for_id(self.cascade, group)
                    .and_then(paint_rules::opacity_layer)
            })
    }

    /// Visit node `node_id`: list its own events and push the frames of what
    /// is inside it.
    fn visit(&mut self, node_id: usize) {
        let document = self.document;
        // A subtree with nothing on this page lists no events.
        if self
            .entered
            .as_ref()
            .is_some_and(|entered| !entered.contains(&node_id))
        {
            return;
        }
        let Some(node) = document.get_node(node_id) else {
            return; // cov:ignore: node ids on the stack come from the arena
        };
        if !node.is_in_document() || node.is_unrendered_html_element() {
            return;
        }
        if self.leave_escaped_clips(node_id) {
            return;
        }
        match node.kind() {
            NodeKind::Element => self.visit_element(node_id, node),
            // A text node laid out as an anonymous flex or grid item is a
            // paragraph of its own. Any other text node outside a paragraph
            // has no lines to draw.
            NodeKind::Text if node.is_ifc_root() => {
                // A lone text node has no inline elements, so no groups.
                push_paragraph(
                    document,
                    self.items,
                    node_id,
                    None,
                    LinePart::All,
                    &mut self.events,
                );
            }
            _ => {} // cov:ignore: comments and other node kinds are out of the document
        }
    }

    /// Visit element `node_id`: open the transform, opacity group and clip
    /// around its subtree, list its own boxes, and push the frames of its
    /// children.
    fn visit_element(&mut self, node_id: usize, node: &'a Node) {
        let (cascade, items) = (self.cascade, self.items);
        if node.is_display_none() || node.is_hidden_by_text_overflow() {
            return;
        }
        let Some(cv) = cascade.computed.get(node_id) else {
            return; // cov:ignore: the cascade has a value for every arena node
        };
        self.begin_negative_box(node_id);
        if !self.open_motion(node_id, cv) {
            return;
        }
        // The group stays open until the element's whole subtree has been
        // listed.
        if let Some(alpha) = paint_rules::element_opacity_layer(self.document, node_id, cv) {
            self.push_opacity(alpha);
        }
        let own: Vec<&PageFragmentItem> = items
            .of(node_id)
            .iter()
            .copied()
            .filter(|item| item.kind != PageFragmentKind::Text)
            .collect();
        if paint_rules::element_generates_box(self.document, node_id, cv)
            && !paint_rules::is_visibility_hidden_table(cv)
            && !node.hides_empty_table_cell
        {
            self.list_boxes(node_id, node, cv, &own);
        }
        self.list_column_rules(node_id);
        self.list_marker(node_id, node);
        self.begin_negative_context(node_id);
        // The clip is the padding box of the element's whole box resolved from
        // shared source geometry. It opens after the element's own box and
        // closes after its subtree.
        let clip = items.overflow_clips.get(&NodeId::new(node_id as u64));
        // A closed vertical axis hides descendants on pages the box does not
        // reach. An open vertical axis still admits them and must preserve the
        // horizontal clip.
        if own.is_empty() && clip.is_some_and(|entry| entry.clip.clip_y) {
            return;
        }
        if let Some(entry) = clip {
            let close = if paint_rules::is_visibility_hidden_table(cv) {
                // Like the native painter, retain a hidden table's scope
                // only when its descendants contribute paint to this page.
                Frame::PopClipIfPainted(self.events.len())
            } else {
                Frame::PopClip
            };
            self.push_scope(Scope::Clip(entry.clip, ClipKind::Overflow));
            self.opened_overflow_clip(node_id, None);
            self.stack.push(close);
        }
        self.enter_subtree(node_id, node, cv, clip.is_some());
    }

    /// Open the transforms around element `node_id`, and report whether it
    /// is painted at all: a singular transform hides it and its subtree.
    ///
    /// A transform stays in effect, like an opacity group, until the
    /// element's whole subtree has been listed.
    fn open_motion(&mut self, node_id: usize, cv: &ComputedValues) -> bool {
        let (document, cascade) = (self.document, self.cascade);
        let space = self.space();
        // The painter places a fixed box in the page area apart from the
        // relative offsets around it; any transform around it would contain
        // it instead.
        if space != PaintTransform::IDENTITY
            && self.motion.viewport_fixed(document, cascade, node_id)
        {
            self.push_transform(PaintTransform::translate(-space.e, -space.f));
        }
        match paint_transform::element_motion(
            document,
            cascade,
            &document.page_projection.run_context,
            &mut self.motion,
            self.items.page,
            node_id,
            cv,
        ) {
            Motion::Still => {}
            Motion::Moved(transform) => self.push_transform(transform),
            Motion::Hidden => return false,
        }
        true
    }

    /// List the box of each fragment `own` of element `node_id`, and the
    /// content of a replaced element after it.
    fn list_boxes(
        &mut self,
        node_id: usize,
        node: &Node,
        cv: &ComputedValues,
        own: &[&'a PageFragmentItem],
    ) {
        let (document, items) = (self.document, self.items);
        let replaced_content = node.is_inline_svg_root() || document.is_canvas_element(node_id);
        for &item in own {
            let fragment = items.fragment(item);
            if let Some(cells) = document
                .anonymous_table_part_background_cells(node_id)
                // A part that is not visible has no cell backgrounds to clip;
                // its box is dropped with the others below.
                .filter(|_| !paint_rules::hides_own_box(cv))
                .filter(|_| paint_rules::paints_table_part_decoration(cv))
            {
                self.list_table_part_box(cv, item, fragment, cells);
            } else {
                self.events.push(PaintEvent::Box(fragment));
            }
            if item.kind == PageFragmentKind::Replaced || replaced_content {
                self.list_replaced(fragment);
            }
        }
    }

    /// List the box of a table row or row group fragment through the areas
    /// of the `cells` it covers.
    fn list_table_part_box(
        &mut self,
        cv: &ComputedValues,
        item: &PageFragmentItem,
        fragment: Fragment<'a>,
        cells: &[PaintRect],
    ) {
        // Box shadows are ignored on internal table elements only in the
        // collapsing borders model (CSS Backgrounds 3 §7.1).
        if cv.border_collapse == raikiri_style::property::BorderCollapseValue::Separate
            && cv.box_shadow.iter().any(|shadow| !shadow.inset)
        {
            self.events.push(PaintEvent::OuterBoxShadow(fragment));
        }
        let rect = fragment.paint_rect();
        let top = rect.y - item.rect.y + item.box_y;
        // The cells cover the whole part, but this fragment paints only inside
        // its own slice: a cell outside it would clip away everything, and on
        // a long table most cells are outside.
        let in_slice = |clip: &PaintRect| {
            clip.x < rect.x + rect.width
                && clip.y < rect.y + rect.height
                && clip.x + clip.width > rect.x
                && clip.y + clip.height > rect.y
        };
        for cell in cells {
            let clip = PaintRect::new(rect.x + cell.x, top + cell.y, cell.width, cell.height);
            if !in_slice(&clip) {
                continue;
            }
            self.events.push(PaintEvent::PushClip(
                PaintClip::new(clip),
                ClipKind::TableCell,
            ));
            self.events.push(PaintEvent::Box(fragment));
            self.events.push(PaintEvent::PopClip);
        }
    }

    /// List the content of the replaced element of `fragment`, inside its
    /// overflow clip.
    fn list_replaced(&mut self, fragment: Fragment<'a>) {
        if let Some(clip) = fragment.overflow_clip() {
            self.events
                .push(PaintEvent::PushClip(clip, ClipKind::Overflow));
        }
        self.events.push(PaintEvent::Replaced(fragment));
        if fragment.overflow_clip().is_some() {
            self.events.push(PaintEvent::PopClip);
        }
    }

    /// List the column rules element `node_id` owns on this page, inside its
    /// overflow clip.
    fn list_column_rules(&mut self, node_id: usize) {
        let Some(rules) = self
            .document
            .page_projection
            .column_rules
            .get(&self.page_index)
            .and_then(|rules| rules.get(&NodeId::new(node_id as u64)))
        else {
            return;
        };
        let clip = self.items.overflow_clips.get(&NodeId::new(node_id as u64));
        if let Some(entry) = clip {
            self.events
                .push(PaintEvent::PushClip(entry.clip, ClipKind::Overflow));
        }
        self.events
            .extend(rules.iter().copied().map(PaintEvent::ColumnRule));
        if clip.is_some() {
            self.events.push(PaintEvent::PopClip);
        }
    }

    /// List the marker of element `node_id`: its raster image, unless the
    /// marker is inside the first line and listed with it, and the supplied
    /// lines of its marker text.
    fn list_marker(&mut self, node_id: usize, node: &Node) {
        let image_marker = self
            .document
            .page_marker_image(self.page_index, NodeId::new(node_id as u64))
            .is_some();
        let inline_marker = crate::generated_content::inside_marker_in_flow(self.cascade, node_id)
            && node.is_ifc_root();
        let image_marker = image_marker && !inline_marker;
        let marker =
            crate::generated_content::generated_node_id(node_id, raikiri_style::PseudoElem::Marker);
        let lines = self
            .lines
            .and_then(|lines| lines.paragraphs.get(&NodeId::new(marker as u64)))
            .filter(|lines| !lines.is_empty());
        if !image_marker && lines.is_none() {
            return;
        }
        let clip = self.items.overflow_clips.get(&NodeId::new(node_id as u64));
        if let Some(entry) = clip {
            self.events
                .push(PaintEvent::PushClip(entry.clip, ClipKind::Overflow));
        }
        if image_marker {
            self.events
                .push(PaintEvent::MarkerImage(NodeId::new(node_id as u64)));
        }
        if let Some(lines) = lines {
            self.events
                .extend(lines.iter().copied().map(PaintEvent::TextLine));
        }
        if clip.is_some() {
            self.events.push(PaintEvent::PopClip);
        }
    }

    /// Push the frames of what is inside element `node_id`, whose own events
    /// are listed. `clipped` says it opened an overflow clip.
    fn enter_subtree(&mut self, node_id: usize, node: &Node, cv: &ComputedValues, clipped: bool) {
        let (document, cascade) = (self.document, self.cascade);
        // A plain block in a block container leaves its inline content to the
        // end of the layer (CSS 2.1 Appendix E), after the backgrounds of the
        // blocks that follow it.
        let deferring = self.layers.last().is_some_and(|layer| layer.allowed);
        let defers = deferring
            && !clipped
            && !self.negative_levels.holds(node_id)
            && paint_rules::defers_inline_content(document, cascade, node_id);
        // A plain block that clips collects its inline content, and a flex or
        // grid container that clips the items with a stack level, in a layer
        // of its own, which it hands to the enclosing layer inside its clip.
        let merges = deferring
            && clipped
            && !self.negative_levels.holds(node_id)
            && paint_rules::merges_clipped_layer(document, cascade, node_id);
        // In-flow blocks inside a paragraph's inline content paint their
        // backgrounds before its lines. With content positioned below them,
        // the paragraph's content lists them after that content.
        let blocks: Vec<usize> = if node.is_ifc_root()
            && self.plain_text_child(node_id).is_none()
            && !document
                .paragraph_structure(cascade, node_id)
                .holds_negative
        {
            self.page_blocks(node_id)
        } else {
            Vec::new()
        };
        if defers && node.is_ifc_root() {
            self.defer_content(node_id);
            self.push_blocks(blocks);
            return;
        }
        if node.is_inline_svg_root() || document.anonymous_table_contents_paint_only(node_id) {
            self.stack
                .extend(node.is_ifc_root().then_some(Frame::Content(node_id)));
            return;
        }
        // A `display: contents` element has no box, so its children share the
        // enclosing layer.
        if !defers && paint_rules::element_generates_box(document, node_id, cv) {
            self.open_layer(node_id, node, deferring, merges);
        }
        if node.is_ifc_root() {
            // The paragraph's own text and inline elements are listed first;
            // only the boxes laid out beside its lines are visited like
            // ordinary children. Those in an inline opacity group are visited
            // in the group.
            if merges {
                self.defer_content(node_id);
            } else {
                self.stack.push(Frame::Content(node_id));
            }
            self.push_blocks(blocks);
            return;
        }
        self.push_children(node_id, node, defers);
    }

    /// Leave the inline content of paragraph root `node_id` to the end of the
    /// layer on top.
    fn defer_content(&mut self, node_id: usize) {
        if let Some(layer) = self.layers.last_mut() {
            layer.pending.push(Frame::Content(node_id));
        }
    }

    /// Visit the in-flow `blocks` inside a paragraph, in order.
    fn push_blocks(&mut self, blocks: Vec<usize>) {
        self.stack
            .extend(blocks.into_iter().rev().map(Frame::Visit));
    }

    /// Open the layer of element `node_id`, which collects the content its
    /// blocks defer. It may defer when `deferring` says the layer around it
    /// does, except in columns; `merges` says it hands what it collects to
    /// the layer around it.
    fn open_layer(&mut self, node_id: usize, node: &Node, deferring: bool, merges: bool) {
        let columns = node.is_multicol_container();
        let close = if self.negative_levels.holds(node_id) {
            LayerClose::Paint
        } else if merges {
            LayerClose::Merge(node_id)
        } else if paint_rules::hoists_positioned_content(self.document, self.cascade, node_id) {
            LayerClose::Hoist
        } else {
            LayerClose::Paint
        };
        self.layers.push(Layer::new(deferring && !columns, close));
        self.stack.push(Frame::EndDeferral);
    }

    /// Push the frames of the children of element `node_id`, in paint order.
    /// With `defers`, an anonymous cell's paragraph waits for the end of the
    /// layer.
    fn push_children(&mut self, node_id: usize, node: &Node, defers: bool) {
        let (document, cascade) = (self.document, self.cascade);
        let sorted = |mut children: Vec<usize>| {
            if !paint_rules::sort_details_paint_children(document, node_id, &mut children, cascade)
            {
                paint_rules::sort_document_paint_children(
                    document,
                    &mut children,
                    node.display(),
                    cascade,
                );
            }
            children
        };
        // The boxes of a `::before` and an `::after` that are flex or grid
        // items, floats or out-of-flow boxes of a container without lines of
        // its own are its children too.
        let own_children = || document.with_generated_items(node_id, node.children.clone());
        let children = if let Some(children) = document.anonymous_table_paint_sequence(node_id) {
            sorted(children)
        } else if let Some(entered) = &self.entered
            && entered.len() < node.children.len()
        {
            let mut cache = self.child_orders();
            cache
                .parents
                .entry(node_id)
                .or_insert_with(|| self.index_children(sorted(own_children())))
                .select(entered)
        } else {
            sorted(own_children())
        };
        self.stack.extend(
            children
                .into_iter()
                .rev()
                .map(|key| match document.child_frame(key) {
                    Frame::Paragraph(key)
                        if defers
                            && !paint_rules::generated_box_below_blocks(document, cascade, key)
                            && !paint_rules::generated_box_in_translucent_inline(
                                document, cascade, key,
                            ) =>
                    {
                        Frame::DeferredParagraph(key)
                    }
                    frame => frame,
                }),
        );
    }

    /// The page's cache of child orders, emptied when the cascade changed.
    fn child_orders(&self) -> std::cell::RefMut<'a, super::ChildOrders> {
        let mut cache = self.document.page_projection.child_orders.borrow_mut();
        let generation = self.cascade.element_generation();
        if cache.generation != generation {
            cache.parents.clear();
            cache.paragraphs.clear();
            cache.generation = generation;
        }
        cache
    }

    /// The in-flow blocks inside the inline content of paragraph `root`
    /// that the walk visits on this page, in order. As for the children of
    /// a box, a page whose walk enters fewer nodes than a paragraph with many
    /// blocks has selects them by rank rather than visiting every one.
    fn page_blocks(&self, root: usize) -> Vec<usize> {
        /// Paragraphs with fewer blocks list them all.
        const MANY: usize = 32;
        let Some(entered) = &self.entered else {
            return self.document.paragraph_blocks(self.cascade, root);
        };
        let mut cache = self.child_orders();
        if let Some(order) = cache.paragraphs.get(&root) {
            return order.select(entered);
        }
        let blocks = self.document.paragraph_blocks(self.cascade, root);
        if blocks.len() < MANY {
            return blocks;
        }
        let order = self.index_children(blocks);
        let selected = order.select(entered);
        cache.paragraphs.insert(root, order);
        selected
    }

    fn index_children(&self, children: Vec<usize>) -> super::ChildOrder {
        let mut order = super::ChildOrder::default();
        for (rank, child) in children.into_iter().enumerate() {
            // These frames can affect other siblings before visit checks
            // whether the child has anything on this page.
            // The box of a `::before` or `::after` is no node of the page's
            // listing, which names its element, so it is always visited.
            if paint_rules::closes_deferred_inline_content(self.document, self.cascade, child)
                || self.document.generated_box_origin(child).is_some()
                || paint_rules::defers_to_positioned_layer(
                    self.document,
                    self.cascade,
                    child,
                    &self.paragraphs,
                )
            {
                order.required.push((rank, child));
            } else {
                order.positions.insert(child, rank);
            }
        }
        order
    }
}
