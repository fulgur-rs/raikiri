//! The parts of a paragraph's lines that [`super::hold_ifc_lines`] paints:
//! the boxes beside the lines, the inline boxes on them, and the paint they
//! go into.

use super::typographic::{self, BackgroundSlice, GroupShape, Paragraph, TypographicPaint};
use super::{IfcPosition, draw_custom_highlights, line_rect, piece_fixed_viewport};
use crate::text::DecorationContext;
use anyrender::PaintScene;
use kurbo::{Affine, Rect};
use peniko::Fill;
use raikiri_dom::generated_content::{computed_for_id, generated_origin};
use raikiri_dom::{
    Document, InlineBoxPiece, Node, PositionedContentImage, PositionedLine, PositionedLines,
    PositionedMarker, cumulative_offset,
};
use raikiri_style::CascadeResult;
use shodo::geometry::WritingMode;
use shodo::hit::LineLayout;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[cfg(test)]
mod tests;

fn first_content_image_pieces<const COUNT: bool>(
    pieces: &[InlineBoxPiece],
) -> HashMap<usize, usize> {
    let mut first = HashMap::with_capacity(pieces.len());
    for (index, piece) in pieces.iter().enumerate() {
        #[cfg(any(test, feature = "generated-image-diagnostics"))]
        if COUNT {
            crate::generated_image_diagnostics::index_visit();
        }
        // A later piece can have a different source owner and group. Keep
        // the first match even when its group is absent.
        first.entry(piece.node).or_insert(index);
    }
    first
}

/// A box laid out beside the lines, as one piece on its line and as the joined
/// box it is sliced from.
pub(super) type BlockPiece = (InlineBoxPiece, BackgroundSlice);

/// The page-local slice that a transformed generated block turns about.
/// Relative positioning moves the slice after flow ownership is decided.
fn transformed_block_piece(
    mut piece: InlineBoxPiece,
    page_lines: Option<crate::walk::PageLines>,
    base: IfcPosition,
) -> Option<InlineBoxPiece> {
    let Some(crate::walk::PageLines::AlongY {
        start,
        end,
        paint_shift,
        ..
    }) = page_lines
    else {
        return Some(piece);
    };
    let flow_origin = base.y + base.shift_y - paint_shift;
    let top = piece.border_box.y + flow_origin;
    let bottom = top + piece.border_box.height;
    let low = top.max(start);
    let high = bottom.min(end);
    if high <= low {
        return None;
    }
    piece.has_start_edge &= low == top;
    piece.has_end_edge &= high == bottom;
    piece.border_box.y += low - top;
    piece.border_box.height = high - low;
    let content_top = piece.content_box.y + flow_origin;
    let content_bottom = content_top + piece.content_box.height;
    let content_low = content_top.max(low);
    piece.content_box.y += content_low - content_top;
    piece.content_box.height = (content_bottom.min(high) - content_low).max(0.0);
    Some(piece)
}

/// Where a page that keeps the paragraph whole holds it: the paragraph's
/// content box, whose position in the page `base` gives. `None` when no page
/// keeps the paragraph whole.
pub(super) fn kept_whole_box(
    document: &Document,
    root_id: usize,
    page_lines: Option<crate::walk::PageLines>,
    vertical: bool,
    base: IfcPosition,
) -> Option<Rect> {
    page_lines
        .filter(|lines| lines.keeps_paragraph_whole(vertical))
        .and_then(|_| document.ifc_layout_node(root_id))
        .map(|node| {
            Rect::from_origin_size(
                (f64::from(base.x), f64::from(base.y + base.shift_y)),
                (
                    f64::from(node.layout().content_box_width()),
                    f64::from(node.layout().content_box_height()),
                ),
            )
        })
}

/// The inline boxes of a paragraph by the line they sit on.
pub(super) struct PiecesByLine {
    pub(super) pieces: Vec<Vec<InlineBoxPiece>>,
    /// The slice of the joined box that each piece in `pieces` is painted
    /// from, in the same order.
    pub(super) slices: Vec<Vec<Option<BackgroundSlice>>>,
}

impl PiecesByLine {
    pub(super) fn new(
        positioned: &PositionedLines<'_>,
        document: &Document,
        cascade: &CascadeResult,
        root_id: usize,
    ) -> Self {
        let writing_mode = positioned.writing_mode;
        let pieces = document
            .ifc_layout_node(root_id)
            .and_then(|node| node.ifc_inline_boxes())
            .unwrap_or_default();
        // A box split across lines is sliced from one joined box, which spans
        // every line of the paragraph, including those on other pages, along
        // the paragraph's inline axis.
        let progression = |node| {
            crate::walk::InlineProgression::new(
                writing_mode,
                computed_for_id(cascade, node)
                    .is_some_and(|cv| cv.direction == raikiri_style::property::Direction::Rtl),
            )
        };
        let all_slices = typographic::background_slices(&pieces, progression);
        let mut pieces_by_line = vec![Vec::new(); positioned.all_lines().len()];
        let mut slices_by_line = vec![Vec::new(); positioned.all_lines().len()];
        for (piece, slice) in pieces.into_iter().zip(all_slices) {
            if let (Some(line_pieces), Some(line_slices)) = (
                pieces_by_line.get_mut(piece.line),
                slices_by_line.get_mut(piece.line),
            ) {
                line_pieces.push(piece);
                line_slices.push(slice);
            }
        }
        Self {
            pieces: pieces_by_line,
            slices: slices_by_line,
        }
    }
}

/// The block-level `::before` and `::after` boxes of a paragraph, none when
/// `off_band`.
///
/// A block-level `::before` or `::after` paints its own box, cut along the
/// block axis where pagination cuts its lines. Its pieces on the lines hold
/// only its text. Like other block boxes, it is sliced even under
/// `box-decoration-break: clone`, as pagination reserves no room for cloned
/// edges.
pub(super) fn block_pieces(root_node: &Node, off_band: bool) -> Vec<BlockPiece> {
    root_node
        .ifc_generated_block_pieces()
        .into_iter()
        .filter(|_| !off_band)
        .map(|block| {
            (
                InlineBoxPiece {
                    node: block.node,
                    line: block.line,
                    border_box: block.border_box,
                    content_box: block.content_box,
                    has_start_edge: block.has_block_start_edge,
                    has_end_edge: block.has_block_end_edge,
                    parent: None,
                    source_container: None,
                    source_owner: None,
                },
                BackgroundSlice {
                    outer: block.joined_border_box,
                    content: block.joined_content_box,
                },
            )
        })
        .collect()
}

/// The paint of a paragraph's lines, before it is composited.
pub(super) struct LineGroups {
    /// The paint of a translucent `::first-line`, with its opacity.
    pub(super) first_line: Option<(TypographicPaint, f32)>,
    pub(super) rest: TypographicPaint,
}

/// The groups of a paragraph's lines, as far as they are the same whichever
/// of the lines are painted.
pub(super) struct LineShapes {
    /// The groups of a translucent `::first-line`, with its opacity.
    first_line: Option<(Rc<GroupShape>, f32)>,
    rest: Rc<GroupShape>,
}

impl LineShapes {
    pub(super) fn new(
        paragraph: Paragraph<'_>,
        root_node: &Node,
        pieces_by_line: &[Vec<InlineBoxPiece>],
        blocks: &[BlockPiece],
    ) -> Self {
        // A translucent `::first-line` composites the paint of the first line
        // as one group. It splits the inline elements on that line from their
        // other lines (CSS Pseudo 4 §2.1.1), so the first line has groups of
        // its own.
        let first_line_opacity = raikiri_dom::paint_rules::first_line_opacity_layer(
            paragraph.document,
            paragraph.root_id,
        );
        // A box goes with the paint of its first line, below the text of the
        // lines after it.
        let on_first_line =
            |piece: &InlineBoxPiece| first_line_opacity.is_some() && piece.line == 0;
        let first_line = first_line_opacity.map(|opacity| {
            let mut pieces = pieces_by_line.first().cloned().unwrap_or_default();
            pieces.extend(blocks.iter().map(|(piece, _)| *piece).filter(on_first_line));
            (GroupShape::of(paragraph, root_node, &pieces), opacity)
        });
        // One set of groups serves every other line, so an element or
        // pseudo-element split over lines composites its complete paint at
        // once (CSS Color 4 §3.3).
        let mut rest_pieces: Vec<_> = pieces_by_line
            .iter()
            .skip(usize::from(first_line.is_some()))
            .flatten()
            .cloned()
            .collect();
        rest_pieces.extend(
            blocks
                .iter()
                .map(|(piece, _)| *piece)
                .filter(|piece| !on_first_line(piece)),
        );
        let rest = GroupShape::of(paragraph, root_node, &rest_pieces);
        Self { first_line, rest }
    }

    /// The empty paint of the paragraph's lines.
    pub(super) fn paint(&self) -> LineGroups {
        LineGroups {
            first_line: self.first_line.as_ref().map(|(shape, opacity)| {
                (
                    TypographicPaint::on(shape).into_first_line_group(),
                    *opacity,
                )
            }),
            rest: TypographicPaint::on(&self.rest),
        }
    }
}

impl LineGroups {
    /// The paint that line `line_index`, and a box on it, goes into.
    pub(super) fn for_line(&mut self, line_index: usize) -> &mut TypographicPaint {
        match self.first_line.as_mut() {
            Some((first, _)) if line_index == 0 => first,
            _ => &mut self.rest,
        }
    }
}

/// What the lines of a paragraph are painted from.
pub(super) struct LinePaint<'a, 'r> {
    pub(super) image_cache: &'r crate::walk::ImageBrushCache,
    pub(super) paragraph: Paragraph<'a>,
    /// The paint offsets of the relatively positioned inline elements.
    pub(super) offsets: &'a [(usize, (f32, f32))],
    /// The content-box origin of the paragraph in page coordinates.
    pub(super) base: IfcPosition,
    pub(super) writing_mode: WritingMode,
    /// Whether the lines run along the vertical axis.
    pub(super) vertical: bool,
    pub(super) base_decorations: &'r DecorationContext,
    /// How far pagination moved each line along the block axis.
    pub(super) shifts: &'r [f32],
    pub(super) root_node: &'a Node,
    pub(super) pieces: Rc<PiecesByLine>,
    /// The nodes of the block-level boxes, which paint beside the lines
    /// rather than on them.
    pub(super) block_nodes: HashSet<usize>,
    /// The pages that hold the paragraph's lines, when it is cut for pages.
    pub(super) page_lines: Option<crate::walk::PageLines>,
    /// The content box of a paragraph that a page keeps whole.
    pub(super) paragraph_box: Option<Rect>,
    /// The line layout that locates custom highlights, when there are any.
    pub(super) hit_layout: Option<LineLayout<'a>>,
    pub(super) custom_highlights: &'r [crate::TextHighlightRange],
    pub(super) paint_transform: Affine,
    pub(super) fixed_viewport: Option<Rect>,
    pub(super) pixel_source: Option<&'r dyn raikiri_traits::ImagePixelSource>,
    pub(super) warnings: &'r mut Vec<raikiri_traits::RenderWarning>,
    /// The glyphs of the inline elements with `background-clip: text`, by
    /// element and line, which cut those layers of their boxes.
    pub(super) text_clip_masks: super::line_text::TextClipMasks,
    /// Whether the text shadows are painted.
    pub(super) text_shadows: bool,
}

impl<'a> LinePaint<'a, '_> {
    /// Paint `line` into `paint`: its markers, the boxes of its inline
    /// elements, the images of its generated content, its custom highlights
    /// and its text, in that order. A line a page does not hold paints
    /// nothing.
    pub(super) fn paint_line(&mut self, paint: &mut TypographicPaint, line: PositionedLine<'a>) {
        let line_index = line.index;
        let (column_x, column_y) = line.offset;
        let base = self.base;
        let position = IfcPosition {
            x: base.x + column_x,
            y: base.y + column_y,
            shift_y: base.shift_y,
        };
        if let Some(page_lines) = self.page_lines
            && !page_lines.holds_line(
                self.paint_transform,
                self.paragraph_box
                    .unwrap_or_else(|| line_rect(&line, position)),
            )
        {
            return;
        }
        // A line that reaches past the page's area is cut at its edge.
        let cut = self
            .page_lines
            .filter(|_| self.paragraph_box.is_none())
            .and_then(|page_lines| page_lines.line_cut(line_rect(&line, position)));
        if let Some(cut) = cut {
            paint.begin_line_clip(cut);
        }
        self.paint_marker_images(paint, &line.markers, position);
        self.paint_first_line_background(paint, &line, position);
        self.paint_line_boxes(paint, line_index, position);
        self.paint_content_images(paint, &line.content_images, line_index, position);
        if !self.vertical
            && let Some(hit_layout) = self.hit_layout.as_ref()
        {
            draw_custom_highlights(
                paint,
                self.paragraph,
                line_index,
                line.line,
                hit_layout,
                position,
                self.offsets,
                self.custom_highlights,
                &line.runs,
                &line.converter,
            );
        }
        self.paint_text(paint, line, position);
        paint.end_line_clip();
    }

    /// Paint the boxes of `blocks` into `groups`.
    pub(super) fn paint_block_pieces(&mut self, groups: &mut LineGroups, blocks: &[BlockPiece]) {
        let Paragraph {
            document,
            cascade,
            root_id,
        } = self.paragraph;
        let base = self.base;
        for (piece, joined) in blocks {
            let Some(cv) = computed_for_id(cascade, piece.node)
                .filter(|cv| cv.visibility == raikiri_style::property::Visibility::Visible)
            else {
                continue;
            };
            let turned = raikiri_dom::paint_rules::pseudo_transform(cascade, piece.node);
            let local_piece;
            let piece = if turned.is_some() {
                let Some(slice) = transformed_block_piece(*piece, self.page_lines, base) else {
                    continue;
                };
                local_piece = slice;
                &local_piece
            } else {
                piece
            };
            let outer = piece.border_box;
            if outer.width <= 0.0 || outer.height <= 0.0 {
                continue;
            }
            let (dx, dy) = cumulative_offset(document, root_id, self.offsets, piece.node);
            let (x, y) = (base.x + dx, base.y + base.shift_y + dy);
            let paint = groups.for_line(piece.line);
            let group = paint.piece_group(piece);
            let mut piece_transform = self.paint_transform;
            if let Some(turned) = turned {
                let turn = crate::walk::element_transform(
                    turned,
                    x + outer.x,
                    y + outer.y,
                    outer.width,
                    outer.height,
                    piece_reference_insets(turned, outer, piece.content_box),
                    kurbo::Affine::IDENTITY,
                );
                piece_transform *= turn;
                paint.turn(group, piece, turn);
            }
            // The piece's edges are along the block axis: its progression runs
            // down the page, or across it in a vertical paragraph, from the
            // side its lines start on.
            crate::walk::paint_inline_box(
                self.image_cache,
                paint.box_target(group, piece),
                cv,
                piece,
                false,
                Some(joined),
                crate::walk::InlineProgression {
                    vertical: !self.vertical,
                    reversed: matches!(
                        self.writing_mode,
                        WritingMode::VerticalRl | WritingMode::SidewaysRl
                    ),
                },
                x,
                y,
                self.pixel_source,
                self.warnings,
                piece_transform,
                piece_fixed_viewport(self.paragraph, cv, piece, self.fixed_viewport),
                None,
            );
        }
    }

    /// Paint the image markers of a line, below its boxes and text.
    fn paint_marker_images(
        &self,
        paint: &mut TypographicPaint,
        markers: &[PositionedMarker],
        position: IfcPosition,
    ) {
        let document = self.paragraph.document;
        // Positioned lines list only the markers whose image the document
        // holds.
        let images = markers.iter().filter_map(|marker| {
            document
                .list_marker_image_shared(marker.owner)
                .map(|image| (marker, image))
        });
        for (marker, image) in images {
            let rect = marker.rect;
            let brush = self.image_cache.whole(image);
            paint.target(None).fill(
                Fill::NonZero,
                Affine::translate((
                    f64::from(position.x + rect.x),
                    f64::from(position.y + position.shift_y + rect.y),
                )) * Affine::scale_non_uniform(
                    f64::from(rect.width) / f64::from(image.width),
                    f64::from(rect.height) / f64::from(image.height),
                ),
                brush.as_ref(),
                None,
                &Rect::new(0.0, 0.0, f64::from(image.width), f64::from(image.height)),
            );
        }
    }

    /// Paint the background of the `::first-line` around the first formatted
    /// line, which sits at `position`.
    ///
    /// A `::first-line` acts as an inline box around the content of the line,
    /// so its background is below the boxes of the inline elements on the
    /// line and below its text.
    fn paint_first_line_background(
        &mut self,
        paint: &mut TypographicPaint,
        line: &PositionedLine<'a>,
        position: IfcPosition,
    ) {
        let Some((origin, cv)) = self.root_node.ifc_first_line_background() else {
            return;
        };
        if line.index != 0 || cv.visibility != raikiri_style::property::Visibility::Visible {
            return;
        }
        let root_node = self.root_node;
        let Some(rect) = first_line_box(line, self.paragraph.document, |node| {
            root_node.ifc_first_line_margins(node)
        }) else {
            return;
        };
        let piece = InlineBoxPiece {
            node: *origin,
            line: 0,
            border_box: rect,
            content_box: rect,
            has_start_edge: true,
            has_end_edge: true,
            parent: None,
            source_container: None,
            source_owner: None,
        };
        crate::walk::paint_inline_box(
            self.image_cache,
            paint.first_line_box_target(),
            cv,
            &piece,
            true,
            None,
            crate::walk::InlineProgression::new(
                self.writing_mode,
                cv.direction == raikiri_style::property::Direction::Rtl,
            ),
            position.x,
            position.y + position.shift_y,
            self.pixel_source,
            self.warnings,
            self.paint_transform,
            piece_fixed_viewport(self.paragraph, cv, &piece, self.fixed_viewport),
            None,
        );
    }

    /// Paint the boxes of the inline elements on line `line_index`, which
    /// sit at `position`.
    ///
    /// They go below the line's text (CSS 2.1 Appendix E: an inline box's
    /// background and borders, then its text).
    fn paint_line_boxes(
        &mut self,
        paint: &mut TypographicPaint,
        line_index: usize,
        position: IfcPosition,
    ) {
        let Paragraph {
            document,
            cascade,
            root_id,
        } = self.paragraph;
        let background_slices = &self.pieces.slices[line_index];
        let root_node = self.root_node;
        let block_nodes = &self.block_nodes;
        let styled_pieces = self.pieces.pieces[line_index]
            .iter()
            .enumerate()
            .filter(|(_, piece)| {
                !(block_nodes.contains(&piece.node)
                    || generated_origin(piece.node)
                        .is_some_and(|(_, pseudo)| pseudo == raikiri_style::PseudoElem::Marker))
            })
            .filter_map(|(piece_index, piece)| {
                piece_style(root_node, cascade, piece, line_index)
                    .map(|(cv, source)| (piece_index, piece, cv, source))
            });
        for (piece_index, piece, cv, source) in styled_pieces {
            let (dx, dy) = cumulative_offset(document, root_id, self.offsets, source);
            // The pieces already carry the line's pagination shift, which
            // `position` holds too.
            let line_shift = self.shifts.get(line_index).copied().unwrap_or(0.0);
            let group = paint.piece_group(piece);
            // An atomic `::before` or `::after` turns about its own box, as
            // painted here (CSS Transforms 1 §6).
            let mut piece_transform = self.paint_transform;
            if let Some(turned) = raikiri_dom::paint_rules::pseudo_transform(cascade, piece.node) {
                let outer = piece.border_box;
                let turn = crate::walk::element_transform(
                    turned,
                    position.x + dx + outer.x,
                    position.y + position.shift_y + dy - line_shift + outer.y,
                    outer.width,
                    outer.height,
                    piece_reference_insets(turned, outer, piece.content_box),
                    kurbo::Affine::IDENTITY,
                );
                piece_transform *= turn;
                paint.turn(group, piece, turn);
            }
            // A `display: contents` `::before` or `::after` has no box to
            // paint (CSS Display 3 §2.5).
            if raikiri_dom::paint_rules::hides_own_box(cv)
                || (generated_origin(piece.node).is_some()
                    && cv.display == raikiri_style::DisplayValue::Contents)
            {
                continue;
            }
            crate::walk::paint_inline_box(
                self.image_cache,
                paint.box_target(group, piece),
                cv,
                piece,
                root_node.ifc_has_ruby_annotation_container(piece.node),
                background_slices[piece_index].as_ref(),
                crate::walk::InlineProgression::new(
                    self.writing_mode,
                    cv.direction == raikiri_style::property::Direction::Rtl,
                ),
                position.x + dx,
                position.y + position.shift_y + dy - line_shift,
                self.pixel_source,
                self.warnings,
                piece_transform,
                piece_fixed_viewport(self.paragraph, cv, piece, self.fixed_viewport),
                self.text_clip_masks.get(piece.node, piece.line),
            );
        }
    }

    /// Paint the images of `::before` and `::after` content on line
    /// `line_index`, which sits at `position`.
    ///
    /// They are replaced content inside their pseudo-element's inline box:
    /// above its background, below the line's text. They move with the
    /// pseudo-element's relatively positioned inline ancestors.
    fn paint_content_images(
        &self,
        paint: &mut TypographicPaint,
        images: &[PositionedContentImage],
        line_index: usize,
        position: IfcPosition,
    ) {
        #[cfg(any(test, feature = "generated-image-diagnostics"))]
        if crate::generated_image_diagnostics::enabled() {
            return self.paint_content_images_counted::<true>(paint, images, line_index, position);
        }
        self.paint_content_images_counted::<false>(paint, images, line_index, position);
    }

    fn paint_content_images_counted<const COUNT: bool>(
        &self,
        paint: &mut TypographicPaint,
        images: &[PositionedContentImage],
        line_index: usize,
        position: IfcPosition,
    ) {
        if images.is_empty() {
            return;
        }
        let line_pieces = &self.pieces.pieces[line_index];
        let first_pieces = first_content_image_pieces::<COUNT>(line_pieces);
        let Paragraph {
            document, root_id, ..
        } = self.paragraph;
        // Positioned lines list only the content images whose pixels the
        // document holds.
        let pixel_images = images.iter().filter_map(|image| {
            document
                .content_image_shared(image.owner, image.pseudo, image.index)
                .map(|pixels| (image, pixels))
        });
        for (image, pixels) in pixel_images {
            #[cfg(any(test, feature = "generated-image-diagnostics"))]
            if COUNT {
                crate::generated_image_diagnostics::image_lookup();
            }
            let pseudo_node =
                raikiri_dom::generated_content::generated_node_id(image.owner, image.pseudo);
            let group = first_pieces
                .get(&pseudo_node)
                .and_then(|&index| paint.piece_group(&line_pieces[index]));
            let (dx, dy) = cumulative_offset(document, root_id, self.offsets, pseudo_node);
            let rect = image.rect;
            let (left, top) = (
                f64::from(position.x + dx + rect.x),
                f64::from(position.y + position.shift_y + dy + rect.y),
            );
            // An image that replaces its pseudo-element is drawn at its
            // `object-fit` rectangle, clipped to its box.
            let object = document
                .content_image_object_rect(image.owner, image.pseudo, image.index)
                .unwrap_or(raikiri_traits::PaintRect::new(
                    0.0,
                    0.0,
                    rect.width,
                    rect.height,
                ));
            let clipped = object.x < 0.0
                || object.y < 0.0
                || object.x + object.width > rect.width
                || object.y + object.height > rect.height;
            let target = paint.target(group);
            if clipped {
                target.push_clip_layer(
                    Affine::IDENTITY,
                    &Rect::new(
                        left,
                        top,
                        left + f64::from(rect.width),
                        top + f64::from(rect.height),
                    ),
                );
            }
            let brush = self.image_cache.whole(pixels);
            target.fill(
                Fill::NonZero,
                Affine::translate((left + f64::from(object.x), top + f64::from(object.y)))
                    * Affine::scale_non_uniform(
                        f64::from(object.width) / f64::from(pixels.width),
                        f64::from(object.height) / f64::from(pixels.height),
                    ),
                brush.as_ref(),
                None,
                &Rect::new(0.0, 0.0, f64::from(pixels.width), f64::from(pixels.height)),
            );
            if clipped {
                target.pop_layer();
            }
        }
    }
}

/// The style the box of `piece`, on line `line_index`, is painted with, and
/// the node whose relative offset moves the box. `None` when no style applies
/// to it.
fn piece_style<'c>(
    root_node: &'c Node,
    cascade: &'c CascadeResult,
    piece: &InlineBoxPiece,
    line_index: usize,
) -> Option<(&'c raikiri_style::ComputedValues, usize)> {
    let retained =
        root_node.ifc_typographic_fragment(piece.node, piece.source_container, piece.source_owner);
    let cv = retained
        .map(|(style, _)| style)
        .or_else(|| {
            // The first line's boxes take their values from the
            // `::first-line` around them.
            root_node
                .ifc_first_line_element_style(piece.node)
                .filter(|_| line_index == 0)
        })
        .or_else(|| computed_for_id(cascade, piece.node))?;
    let source = retained.map(|(_, owner)| owner).unwrap_or(piece.node);
    Some((cv, source))
}

/// The box a `::first-line` has on `line`, in the paragraph's content box:
/// the content area of the line's font along the block axis, and what an
/// inline box around the content covers along the inline axis, without the
/// trailing space that hangs. The margins, borders and padding of the inline
/// elements at its ends are inside it; `margins` gives the inline-start and
/// inline-end margins an element is laid out with, by node id. `None` when
/// the line has no content.
fn first_line_box(
    line: &PositionedLine<'_>,
    document: &Document,
    margins: impl Fn(usize) -> (f32, f32),
) -> Option<raikiri_dom::BoxRect> {
    use shodo::Fragment;
    // The glyphs and atomic boxes outside the inline elements, whose last one
    // may hang past the line, and the margin boxes of the outermost inline
    // elements, which end before the space that hangs. Like Chromium's, the
    // box runs from the margin edge of what starts the line to that of what
    // ends it, so a negative margin pulls it in past the glyphs.
    let mut content: Option<(f32, f32)> = None;
    let mut boxes: Option<(f32, f32)> = None;
    let include = |extent: &mut Option<(f32, f32)>, start: f32, end: f32| {
        *extent = Some(extent.map_or((start, end), |(low, high)| (low.min(start), high.max(end))));
    };
    let box_nodes: HashSet<usize> = line
        .line
        .fragments()
        .filter_map(|fragment| match fragment {
            Fragment::InlineBox(inline_box) => Some(inline_box.node.0 as usize),
            _ => None,
        })
        .collect();
    // Whether the text or atomic box of `node` sits in an inline element of
    // the line, whose box then covers it: a generated box holds its text,
    // and an element the content of its descendants.
    let held = |node: usize| {
        let element = generated_origin(node).map_or(node, |(element, _)| element);
        box_nodes.contains(&node)
            || box_nodes.contains(&element)
            || document
                .ancestors(element)
                .any(|id| box_nodes.contains(&id))
    };
    let mut include_content = |node: Option<usize>, start: f32, size: f32| {
        if !node.is_some_and(held) {
            include(&mut content, start, start + size);
        }
    };
    for fragment in line.line.fragments() {
        match fragment {
            Fragment::GlyphRun(run) => include_content(
                run.node().map(|node| node.0 as usize),
                run.inline_start(),
                run.inline_size(),
            ),
            Fragment::Atomic(atomic) => {
                include_content(
                    Some(atomic.node.0 as usize),
                    atomic.margin_rect.inline_start,
                    atomic.margin_rect.inline_size,
                );
            }
            Fragment::InlineBox(inline_box) if inline_box.parent.is_none() => {
                let (start, end) = margins(inline_box.node.0 as usize);
                let mut start = f32::from(u8::from(inline_box.has_start_edge)) * start;
                let mut end = f32::from(u8::from(inline_box.has_end_edge)) * end;
                // The element's inline-start edge is on the line's
                // inline-end side when its direction opposes the line's.
                if inline_box.start_edge_is_reversed {
                    std::mem::swap(&mut start, &mut end);
                }
                let rect = inline_box.rect;
                include(
                    &mut boxes,
                    rect.inline_start - start,
                    rect.inline_start + rect.inline_size + end,
                );
            }
            Fragment::InlineBox(_) | Fragment::RubyAnnotation(_) | Fragment::OutOfFlowAnchor(_) => {
            }
        }
    }
    let content = content.map(|(start, end)| (start, (end - line.line.hang_end()).max(start)));
    let extent = match (content, boxes) {
        (Some((a, b)), Some((c, d))) => Some((a.min(c), b.max(d))),
        (only, None) | (None, only) => only,
    };
    let (start, end) = extent?;
    let metrics = line.line.metrics();
    let block_start = metrics.text_over.min(metrics.text_under);
    let rect = line.converter.rect(shodo::geometry::LogicalRect {
        inline_start: start,
        block_start: line.line.block_offset() + block_start,
        inline_size: (end - start).max(0.0),
        block_size: (metrics.text_over - metrics.text_under).abs(),
    });
    Some(raikiri_dom::BoxRect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    })
}

/// How far the reference box of `cv`'s transform lies inside a piece with
/// border box `outer` and content box `content`, as
/// [`raikiri_dom::paint_rules::transform_reference_insets`] gives it.
fn piece_reference_insets(
    cv: &raikiri_style::ComputedValues,
    outer: raikiri_dom::BoxRect,
    content: raikiri_dom::BoxRect,
) -> raikiri_traits::PaintInsets {
    raikiri_dom::paint_rules::transform_reference_insets(
        cv,
        outer.insets_to(content),
        raikiri_traits::PaintInsets::new(0.0, 0.0, 0.0, 0.0),
    )
}
