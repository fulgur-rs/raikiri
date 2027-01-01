//! What an element hands to its children: the origin they are placed from,
//! the offsets that generated text gives them, and the frames that paint
//! them and the lines of its own paragraph.

use super::element_box::ElementBox;
use super::frames::{AnonymousParagraphFrame, LayerClose, LinesFrame, PaintFrame, VisitFrame};
use super::paint_walk::PaintWalk;
use super::{
    box_intersects_page, first_text_descendant, fixed_background_viewport, generated_flow_height,
    generated_pseudo_text_advance, generated_pseudo_text_height, ifc_paint_extent,
};
use crate::text;
use anyrender::PaintScene;
use kurbo::Affine;
use raikiri_dom::Node;
use raikiri_style::property::{
    ColumnCountValue, DisplayValue, PositionValue, WillChange, ZIndexValue,
};
use raikiri_traits::NodeKind;

/// Where the children of an element are placed from, and what they inherit
/// of its visit.
pub(super) struct ChildOrigin<'a> {
    pub(super) parent_x: f32,
    pub(super) parent_y: f32,
    pub(super) font_size: f32,
    pub(super) shift_y: f32,
    pub(super) transform_x: f32,
    pub(super) transform_y: f32,
    /// How far the relative offsets that paint applies to the element and
    /// its ancestors move `parent_y` from where layout placed it.
    pub(super) paint_offset_y: f32,
    pub(super) inside_fixed: bool,
    pub(super) inside_fixed_containing_block: bool,
    pub(super) fragment_id: Option<usize>,
    pub(super) fragment_origin_x: f32,
    pub(super) fragment_origin_y: f32,
    pub(super) fragmentainer: Option<usize>,
    pub(super) decorations: &'a text::DecorationContext,
}

impl<'a> ChildOrigin<'a> {
    /// Where the children of `element`, visited as `visit`, are placed from.
    /// `decorations` is what they inherit of the text decorations.
    pub(super) fn new(
        element: &ElementBox<'_>,
        visit: &VisitFrame,
        decorations: &'a text::DecorationContext,
    ) -> Self {
        // Relative insets are already present in `layout.location`
        // except where the placement of the box applies them by hand, as
        // `pos_dx` and `pos_dy`.
        let parent_x = element.abs_x + element.pos_dx + element.fixed_dx;
        let parent_y = element.abs_y + element.pos_dy + element.fixed_dy;
        let paint_offset_y = visit.paint_offset_y + element.pos_dy + element.fixed_dy;
        // The descendants of a box that is placed in a column are
        // placed from the origin of its fragment, which stands where
        // layout left it. The offset that paint adds to the box moves
        // them as well, as it does the descendants that follow the
        // parent chain.
        let (fragment_origin_x, fragment_origin_y) = if element.placed_in_column {
            (
                visit.fragment_origin_x + element.pos_dx,
                visit.fragment_origin_y + element.pos_dy,
            )
        } else {
            (visit.fragment_origin_x, visit.fragment_origin_y)
        };
        Self {
            parent_x,
            parent_y,
            font_size: element.cv.font_size.px(),
            shift_y: element.child_shift_y,
            transform_x: element.child_transform_x,
            transform_y: element.child_transform_y,
            paint_offset_y,
            // A paragraph inside a fixed box, or a fixed box that is a
            // paragraph itself, repeats on every page and is not clipped
            // like flowed text.
            inside_fixed: visit.inside_fixed || element.fixed_in_viewport,
            inside_fixed_containing_block: visit.inside_fixed_containing_block
                || element.establishes_fixed_containing_block,
            fragment_id: visit.fragment_id,
            fragment_origin_x,
            fragment_origin_y,
            fragmentainer: visit.fragmentainer,
            decorations,
        }
    }
}

/// How the children of an element take part in the paint of its layer.
pub(super) struct ChildPlan {
    /// The `fragment_clip_height` of the visit of the element.
    pub(super) fragment_clip_height: Option<f32>,
    /// The height the columns of the element, or of the container it sits
    /// in as a `display: contents` element, clip its children to.
    pub(super) multicol_clip_height: Option<f32>,
    /// How far the generated text before the element pushes its direct text
    /// along the line.
    pub(super) before_advance: f32,
    /// Whether the inline content of the element waits for the end of its
    /// layer.
    pub(super) defers: bool,
    /// Whether the lines of the element are held for the boxes beside them.
    pub(super) hold_lines: bool,
    /// Whether the paragraph of the element has content positioned below its
    /// blocks.
    pub(super) negative_content: bool,
    /// How the layer of the element ends when it merges its inline content
    /// into the enclosing layer, inside its overflow clip.
    pub(super) merge: Option<LayerClose>,
    /// Whether the frame of the `::after` content of the element was pushed.
    pub(super) after_pushed: bool,
}

/// The frames that paint the children of an element, each list last child
/// first: the children in place, those below the lines of the paragraph,
/// and the blocks the paragraph paints before its lines.
pub(super) struct ChildFrames<'w> {
    pub(super) children: Vec<PaintFrame<'w>>,
    pub(super) below_lines: Vec<PaintFrame<'w>>,
    pub(super) blocks: Vec<PaintFrame<'w>>,
    /// Floats beside the paragraph's lines, which paint after its in-flow
    /// blocks and before its lines.
    pub(super) floats: Vec<PaintFrame<'w>>,
}

/// How far the generated inline text before each child pushes it along the
/// line, as `(child, offset)` pairs, from the `(child, is_text, advance)`
/// triples of the children in source order.
///
/// A child that carries generated text starts where the ones before it end.
/// Each text child between two such children adds one collapsed space to the
/// line.
fn inline_flow_offsets(
    child_generated_advances: &[(usize, bool, f32)],
    collapsed_space: f32,
) -> Vec<(usize, f32)> {
    let mut flow_advance = 0.0;
    let mut saw_generated_inline = false;
    let mut offsets = Vec::new();
    for (index, (child, is_text, advance)) in child_generated_advances.iter().enumerate() {
        if *is_text {
            let has_following_generated_inline = child_generated_advances
                .iter()
                .skip(index + 1)
                .any(|(_, _, following)| *following > 0.0);
            if saw_generated_inline && has_following_generated_inline {
                flow_advance += collapsed_space;
            }
        } else if *advance > 0.0 {
            offsets.push((*child, flow_advance));
            flow_advance += *advance;
            saw_generated_inline = true;
        }
    }
    offsets
}

/// The shifts that generated text puts on the children of an element, as
/// `(child, shift)` pairs sorted by child, so each child finds its own shift
/// without walking its siblings'. Only [`PaintWalk::generated_offsets`]
/// builds them, which keeps them sorted.
pub(super) struct GeneratedOffsets {
    /// How far the generated text before a child pushes it along the line.
    inline: Vec<(usize, f32)>,
    /// How far the generated text above a child pushes it down.
    vertical: Vec<(usize, f32)>,
}

impl<'w, S: PaintScene> PaintWalk<'w, S> {
    /// The shifts that the generated text of `children` puts on them: the
    /// inline offsets of the children that carry generated text, and the
    /// vertical offsets of the children of a block container.
    pub(super) fn generated_offsets(
        &mut self,
        element: &ElementBox<'w>,
        children: &[usize],
    ) -> GeneratedOffsets {
        GeneratedOffsets {
            inline: by_child(self.inline_generated_offsets(element, children)),
            vertical: by_child(self.vertical_generated_offsets(element, children)),
        }
    }

    /// How far the generated text before each of `children` pushes it along
    /// the line, as `(child, offset)` pairs; empty when no child carries
    /// generated text.
    fn inline_generated_offsets(
        &self,
        element: &ElementBox<'w>,
        children: &[usize],
    ) -> Vec<(usize, f32)> {
        let child_generated_advances = self.child_generated_advances(children);
        if child_generated_advances
            .iter()
            .any(|(_, _, advance)| *advance > 0.0)
        {
            let family = element
                .cv
                .font_family
                .first()
                .cloned()
                .unwrap_or_else(|| raikiri_style::FontFamilyName::generic("serif"));
            let collapsed_space = text::measure_margin_text_advance(
                self.document,
                " ",
                element.cv.font_size.px(),
                std::slice::from_ref(&family),
            );
            inline_flow_offsets(&child_generated_advances, collapsed_space)
        } else {
            Vec::new()
        }
    }

    /// For each of `children`, whether it is a text node and how far the
    /// generated text of its `::before` and `::after` advances along the line.
    ///
    /// The current Taffy bridge treats inline children as zero-sized block
    /// items. Keep that layout authority, but provide the measured paint-time
    /// inline advance for generated pseudo text so a sequence such as
    /// `span::before { content: counter(c) }` remains in source order. This is
    /// deliberately limited to siblings that actually carry generated content;
    /// ordinary inline layout remains unchanged until a full IFC lands.
    fn child_generated_advances(&self, children: &[usize]) -> Vec<(usize, bool, f32)> {
        let (document, cascade, counter_snapshots) =
            (self.document, self.cascade, self.counter_snapshots);
        children
            .iter()
            .map(|&child| {
                let is_text = document
                    .get_node(child)
                    .is_some_and(|child_node| child_node.kind() == NodeKind::Text);
                let advance = if !is_text
                    && cascade
                        .computed
                        .get(child)
                        .is_some_and(|child_cv| child_cv.display.is_inline_flow())
                {
                    generated_pseudo_text_advance(
                        document,
                        cascade,
                        child,
                        raikiri_style::PseudoElem::Before,
                        counter_snapshots,
                    ) + generated_pseudo_text_advance(
                        document,
                        cascade,
                        child,
                        raikiri_style::PseudoElem::After,
                        counter_snapshots,
                    )
                } else {
                    0.0
                };
                (child, is_text, advance)
            })
            .collect()
    }

    /// How far the generated text above each of `children` pushes it down, as
    /// `(child, offset)` pairs; empty unless `element` is a block container.
    fn vertical_generated_offsets(
        &mut self,
        element: &ElementBox<'w>,
        children: &[usize],
    ) -> Vec<(usize, f32)> {
        let (document, cascade, counter_snapshots) =
            (self.document, self.cascade, self.counter_snapshots);
        let (cv, node_id) = (element.cv, element.node_id);
        if cv.display.is_inline_flow() {
            return Vec::new();
        }
        let mut flow_extra = generated_pseudo_text_height(
            document,
            cascade,
            node_id,
            raikiri_style::PseudoElem::Before,
            counter_snapshots,
        );
        let mut offsets = Vec::new();
        for &child in children {
            offsets.push((child, flow_extra));
            if let Some(child_node) = document.get_node(child) {
                let child_cv = &cascade.computed[child];
                let child_is_normal_flow = matches!(
                    child_cv.position,
                    PositionValue::Static | PositionValue::Relative | PositionValue::Sticky
                );
                if child_node.kind() != NodeKind::Text
                    && !child_cv.display.is_inline_flow()
                    && child_is_normal_flow
                {
                    let required_height = generated_flow_height(
                        document,
                        cascade,
                        child,
                        counter_snapshots,
                        &mut self.generated_flow_heights,
                    );
                    flow_extra += (required_height - child_node.layout().size.height).max(0.0);
                }
            }
        }
        offsets
    }

    /// The frame that draws the lines of the paragraph that `element` is,
    /// when they paint on this page.
    pub(super) fn paragraph_lines(
        &self,
        element: &ElementBox<'w>,
        origin: &ChildOrigin<'_>,
        children: &[usize],
        paint_transform: Affine,
    ) -> Option<LinesFrame> {
        let ElementBox {
            node,
            node_id,
            layout,
            abs_y,
            ..
        } = *element;
        let (document, cascade) = (self.document, self.cascade);
        let geometry = self.geometry;
        // A paragraph inside a fixed box, or a fixed box that is a
        // paragraph itself, repeats on every page and is not clipped
        // like flowed text, as the text branch below does.
        let ifc_inside_fixed = origin.inside_fixed;
        // The page a text node belongs to is looked up on the text node
        // itself; the block's own page value can differ (an absolutely
        // positioned box named for a page), so ask as the first text
        // child would.
        let ifc_page_probe = if node.is_ifc_root() {
            first_text_descendant(document, node_id).unwrap_or(node_id)
        } else {
            node_id
        };
        if node.is_ifc_root()
            && raikiri_dom::paint_rules::named_page_matches(
                document,
                cascade,
                ifc_page_probe,
                self.active_page_name,
            )
            && (ifc_inside_fixed
                || box_intersects_page(
                    abs_y,
                    ifc_paint_extent(node, &layout),
                    geometry.page_top,
                    geometry.page_bottom,
                ))
        {
            // The block's own background and border were painted
            // above; its lines are drawn at the content-box origin,
            // where a child text node would have been placed. That
            // origin comes from the taffy layout's border and padding
            // (the text child's `location`), not from
            // `used_padding_for_paint`, which places the element's own
            // generated content.
            let content_x = origin.parent_x
                + geometry.page_offset_x
                + origin.transform_x
                + layout.border.left
                + layout.padding.left;
            let content_y = origin.parent_y
                + geometry.page_offset_y
                + origin.transform_y
                + layout.border.top
                + layout.padding.top;
            Some(LinesFrame {
                node_id,
                x: content_x,
                y: content_y,
                shift_y: origin.shift_y,
                translation_y: origin.transform_y + origin.paint_offset_y,
                decorations: origin.decorations.clone(),
                fragmentainer: origin.fragmentainer,
                inside_fixed: ifc_inside_fixed,
                paint_transform,
                fixed_viewport: fixed_background_viewport(
                    geometry.page_area,
                    self.root_transform,
                    origin.inside_fixed_containing_block,
                ),
                // Lines clipped to the page content box hold no
                // boxes, which that clip does not cover.
                hold: !children.is_empty()
                    && node.ifc_lines().is_some()
                    && geometry
                        .text_page_clip(cascade, self.page_box, ifc_inside_fixed)
                        .is_none(),
                boxes_in_groups: children.iter().any(|&child| {
                    !crate::ifc_text::enclosing_inline_opacities(
                        crate::ifc_text::Paragraph {
                            document,
                            cascade,
                            root_id: node_id,
                        },
                        child,
                    )
                    .is_empty()
                }),
            })
        } else {
            None
        }
    }

    /// How the children of `element`, visited as `visit`, take part in the
    /// paint of its layer. `overflow_clip_pushed` is the clip that
    /// [`PaintWalk::open_clips`] opened for the element and the transform it
    /// was pushed in, `hold_lines` whether the lines of the element are held
    /// for the boxes beside them, `before_advance` how far the generated text
    /// before it pushes its direct text, and `after_pushed` whether the frame
    /// of its `::after` content was pushed.
    pub(super) fn child_plan(
        &self,
        element: &ElementBox<'w>,
        visit: &VisitFrame,
        overflow_clip_pushed: Option<(raikiri_traits::PaintClip, Affine)>,
        hold_lines: bool,
        before_advance: f32,
        after_pushed: bool,
    ) -> ChildPlan {
        let (document, cascade) = (self.document, self.cascade);
        let (node, node_id) = (element.node, element.node_id);
        let own_multicol_clip_height = multicol_clip_height(element, visit.column_clip_height);
        // A plain block in a block container leaves its inline
        // content to the end of the layer (CSS 2.1 Appendix E): its
        // lines and the boxes laid out beside them paint after the
        // backgrounds of the blocks that follow it.
        let defers_here = !element.multicol_clip_pushed
            && !element.fragmentainer_clip_pushed
            && visit.fragmentainer.is_none()
            && !visit.is_fragment_visit
            && !element.fixed_in_viewport;
        // While the glyph masks are recorded, a box with `background-clip:
        // text` paints the content its mask is made of inside its own
        // subtree. The order of that walk's paint does not matter, as it is
        // discarded.
        let text_clip = self.records_text_clip_mask(element);
        let defers = defers_here
            && !text_clip
            && !self.negative_levels.holds(node_id)
            && overflow_clip_pushed.is_none()
            && raikiri_dom::paint_rules::defers_inline_content(document, cascade, node_id);
        // A plain block that clips collects its inline content, and a
        // flex or grid container that clips the items with a stack
        // level, in a layer of its own, which it hands to the
        // enclosing layer inside its clip.
        let merge = overflow_clip_pushed
            .filter(|_| {
                defers_here
                    && !text_clip
                    && !self.negative_levels.holds(node_id)
                    && self
                        .deferral_scopes
                        .last()
                        .is_some_and(|layer| layer.allowed)
                    && raikiri_dom::paint_rules::merges_clipped_layer(document, cascade, node_id)
            })
            .map(|(clip, transform)| LayerClose::Merge {
                node_id,
                clip,
                transform,
            });
        // With content positioned below the blocks, the lines place
        // the blocks between that content and the rest.
        let negative_content = node.is_ifc_root()
            && self.image_cache.paragraphs().holds_negative_stack_level(
                document,
                cascade,
                node_id,
                visit.fragmentainer.is_some(),
            );
        ChildPlan {
            fragment_clip_height: visit.fragment_clip_height,
            multicol_clip_height: own_multicol_clip_height,
            before_advance,
            defers,
            hold_lines,
            negative_content,
            merge,
            after_pushed,
        }
    }

    /// The frames that paint `children`, the children of `element`.
    pub(super) fn child_frames(
        &self,
        element: &ElementBox<'w>,
        origin: &ChildOrigin<'_>,
        children: Vec<usize>,
        offsets: &GeneratedOffsets,
        plan: &ChildPlan,
    ) -> ChildFrames<'w> {
        let (document, cascade) = (self.document, self.cascade);
        let (node, node_id) = (element.node, element.node_id);
        // Frames of the children, last child first.
        let mut child_frames = Vec::new();
        let mut below_lines_frames = Vec::new();
        // Floats beside the paragraph's lines, which paint above its blocks
        // and the boxes with a negative stack level and below the lines
        // (CSS 2.1 Appendix E steps 4, 5 and 7): a shape can let the lines
        // over a float.
        let mut float_frames = Vec::new();
        // In-flow blocks inside the paragraph's inline content, whose
        // backgrounds paint before its lines.
        let mut block_frames = Vec::new();
        let blocks_first = node.is_ifc_root() && !children.is_empty();
        for child in children.into_iter().rev() {
            // The box of an `inline-block` `::before` or `::after` sits on
            // the lines as any atomic inline does, so it paints inside the
            // opacities of the inline elements around it.
            let cell = document.anonymous_table_cell(child);
            // A `text-overflow` ellipsis removed it from its line.
            if cell.is_some_and(Node::is_hidden_by_text_overflow) {
                continue;
            }
            if let Some(cell) = cell
                && document.generated_atomic_id(child).is_none()
            {
                // A fixed box at its static position is drawn from the page
                // that holds that position on, not on the pages before it
                // (Chromium).
                if document
                    .viewport_fixed_generated_values(cascade, child)
                    .is_some()
                    && document
                        .fixed_static_page_origin(child)
                        .is_some_and(|origin| origin > self.geometry.fixed_origin_y + 0.001)
                {
                    continue;
                }
                // The box of a `::before` or `::after` of an inline element
                // paints inside the stacking contexts of that element and
                // the inline elements around it, translucent ones or ones
                // with a stack level, in place. Beside held lines the box
                // joins the element's group, which composites it with the
                // rest of the element's paint; beside other lines it paints
                // inside the elements' opacities.
                let paragraph = crate::ifc_text::Paragraph {
                    document,
                    cascade,
                    root_id: node_id,
                };
                let (inline_opacities, in_place) = if node.is_ifc_root() {
                    (
                        crate::ifc_text::enclosing_inline_opacities(paragraph, child),
                        crate::ifc_text::box_in_inline_group(paragraph, child),
                    )
                } else {
                    (Vec::new(), false)
                };
                // A box with a negative stack level paints in its place,
                // below the in-flow blocks it sorts before and below the
                // paragraph's lines (CSS 2.1 Appendix E steps 3 and 7).
                let below =
                    raikiri_dom::paint_rules::generated_box_below_blocks(document, cascade, child);
                let frames = if below && node.is_ifc_root() {
                    &mut below_lines_frames
                } else {
                    &mut child_frames
                };
                let captured = in_place && plan.hold_lines;
                let wrapped = if captured {
                    &[][..]
                } else {
                    &inline_opacities[..]
                };
                if captured {
                    frames.push(PaintFrame::EndBox {
                        root: node_id,
                        node_id: child,
                        early: below,
                    });
                }
                frames.extend(wrapped.iter().map(|_| PaintFrame::PopOpacity));
                let positioned = !in_place
                    && raikiri_dom::paint_rules::defers_generated_box(document, cascade, child);
                let defers = plan.defers && !in_place && !below;
                frames.push(
                    self.anonymous_cell_frame(node_id, child, cell, origin, defers, positioned),
                );
                frames.extend(
                    wrapped
                        .iter()
                        .rev()
                        .map(|&(node_id, alpha)| PaintFrame::PushOpacity { node_id, alpha }),
                );
                if captured {
                    frames.push(PaintFrame::BeginBox {
                        root: node_id,
                        node_id: child,
                        early: below,
                    });
                }
                continue;
            }
            // A box beside held lines joins the groups of the
            // paragraph, which composite it with the rest of their
            // paint once the lines and boxes are all recorded.
            // A box beside other lines inside translucent inline
            // elements paints inside their opacity. Each box gets
            // layers of its own, apart from the group the elements'
            // text composites in.
            let inline_opacities = if node.is_ifc_root() && !plan.hold_lines {
                crate::ifc_text::enclosing_inline_opacities(
                    crate::ifc_text::Paragraph {
                        document,
                        cascade,
                        root_id: node_id,
                    },
                    child,
                )
            } else {
                Vec::new()
            };
            // A box with a negative stack level paints below the
            // paragraph's lines (CSS 2.1 Appendix E steps 3 and 7).
            // The box of an `inline-block` `::before` or `::after` takes
            // the style of its pseudo-element.
            let style_id = document.generated_atomic_id(child).unwrap_or(child);
            let below_lines = node.is_ifc_root()
                && raikiri_dom::generated_content::computed_for_id(cascade, style_id).is_some_and(
                    |child_cv| {
                        child_cv.position != PositionValue::Static
                            && matches!(child_cv.z_index, ZIndexValue::Integer(level) if level < 0)
                    },
                );
            let block = blocks_first
                && raikiri_dom::paint_rules::paints_before_paragraph_lines(
                    document, cascade, node_id, child,
                );
            let float_box = node.is_ifc_root()
                && !below_lines
                && !block
                && raikiri_dom::paint_rules::paints_as_plain_float(document, cascade, child);
            let frames = if block {
                &mut block_frames
            } else if below_lines {
                &mut below_lines_frames
            } else if float_box {
                &mut float_frames
            } else {
                &mut child_frames
            };
            // A box beside held lines joins the groups of the
            // paragraph, which composite it with the rest of their
            // paint once the lines and boxes are all recorded.
            let captured = (plan.hold_lines && !block) || (block && plan.negative_content);
            if captured {
                frames.push(PaintFrame::EndBox {
                    root: node_id,
                    node_id: child,
                    early: below_lines || block || float_box,
                });
            }
            frames.extend(inline_opacities.iter().map(|_| PaintFrame::PopOpacity));
            frames.push(match cell {
                // It paints in place, as an atomic inline does, not with the
                // anonymous cells deferred to the end of the layer.
                Some(cell) => self.anonymous_cell_frame(node_id, child, cell, origin, false, false),
                None => PaintFrame::Visit(self.child_visit(child, origin, offsets, plan)),
            });
            frames.extend(
                inline_opacities
                    .iter()
                    .rev()
                    .map(|&(node_id, alpha)| PaintFrame::PushOpacity { node_id, alpha }),
            );
            if captured {
                frames.push(PaintFrame::BeginBox {
                    root: node_id,
                    node_id: child,
                    early: below_lines || block || float_box,
                });
            }
        }
        ChildFrames {
            children: child_frames,
            below_lines: below_lines_frames,
            blocks: block_frames,
            floats: float_frames,
        }
    }

    /// The frame of the paragraph of `cell`, an anonymous table cell that is
    /// the child `child` of element `parent`, which waits for the end of the
    /// layer when it `defers`, or with the positioned boxes when it is
    /// `positioned`.
    fn anonymous_cell_frame(
        &self,
        parent: usize,
        child: usize,
        cell: &'w Node,
        origin: &ChildOrigin<'_>,
        defers: bool,
        positioned: bool,
    ) -> PaintFrame<'w> {
        // The box of an out-of-flow `::before` or `::after` is placed against
        // its containing block, which may be an ancestor of its element.
        let location = self
            .document
            .out_of_flow_offset(parent, child)
            .unwrap_or(cell.layout().location);
        let (mut x, mut y) = (origin.parent_x + location.x, origin.parent_y + location.y);
        // The box of a `::before` or `::after` fixed to the viewport repeats
        // on every page at its place on the page, as a fixed element does.
        let fixed = self
            .document
            .viewport_fixed_generated_values(self.cascade, child);
        if let Some(cv) = fixed {
            let (dx, dy) = self.fixed_offset(child, cv, cell.layout(), (x, y));
            (x, y) = (x + dx, y + dy);
        }
        PaintFrame::AnonymousParagraph(AnonymousParagraphFrame {
            key: child,
            cell,
            x,
            y,
            shift_y: origin.shift_y,
            transform_x: origin.transform_x,
            transform_y: origin.transform_y,
            paint_offset_y: origin.paint_offset_y,
            fragmentainer: origin.fragmentainer,
            inside_fixed: origin.inside_fixed || fixed.is_some(),
            decorations: origin.decorations.clone(),
            fixed_viewport: fixed_background_viewport(
                self.geometry.page_area,
                self.root_transform,
                origin.inside_fixed_containing_block,
            ),
            defer: defers,
            positioned,
        })
    }

    /// The visit of the child `child` of an element, which generated text of
    /// the element may shift.
    fn child_visit(
        &self,
        child: usize,
        origin: &ChildOrigin<'_>,
        offsets: &GeneratedOffsets,
        plan: &ChildPlan,
    ) -> VisitFrame {
        let (document, cascade) = (self.document, self.cascade);
        let child_fragment_clip_height = self.child_fragment_clip_height(child, plan);
        let is_direct_text = document
            .get_node(child)
            .is_some_and(|node| node.kind() == NodeKind::Text);
        let generated_text_shift = if is_direct_text {
            plan.before_advance
        } else {
            0.0
        };
        let inline_generated_offset = generated_shift(&offsets.inline, child);
        let vertical_generated_offset = generated_shift(&offsets.vertical, child);
        VisitFrame {
            node_id: child,
            parent_abs_x: origin.parent_x + generated_text_shift + inline_generated_offset,
            parent_abs_y: origin.parent_y + vertical_generated_offset,
            parent_font_size: origin.font_size,
            shift_y: origin.shift_y,
            transform_x: origin.transform_x,
            transform_y: origin.transform_y,
            paint_offset_y: origin.paint_offset_y,
            fragment_clip_height: child_fragment_clip_height,
            column_clip_height: (cascade.computed[child].display == DisplayValue::Contents
                || document.get_node(child).is_some_and(Node::generates_no_box))
            .then_some(plan.multicol_clip_height)
            .flatten(),
            fragment_id: origin.fragment_id,
            fragment_origin_x: origin.fragment_origin_x,
            fragment_origin_y: origin.fragment_origin_y,
            fragmentainer: origin.fragmentainer,
            fragment_rect: None,
            fragment_clip: None,
            is_fragment_visit: false,
            inside_fixed: origin.inside_fixed,
            inside_fixed_containing_block: origin.inside_fixed_containing_block,
            decorations: origin.decorations.clone(),
        }
    }

    /// The height that the visit of the child `child` is clipped to.
    fn child_fragment_clip_height(&self, child: usize, plan: &ChildPlan) -> Option<f32> {
        let (document, cascade) = (self.document, self.cascade);
        match plan.multicol_clip_height {
            // A grid or table that layout placed whole is cut at the column
            // end. One that layout broke into column pieces is drawn in them.
            Some(clip_height)
                if document.get_node(child).is_some_and(|child_node| {
                    (cascade.computed[child].display.is_grid_container()
                        || matches!(
                            cascade.computed[child].display,
                            DisplayValue::Table | DisplayValue::InlineTable
                        ))
                        && !self.split_nodes.contains(&child)
                        && child_node.kind() == NodeKind::Element
                }) =>
            {
                Some(clip_height)
            }
            // A zero-height block at a multicolumn break can own
            // an overflowing parallel flow. It has no fragment
            // area in the column, so its descendants must not
            // paint into the following sibling's fragment. A
            // block that layout broke into column pieces places
            // its descendants in those pieces itself. A
            // `display: contents` element has no box at all, so
            // its children are the ones the columns hold. Boxes that
            // are out of its flow are not its parallel flow: their
            // containing block lies outside it.
            Some(_) // cov:ignore: exercised by ignored exact paged-text WPT.
                if !self.fragmented_nodes.contains(&child) && document.get_node(child).is_some_and(|child_node| { // cov:ignore: exercised by ignored exact paged-text WPT.
                    child_node.kind() == NodeKind::Element // cov:ignore: exercised by ignored exact paged-text WPT.
                        && cascade.computed[child].display != DisplayValue::Contents
                        && !child_node.generates_no_box()
                        && child_node.layout().size.height <= 0.0 // cov:ignore: exercised by ignored exact paged-text WPT.
                        && !child_node.children.is_empty() // cov:ignore: exercised by ignored exact paged-text WPT.
                        && self.holds_in_flow_paint(child)
                }) => // cov:ignore: exercised by ignored exact paged-text WPT.
            {
                Some(0.0) // cov:ignore: exercised by ignored exact paged-text WPT.
            }
            Some(_) => None,
            None => plan.fragment_clip_height,
        }
    }

    /// Whether the subtree of the element `root` has anything in its own flow
    /// that can paint: text, generated content, or a box with a block size.
    /// Absolutely and fixed positioned boxes are not part of that flow, unless
    /// a box of the subtree is their containing block, which then places them
    /// itself.
    fn holds_in_flow_paint(&self, root: usize) -> bool {
        let (document, cascade) = (self.document, self.cascade);
        let is_containing_block = |id: usize| {
            let cv = &cascade.computed[id];
            cv.display != DisplayValue::Contents
                && (cv.position != PositionValue::Static
                    || cv.will_change.contains(WillChange::POSITION))
                || raikiri_dom::establishes_fixed_containing_block(document, id, cv)
        };
        let has_generated_content = |id: usize| {
            [
                raikiri_style::PseudoElem::Before,
                raikiri_style::PseudoElem::After,
            ]
            .into_iter()
            .any(|pseudo| {
                super::generated_pseudo_content_with_snapshots(
                    document,
                    cascade,
                    id,
                    pseudo,
                    self.counter_snapshots,
                )
                .is_some()
            })
        };
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            if (id == root && is_containing_block(id)) || has_generated_content(id) {
                return true;
            }
            let children = document.get_node(id).map(|node| &node.children[..]);
            for (child, child_node) in children
                .unwrap_or_default()
                .iter()
                .filter_map(|&child| Some((child, document.get_node(child)?)))
            {
                let kind = child_node.kind();
                if kind == NodeKind::Text {
                    // Only collapsible white space paints nothing.
                    let text = child_node.text_content().unwrap_or_default();
                    if !text
                        .trim_matches([' ', '\t', '\n', '\r', '\x0c'])
                        .is_empty()
                    {
                        return true;
                    }
                } else if kind == NodeKind::Element {
                    let cv = &cascade.computed[child];
                    // A `display: contents` element has no box to take out of
                    // the flow whatever its `position`, so its children stay.
                    let out_of_flow = cv.display != DisplayValue::Contents
                        && matches!(cv.position, PositionValue::Absolute | PositionValue::Fixed);
                    if cv.display == DisplayValue::None || out_of_flow {
                        continue;
                    }
                    if child_node.layout().size.height > 0.0 || is_containing_block(child) {
                        return true;
                    }
                    pending.push(child);
                }
            }
        }
        false
    }

    /// The children of `element` that are visited, in the order they paint:
    /// the stacking order of positioned siblings, with source order within a
    /// level.
    pub(super) fn paint_children(&self, element: &ElementBox<'w>) -> Vec<usize> {
        let (document, cascade) = (self.document, self.cascade);
        let ElementBox {
            node, node_id, cv, ..
        } = *element;
        // Paint positioned siblings in stacking order while keeping
        // source order for equal stack levels. Flex/grid containers use
        // order-modified document order within each stacking bucket,
        // as required by CSS Display's `order` property behavior.
        // This is intentionally local to the current parent; full
        // nested stacking-context isolation remains outside this
        // minimal painter.
        let mut children =
            if node.is_inline_svg_root() || document.anonymous_table_contents_paint_only(node_id) {
                Vec::new()
            } else if node.is_ifc_root() {
                // The paragraph's own text and inline elements are drawn
                // from the lines; only the boxes laid out beside them are
                // visited like ordinary children.
                document.ifc_source_boxes(node)
            } else if let Some(children) = document.anonymous_table_paint_sequence(node_id) {
                children
            } else {
                document.with_generated_items(node_id, node.children.clone())
            };
        if !raikiri_dom::paint_rules::sort_details_paint_children(
            document,
            node_id,
            &mut children,
            cascade,
        ) {
            raikiri_dom::paint_rules::sort_document_paint_children(
                document,
                &mut children,
                cv.display,
                cascade,
            );
        }
        children
    }
}

/// The height that the columns of `element`, or of the container it sits
/// in as a `display: contents` element, clip its children to.
pub(super) fn multicol_clip_height(
    element: &ElementBox<'_>,
    column_clip_height: Option<f32>,
) -> Option<f32> {
    let ElementBox {
        node, cv, layout, ..
    } = *element;
    let own_multicol_clip_height = match cv.column_count {
        ColumnCountValue::Count(count)
            if count > 1
                && node.is_multicol_container()
                && layout.size.height > 0.0
                // Rows of columns overflow the container below it.
                && matches!(cv.column_height, raikiri_style::ComputedColumnWidth::Auto)
                && cv.column_wrap != raikiri_style::property::ColumnWrapValue::Wrap =>
        {
            Some(layout.size.height)
        }
        _ => None,
    };
    // A `display: contents` element has no box, so the columns of
    // the container it sits in hold its children.
    own_multicol_clip_height.or(
        (cv.display == DisplayValue::Contents || node.generates_no_box())
            .then_some(column_clip_height)
            .flatten(),
    )
}

/// `shifts` sorted by child, keeping the first shift given for a child.
fn by_child(mut shifts: Vec<(usize, f32)>) -> Vec<(usize, f32)> {
    shifts.sort_by_key(|&(child, _)| child);
    shifts.dedup_by_key(|&mut (child, _)| child);
    shifts
}

/// How far the generated text shifts `child`, from `(child, shift)` pairs
/// sorted by child; no shift when the child has none.
fn generated_shift(shifts: &[(usize, f32)], child: usize) -> f32 {
    shifts
        .binary_search_by_key(&child, |&(shifted, _)| shifted)
        .map_or(0.0, |index| shifts[index].1)
}

#[cfg(test)]
mod tests;
