//! The root element's box, which places the canvas background.
//!
//! After layout, canvas backgrounds and root transforms use the root's actual
//! border box. An explicit cascade query before layout resolves a provisional
//! box from the computed style and page area.

use super::page::{page_content_insets, page_margins, used_computed_length_percentage_or_auto};
use crate::Document;
use raikiri_layout_geometry::Edges;
use raikiri_style::property::{BoxSizing, Direction, DisplayValue, WritingMode};
use raikiri_style::{CascadeResult, ComputedLengthPercentageOrAuto, ComputedValues};
use raikiri_traits::{NodeId, NodeKind, PageBox, PaintInsets, PaintRect, PaintTransform};

/// The root element's box on one page, in page coordinates.
///
/// Paged media cuts the root element across pages like any other box, and
/// the canvas it paints on runs through every page as one surface. On the
/// page whose flow starts at `content_origin_y`, the box sits that far back
/// along the flow from where it sits on the first page, so a later page
/// shows the part of it that continues there, or nothing of it.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RootBox {
    /// The root element.
    pub node: NodeId,
    /// The border box, in page coordinates. Its block-start edge is before
    /// the page on a page after the first one.
    pub border_box: PaintRect,
    /// Used border widths.
    pub border: PaintInsets,
    /// Used padding.
    pub padding: PaintInsets,
    /// The root's `transform`, with its origin and percentages resolved
    /// against [`Self::border_box`], in page coordinates. `None` when the
    /// root has no transform. The matrix may be singular, in which case the
    /// root and its content are not rendered (CSS Transforms 1 §6).
    /// Apply this around the whole canvas, outside paint events and their
    /// coordinate transforms. Relative placement keeps its existing
    /// layout and paint handling.
    pub transform: Option<PaintTransform>,
}

/// The box of the root element on the page whose share of the flow starts
/// at `content_origin_y`, in a document of `page_count` pages, or `None`
/// when there is no root element or it generates no box.
///
/// With a current completed layout, the border box, border and padding come
/// from the laid-out root element. The box is translated into this page's
/// coordinates, preserving its actual authored or content-derived size.
/// Before layout, or for a different caller-selected cascade, a provisional
/// box is resolved from the computed style and page area: its auto block
/// size spans the requested number of pages. A root with `display: none`
/// generates no box.
///
/// The pages run down the flow, or across it along x for a root whose
/// blocks stack on vertical axes; there, `content_origin_y` is the distance
/// along x, and a later page sees the box moved by it.
#[doc(hidden)]
pub fn root_box(
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_count: u32,
) -> Option<RootBox> {
    let root = root_element(document)?;
    let computed = cascade.computed.get(root)?;
    // A root with `display: none` generates no box.
    if matches!(computed.display, DisplayValue::None) {
        return None;
    }
    let margins = page_margins(cascade, page_box);
    let insets = page_content_insets(cascade, page_box);
    let area_x = margins.left + insets.left;
    let area_y = margins.top + insets.top;
    let area_width = insets.page_area_width(margins, page_box);
    let area_height = insets.page_area_height(margins, page_box);
    // The pages of a root whose blocks stack on vertical axes follow the x
    // axis: the root's block axis runs across them, and its inline axis
    // down each page.
    let pages_along_x = super::pages_follow_x_axis(document, cascade);
    if document.layout_cascade_generation == Some(cascade.generation())
        && !document.layout_dirty
        && document.nodes.initial_containing_block_key().is_some()
    {
        let layout = document.nodes[root].layout;
        let (x, y) = match pages_along_x {
            None => (
                area_x + layout.location.x,
                area_y + layout.location.y - content_origin_y,
            ),
            Some(false) => (
                area_x + layout.location.x - content_origin_y,
                area_y + layout.location.y,
            ),
            Some(true) => {
                let layout_width = document.laid_out_page_area_width().unwrap_or(area_width);
                (
                    area_x + layout.location.x + content_origin_y + area_width - layout_width,
                    area_y + layout.location.y,
                )
            }
        };
        let border_box = PaintRect::new(x, y, layout.size.width, layout.size.height);
        let insets =
            |edges: Edges<f32>| PaintInsets::new(edges.top, edges.right, edges.bottom, edges.left);
        return Some(RootBox {
            node: NodeId(root as u64),
            border_box,
            border: insets(layout.border),
            padding: insets(layout.padding),
            transform: (!computed.transform.is_empty()).then(|| {
                root_transform(
                    computed,
                    border_box,
                    insets(layout.border),
                    insets(layout.padding),
                )
            }),
        });
    }

    let inline_size = if pages_along_x.is_some() {
        area_height
    } else {
        area_width
    };

    // Margins and padding resolve against the inline size of the root's
    // containing block, the page area (CSS Writing Modes 4 §7.2). The
    // provisional fallback keeps its historical non-negative block margin.
    let margin = |value| used_computed_length_percentage_or_auto(value, inline_size);
    let border = PaintInsets::new(
        computed.border.top.width().px(),
        computed.border.right.width().px(),
        computed.border.bottom.width().px(),
        computed.border.left.width().px(),
    );
    let padding = PaintInsets::new(
        computed.padding.top.resolve(inline_size).max(0.0),
        computed.padding.right.resolve(inline_size).max(0.0),
        computed.padding.bottom.resolve(inline_size).max(0.0),
        computed.padding.left.resolve(inline_size).max(0.0),
    );
    // A root on vertical axes maps a declared `inline-size` / `block-size`
    // onto its height / width.
    let logical = super::bridge::vertical_logical_size(cascade, root);
    let (width, height) = logical
        .as_ref()
        .map_or((&computed.width, &computed.height), |size| {
            (&size.width, &size.height)
        });
    let horizontal = Axis {
        size: width,
        min: &computed.min_width,
        max: &computed.max_width,
        area: area_width,
        edges: border.left + border.right + padding.left + padding.right,
        margins: (
            margin(&computed.margin.left),
            margin(&computed.margin.right),
        ),
    };
    let vertical = Axis {
        size: height,
        min: &computed.min_height,
        max: &computed.max_height,
        area: area_height,
        edges: border.top + border.bottom + padding.top + padding.bottom,
        margins: (
            margin(&computed.margin.top),
            margin(&computed.margin.bottom),
        ),
    };
    let rtl = matches!(computed.direction, Direction::Rtl);
    let border_box = match pages_along_x {
        None => {
            let (margin_left, width) = horizontal.across_pages(computed, rtl);
            let (margin_top, height) =
                vertical.along_pages(computed, false, content_origin_y, page_count);
            PaintRect::new(
                area_x + margin_left,
                area_y + margin_top - content_origin_y,
                width,
                height,
            )
        }
        Some(right_to_left) => {
            // `sideways-lr` runs its inline axis from bottom to top, so its
            // inline start is the bottom side.
            let bottom_to_top = computed.cssom_writing_mode == WritingMode::SidewaysLr;
            let (margin_top, height) = vertical.across_pages(computed, rtl != bottom_to_top);
            let (margin_start, width) =
                horizontal.along_pages(computed, right_to_left, content_origin_y, page_count);
            // A later page sees the box moved by the flow before it, away
            // from the side the pages continue to. Browsers stitch the
            // fragments of a right-to-left root box in page order from its
            // left end, as though the pages continued to the right: the
            // first page shows the part the last page would hold in flow
            // order, and so on.
            let x = if right_to_left {
                let last_origin = area_width * page_count.saturating_sub(1) as f32;
                let mirrored_origin = (last_origin - content_origin_y).max(0.0);
                area_x + area_width - margin_start - width + mirrored_origin
            } else {
                area_x + margin_start - content_origin_y
            };
            PaintRect::new(x, area_y + margin_top, width, height)
        }
    };
    let transform = (!computed.transform.is_empty())
        .then(|| root_transform(computed, border_box, border, padding));
    Some(RootBox {
        node: NodeId(root as u64),
        border_box,
        border,
        padding,
        transform,
    })
}

/// The sizing inputs of the root along one physical axis.
struct Axis<'a> {
    size: &'a ComputedLengthPercentageOrAuto,
    min: &'a ComputedLengthPercentageOrAuto,
    max: &'a ComputedLengthPercentageOrAuto,
    /// Extent of the page area along the axis.
    area: f32,
    /// Border and padding on both sides.
    edges: f32,
    /// Used margins on the start and end side, in physical order; `None`
    /// for `auto`.
    margins: (Option<f32>, Option<f32>),
}

impl Axis<'_> {
    /// The used start margin and border-box size of the root across the
    /// pages, where each page holds all of it.
    ///
    /// CSS 2.1 §10.3.3 and §10.4: the used size comes first, from a
    /// definite size or by filling what the margins leave, clamped by the
    /// limits. The margins then solve the box equation with that size:
    /// `auto` margins share what is left, and are zero when the box
    /// overflows the page area; an over-constrained equation gives up the
    /// end margin, the start one when `reversed`.
    fn across_pages(&self, computed: &ComputedValues, reversed: bool) -> (f32, f32) {
        let (start, end) = self.margins;
        let size = definite_border_box_size(
            computed, self.size, self.min, self.max, self.area, self.edges,
        )
        .unwrap_or_else(|| {
            let fill = self.area - start.unwrap_or(0.0) - end.unwrap_or(0.0);
            clamp_auto_size(
                computed,
                (fill - self.edges).max(0.0),
                self.min,
                self.max,
                self.area,
                self.edges,
            ) + self.edges
        });
        let free = self.area - size - start.unwrap_or(0.0) - end.unwrap_or(0.0);
        let start = match (start, end) {
            (None, None) if free >= 0.0 => free / 2.0,
            (None, Some(end)) if free >= 0.0 => self.area - size - end,
            (Some(start), None) if free >= 0.0 => start,
            (_, end) if reversed => self.area - size - end.unwrap_or(0.0),
            (start, _) => start.unwrap_or(0.0),
        };
        (start, size)
    }

    /// The used block-start margin and border-box size of the root along
    /// the flow of `page_count` pages, which starts at the end side when
    /// `reversed`. The page holding the flow from `content_origin` is
    /// among them.
    ///
    /// An auto size fills the flow of all the pages, each as long as this
    /// page's area, between the margins. Layout does not size the root by
    /// its content, so the flow is the extent of the pages it runs through;
    /// pages of different sizes and a root margin cut at a page break are
    /// not followed.
    fn along_pages(
        &self,
        computed: &ComputedValues,
        reversed: bool,
        content_origin: f32,
        page_count: u32,
    ) -> (f32, f32) {
        let (start, end) = if reversed {
            (self.margins.1, self.margins.0)
        } else {
            self.margins
        };
        let start = start.unwrap_or(0.0).max(0.0);
        let end = end.unwrap_or(0.0);
        let size = definite_border_box_size(
            computed, self.size, self.min, self.max, self.area, self.edges,
        )
        .unwrap_or_else(|| {
            // The flow runs at least to the end of this page.
            let flow = (self.area * page_count.max(1) as f32).max(content_origin + self.area);
            let content = (flow - start - end - self.edges).max(0.0);
            clamp_auto_size(computed, content, self.min, self.max, self.area, self.edges)
                + self.edges
        });
        (start, size)
    }
}

/// The first `<html>` element child of the document node.
/// Shared with paint projection so both identify the externally transformed root.
pub(crate) fn root_element(document: &Document) -> Option<usize> {
    document
        .get_node(document.root_index())?
        .children
        .iter()
        .copied()
        .find(|&id| {
            document.get_node(id).is_some_and(|node| {
                node.is_in_document()
                    && node.kind() == NodeKind::Element
                    && node.tag_name() == Some("html")
            })
        })
}

/// The border-box size from a definite `width` or `height`, clamped by
/// its `min-` and `max-` limits and read as `box-sizing` says.
fn definite_border_box_size(
    computed: &ComputedValues,
    size: &ComputedLengthPercentageOrAuto,
    min: &ComputedLengthPercentageOrAuto,
    max: &ComputedLengthPercentageOrAuto,
    basis: f32,
    edges: f32,
) -> Option<f32> {
    let size = used_computed_length_percentage_or_auto(size, basis)?.max(0.0);
    let content = if matches!(computed.box_sizing, BoxSizing::BorderBox) {
        (size - edges).max(0.0)
    } else {
        size
    };
    Some(clamp_auto_size(computed, content, min, max, basis, edges) + edges)
}

/// `content` clamped by `max` and then `min`, both read as `box-sizing`
/// says.
fn clamp_auto_size(
    computed: &ComputedValues,
    content: f32,
    min: &ComputedLengthPercentageOrAuto,
    max: &ComputedLengthPercentageOrAuto,
    basis: f32,
    edges: f32,
) -> f32 {
    let limit = |value| {
        used_computed_length_percentage_or_auto(value, basis).map(|limit| {
            if matches!(computed.box_sizing, BoxSizing::BorderBox) {
                (limit - edges).max(0.0)
            } else {
                limit.max(0.0)
            }
        })
    };
    let content = limit(max).map_or(content, |max| content.min(max));
    limit(min).map_or(content, |min| content.max(min))
}

/// The root's transform about its `transform-origin`, in page coordinates.
// spec: https://www.w3.org/TR/css-transforms-1/#transform-rendering
fn root_transform(
    computed: &ComputedValues,
    border_box: PaintRect,
    border: PaintInsets,
    padding: PaintInsets,
) -> PaintTransform {
    use crate::page_projection::paint_transform::{
        Affine, function_matrix, reference_box, transform_reference_insets,
    };
    let (x, y, width, height) = reference_box(
        f64::from(border_box.x),
        f64::from(border_box.y),
        f64::from(border_box.width),
        f64::from(border_box.height),
        transform_reference_insets(computed, border, padding),
    );
    let origin = (
        x + crate::image_geometry::position_offset(computed.transform_origin.horizontal, width),
        y + crate::image_geometry::position_offset(computed.transform_origin.vertical, height),
    );
    let matrix = Affine::translate(origin.0, origin.1)
        .then(function_matrix(computed, width, height, Affine::IDENTITY))
        .then(Affine::translate(-origin.0, -origin.1));
    let [a, b, c, d, e, f] = matrix.0.map(|value| value as f32);
    PaintTransform::new(a, b, c, d, e, f)
}

#[cfg(test)]
#[path = "root_box/tests.rs"]
mod tests;
