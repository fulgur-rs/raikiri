//! The state that the frames of the paint stack change, and the frames that
//! change nothing else.

use super::frames::{
    DeferralLayer, LayerClose, PaintFrame, VisitFrame, finish_lines_leaving_groups, leave_groups,
    leaves_groups, positioned_frame, set_aside,
};
use super::page_geometry::PageGeometry;
use super::{ImageBrushCache, in_left_group, paint_generated_pseudo_in, traced_text};
use crate::capture::CaptureScene;
use crate::transform::TransformScene;
use anyrender::PaintScene;
use kurbo::{Affine, Rect};
use peniko::Mix;
use raikiri_dom::paint_rules::{self, LeavingParagraphs};
use raikiri_dom::{CompactCounterSnapshots, Document};
use raikiri_style::CascadeResult;
use raikiri_traits::{ImagePixelSource, PageBox, PaintClip, RenderWarning};
use std::collections::{HashMap, HashSet};

/// The fragments of each node under each parent fragment, in layout order.
type FragmentsByParentAndNode = HashMap<(Option<usize>, usize), Vec<usize>>;

/// Index the `fragments` of the layout: for each parent fragment and node,
/// the fragments of the node under it in layout order, the set of nodes
/// that have a fragment, and the set of those that have more than one.
pub(super) fn index_fragments(
    fragments: &[raikiri_dom::LayoutFragment],
) -> (FragmentsByParentAndNode, HashSet<usize>, HashSet<usize>) {
    let mut by_parent_and_node = FragmentsByParentAndNode::new();
    let mut fragmented_nodes = HashSet::new();
    let mut split_nodes = HashSet::new();
    for (fragment_id, fragment) in fragments.iter().enumerate() {
        if !fragmented_nodes.insert(fragment.node_id) {
            split_nodes.insert(fragment.node_id);
        }
        by_parent_and_node
            .entry((fragment.parent, fragment.node_id))
            .or_default()
            .push(fragment_id);
    }
    (by_parent_and_node, fragmented_nodes, split_nodes)
}

/// An overflow clip open around the paint that follows: the block it clips,
/// the clip and the transform it was pushed in, and the depth of the clip
/// scopes, opacity groups and captures right after it opened (see
/// [`PaintWalk::layer_depth`]).
#[derive(Clone, Copy)]
pub(super) struct OpenOverflowClip {
    pub(super) node_id: usize,
    pub(super) clip: PaintClip,
    pub(super) transform: Affine,
    pub(super) depth: (usize, usize, usize),
}

/// Whether a clip was emitted immediately or recorded until its content
/// proves that the scope has paint to retain.
pub(super) enum ClipScope {
    Eager,
    Captured { trace_start: Option<usize> },
}

/// Empty ordinary groups and clips have no effect. Keep every draw and every
/// special composition/filter conservatively, even when it contains no draw.
pub(super) fn scene_has_effects(scene: &anyrender::Scene) -> bool {
    use anyrender::recording::RenderCommand;
    scene.commands.iter().any(|command| match command {
        RenderCommand::PushClipLayer(_) | RenderCommand::PopLayer => false,
        RenderCommand::PushLayer(layer) => {
            layer.blend != peniko::BlendMode::from(Mix::Normal)
                || layer.filter.is_some()
                || layer.backdrop_filter.is_some()
        }
        _ => true,
    })
}

/// The glyph masks that cut the `background-clip: text` layers of boxes, by
/// box. A layer clipped to the text paints with the box's background, below
/// its border and content, but its mask is made of the glyphs the box and
/// its descendants paint later, some after the backgrounds of the blocks
/// that follow (CSS 2.1 Appendix E). So a page with such boxes is walked
/// twice: first to record the masks, then to paint.
pub(super) enum TextClipMasks {
    /// No box clips its background to the text.
    Off,
    /// The masks are being recorded, by a walk whose paint is discarded.
    Record(HashMap<usize, anyrender::Scene>),
    /// The masks an earlier walk of the page recorded.
    Apply(HashMap<usize, anyrender::Scene>),
}

/// The walk of one page: what it paints into and the work that waits for
/// frames further down the stack.
pub(super) struct PaintWalk<'w, S> {
    pub(super) image_cache: &'w ImageBrushCache,
    pub(super) document: &'w Document,
    pub(super) order: paint_rules::DocumentOrder<'w>,
    pub(super) cascade: &'w CascadeResult,
    pub(super) counter_snapshots: &'w CompactCounterSnapshots,
    pub(super) page_box: PageBox,
    /// The page name that `@page` rules are matched against, if any.
    pub(super) active_page_name: Option<Option<&'w str>>,
    pub(super) geometry: PageGeometry,
    /// Where the flow of the page starts on its y axis.
    pub(super) content_origin_y: f32,
    pub(super) root_transform: Affine,
    pub(super) root_id: usize,
    /// The element whose background the canvas takes, if any.
    pub(super) canvas_owner: Option<usize>,
    pub(super) layout_fragments: &'w [raikiri_dom::LayoutFragment],
    pub(super) fragments_by_parent_and_node: FragmentsByParentAndNode,
    pub(super) fragmented_nodes: HashSet<usize>,
    /// The nodes that layout broke into more than one fragment.
    pub(super) split_nodes: HashSet<usize>,
    /// The stacking contexts that isolate an element that blends with
    /// their content (see [`raikiri_dom::paint_rules::blend_isolating_contexts`]).
    pub(super) blend_isolators: HashSet<usize>,
    /// Whether an element of the page has a backdrop filter, so that the
    /// groups that are backdrop roots are marked as such (see
    /// [`crate::backdrop_raster`]).
    pub(super) backdrops: bool,
    /// The outlines of the SVG clip paths that `clip-path: url()` names,
    /// found once per reference.
    pub(super) clip_outlines: super::svg_clip::SvgClipOutlines,
    /// The shapes that the `border-shape` of a block clips its overflow to,
    /// in place of its clip rectangle, by [`overflow_shape_key`].
    pub(super) overflow_shapes: HashMap<OverflowShapeKey, super::compositing::ClipShape>,
    /// The glyph masks of the boxes with `background-clip: text`.
    pub(super) text_clip_masks: TextClipMasks,
    /// The elements whose paint is being recorded for their glyph mask,
    /// innermost last.
    pub(super) text_clip_nodes: Vec<usize>,
    /// The height of the content generated for a node, found once.
    pub(super) generated_flow_heights: HashMap<usize, f32>,
    pub(super) pixel_source: Option<&'w dyn ImagePixelSource>,
    pub(super) custom_highlights: &'w [crate::TextHighlightRange],
    pub(super) warnings: &'w mut Vec<RenderWarning>,
    /// Whether each paragraph's content can leave its lines, found once.
    pub(super) paragraphs: LeavingParagraphs,
    pub(super) scene: &'w mut TransformScene<'w, CaptureScene<'w, S>>,
    pub(super) trace: Option<&'w mut Vec<crate::PaintTraceEvent>>,
    /// Paragraphs whose groups wait for the boxes beside their lines,
    /// innermost last.
    pub(super) held_lines: Vec<crate::ifc_text::HeldLines<'w>>,
    /// Boxes recorded before the lines of their paragraph, which place them:
    /// the paragraph root, the box and its paint.
    pub(super) early_boxes: Vec<(usize, usize, anyrender::Scene)>,
    /// The paint of the inline groups waiting for the end of their layer (see
    /// [`PaintFrame::InlineGroup`]), in page space, by element.
    pub(super) left_groups: HashMap<usize, anyrender::Scene>,
    /// Paragraphs whose text below their blocks was traced before the blocks.
    pub(super) traced_below: HashSet<usize>,
    /// Text owners whose lines paint on this page, shared by the paragraph's
    /// ordinary, negative and deferred inline trace steps.
    pub(super) trace_text_owners: HashMap<usize, HashSet<usize>>,
    /// Each open layer collects the content that waits for its end. The
    /// outermost layer closes after the whole body.
    pub(super) deferral_scopes: Vec<DeferralLayer<'w>>,
    pub(super) stack: Vec<PaintFrame<'w>>,
    pub(super) clip_scopes: Vec<ClipScope>,
    /// The overflow clips open around the paint that follows, innermost
    /// last.
    pub(super) open_overflow_clips: Vec<OpenOverflowClip>,
    /// How many opacity groups are open.
    pub(super) open_opacities: usize,
    pub(super) negative_levels: paint_rules::NegativeLevels,
    pub(super) negative_contexts: Vec<super::negative_levels::Context>,
    pub(super) negative_boxes: Vec<super::negative_levels::BoxCapture>,
    pub(super) inline_boxes: Vec<super::negative_levels::InlineBoxScope>,
    pub(super) inline_traces: HashMap<usize, super::negative_levels::InlineTrace>,
    pub(super) trace_clips: Vec<crate::PaintTraceEvent>,
}

/// What tells apart the overflow clips of the fragments of a block: its
/// node id and the bits of its clip rectangle.
pub(super) type OverflowShapeKey = (usize, [u32; 4]);

/// The key of the overflow clip `clip` of a fragment of block `node_id`.
pub(super) fn overflow_shape_key(node_id: usize, clip: PaintClip) -> OverflowShapeKey {
    let rect = clip.rect;
    (
        node_id,
        [rect.x, rect.y, rect.width, rect.height].map(f32::to_bits),
    )
}

impl<'w, S: PaintScene> PaintWalk<'w, S> {
    /// Carry out `frame`, and give it back if it is the visit of a node, which
    /// the walk goes on with.
    pub(super) fn step(&mut self, frame: PaintFrame<'w>) -> Option<VisitFrame> {
        match frame {
            PaintFrame::EndNegative => self.end_negative_box(),
            PaintFrame::EndNegativeContext(id) => self.end_negative_context(id),
            PaintFrame::Visit(visit) => return Some(visit),
            PaintFrame::AnonymousParagraph(paragraph) => self.anonymous_paragraph(paragraph),
            PaintFrame::Lines(lines) => self.lines(lines),
            PaintFrame::RestoreTransform(transform) => self.scene.transform = transform,
            PaintFrame::EndDeferral => self.end_deferral(),
            PaintFrame::PushClip {
                node_id,
                clip,
                transform,
            } => self.push_clip(node_id, clip, transform),
            PaintFrame::BeginBox {
                root,
                node_id,
                early,
            } => self.begin_box(root, node_id, early),
            PaintFrame::EndBox {
                root,
                node_id,
                early,
            } => self.end_box(root, node_id, early),
            PaintFrame::TraceBelowBlocks { root } => self.trace_below_blocks(root),
            PaintFrame::FinishLines { root } => self.finish_lines(root),
            PaintFrame::InlineGroup { root, node_id } => self.inline_group(root, node_id),
            PaintFrame::PopClip => self.pop_clip(),
            PaintFrame::PushOpacity { node_id, alpha } => self.push_opacity(node_id, alpha),
            PaintFrame::PopOpacity => self.pop_opacity(),
            PaintFrame::ApplyMask { mask, transform } => self.apply_mask(mask, transform),
            PaintFrame::EndTextClip => self.end_text_clip(),
            PaintFrame::PaintAfter {
                node_id,
                x,
                y,
                width,
                height,
                before_advance,
                content_advance,
                clip,
            } => {
                let _ = paint_generated_pseudo_in(
                    self.scene,
                    self.document,
                    self.cascade,
                    node_id,
                    raikiri_style::PseudoElem::After,
                    x + before_advance + content_advance,
                    y,
                    (width - before_advance).max(0.0),
                    height,
                    self.counter_snapshots,
                    clip,
                );
            }
        }
        None
    }

    /// Carry out the frames on the stack until none is left, visiting the
    /// nodes among them.
    pub(super) fn run(&mut self) {
        while let Some(frame) = self.stack.pop() {
            let Some(frame) = set_aside(
                frame,
                self.document,
                &mut self.order,
                self.cascade,
                &self.paragraphs,
                &mut self.deferral_scopes,
                &mut self.stack,
            ) else {
                continue;
            };
            let Some(visit) = self.step(frame) else {
                continue;
            };
            self.visit(visit);
        }
    }

    /// Close the innermost layer of deferred content: paint what it deferred,
    /// then drop it.
    fn end_deferral(&mut self) {
        let (document, cascade) = (self.document, self.cascade);
        // Keep the layer open while its content paints, so a box
        // among it that closes deferred content flushes into it.
        let replay = self
            .deferral_scopes
            .last_mut()
            .map(|layer| match layer.close {
                LayerClose::Merge { .. } => Vec::new(),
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
                        .next(PaintFrame::PopClip)
                }
                LayerClose::Hoist => Vec::new(),
            })
            .unwrap_or_default();
        if !replay.is_empty() {
            self.stack.push(PaintFrame::EndDeferral);
            self.stack.extend(replay.into_iter().rev());
            return;
        }
        let closed = self.deferral_scopes.pop();
        if let (Some(layer), Some(outer)) = (closed, self.deferral_scopes.last_mut()) {
            match layer.close {
                LayerClose::Paint => {}
                LayerClose::Merge {
                    node_id,
                    clip,
                    transform,
                } => {
                    let mut pending = layer.pending;
                    if layer.after
                        && !pending.is_empty()
                        && matches!(self.stack.last(), Some(PaintFrame::PaintAfter { .. }))
                    {
                        pending.extend(self.stack.pop());
                    }
                    if !pending.is_empty() {
                        outer.pending.push(PaintFrame::PushClip {
                            node_id,
                            clip,
                            transform,
                        });
                        outer.pending.extend(pending);
                        outer.pending.push(PaintFrame::PopClip);
                    }
                    // The clip does not cut a box whose containing block is
                    // outside the block.
                    outer.positioned.extend(paint_rules::clip_contained_frames(
                        document,
                        cascade,
                        node_id,
                        layer.positioned,
                        positioned_frame,
                        || PaintFrame::PushClip {
                            node_id,
                            clip,
                            transform,
                        },
                        || PaintFrame::PopClip,
                    ));
                }
                // A box the enclosing layer paints at its end hands on
                // its boxes to wait with the boxes still to paint.
                LayerClose::Hoist if outer.queue.is_some() => {
                    if let Some(queue) = &mut outer.queue {
                        queue.hand_on(document, cascade, layer.positioned, positioned_frame);
                    }
                }
                LayerClose::Hoist => outer.positioned.extend(layer.positioned),
            }
        }
    }

    /// Reopen the overflow clip of a block, in the transform the block was
    /// painted in.
    fn push_clip(&mut self, node_id: usize, clip: PaintClip, transform: Affine) {
        self.begin_clip_scope(true);
        let saved_transform = self.scene.transform;
        self.scene.transform = transform;
        let rect = super::border_shape::push_shaped_overflow_clip(
            self.scene,
            self.overflow_shapes.get(&overflow_shape_key(node_id, clip)),
            clip,
            &self.page_box,
        );
        self.scene.transform = saved_transform;
        self.opened_overflow_clip(node_id, clip, transform);
        if let Some(t) = self.trace.as_deref_mut() {
            let event = crate::PaintTraceEvent::PushOverflowClip(
                node_id,
                [rect.x0, rect.y0, rect.x1, rect.y1],
            );
            t.push(event.clone());
            self.trace_clips.push(event);
        }
    }

    /// Start recording the paint of box `node_id`, laid out beside the lines
    /// of paragraph `root`.
    fn begin_box(&mut self, root: usize, node_id: usize, early: bool) {
        let (document, cascade) = (self.document, self.cascade);
        // A box that closes deferred inline content paints it before
        // the recording starts, as its visit would.
        if self
            .deferral_scopes
            .last()
            .is_some_and(|layer| !layer.pending.is_empty())
            && paint_rules::closes_deferred_inline_content(document, cascade, node_id)
        {
            let pending = self
                .deferral_scopes
                .last_mut()
                .map(|layer| std::mem::take(&mut layer.pending))
                .unwrap_or_default();
            self.stack.push(PaintFrame::BeginBox {
                root,
                node_id,
                early,
            });
            self.stack.extend(pending.into_iter().rev());
            return;
        }
        // The trace records the box inside the opacities of the
        // inline elements around it, as it does for boxes beside
        // lines that are not held.
        let trace_start = self.trace.as_deref().map_or(0, Vec::len);
        if let Some(t) = self.trace.as_deref_mut() {
            t.extend(
                crate::ifc_text::enclosing_inline_opacities(
                    crate::ifc_text::Paragraph {
                        document,
                        cascade,
                        root_id: root,
                    },
                    node_id,
                )
                .into_iter()
                .map(|(id, alpha)| crate::PaintTraceEvent::PushOpacity(id, alpha)),
            );
        }
        if early
            || self
                .held_lines
                .last()
                .is_some_and(|lines| lines.root_id() == root)
        {
            self.start_inline_box(root, node_id, trace_start);
            self.scene.scene.begin_capture();
        }
    }

    /// Place the recorded paint of box `node_id` in the held lines of `root`.
    fn end_box(&mut self, root: usize, node_id: usize, early: bool) {
        if let Some(t) = self.trace.as_deref_mut() {
            let opacities = crate::ifc_text::enclosing_inline_opacities(
                crate::ifc_text::Paragraph {
                    document: self.document,
                    cascade: self.cascade,
                    root_id: root,
                },
                node_id,
            );
            t.extend(opacities.iter().map(|_| crate::PaintTraceEvent::PopOpacity));
        }
        if early {
            self.early_boxes
                .push((root, node_id, self.scene.scene.end_capture()));
            self.inline_boxes.pop();
        } else if let Some(lines) = self
            .held_lines
            .last_mut()
            .filter(|lines| lines.root_id() == root)
        {
            lines.place_box(node_id, self.scene.scene.end_capture());
            self.inline_boxes.pop();
        }
    }

    /// Trace the text of paragraph `root` positioned below its blocks, which
    /// its held lines paint below the blocks placed in them.
    fn trace_below_blocks(&mut self, root: usize) {
        if let Some(t) = self.trace.as_deref_mut() {
            self.traced_below.insert(root);
            if traced_text(
                self.document,
                self.cascade,
                root,
                self.trace_text_owners.get(&root),
                |negative| negative,
                |owner| {
                    !self
                        .negative_levels
                        .text_leaves(self.document, self.cascade, root, owner)
                },
            ) {
                t.push(crate::PaintTraceEvent::Text(root));
            }
        }
    }

    /// Composite the held lines of `root` and the boxes placed in them.
    fn finish_lines(&mut self, root: usize) {
        self.finish_inline_negative_trace(root);
        if self
            .held_lines
            .last()
            .is_some_and(|lines| lines.root_id() == root)
            && let Some(lines) = self.held_lines.pop()
        {
            let saved_transform = self.scene.transform;
            self.scene.transform = lines.paint_transform();
            if leaves_groups(&self.deferral_scopes) || !self.negative_levels.is_empty() {
                let left = finish_lines_leaving_groups(
                    self.scene,
                    lines,
                    leaves_groups(&self.deferral_scopes),
                    &self.negative_levels,
                );
                leave_groups(
                    &mut self.order,
                    &mut self.deferral_scopes,
                    &mut self.left_groups,
                    root,
                    left,
                    None,
                );
            } else {
                lines.finish(self.scene);
            }
            self.scene.transform = saved_transform;
        }
    }

    /// Paint the group of positioned inline element `node_id`, which its
    /// paragraph's lines left to the end of the layer.
    fn inline_group(&mut self, root: usize, node_id: usize) {
        self.begin_negative_box(node_id);
        let (document, cascade) = (self.document, self.cascade);
        // The text of one paragraph painted at once is one step, even
        // when it spans several groups.
        if let Some(t) = self.trace.as_deref_mut()
            && t.last() != Some(&crate::PaintTraceEvent::Text(root))
            && traced_text(
                document,
                cascade,
                root,
                self.trace_text_owners.get(&root),
                |_| true,
                |owner| {
                    in_left_group(document, cascade, root, owner, Some(node_id))
                        || (self
                            .negative_levels
                            .leaves_inline_group(document, cascade, root, node_id)
                            && (owner == node_id
                                || document
                                    .inclusive_ancestors(
                                        raikiri_dom::generated_content::generated_origin(owner)
                                            .map_or(owner, |(element, _)| element),
                                    )
                                    .any(|id| id == node_id)))
                },
            )
        {
            t.push(crate::PaintTraceEvent::Text(root));
        }
        let content = self.left_groups.remove(&node_id).unwrap_or_default();
        self.scene.scene.append_scene(content, Affine::IDENTITY);
    }

    /// Begin recording only scopes whose originating box does not paint here,
    /// or which reopen around deferred content that may have no lines here.
    pub(super) fn begin_clip_scope(&mut self, discard_if_empty: bool) {
        let scope = if discard_if_empty {
            self.scene.scene.begin_capture();
            ClipScope::Captured {
                trace_start: self.trace.as_deref().map(Vec::len),
            }
        } else {
            ClipScope::Eager
        };
        self.clip_scopes.push(scope);
    }

    /// The depth of the clip scopes, opacity groups and captures open now.
    /// A clip opened at the current depth is the innermost layer.
    fn layer_depth(&self) -> (usize, usize, usize) {
        (
            self.clip_scopes.len(),
            self.open_opacities,
            self.scene.scene.capture_depth(),
        )
    }

    /// Note that the overflow clip of block `node_id` opened, pushed in
    /// `transform`.
    pub(super) fn opened_overflow_clip(
        &mut self,
        node_id: usize,
        clip: PaintClip,
        transform: Affine,
    ) {
        let depth = self.layer_depth();
        self.open_overflow_clips.push(OpenOverflowClip {
            node_id,
            clip,
            transform,
            depth,
        });
    }

    /// Close the overflow clips that are open innermost around the box of
    /// `visit` and do not cut it, and push the frames that visit it and then
    /// reopen them. Return whether it closed any.
    ///
    /// An overflow clip does not cut a box whose containing block is outside
    /// the block that clips (CSS 2.1 §11.1.1). Such a box painted in place,
    /// as in the columns of a multi-column container, would otherwise paint
    /// inside the clip.
    pub(super) fn leave_escaped_clips(&mut self, visit: &VisitFrame) -> bool {
        let mut left = Vec::new();
        while let Some(&open) = self.open_overflow_clips.last()
            && open.depth == self.layer_depth()
            && paint_rules::escapes_overflow_clip(
                self.document,
                self.cascade,
                open.node_id,
                visit.node_id,
            )
        {
            self.pop_clip();
            left.push(open);
        }
        if left.is_empty() {
            return false;
        }
        self.stack
            .extend(left.into_iter().map(|open| PaintFrame::PushClip {
                node_id: open.node_id,
                clip: open.clip,
                transform: open.transform,
            }));
        self.stack.push(PaintFrame::Visit(visit.clone()));
        true
    }

    fn pop_clip(&mut self) {
        if let Some(t) = self.trace.as_deref_mut() {
            t.push(crate::PaintTraceEvent::PopClip);
            self.trace_clips.pop();
        }
        self.scene.pop_layer();
        let scope = self
            .clip_scopes
            .pop()
            .expect("every paint clip has a scope");
        while self
            .open_overflow_clips
            .last()
            .is_some_and(|open| open.depth.0 > self.clip_scopes.len())
        {
            self.open_overflow_clips.pop();
        }
        if let ClipScope::Captured { trace_start } = scope {
            let captured = self.scene.scene.end_capture();
            let traced_paint =
                trace_start
                    .zip(self.trace.as_deref())
                    .is_some_and(|(start, trace)| {
                        trace[start..].iter().any(|event| {
                            matches!(
                                event,
                                crate::PaintTraceEvent::Box(_)
                                    | crate::PaintTraceEvent::Replaced(_)
                                    | crate::PaintTraceEvent::Text(_)
                            )
                        })
                    });
            if traced_paint || scene_has_effects(&captured) {
                // The recorded transforms are already in scene coordinates.
                self.scene.scene.append_scene(captured, Affine::IDENTITY);
            } else if let Some((start, trace)) = trace_start.zip(self.trace.as_deref_mut()) {
                trace.truncate(start);
            }
        }
    }

    /// Open the opacity group of a translucent inline element around a box
    /// laid out beside its paragraph's lines.
    fn push_opacity(&mut self, node_id: usize, alpha: f32) {
        self.open_opacities += 1;
        if let Some(t) = self.trace.as_deref_mut() {
            t.push(crate::PaintTraceEvent::PushOpacity(node_id, alpha));
        }
        self.scene.scene.push_layer(
            Mix::Normal,
            alpha,
            Affine::IDENTITY,
            &Rect::new(
                0.0,
                0.0,
                f64::from(self.page_box.width.max(0.0)),
                f64::from(self.page_box.height.max(0.0)),
            ),
            None,
            None,
        );
    }

    fn pop_opacity(&mut self) {
        self.open_opacities = self.open_opacities.saturating_sub(1);
        if let Some(t) = self.trace.as_deref_mut() {
            t.push(crate::PaintTraceEvent::PopOpacity);
        }
        self.scene.pop_layer();
    }
}
