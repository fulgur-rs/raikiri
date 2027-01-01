//! How the built-in painter moves an element's box and subtree away from
//! their layout location: by relative offsets that layout leaves to paint,
//! and by `transform`.
//!
//! The paint order lists such a move as a transform around the element's
//! events, and the text runs carry the same transforms, composed.

use super::records::PageFragment;
use super::text_runs::{RunContext, column_clip_owner};
use crate::Document;
use crate::image_geometry::position_offset;
use raikiri_style::resolve::ComputedTransformFunction;
use raikiri_style::{CascadeResult, ComputedValues};
use raikiri_traits::{PaintInsets, PaintTransform};
use std::collections::HashMap;

/// Where the border box of an element with a transform that does more than
/// translate is laid out.
#[derive(Debug, Clone, Copy)]
pub(super) struct TransformBox {
    x: f32,
    y: f32,
    /// `y` is relative to the page's content box rather than in shared flow
    /// coordinates without page cuts.
    repeat: bool,
}

/// The layout boxes of the elements whose transforms do more than translate.
#[derive(Debug, Default, Clone)]
pub(super) struct TransformBoxes {
    /// Boxes in the flow, from their placement on any page.
    flow: HashMap<usize, TransformBox>,
    /// Repeated boxes, such as table headers, which may sit at a different
    /// place on each page, by page index.
    repeats: HashMap<(u32, usize), TransformBox>,
}

impl TransformBoxes {
    pub(super) fn clear(&mut self) {
        self.flow.clear();
        self.repeats.clear();
    }

    fn get(&self, page: &PageFragment, id: usize) -> Option<&TransformBox> {
        self.repeats
            .get(&(page.page_index, id))
            .or_else(|| self.flow.get(&id))
    }
}

/// The layout boxes of the elements whose transforms do more than translate,
/// from their placements.
pub(super) fn transform_boxes(
    document: &Document,
    cascade: &CascadeResult,
    pages: &[PageFragment],
) -> TransformBoxes {
    let mut boxes = TransformBoxes::default();
    for page in pages {
        for item in &page.items {
            let Ok(id) = usize::try_from(item.node_id.0) else {
                continue; // cov:ignore: placement node ids are arena indices
            };
            if item.kind == super::records::PageFragmentKind::Text
                || cascade.computed.get(id).is_none_or(translation_only)
            {
                continue;
            }
            // A table's placement is its grid box; the painter places the
            // element's own box.
            let grid = document
                .get_node(id)
                .and_then(|node| node.table_grid_box)
                .map_or((0.0, 0.0), |rect| (rect.x, rect.y));
            let x = item.rect.x - grid.0;
            if item.is_repeat {
                boxes
                    .repeats
                    .entry((page.page_index, id))
                    .or_insert(TransformBox {
                        x,
                        y: item.box_y - grid.1,
                        repeat: true,
                    });
            } else if page.flow_axis == super::records::FlowAxis::Y {
                // A page cutting the flow along x leaves each box where
                // layout put it, which is where it is looked up otherwise.
                boxes.flow.entry(id).or_insert(TransformBox {
                    x,
                    y: item.box_y - grid.1 + page.content_origin_y,
                    repeat: false,
                });
            }
        }
    }
    boxes
}

/// Whether every function of `cv`'s transform list translates.
pub(crate) fn translation_only(cv: &ComputedValues) -> bool {
    cv.transform.iter().all(|function| {
        matches!(
            function,
            ComputedTransformFunction::Translate(..)
                | ComputedTransformFunction::TranslateX(..)
                | ComputedTransformFunction::TranslateY(..)
        )
    })
}

/// A 2D affine matrix in double precision, as the painter computes it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Affine(pub(crate) [f64; 6]);

impl Affine {
    pub(crate) const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub(crate) fn translate(x: f64, y: f64) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub(crate) fn then(self, inner: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [ia, ib, ic, id, ie, iff] = inner.0;
        Self([
            a * ia + c * ib,
            b * ia + d * ib,
            a * ic + c * id,
            b * ic + d * id,
            a * ie + c * iff + e,
            b * ie + d * iff + f,
        ])
    }

    fn is_invertible(self) -> bool {
        let [a, b, c, d, _, _] = self.0;
        self.0.iter().all(|value| value.is_finite()) && a * d - b * c != 0.0
    }
}

/// The product of `cv`'s transform functions, with percentages resolved
/// against a `width` by `height` box. `offset` is the element's offset
/// transform about its transform origin, which stands where `offset-path`
/// places it in the list.
pub(crate) fn function_matrix(
    cv: &ComputedValues,
    width: f64,
    height: f64,
    offset: Affine,
) -> Affine {
    let skew = |x: f32, y: f32| {
        Affine([
            1.0,
            f64::from(y).to_radians().tan(),
            f64::from(x).to_radians().tan(),
            1.0,
            0.0,
            0.0,
        ])
    };
    let mut matrix = Affine::translate(0.0, 0.0);
    for function in cv.transform.iter() {
        matrix = matrix.then(match *function {
            ComputedTransformFunction::Matrix(values) => Affine(values.map(f64::from)),
            ComputedTransformFunction::Translate(..)
            | ComputedTransformFunction::TranslateX(..)
            | ComputedTransformFunction::TranslateY(..) => {
                let (x, y) = function.translation(width, height).unwrap_or_default();
                Affine::translate(x, y)
            }
            ComputedTransformFunction::Scale(x, y) => {
                Affine([f64::from(x), 0.0, 0.0, f64::from(y), 0.0, 0.0])
            }
            ComputedTransformFunction::ScaleX(x) => Affine([f64::from(x), 0.0, 0.0, 1.0, 0.0, 0.0]),
            ComputedTransformFunction::ScaleY(y) => Affine([1.0, 0.0, 0.0, f64::from(y), 0.0, 0.0]),
            ComputedTransformFunction::Rotate(angle) => {
                let (sin, cos) = f64::from(angle.0).to_radians().sin_cos();
                Affine([cos, sin, -sin, cos, 0.0, 0.0])
            }
            ComputedTransformFunction::Skew(x, y) => skew(x.0, y.0),
            ComputedTransformFunction::SkewX(x) => skew(x.0, 0.0),
            ComputedTransformFunction::SkewY(y) => skew(0.0, y.0),
            ComputedTransformFunction::OffsetPath => offset,
        });
    }
    matrix
}

/// The reference box of `cv`'s transform, as `(x, y, width, height)`, for
/// a box whose border box the painter puts at `x`, `y` with size `width` by
/// `height` (CSS Transforms 1 §6). `insets` are the border box's border and
/// padding widths, which [`transform_reference_insets`] gives only when
/// `transform-box` names the content box.
pub(crate) fn reference_box(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    insets: PaintInsets,
) -> (f64, f64, f64, f64) {
    let (top, right, bottom, left) = (
        f64::from(insets.top),
        f64::from(insets.right),
        f64::from(insets.bottom),
        f64::from(insets.left),
    );
    (
        x + left,
        y + top,
        (width - left - right).max(0.0),
        (height - top - bottom).max(0.0),
    )
}

/// How far the reference box of `cv`'s transform lies inside a border box
/// with the given `border` and `padding` widths (CSS Transforms 1 §6): their
/// sum for `transform-box: content-box` and `fill-box`, which stands for the
/// content box of a CSS box, and nothing for the values that name the border
/// box.
pub fn transform_reference_insets(
    cv: &ComputedValues,
    border: PaintInsets,
    padding: PaintInsets,
) -> PaintInsets {
    if !cv.transform_box.uses_content_box() {
        return PaintInsets::new(0.0, 0.0, 0.0, 0.0);
    }
    PaintInsets::new(
        border.top + padding.top,
        border.right + padding.right,
        border.bottom + padding.bottom,
        border.left + padding.left,
    )
}

/// [`transform_reference_insets`] for a box laid out as `layout`.
///
/// A table cell's laid-out padding also holds the room that
/// `vertical-align` leaves above and below its content; that room belongs
/// to the cell's content box, so only the cell's own padding is inset.
pub fn layout_reference_insets(
    cv: &ComputedValues,
    layout: &raikiri_layout_geometry::BoxLayout,
) -> PaintInsets {
    let insets = |edges: raikiri_layout_geometry::Edges<f32>| {
        PaintInsets::new(edges.top, edges.right, edges.bottom, edges.left)
    };
    let mut padding = layout.padding;
    if cv.display == raikiri_style::DisplayValue::TableCell {
        let own = |value: &raikiri_style::ComputedPadding, used: f32| {
            value.resolve(layout.size.width).min(used)
        };
        padding = raikiri_layout_geometry::Edges {
            top: own(&cv.padding.top, padding.top),
            right: own(&cv.padding.right, padding.right),
            bottom: own(&cv.padding.bottom, padding.bottom),
            left: own(&cv.padding.left, padding.left),
        };
    }
    transform_reference_insets(cv, insets(layout.border), insets(padding))
}

/// Whether `cv`'s transform maps its box to a degenerate shape, so that
/// nothing of the element is painted (CSS Transforms 1 §5).
pub(crate) fn is_singular(cv: &ComputedValues) -> bool {
    // The linear part does not depend on the box, and a percentage
    // translation of a finite box is finite.
    !function_matrix(cv, 1.0, 1.0, Affine::IDENTITY).is_invertible()
}

/// The transform of a box painted at `rect`, which carries `cv`'s
/// `transform`: the matrix turned about the transform origin of the box's
/// reference box, in the coordinates `rect` is in. `edges` are the box's
/// border and padding widths. Like [`element_transform`], it works on the box
/// snapped to whole pixels, as the painter does.
pub(crate) fn box_transform(
    cv: &ComputedValues,
    rect: raikiri_traits::PaintRect,
    edges: PaintInsets,
) -> PaintTransform {
    // spec: https://www.w3.org/TR/css-transforms-1/#transform-rendering
    let paint_x = f64::from(rect.x).round();
    let paint_y = f64::from(rect.y).round();
    let (paint_x, paint_y, width, height) = reference_box(
        paint_x,
        paint_y,
        f64::from(rect.x + rect.width).round() - paint_x,
        f64::from(rect.y + rect.height).round() - paint_y,
        transform_reference_insets(cv, edges, PaintInsets::new(0.0, 0.0, 0.0, 0.0)),
    );
    let origin = (
        paint_x + position_offset(cv.transform_origin.horizontal, width),
        paint_y + position_offset(cv.transform_origin.vertical, height),
    );
    let matrix = Affine::translate(origin.0, origin.1)
        .then(function_matrix(cv, width, height, Affine::IDENTITY))
        .then(Affine::translate(-origin.0, -origin.1));
    let [a, b, c, d, e, f] = matrix.0.map(|value| value as f32);
    PaintTransform::new(a, b, c, d, e, f)
}

/// The transform the painter applies to element `id` and its subtree on
/// `page`, in the coordinates the element's parent paints its content in.
///
/// `offset` is the element's own relative offset and translation, which
/// [`RunContext::box_shift`] reports; `general` says whether its transform does
/// more than translate. `ancestors` is the sum of the offsets of its
/// ancestors. `None` when the element does not move.
pub(super) fn element_transform(
    document: &Document,
    cascade: &CascadeResult,
    page: &PageFragment,
    id: usize,
    offset: (f32, f32),
    general: bool,
    ancestors: (f32, f32),
) -> Option<PaintTransform> {
    let shift = PaintTransform::translate(offset.0, offset.1);
    if !general {
        return (offset != (0.0, 0.0)).then_some(shift);
    }
    let cv = cascade.computed.get(id)?;
    let node = document.get_node(id)?;
    // An element without a placement of its own, such as a box above the
    // page whose descendants reach it, is where layout put it.
    let placed = document
        .page_projection
        .transform_boxes
        .get(page, id)
        .copied()
        .unwrap_or_else(|| {
            let (x, y) = layout_position(document, id);
            TransformBox {
                x,
                y,
                repeat: false,
            }
        });
    // spec: https://www.w3.org/TR/css-transforms-1/#transform-rendering
    // The painter turns the box about its transform origin, on the box it
    // paints: the layout box moved by every offset, in page coordinates and
    // snapped to whole pixels.
    let size = node.layout.size;
    let (dx, dy) = page.flow_shift(placed.repeat);
    let x = page.content_box.x + placed.x + ancestors.0 + offset.0 + dx;
    let y = page.content_box.y + placed.y + ancestors.1 + offset.1 + dy;
    let paint_x = f64::from(x).round();
    let paint_y = f64::from(y).round();
    let (paint_x, paint_y, width, height) = reference_box(
        paint_x,
        paint_y,
        f64::from(x + size.width).round() - paint_x,
        f64::from(y + size.height).round() - paint_y,
        layout_reference_insets(cv, &node.layout),
    );
    let origin = (
        paint_x + position_offset(cv.transform_origin.horizontal, width),
        paint_y + position_offset(cv.transform_origin.vertical, height),
    );
    // The painter applies the matrix in page coordinates, after every
    // offset; the ancestors' offsets are already applied around this one.
    let matrix = Affine::translate(
        origin.0 - f64::from(ancestors.0),
        origin.1 - f64::from(ancestors.1),
    )
    .then(function_matrix(
        cv,
        width,
        height,
        super::motion_path::offset_matrix(document, cascade, id),
    ))
    .then(Affine::translate(
        f64::from(ancestors.0) - origin.0 + f64::from(offset.0),
        f64::from(ancestors.1) - origin.1 + f64::from(offset.1),
    ));
    let [a, b, c, d, e, f] = matrix.0.map(|value| value as f32);
    Some(PaintTransform::new(a, b, c, d, e, f))
}

/// What the paint order does with element `id` on `page`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Motion {
    /// The element is painted where layout put it.
    Still,
    /// The element and its subtree are painted through this transform.
    Moved(PaintTransform),
    /// A singular transform hides the element and its subtree.
    Hidden,
}

/// The location of element `id` from the layout locations of its layout
/// ancestors, in shared flow coordinates without page cuts.
fn layout_position(document: &Document, id: usize) -> (f32, f32) {
    document
        .layout_origin_of(id)
        .map(|origin| (origin.x, origin.y))
        .unwrap_or((0.0, 0.0))
}

/// What [`element_motion`] derives from the ancestors of the elements of
/// one page, kept so that each ancestor is looked at once.
#[derive(Debug, Default)]
pub(super) struct MotionCache {
    /// The summed offsets the painter applies around each element's box.
    ancestors: HashMap<usize, (f32, f32)>,
    /// Whether the element or one of its ancestors makes fixed boxes local
    /// to it.
    fixed_container: HashMap<usize, bool>,
    /// Whether a box above the element, up to the body, clips it to a
    /// column.
    in_columns: HashMap<usize, bool>,
}

impl MotionCache {
    /// Whether element `id` is placed in the page area, as a fixed box no
    /// ancestor contains.
    pub(super) fn viewport_fixed(
        &mut self,
        document: &Document,
        cascade: &CascadeResult,
        id: usize,
    ) -> bool {
        document
            .get_node(id)
            .is_some_and(|node| node.position() == &raikiri_style::property::PositionValue::Fixed)
            && !document
                .parent_of(id)
                .is_some_and(|parent| self.fixed_container(document, cascade, parent))
    }

    /// Whether element `id` or one of its ancestors establishes a containing
    /// block for fixed boxes.
    fn fixed_container(&mut self, document: &Document, cascade: &CascadeResult, id: usize) -> bool {
        // spec: https://www.w3.org/TR/css-transforms-1/#containing-block-for-all-descendants
        let mut path = Vec::new();
        let mut contains = false;
        // Layout and the painter look for the containing block from the
        // body down, so the elements above it never contain fixed boxes.
        for node in document.inclusive_ancestors(id) {
            if let Some(&known) = self.fixed_container.get(&node) {
                contains = known;
                break;
            }
            path.push(node);
            if crate::layout::ifc::assign::is_layout_root(document, node) {
                break;
            }
        }
        for &node in path.iter().rev() {
            contains |= cascade.computed.get(node).is_some_and(|cv| {
                crate::layout::establishes_fixed_containing_block_for_layout(document, node, cv)
            });
            self.fixed_container.insert(node, contains);
        }
        contains
    }

    /// Whether a box above element `id`, up to the body, clips it to a
    /// column.
    fn in_columns(
        &mut self,
        document: &Document,
        cascade: &CascadeResult,
        context: &RunContext,
        id: usize,
    ) -> bool {
        let mut path = Vec::new();
        let mut current = id;
        let mut inside = loop {
            if let Some(&known) = self.in_columns.get(&current) {
                break known;
            }
            let parent = (Some(current) != context.body)
                .then(|| document.parent_of(current))
                .flatten();
            let Some(parent) = parent else {
                self.in_columns.insert(current, false);
                break false;
            };
            path.push(current);
            current = parent;
        };
        for &child in path.iter().rev() {
            inside |= column_clip_owner(document, cascade, context, current);
            self.in_columns.insert(child, inside);
            current = child;
        }
        inside
    }

    /// The summed offsets the painter applies to the boxes around element
    /// `id`, up to the body: a fixed box in the page area starts over.
    fn ancestors(
        &mut self,
        document: &Document,
        cascade: &CascadeResult,
        context: &RunContext,
        id: usize,
    ) -> (f32, f32) {
        let mut path = Vec::new();
        let mut current = id;
        let mut sum = loop {
            if let Some(&known) = self.ancestors.get(&current) {
                break known;
            }
            let parent = (Some(current) != context.body)
                .then(|| document.parent_of(current))
                .flatten();
            let Some(parent) = parent else {
                self.ancestors.insert(current, (0.0, 0.0));
                break (0.0, 0.0);
            };
            path.push(current);
            current = parent;
        };
        for &child in path.iter().rev() {
            let offset = cascade
                .computed
                .get(current)
                .and_then(|cv| context.box_shift(document, cascade, current, cv).ok())
                .map_or((0.0, 0.0), |shift| shift.offset);
            sum = if self.viewport_fixed(document, cascade, current) {
                offset
            } else {
                (sum.0 + offset.0, sum.1 + offset.1)
            };
            self.ancestors.insert(child, sum);
            current = child;
        }
        sum
    }
}

/// How the painter moves element `id` on `page`, as the paint order lists it.
///
/// Inside columns, the column clips are listed at the content they clip,
/// not at the element that moves; there the boxes keep their layout
/// location, and the runs carry the offsets instead (see
/// [`super::text_runs`]).
pub(super) fn element_motion(
    document: &Document,
    cascade: &CascadeResult,
    context: &RunContext,
    cache: &mut MotionCache,
    page: &PageFragment,
    id: usize,
    cv: &ComputedValues,
) -> Motion {
    if cv.transform.is_empty()
        && document.get_node(id).is_none_or(|node| {
            !matches!(
                node.position(),
                raikiri_style::property::PositionValue::Relative
                    | raikiri_style::property::PositionValue::Sticky
            )
        })
    {
        return Motion::Still;
    }
    let Ok(shift) = context.box_shift(document, cascade, id, cv) else {
        return Motion::Still;
    };
    if shift.general && is_singular(cv) {
        return Motion::Hidden;
    }
    if (shift.offset == (0.0, 0.0) && !shift.general)
        || cache.in_columns(document, cascade, context, id)
    {
        return Motion::Still;
    }
    let ancestors = if shift.general && !cache.viewport_fixed(document, cascade, id) {
        cache.ancestors(document, cascade, context, id)
    } else {
        (0.0, 0.0)
    };
    element_transform(
        document,
        cascade,
        page,
        id,
        shift.offset,
        shift.general,
        ancestors,
    )
    .map_or(Motion::Still, Motion::Moved)
}

/// Where the painter draws the content of an element on one page.
#[derive(Debug, Clone, Copy)]
struct Space {
    /// The transforms the paint order lists around the element, composed;
    /// `None` when a singular transform hides it.
    transform: Option<PaintTransform>,
    /// The offsets of the boxes inside columns down to the element, which
    /// move text lines rather than the boxes (see [`super::text_runs`]).
    columns: (f32, f32),
    /// Whether the element's own transform is singular.
    singular: bool,
}

/// The paint spaces of the elements of one page, each found once, so that
/// looking up many nodes costs time linear in the size of the tree.
#[derive(Debug)]
pub(super) struct PageMotion<'a> {
    document: &'a Document,
    cascade: &'a CascadeResult,
    page: &'a PageFragment,
    cache: MotionCache,
    spaces: HashMap<usize, Space>,
    /// Whether a singular transform moves nothing instead of hiding the
    /// subtree, so that a hidden subtree keeps the motions inside it.
    reveal: bool,
}

impl<'a> PageMotion<'a> {
    pub(super) fn new(
        document: &'a Document,
        cascade: &'a CascadeResult,
        page: &'a PageFragment,
    ) -> Self {
        Self {
            document,
            cascade,
            page,
            cache: MotionCache::default(),
            spaces: HashMap::new(),
            reveal: false,
        }
    }

    /// Like [`Self::new`], but a singular transform counts as no transform,
    /// so that [`Self::transform`] places the nodes a singular transform
    /// hides where they would be drawn without it.
    pub(super) fn revealing(
        document: &'a Document,
        cascade: &'a CascadeResult,
        page: &'a PageFragment,
    ) -> Self {
        Self {
            reveal: true,
            ..Self::new(document, cascade, page)
        }
    }

    /// The transform the painter draws the placement of node `id` through:
    /// the transforms the paint order lists around the node, composed. Text
    /// takes those of the element it is in and, inside columns, the offsets
    /// that move its lines. A node outside the body, which the paint order
    /// does not list, is drawn where layout put it. `None` when a singular
    /// transform hides the node.
    pub(super) fn transform(&mut self, id: usize) -> Option<PaintTransform> {
        let text = self
            .document
            .get_node(id)
            .is_some_and(|node| node.kind() != raikiri_traits::NodeKind::Element);
        let element = if text {
            self.document.parent_of(id)
        } else {
            Some(id)
        };
        let Some(space) = element.map(|element| self.space(element)) else {
            return Some(PaintTransform::IDENTITY); // cov:ignore: placed text always has a parent
        };
        Self::placement(space, text)
    }

    /// Like [`Self::transform`], for a motion made with [`Self::revealing`],
    /// with whether the node's own transform is singular: never for text.
    pub(super) fn revealed(&mut self, id: usize) -> Option<(PaintTransform, bool)> {
        let text = self
            .document
            .get_node(id)
            .is_some_and(|node| node.kind() != raikiri_traits::NodeKind::Element);
        let element = if text {
            self.document.parent_of(id)
        } else {
            Some(id)
        };
        // The document node, which has no parent, is where layout put it.
        let Some(space) = element.map(|element| self.space(element)) else {
            return Some((PaintTransform::IDENTITY, false));
        };
        Some((Self::placement(space, text)?, space.singular && !text))
    }

    /// The transform a node in `space` is drawn through.
    fn placement(space: Space, text: bool) -> Option<PaintTransform> {
        let transform = space.transform?;
        Some(if text && space.columns != (0.0, 0.0) {
            transform * PaintTransform::translate(space.columns.0, space.columns.1)
        } else {
            transform
        })
    }

    /// The paint space of element `id`, from the nearest ancestor whose
    /// space is known.
    fn space(&mut self, id: usize) -> Space {
        let body = self.document.page_projection.run_context.body;
        let mut path = Vec::new();
        let identity = Space {
            transform: Some(PaintTransform::IDENTITY),
            columns: (0.0, 0.0),
            singular: false,
        };
        let mut ancestors = self.document.inclusive_ancestors(id);
        let mut space = loop {
            let Some(node) = ancestors.next() else {
                // Above the body, where the paint order starts, nothing moves.
                path.clear();
                break identity;
            };
            if let Some(&known) = self.spaces.get(&node) {
                break known;
            }
            path.push(node);
            if Some(node) == body {
                break identity;
            }
        };
        for &node in path.iter().rev() {
            space = self.child_space(space, node);
            self.spaces.insert(node, space);
        }
        space
    }

    /// The space of `node` inside its parent's `space`, as the paint order
    /// derives it.
    fn child_space(&mut self, space: Space, node: usize) -> Space {
        let Some(mut transform) = space.transform else {
            return Space {
                singular: false,
                ..space
            };
        };
        let (document, cascade) = (self.document, self.cascade);
        if document
            .get_node(node)
            .is_none_or(|node| node.kind() != raikiri_traits::NodeKind::Element)
        {
            return space; // cov:ignore: the walk visits elements only
        }
        let Some(cv) = cascade.computed.get(node) else {
            return space; // cov:ignore: the cascade has a value for every arena node
        };
        let context = &document.page_projection.run_context;
        let mut columns = space.columns;
        // As in the paint order: a fixed box in the page area leaves the
        // relative offsets around it.
        if self.cache.viewport_fixed(document, cascade, node) {
            if transform != PaintTransform::IDENTITY {
                transform = transform * PaintTransform::translate(-transform.e, -transform.f);
            }
            columns = (0.0, 0.0);
        }
        if self.cache.in_columns(document, cascade, context, node)
            && let Ok(shift) = context.box_shift(document, cascade, node, cv)
            && !shift.general
        {
            columns = (columns.0 + shift.offset.0, columns.1 + shift.offset.1);
        }
        let motion = element_motion(
            document,
            cascade,
            context,
            &mut self.cache,
            self.page,
            node,
            cv,
        );
        let transform = match motion {
            Motion::Still => Some(transform),
            Motion::Moved(own) => Some(transform * own),
            Motion::Hidden => self.reveal.then_some(transform),
        };
        Space {
            transform,
            columns,
            singular: motion == Motion::Hidden,
        }
    }
}
