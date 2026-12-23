//! The text of a line of a paragraph: the runs with their shadows,
//! decorations, glyphs and emphasis marks.

use super::line_paint::LinePaint;
use super::typographic::{Paragraph, TypographicPaint};
use super::{
    IfcPosition, RunDraw, ShadowMarks, ShadowPiece, ShadowRun, VerticalMarks, anyrender_glyph,
    draw_shadow, emphasis_origin, normalized_coords, paint_box, physical_glyph_transform,
    run_transform,
};
use crate::text::{
    DecorationPhase, css_color_to_peniko, draw_resolved_decoration_phase, synthetic_embolden,
};
use anyrender::PaintScene;
use kurbo::Affine;
use peniko::Fill;
use raikiri_dom::generated_content::{computed_for_id, generated_origin};
use raikiri_dom::{DecorationLine, PositionedLine, PositionedRun};
use shodo::geometry::PhysicalConverter;
use std::collections::{HashMap, HashSet};

/// Where a line paints.
struct LineFrame<'l> {
    line: &'l shodo::Line,
    converter: PhysicalConverter,
    position: IfcPosition,
    /// The map from the line's origin to the page.
    transform: Affine,
}

impl<'a> LinePaint<'a, '_> {
    /// Paint the runs of `line`, which sits at `position`.
    pub(super) fn paint_text(
        &self,
        paint: &mut TypographicPaint,
        line: PositionedLine<'a>,
        position: IfcPosition,
    ) {
        let Paragraph {
            document,
            cascade,
            root_id,
        } = self.paragraph;
        let transform = Affine::translate((
            f64::from(position.x),
            f64::from(position.y + position.shift_y),
        ));
        let resolved_decorations = raikiri_dom::text_decoration::positioned_line_decorations(
            document,
            cascade,
            root_id,
            self.base_decorations,
            &line,
            (position.x, position.y + position.shift_y),
        );
        let frame = LineFrame {
            line: line.line,
            converter: line.converter,
            position,
            transform,
        };
        let runs = self.run_draws(paint, line.runs, resolved_decorations);
        // Consecutive runs of one box paint in phases: every shadow, then
        // every underline and overline, then the glyphs, then every
        // line-through (CSS 2.2 Appendix E; CSS Text Decoration 3 §4).
        // Different boxes keep their tree order, so a later box's shadow
        // still covers an earlier box's text.
        for segment in runs.chunk_by(|a, b| a.paint_box == b.paint_box) {
            if self.text_shadows {
                self.paint_shadows(paint, segment, &frame);
            }
            if !self.vertical {
                paint_decorations(paint, segment, DecorationPhase::BeforeGlyphs);
            }
            self.paint_glyphs(paint, segment, &frame);
            if !self.vertical {
                paint_decorations(paint, segment, DecorationPhase::AfterGlyphs);
            }
        }
    }

    /// The glyph masks, line by line, of the inline elements `clipped` with
    /// `background-clip: text`: on each line, the glyphs of the runs that
    /// the element or an inline element inside it holds, where the line
    /// paints them. Such a layer paints with the element's box, before the
    /// text of its line, so the masks are gathered from `lines` first.
    pub(super) fn text_clip_masks(
        &self,
        lines: impl Iterator<Item = PositionedLine<'a>>,
        clipped: HashSet<usize>,
    ) -> TextClipMasks {
        let Paragraph {
            document,
            cascade,
            root_id,
        } = self.paragraph;
        let mut masks: HashMap<(usize, usize), anyrender::Scene> = HashMap::new();
        for line in lines {
            let (column_x, column_y) = line.offset;
            let line_transform = Affine::translate((
                f64::from(self.base.x + column_x),
                f64::from(self.base.y + column_y + self.base.shift_y),
            ));
            for run in &line.runs {
                let mut owners = text_clipped_ancestors(document, cascade, root_id, run.owner);
                // A `::first-letter` run's text belongs to the DOM text
                // node, but it paints with the letter's own box, which is
                // not among the text's ancestors: the letter is masked for
                // that box, and its opacity weighs the masks around it.
                let first_letter = generated_origin(run.style_owner)
                    .is_some_and(|(_, pseudo)| pseudo == raikiri_style::PseudoElem::FirstLetter);
                if first_letter {
                    let opacity = box_opacity(document, cascade, run.style_owner);
                    for (_, alpha) in &mut owners {
                        *alpha *= opacity;
                    }
                    owners.push((run.style_owner, 1.0));
                }
                let owners: Vec<(usize, f32)> = owners
                    .into_iter()
                    .filter(|(owner, _)| clipped.contains(owner))
                    .collect();
                let Some(font) = run.run.font_data().filter(|_| !owners.is_empty()) else {
                    continue;
                };
                let font_size = run.run.font_size();
                let coords = normalized_coords(&run.run);
                let glyph_transform = physical_glyph_transform(
                    &line.converter,
                    run.glyph_transform(),
                    run.run.skew(),
                );
                let transform = line_transform
                    * Affine::translate((f64::from(run.offset.0), f64::from(run.offset.1)));
                for (owner, alpha) in owners {
                    masks.entry((owner, line.index)).or_default().draw_glyphs(
                        &font,
                        font_size,
                        true,
                        &coords,
                        synthetic_embolden(run.run.embolden(), font_size),
                        Fill::NonZero,
                        peniko::Color::BLACK.with_alpha(alpha),
                        1.0,
                        transform,
                        glyph_transform,
                        run.glyphs.iter().map(anyrender_glyph),
                    );
                }
            }
        }
        TextClipMasks {
            clipped,
            masks,
            no_glyphs: anyrender::Scene::new(),
        }
    }

    /// The runs of a line with what each is drawn with, in line order.
    fn run_draws(
        &self,
        paint: &mut TypographicPaint,
        runs: Vec<PositionedRun<'a>>,
        decorations: Vec<Vec<DecorationLine>>,
    ) -> Vec<RunDraw<'a>> {
        let Paragraph {
            document, cascade, ..
        } = self.paragraph;
        let mut draws = Vec::new();
        for (mut positioned_run, decorations) in runs.into_iter().zip(decorations) {
            let run = positioned_run.run;
            let cv = positioned_run.style;
            let glyphs = std::mem::take(&mut positioned_run.glyphs);
            let offset = positioned_run.offset;
            let paint_box = paint_box(
                document,
                cascade,
                positioned_run.owner,
                positioned_run.style_owner,
            );
            // Text outside every typographic box is in the groups of the
            // inline elements around it.
            let group = paint
                .nearest(positioned_run.style_owner, positioned_run.owner)
                .or_else(|| paint.element_group(self.paragraph, paint_box));
            draws.push(RunDraw {
                run,
                glyph_transform: positioned_run.glyph_transform(),
                turned: positioned_run
                    .annotation
                    .is_some_and(|annotation| annotation.turned),
                style: cv,
                color: css_color_to_peniko(cv.color),
                glyphs,
                decorations,
                offset,
                group,
                paint_box,
                annotation_baseline: positioned_run
                    .annotation
                    .map(|annotation| annotation.baseline),
            });
        }
        draws
    }

    /// Paint the text shadows of the runs of one box.
    ///
    /// Each shadow layer covers every run of the box before the next one up,
    /// so the first declared shadow stays on top. The runs of a layer that
    /// paint into one group with one blur radius are blurred together.
    fn paint_shadows(
        &self,
        paint: &mut TypographicPaint,
        segment: &[RunDraw<'_>],
        frame: &LineFrame<'_>,
    ) {
        let position = frame.position;
        let layers = segment
            .iter()
            .map(|draw| draw.style.text_shadow.len())
            .max()
            .unwrap_or(0);
        if layers == 0 {
            return;
        }
        let runs: Vec<_> = runs_with_fonts(segment)
            .map(|(draw, font)| {
                let coords = normalized_coords(&draw.run);
                let glyph_transform = physical_glyph_transform(
                    &frame.converter,
                    draw.glyph_transform,
                    draw.run.skew(),
                );
                (draw, font, coords, glyph_transform)
            })
            .collect();
        for layer in (0..layers).rev() {
            let pieces: Vec<ShadowPiece<'_, '_>> = runs
                .iter()
                .filter_map(|(draw, font, coords, glyph_transform)| {
                    let shadow = draw.style.text_shadow.get(layer)?;
                    Some(ShadowPiece {
                        run: ShadowRun {
                            draw,
                            font,
                            coords,
                            glyph_transform: *glyph_transform,
                            document: self.paragraph.document,
                            marks: self.shadow_marks(frame, draw),
                            vertical: self.vertical,
                            missing_glyph_boxes: !self.vertical && !draw.turned,
                        },
                        shadow,
                        transform: run_transform(frame.transform, draw),
                        position: IfcPosition {
                            x: position.x + draw.offset.0,
                            y: position.y + draw.offset.1,
                            shift_y: position.shift_y,
                        },
                    })
                })
                .collect();
            for together in
                pieces.chunk_by(|a, b| a.run.draw.group == b.run.draw.group && a.blur() == b.blur())
            {
                draw_shadow(paint.target(together[0].run.draw.group), together);
            }
        }
    }

    /// Where the emphasis marks of `draw`'s shadows are placed from.
    ///
    /// A run draws its shadows' marks where it draws its own: none for a run
    /// of a ruby annotation in a vertical paragraph, whose clusters are laid
    /// out on its own line.
    fn shadow_marks<'f>(&self, frame: &'f LineFrame<'_>, draw: &RunDraw<'_>) -> ShadowMarks<'f> {
        let position = frame.position;
        if !self.vertical {
            return ShadowMarks::Horizontal(emphasis_origin(
                position,
                frame.line.block_offset(),
                draw,
            ));
        }
        if draw.annotation_baseline.is_some() {
            return ShadowMarks::None;
        }
        ShadowMarks::Vertical(VerticalMarks {
            line: frame.line,
            writing_mode: self.writing_mode,
            converter: &frame.converter,
            origin: (
                position.x + draw.offset.0,
                position.y + position.shift_y + draw.offset.1,
            ),
        })
    }

    /// Paint the glyphs of the runs of one box, with their emphasis marks.
    fn paint_glyphs(
        &self,
        paint: &mut TypographicPaint,
        segment: &[RunDraw<'_>],
        frame: &LineFrame<'_>,
    ) {
        let document = self.paragraph.document;
        let position = frame.position;
        let vertical = self.vertical;
        for (draw, font) in runs_with_fonts(segment) {
            let owner_style = draw.style;
            let font_size = draw.run.font_size();
            let coords = normalized_coords(&draw.run);
            let glyph_transform =
                physical_glyph_transform(&frame.converter, draw.glyph_transform, draw.run.skew());
            let run_transform = run_transform(frame.transform, draw);
            let scene = paint.target(draw.group);
            if crate::text::has_glyph_outlines(&font) {
                scene.draw_glyphs(
                    &font,
                    font_size,
                    true,
                    &coords,
                    synthetic_embolden(draw.run.embolden(), font_size),
                    Fill::NonZero,
                    draw.color,
                    1.0,
                    run_transform,
                    glyph_transform,
                    draw.glyphs.iter().map(anyrender_glyph),
                );
            } else if !vertical && !draw.turned {
                // Horizontal runs only: a vertical run's advances run
                // down the line, which the boxes do not follow yet.
                crate::text::draw_missing_glyph_boxes(
                    scene,
                    crate::text::missing_glyph_origins(
                        &draw.run,
                        draw.glyphs
                            .iter()
                            .map(|glyph| (glyph.cluster, glyph.x, glyph.y)),
                    ),
                    font_size,
                    draw.color,
                    run_transform,
                );
            }
            // Emphasis marks sit over or under their characters. A
            // vertical annotation run's clusters are laid out on its own
            // line, whose inline axis the marks are not placed along yet.
            if !vertical && !draw.turned {
                crate::emphasis::draw_marks(
                    scene,
                    document,
                    &draw.run,
                    &draw.glyphs,
                    emphasis_origin(position, frame.line.block_offset(), draw),
                    owner_style,
                    draw.color,
                );
            } else if vertical && draw.annotation_baseline.is_none() {
                crate::emphasis::draw_vertical_marks(
                    scene,
                    document,
                    (frame.line, &draw.run),
                    (self.writing_mode, &frame.converter),
                    (
                        position.x + draw.offset.0,
                        position.y + position.shift_y + draw.offset.1,
                    ),
                    owner_style,
                    draw.color,
                );
            }
        }
    }
}

/// Paint the decoration lines of the runs of one box that belong to `phase`.
fn paint_decorations(
    paint: &mut TypographicPaint,
    segment: &[RunDraw<'_>],
    phase: DecorationPhase,
) {
    for draw in segment {
        draw_resolved_decoration_phase(paint.target(draw.group), &draw.decorations, phase);
    }
}

/// The glyph masks of the text-clipped inline elements of a paragraph, by
/// element and line.
#[derive(Default)]
pub(super) struct TextClipMasks {
    /// The elements whose text-clipped layers are cut to their glyphs.
    clipped: HashSet<usize>,
    masks: HashMap<(usize, usize), anyrender::Scene>,
    /// The mask of a line where an element has no glyphs.
    no_glyphs: anyrender::Scene,
}

impl TextClipMasks {
    /// The mask that cuts the text-clipped layers of the piece of `node` on
    /// line `line`; `None` when they cannot be cut.
    pub(super) fn get(&self, node: usize, line: usize) -> Option<&anyrender::Scene> {
        self.clipped
            .contains(&node)
            .then(|| self.masks.get(&(node, line)).unwrap_or(&self.no_glyphs))
    }
}

/// The inline elements and pseudo-elements from `node` up to the paragraph
/// root `root_id`, the root left out, whose background layers are clipped to
/// the text, each with the opacity its glyphs from `node` are drawn with in
/// its mask: the product of the opacities of the boxes between `node` and
/// it, `node` included and the clipped box left out, since its own opacity
/// covers its background as a whole. A pseudo-element's parent is its
/// originating element.
fn text_clipped_ancestors(
    document: &raikiri_dom::Document,
    cascade: &raikiri_style::CascadeResult,
    root_id: usize,
    node: usize,
) -> Vec<(usize, f32)> {
    let mut clipped = Vec::new();
    let mut alpha = 1.0;
    let mut current = Some(node);
    while let Some(id) = current.filter(|id| *id != root_id) {
        if text_clipped(cascade, id) {
            clipped.push((id, alpha));
        }
        alpha *= box_opacity(document, cascade, id);
        current = match generated_origin(id) {
            Some((element, _)) => Some(element),
            None => document.parent_of(id),
        };
    }
    clipped
}

/// The opacity the box of `id` composites its content with: 1 for a text
/// node, which makes no box of its own.
fn box_opacity(
    document: &raikiri_dom::Document,
    cascade: &raikiri_style::CascadeResult,
    id: usize,
) -> f32 {
    let makes_box = generated_origin(id).is_some()
        || document
            .get_node(id)
            .is_some_and(|node| node.kind() == raikiri_dom::NodeKind::Element);
    computed_for_id(cascade, id)
        .filter(|_| makes_box)
        .and_then(raikiri_dom::paint_rules::opacity_layer)
        .unwrap_or(1.0)
}

/// Whether the background of the box `id`, an element or a pseudo-element
/// other than a marker, has layers clipped to the text.
pub(super) fn text_clipped(cascade: &raikiri_style::CascadeResult, id: usize) -> bool {
    generated_origin(id).is_none_or(|(_, pseudo)| pseudo != raikiri_style::PseudoElem::Marker)
        && computed_for_id(cascade, id).is_some_and(crate::walk::has_text_clip)
}

/// Whether all the text of the inline element `node` paints on the lines of
/// its paragraph, so its glyph mask can be gathered from them: none of its
/// in-flow or floated descendants, generated `::before` and `::after` boxes
/// included, is a box of its own (an atomic inline, a float or a block inside
/// the inline), whose text paints apart from the lines. Out-of-flow
/// positioned descendants are not part of the mask.
pub(super) fn paints_all_text_on_lines(
    document: &raikiri_dom::Document,
    cascade: &raikiri_style::CascadeResult,
    node: usize,
) -> bool {
    use raikiri_dom::generated_content::{generated_node_id, is_laid_out_generated_content};
    use raikiri_style::property::{FloatValue, PositionValue};
    use raikiri_style::{DisplayValue, PseudoElem};
    let on_lines = |cv: &raikiri_style::ComputedValues| {
        cv.float == FloatValue::None
            && matches!(cv.display, DisplayValue::Inline | DisplayValue::Contents)
    };
    // The `::before` and `::after` of an element are laid out apart from
    // its DOM children, so each is checked with its element.
    // A generated box has no `::before` or `::after` of its own.
    let generated_on_lines = |element: usize| {
        generated_origin(element).is_some()
            || [PseudoElem::Before, PseudoElem::After]
                .into_iter()
                .all(|pseudo| {
                    !is_laid_out_generated_content(cascade, element, pseudo)
                        || computed_for_id(cascade, generated_node_id(element, pseudo)).is_none_or(
                            |cv| {
                                // An out-of-flow one is left out, as the
                                // positioned descendants are below.
                                on_lines(cv)
                                    || matches!(
                                        cv.position,
                                        PositionValue::Absolute | PositionValue::Fixed
                                    )
                            },
                        )
                })
    };
    if !generated_on_lines(node) {
        return false;
    }
    let mut pending: Vec<usize> = document
        .get_node(node)
        .map(|node| node.children.clone())
        .unwrap_or_default();
    while let Some(id) = pending.pop() {
        // Hidden and out-of-flow positioned descendants are left out.
        let in_flow = |cv: &&raikiri_style::ComputedValues| {
            cv.display != DisplayValue::None
                && !matches!(cv.position, PositionValue::Absolute | PositionValue::Fixed)
        };
        let Some(cv) = cascade.computed.get(id).filter(in_flow) else {
            continue;
        };
        if !on_lines(cv) || !generated_on_lines(id) {
            return false;
        }
        if let Some(child) = document.get_node(id) {
            pending.extend(child.children.iter().copied());
        }
    }
    true
}

/// The runs of one box with their font data. Positioned lines list only the
/// runs that have a font.
fn runs_with_fonts<'s, 'r>(
    segment: &'s [RunDraw<'r>],
) -> impl Iterator<Item = (&'s RunDraw<'r>, peniko::FontData)> {
    segment
        .iter()
        .filter_map(|draw| draw.run.font_data().map(|font| (draw, font)))
}
