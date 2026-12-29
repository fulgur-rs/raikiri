//! The clip shape, blend mode and filter of the group an element paints its
//! subtree in: `clip-path` (CSS Masking 1 §5.1), `mix-blend-mode` (CSS
//! Compositing and Blending 1 §3.4.1) and `filter` (Filter Effects 1 §5).

use anyrender::filters::{Filter, FilterEffect};
use anyrender::recording::{GlyphRunCommand, LayerCommand, RenderCommand};
use anyrender::{Paint, Scene};
use kurbo::{BezPath, PathEl, Point, Rect, Shape};
use peniko::{BlendMode, Color, Compose, Fill, Mix};
use raikiri_dom::shape_geometry::{ResolvedShape, ShapeLengths, resolve_basic_shape};
use raikiri_layout_geometry::Edges;
use raikiri_style::property::{
    BasicShape, BorderShape, BorderShapeBox, BorderShapeItem, ClipPath, FillRule, FilterFunction,
    GeometryBox, MixBlendMode, TextShadowColor,
};
use raikiri_style::{
    ComputedBorderRadius, ComputedLengthPercentage, ComputedValues, ResolveContext,
    resolve_length_percentage, resolve_text_shadow_item, used_line_height_length,
};
use std::sync::Arc;

/// The `<blend-mode>` of `mix-blend-mode` as the mix of a layer.
pub(super) fn blend_mix(mode: MixBlendMode) -> Mix {
    match mode {
        MixBlendMode::Multiply => Mix::Multiply,
        MixBlendMode::Screen => Mix::Screen,
        MixBlendMode::Overlay => Mix::Overlay,
        MixBlendMode::Darken => Mix::Darken,
        MixBlendMode::Lighten => Mix::Lighten,
        MixBlendMode::ColorDodge => Mix::ColorDodge,
        MixBlendMode::ColorBurn => Mix::ColorBurn,
        MixBlendMode::HardLight => Mix::HardLight,
        MixBlendMode::SoftLight => Mix::SoftLight,
        MixBlendMode::Difference => Mix::Difference,
        MixBlendMode::Exclusion => Mix::Exclusion,
        MixBlendMode::Hue => Mix::Hue,
        MixBlendMode::Saturation => Mix::Saturation,
        MixBlendMode::Color => Mix::Color,
        MixBlendMode::Luminosity => Mix::Luminosity,
        _ => Mix::Normal,
    }
}

/// The boxes of an element that `clip-path` can take its reference box from.
pub(super) struct ReferenceBoxes {
    /// The border box.
    pub(super) border_box: Rect,
    /// The widths of the borders.
    pub(super) border: Edges<f32>,
    /// The padding.
    pub(super) padding: Edges<f32>,
    /// The margins.
    pub(super) margin: Edges<f32>,
    /// The used `border-radius` of the border box.
    pub(super) border_radius: ComputedBorderRadius,
}

impl ReferenceBoxes {
    /// The box `geometry_box` names. An HTML element has no SVG boxes: the
    /// `fill-box` is its content box, and the `stroke-box` and `view-box`
    /// its border box (CSS Masking 1 §5.1).
    fn rect(&self, geometry_box: GeometryBox) -> Rect {
        match geometry_box {
            GeometryBox::PaddingBox => inset(self.border_box, self.border),
            GeometryBox::ContentBox | GeometryBox::FillBox => {
                inset(inset(self.border_box, self.border), self.padding)
            }
            GeometryBox::MarginBox => outset(self.border_box, self.margin),
            _ => self.border_box,
        }
    }

    /// The box `reference` of `border-shape` names: `half-border-box` lies
    /// halfway between the border box and the padding box (CSS Borders 4
    /// §7.3).
    fn shape_box(&self, reference: BorderShapeBox) -> Rect {
        match reference {
            BorderShapeBox::HalfBorderBox => {
                let border = self.border;
                inset(
                    self.border_box,
                    Edges {
                        top: border.top / 2.0,
                        right: border.right / 2.0,
                        bottom: border.bottom / 2.0,
                        left: border.left / 2.0,
                    },
                )
            }
            BorderShapeBox::Geometry(geometry_box) => self.rect(geometry_box),
        }
    }

    /// The shape of the box `geometry_box` names, with the corners the
    /// border radius gives that box (CSS Backgrounds 3 §4.3).
    fn rounded(&self, geometry_box: GeometryBox) -> BezPath {
        let border_box = self.border_box;
        let shaped =
            super::used_border_radii(&self.border_radius, border_box.width(), border_box.height());
        let radii = *shaped;
        let rect = self.rect(geometry_box);
        // The edges of `rect` measured outward from the border box.
        let grow = [
            border_box.x0 - rect.x0,
            border_box.y0 - rect.y0,
            rect.x1 - border_box.x1,
            rect.y1 - border_box.y1,
        ];
        let corners = [(0, 1), (2, 1), (2, 3), (0, 3)];
        let radii: [[f64; 2]; 4] = std::array::from_fn(|index| {
            let [x, y] = radii[index];
            let (dx, dy) = corners[index];
            if x == 0.0 || y == 0.0 {
                return [0.0; 2];
            }
            let x = (x + grow[dx]).max(0.0);
            let y = (y + grow[dy]).max(0.0);
            if x == 0.0 || y == 0.0 {
                [0.0; 2]
            } else {
                [x, y]
            }
        });
        // Shaped corners follow the curves of the border box moved to the
        // edges of `rect`.
        let radii = shaped.inset(radii, (-grow[0], -grow[1], -grow[2], -grow[3]));
        super::rounded_rect_path(rect.x0, rect.y0, rect.x1, rect.y1, radii)
    }
}

fn inset(rect: Rect, edges: Edges<f32>) -> Rect {
    let x0 = rect.x0 + f64::from(edges.left);
    let y0 = rect.y0 + f64::from(edges.top);
    Rect::new(
        x0,
        y0,
        (rect.x1 - f64::from(edges.right)).max(x0),
        (rect.y1 - f64::from(edges.bottom)).max(y0),
    )
}

fn outset(rect: Rect, edges: Edges<f32>) -> Rect {
    Rect::new(
        rect.x0 - f64::from(edges.left),
        rect.y0 - f64::from(edges.top),
        rect.x1 + f64::from(edges.right),
        rect.y1 + f64::from(edges.bottom),
    )
}

/// The `filter` (or `backdrop-filter`) `functions` of `cv` as the filter of
/// a layer, the functions applied one after the other (Filter Effects 1 §5),
/// with lengths in the space of the element. `None` when it has no filter, or when the
/// chain references an SVG filter, which is not supported: a reference to a
/// filter that does not exist leaves the element unfiltered, which is also
/// what this draws.
pub(super) fn css_filter(
    cv: &ComputedValues,
    functions: &[FilterFunction],
    root: &ComputedValues,
    viewport: (f32, f32),
) -> Option<Arc<Filter>> {
    if functions.is_empty() {
        return None;
    }
    let context = ResolveContext::with_root_line_height(
        root.font_size,
        used_line_height_length(root.line_height, root.font_size),
    )
    .with_viewport(viewport.0, viewport.1);
    let line_height = used_line_height_length(cv.line_height, cv.font_size);
    // Filter Effects 1 §6.1: amounts past 100% clamp to 1 for these.
    let unit = |amount: f32| amount.min(1.0);
    let mut effects: Vec<FilterEffect> = Vec::new();
    // The square of the standard deviation of the blurs just before the
    // current function: Gaussian blurs one after the other are one blur whose
    // variance is the sum of theirs, which runs once over the image.
    let mut variance: Option<f64> = None;
    for function in functions {
        if let FilterFunction::Blur(length) = function {
            let px = resolve_length_percentage(*length, cv.font_size, line_height, &context);
            #[rustfmt::skip]
            let ComputedLengthPercentage::Px(px) = px else { return None };
            *variance.get_or_insert(0.0) += f64::from(px.max(0.0)).powi(2);
            continue;
        }
        if let Some(variance) = variance.take() {
            effects.push(FilterEffect::blur(variance.sqrt() as f32));
        }
        effects.push(match function {
            FilterFunction::Brightness(amount) => FilterEffect::brightness(*amount),
            FilterFunction::Contrast(amount) => FilterEffect::contrast(*amount),
            FilterFunction::Grayscale(amount) => FilterEffect::grayscale(unit(*amount)),
            FilterFunction::HueRotate(angle) => FilterEffect::hue_rotate(angle.0.to_radians()),
            FilterFunction::Invert(amount) => FilterEffect::invert(unit(*amount)),
            FilterFunction::Opacity(amount) => FilterEffect::opacity(unit(*amount)),
            FilterFunction::Saturate(amount) => FilterEffect::saturate(*amount),
            FilterFunction::Sepia(amount) => FilterEffect::sepia(unit(*amount)),
            FilterFunction::DropShadow(shadow) => {
                // The third length is the standard deviation of the blur,
                // not a blur radius as for `box-shadow`.
                let shadow = resolve_text_shadow_item(*shadow, cv.font_size, line_height, &context);
                let color = match shadow.color {
                    TextShadowColor::Resolved(color) => color,
                    _ => cv.color,
                };
                FilterEffect::drop_shadow(
                    shadow.offset_x.px(),
                    shadow.offset_y.px(),
                    shadow.blur_radius.px().max(0.0),
                    peniko::Color::from_rgba8(color.r, color.g, color.b, color.a),
                )
            }
            _ => return None,
        });
    }
    if let Some(variance) = variance {
        effects.push(FilterEffect::blur(variance.sqrt() as f32));
    }
    Some(Arc::new(Filter::linear_list(effects.into_iter())))
}

/// A clip shape and the rule that fills it.
pub(super) type ClipShape = (BezPath, Fill);

/// The fill rule `rule` names.
fn fill(rule: FillRule) -> Fill {
    if matches!(rule, FillRule::EvenOdd) {
        Fill::EvenOdd
    } else {
        Fill::NonZero
    }
}

/// The shape `clip-path` of `cv` clips the element to, in the coordinates of
/// `boxes`, and its fill rule, or `None` when it clips nothing. `root` is the
/// style of the root element, which `rem` and `rlh` lengths resolve against.
///
/// `outline` gives the outline of the SVG `clipPath` a `url()` names, for a
/// box of the size of the border box at the origin.
pub(super) fn clip_path_shape(
    cv: &ComputedValues,
    boxes: &ReferenceBoxes,
    root: &ComputedValues,
    viewport: (f32, f32),
    outline: impl FnOnce(&str, f64, f64) -> Option<ClipShape>,
) -> Option<ClipShape> {
    let (shape, geometry_box) = match &cv.clip_path {
        ClipPath::GeometryBox(geometry_box) => {
            return Some((boxes.rounded(*geometry_box), Fill::NonZero));
        }
        // CSS Masking 1 §5.1: the user space of an element that has a CSS
        // layout box has its origin at the reference box, the border box.
        ClipPath::Url(url) => {
            let border_box = boxes.border_box;
            let (mut path, rule) = outline(url, border_box.width(), border_box.height())?;
            path.apply_affine(kurbo::Affine::translate((border_box.x0, border_box.y0)));
            return Some((path, rule));
        }
        ClipPath::BasicShape {
            shape,
            geometry_box,
        } => (&**shape, geometry_box.unwrap_or(GeometryBox::BorderBox)),
        _ => return None,
    };
    let rect = boxes.rect(geometry_box);
    let context = resolve_context(root, viewport);
    let lengths = shape_lengths(cv, &context);
    basic_shape_path(shape, rect, &lengths, 0.0)
}

/// The paths of the `border-shape` of `cv`, in the coordinates of `boxes`,
/// or `None` for `none` (CSS Borders 4 §7) and for a shape that the parser
/// does not produce. `root` is the style of the root
/// element, which `rem` and `rlh` lengths resolve against.
pub(super) fn border_shape_paths(
    cv: &ComputedValues,
    boxes: &ReferenceBoxes,
    root: &ComputedValues,
    viewport: (f32, f32),
) -> Option<BorderShapePaths> {
    let BorderShape::Shapes(shapes) = &cv.border_shape else {
        return None;
    };
    let context = resolve_context(root, viewport);
    let lengths = shape_lengths(cv, &context);
    let path = |item: &BorderShapeItem, reference, shrink| {
        basic_shape_path(&item.shape, boxes.shape_box(reference), &lengths, shrink)
    };
    let outer = path(&shapes.outer, shapes.outer_box(), 0.0)?;
    let inner = match shapes.inner.as_ref().zip(shapes.inner_box()) {
        Some((inner, reference)) => Some(path(inner, reference, 0.0)?),
        None => None,
    };
    // A single shape is stroked along its middle, so the inside edge of the
    // border is half its width inside the shape (CSS Borders 4 §7.2).
    let content = match &inner {
        Some(inner) => inner.clone(),
        None => {
            let width = f64::from(super::border_shape::relevant_side(cv).width().px());
            path(&shapes.outer, shapes.outer_box(), width / 2.0)?
        }
    };
    Some(BorderShapePaths {
        outer,
        inner,
        content,
        outer_shape: OuterShape {
            shape: shapes.outer.shape.clone(),
            rect: boxes.shape_box(shapes.outer_box()),
            font_size: lengths.font_size,
            line_height: lengths.line_height,
            context,
        },
    })
}

/// The paths of a `border-shape`: the shape a single shape strokes, or the
/// outer and inner boundaries of the border between two.
pub(super) struct BorderShapePaths {
    /// The first shape and its fill rule.
    pub(super) outer: ClipShape,
    /// The second shape and its fill rule, when there are two.
    pub(super) inner: Option<ClipShape>,
    /// The inside edge of the border, which clips the overflow: the second
    /// shape, or the inside edge of the stroke along a single one.
    pub(super) content: ClipShape,
    /// The first shape as written, which moves outward exactly.
    pub(super) outer_shape: OuterShape,
}

/// The first shape of a `border-shape` with what resolves it: its
/// reference box and the lengths of the element and the page.
pub(super) struct OuterShape {
    shape: BasicShape,
    rect: Rect,
    font_size: raikiri_style::ComputedLength,
    line_height: Option<raikiri_style::ComputedLength>,
    context: ResolveContext,
}

impl OuterShape {
    /// The outline of the shape moved `by` outward, as a stroke along it
    /// has its outside edge, or `None` for a shape the parser does not
    /// produce.
    pub(super) fn grown(&self, by: f64) -> Option<ClipShape> {
        let lengths = ShapeLengths {
            font_size: self.font_size,
            line_height: self.line_height,
            context: &self.context,
        };
        basic_shape_path(&self.shape, self.rect, &lengths, -by)
    }
}

/// The root and viewport lengths of a shape on a page of the size
/// `viewport` whose root element has the style `root`.
fn resolve_context(root: &ComputedValues, viewport: (f32, f32)) -> ResolveContext {
    ResolveContext::with_root_line_height(
        root.font_size,
        used_line_height_length(root.line_height, root.font_size),
    )
    .with_viewport(viewport.0, viewport.1)
}

/// What resolves the lengths of a shape on an element with the style `cv`.
fn shape_lengths<'a>(cv: &ComputedValues, context: &'a ResolveContext) -> ShapeLengths<'a> {
    ShapeLengths {
        font_size: cv.font_size,
        line_height: used_line_height_length(cv.line_height, cv.font_size),
        context,
    }
}

/// The outline of `shape` in the reference box `rect`, moved `shrink` inward
/// along its normals, and its fill rule, or `None` for a shape that the
/// parser does not produce. A `path()` that moves has its curves flattened.
fn basic_shape_path(
    shape: &BasicShape,
    rect: Rect,
    lengths: &ShapeLengths<'_>,
    shrink: f64,
) -> Option<ClipShape> {
    let (path, rule) = match resolve_basic_shape(shape, rect, lengths)? {
        // The inner parallel of an elliptical curve is no ellipse, so a shape
        // with one moves as a path.
        ResolvedShape::Inset { rect, radii }
            if shrink != 0.0 && radii.iter().any(|corner| corner[0] != corner[1]) =>
        {
            let path = super::rounded_rect_path(rect.x0, rect.y0, rect.x1, rect.y1, radii);
            (shrink_path(&path, shrink, Fill::NonZero), FillRule::NonZero)
        }
        ResolvedShape::Inset { rect, radii } => {
            let rect = shrink_rect(rect, shrink);
            // A square corner stays square as the edge moves out.
            let radii = radii.map(|corner| {
                corner.map(|radius| {
                    if radius > 0.0 {
                        (radius - shrink).max(0.0)
                    } else {
                        0.0
                    }
                })
            });
            (
                super::rounded_rect_path(rect.x0, rect.y0, rect.x1, rect.y1, radii),
                FillRule::NonZero,
            )
        }
        ResolvedShape::Circle { center, radius } => (
            kurbo::Circle::new(center, (radius - shrink).max(0.0)).to_path(0.1),
            FillRule::NonZero,
        ),
        ResolvedShape::Ellipse { center, radii } => {
            let path = kurbo::Ellipse::new(center, radii, 0.0).to_path(0.1);
            let path = if shrink == 0.0 {
                path
            } else {
                shrink_path(&path, shrink, Fill::NonZero)
            };
            (path, FillRule::NonZero)
        }
        ResolvedShape::Polygon(points, rule) => {
            let mut path = BezPath::new();
            add_polygon(&mut path, &polygon_corners(points));
            if shrink != 0.0 {
                path = shrink_path(&path, shrink, fill(rule));
            }
            (path, rule)
        }
        resolved => {
            // Kept on one line: its `else` only serves shapes that a later
            // version may add.
            #[rustfmt::skip]
            let ResolvedShape::Path(path, rule) = resolved else { return None };
            if shrink == 0.0 {
                (path, rule)
            } else {
                (shrink_path(&path, shrink, fill(rule)), rule)
            }
        }
    };
    Some((path, fill(rule)))
}

/// `rect` with each edge moved `shrink` inward, no smaller than its center.
fn shrink_rect(rect: Rect, shrink: f64) -> Rect {
    let center = rect.center();
    Rect::new(
        (rect.x0 + shrink).min(center.x),
        (rect.y0 + shrink).min(center.y),
        (rect.x1 - shrink).max(center.x),
        (rect.y1 - shrink).max(center.y),
    )
}

/// The polygon `points` with each edge moved `shrink` toward its inside,
/// with the new corners where neighbouring edges meet, as a mitred stroke
/// along it has its inside edge. An inside that the moved edges close up is
/// empty.
#[cfg(test)]
pub(super) fn shrink_polygon(points: Vec<Point>, shrink: f64) -> Vec<Point> {
    let corners = polygon_corners(points);
    if shrink == 0.0 || corners.len() < 3 {
        return corners;
    }
    // Positive area: the inside is on the left of each edge, in the
    // coordinates the points are in.
    let side = if signed_area(&corners) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let outline = offset_polygon(&corners, shrink * side);
    bounding_loops(&[outline], |winding| winding * side as i32 > 0)
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// The outline `path` moved `shrink` toward the inside of the region it
/// fills under `rule`, its curves flattened. The outline is first cut where
/// its edges cross, and only the pieces with the inside on one side are
/// kept: these bound the region, whatever way its parts wind, cross
/// themselves or overlap. A part of the inside the moved edges close up,
/// and a part where moved loops overlap outside the region, is left out.
pub(super) fn shrink_path(path: &BezPath, shrink: f64, rule: Fill) -> BezPath {
    let mut parts: Vec<Vec<Point>> = Vec::new();
    kurbo::flatten(path, 0.1, |element| match element {
        PathEl::MoveTo(point) => parts.push(vec![point]),
        // A path always starts with a move.
        PathEl::LineTo(point) => parts
            .last_mut()
            .into_iter()
            .for_each(|part| part.push(point)),
        _ => {}
    });
    // Points a hair apart, which flattening leaves where a curve closes a
    // part, are one corner.
    let parts: Vec<Vec<Point>> = parts
        .into_iter()
        .map(|mut part| {
            part.dedup_by(|point, previous| point.distance(*previous) < 1e-6);
            while part.len() > 1 && part[0].distance(part[part.len() - 1]) < 1e-6 {
                part.pop();
            }
            part
        })
        .filter(|part| part.len() >= 3)
        .collect();
    let loops = bounding_loops(&parts, |winding| match rule {
        Fill::NonZero => winding != 0,
        Fill::EvenOdd => winding % 2 != 0,
    });
    // Each loop moves on its own, so loops that end up crossing, such as
    // two holes that grow into each other, overlap. The region is where the
    // moved loops wind the way a bounding loop winds around its inside, so
    // their overlaps are resolved the same way once more.
    let moved: Vec<Vec<Point>> = loops
        .iter()
        .map(|corners| offset_polygon(corners, shrink))
        .collect();
    let mut shrunk = BezPath::new();
    for corners in bounding_loops(&moved, |winding| winding > 0) {
        add_polygon(&mut shrunk, &corners);
    }
    shrunk
}

/// The loops that bound the region of `parts` where `filled` holds for the
/// summed winding number, each turned to have that region on its left, the
/// side [`offset_polygon`] moves an edge to, so that it winds once around
/// it. Edges are cut where they cross unless there are too many of them.
fn bounding_loops(parts: &[Vec<Point>], filled: impl Fn(i32) -> bool) -> Vec<Vec<Point>> {
    // Past this many edges, the edges are not cut where they cross.
    const MAX_CUT_EDGES: usize = 2048;
    let filled = |point: Point| filled(parts.iter().map(|part| winding_number(part, point)).sum());
    let edges: Vec<(Point, Point)> = parts
        .iter()
        .flat_map(|part| (0..part.len()).map(|index| (part[index], part[(index + 1) % part.len()])))
        .collect();
    let mut cuts: Vec<Vec<(f64, Point)>> = vec![Vec::new(); edges.len()];
    if edges.len() <= MAX_CUT_EDGES {
        for first in 0..edges.len() {
            for second in first + 1..edges.len() {
                if let Some((along_first, along_second, point)) =
                    crossing(edges[first], edges[second])
                {
                    cuts[first].push((along_first, point));
                    cuts[second].push((along_second, point));
                }
                // An edge also ends on another, where moved loops meet along
                // a line.
                for (on, other) in [(first, second), (second, first)] {
                    for point in [edges[other].0, edges[other].1] {
                        if let Some(along) = lies_within(edges[on], point) {
                            cuts[on].push((along, point));
                        }
                    }
                }
            }
        }
    }
    // Each piece that bounds the region, turned to have the inside on its
    // left.
    let mut pieces: Vec<(Point, Point)> = Vec::new();
    for (&(start, end), mut cut) in edges.iter().zip(cuts) {
        cut.sort_by(|a, b| a.0.total_cmp(&b.0));
        let along = end - start;
        let left = kurbo::Vec2::new(-along.y, along.x).normalize() * 1e-3;
        let mut from = start;
        // Crossings at one point leave a piece of no length, which joins
        // the loop it lies on at no corner of its own.
        for to in cut.into_iter().map(|(_, point)| point).chain([end]) {
            let middle = from.midpoint(to);
            match (filled(middle + left), filled(middle - left)) {
                (true, false) => pieces.push((from, to)),
                (false, true) => pieces.push((to, from)),
                _ => {}
            }
            from = to;
        }
    }
    // The pieces join end to end into the loops that bound the region.
    let key = |point: Point| (point.x.to_bits(), point.y.to_bits());
    // Edges along one line leave the piece they share once for each.
    let mut seen = std::collections::HashSet::new();
    pieces.retain(|piece| seen.insert((key(piece.0), key(piece.1))));
    let mut starting: std::collections::HashMap<(u64, u64), Vec<usize>> =
        std::collections::HashMap::new();
    for (index, piece) in pieces.iter().enumerate() {
        starting.entry(key(piece.0)).or_default().push(index);
    }
    let mut used = vec![false; pieces.len()];
    let mut loops = Vec::new();
    for first in 0..pieces.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let mut corners = vec![pieces[first].0];
        let mut at = pieces[first].1;
        let next = |at: Point, used: &[bool]| {
            starting
                .get(&key(at))
                .and_then(|next| next.iter().copied().find(|&next| !used[next]))
        };
        while let Some(next) = (at != corners[0]).then(|| next(at, &used)).flatten() {
            used[next] = true;
            corners.push(at);
            at = pieces[next].1;
        }
        // The boundary of a region comes into each corner as often as it
        // leaves it, so the chain comes back to its start.
        loops.push(polygon_corners(corners));
    }
    loops
}

/// Where the edges `first` and `second` cross, as the fraction of each that
/// lies before the crossing and the point itself; `None` when they do not
/// cross or only touch.
fn crossing(first: (Point, Point), second: (Point, Point)) -> Option<(f64, f64, Point)> {
    let ((a, b), (c, d)) = (first, second);
    let side = |from: Point, to: Point, point: Point| (to - from).cross(point - from);
    let crosses = side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0;
    crosses.then(|| {
        let denominator = (b - a).cross(d - c);
        let along_first = (c - a).cross(d - c) / denominator;
        let along_second = (c - a).cross(b - a) / denominator;
        (along_first, along_second, a + (b - a) * along_first)
    })
}

/// How far along `edge` the `point` lies, when it lies on the edge within a
/// hair and short of either end.
fn lies_within(edge: (Point, Point), point: Point) -> Option<f64> {
    let (start, end) = edge;
    let along = end - start;
    let length = along.hypot();
    let at = (point - start).dot(along) / (length * length);
    let off = along.cross(point - start).abs() / length;
    (off < 1e-6 && at * length > 1e-6 && (1.0 - at) * length > 1e-6).then_some(at)
}

/// How many times the polygon `corners` winds around `point`, counting
/// turns to the left as positive.
fn winding_number(corners: &[Point], point: Point) -> i32 {
    (0..corners.len())
        .map(|index| {
            let (a, b) = (corners[index], corners[(index + 1) % corners.len()]);
            let side = (b - a).cross(point - a);
            if a.y <= point.y && b.y > point.y && side > 0.0 {
                1
            } else if b.y <= point.y && a.y > point.y && side < 0.0 {
                -1
            } else {
                0
            }
        })
        .sum()
}

/// Adds the closed polygon `points` to `path`, nothing when it has none.
fn add_polygon(path: &mut BezPath, points: &[Point]) {
    let corners = points
        .iter()
        .enumerate()
        .map(|(index, &point)| match index {
            0 => PathEl::MoveTo(point),
            _ => PathEl::LineTo(point),
        });
    path.extend(corners.chain(points.first().map(|_| PathEl::ClosePath)));
}

/// The corners of the polygon `points`, without repeated points and without
/// a last point that closes it.
fn polygon_corners(mut points: Vec<Point>) -> Vec<Point> {
    points.dedup();
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    points
}

#[cfg(test)]
/// Twice the signed area of the polygon `corners`.
fn signed_area(corners: &[Point]) -> f64 {
    (0..corners.len())
        .map(|index| {
            let (a, b) = (corners[index], corners[(index + 1) % corners.len()]);
            a.to_vec2().cross(b.to_vec2())
        })
        .sum()
}

/// The outline of the polygon `corners` with each edge moved `left` to its
/// left, as the inside edge of a mitred stroke of width `2 * left` along it
/// runs (CSS Borders 4 §7: the stroke of a shape). Where the polygon turns
/// away from the moved side, the moved edges are extended to meet; where it
/// turns toward it, they cross, and the corner is where they cross while
/// both edges still have length there. Otherwise the outline goes back
/// through the corner between them, and the loop that leaves winds the
/// other way. The region the stroke leaves inside the polygon is where the
/// outline winds positively, which [`bounding_loops`] resolves.
fn offset_polygon(corners: &[Point], left: f64) -> Vec<Point> {
    let count = corners.len();
    let edge = |index: usize| corners[(index + 1) % count] - corners[index];
    let lengths: Vec<f64> = (0..count).map(|index| edge(index).hypot()).collect();
    let moved = |vector: kurbo::Vec2| kurbo::Vec2::new(-vector.y, vector.x) * left;
    // At each corner: the moved ends of the edge that comes in and of the
    // one that goes out, their directions, and how far before the one end
    // and after the other start the moved edges, as lines, meet.
    let joins: Vec<_> = (0..count)
        .map(|index| {
            let previous = (index + count - 1) % count;
            let before = edge(previous) / lengths[previous];
            let after = edge(index) / lengths[index];
            let (end, start) = (
                corners[index] + moved(before),
                corners[index] + moved(after),
            );
            let cross = before.cross(after);
            let meet = (cross.abs() > 1e-9).then(|| {
                (
                    (end - start).cross(after) / cross,
                    (start - end).cross(before) / cross,
                )
            });
            let straight = before.dot(after) > 0.0;
            (
                end,
                start,
                before,
                cross * left.signum() > 0.0,
                meet,
                straight,
            )
        })
        .collect();
    let mut outline = Vec::with_capacity(count * 3);
    for (index, &(end, start, before, toward, meet, straight)) in joins.iter().enumerate() {
        let corner = corners[index];
        // How far the corners at the other ends cut the two edges back.
        let cut = |index: usize, at: usize| {
            let (_, _, _, toward, meet, _) = joins[index];
            meet.filter(|_| toward)
                .map_or(0.0, |meet| [meet.0, meet.1][at])
        };
        let previous = (index + count - 1) % count;
        let fits = |(back, on): (f64, f64)| {
            back + cut(previous, 1) <= lengths[previous]
                && on + cut((index + 1) % count, 0) <= lengths[index]
        };
        match meet {
            // The moved edges meet past the corner, or cross where both
            // still run.
            Some(meet) if !toward || fits(meet) => outline.push(end - before * meet.0),
            // Straight on.
            None if straight => outline.push(start),
            // They cross past where one of them ends, or the outline goes
            // back the way it came: through the corner, which leaves a loop
            // that winds the other way.
            _ => outline.extend([end, corner, start]),
        }
    }
    outline
}

#[cfg(test)]
mod tests;

/// The glyphs of `content` as a mask: its text runs in opaque black, under
/// the clips and opacity groups they were painted in, and nothing else. The
/// walk that records the content paints no text shadows (see
/// `PaintWalk::paints_text_shadows`). A `background-clip: text` layer shows only where the mask covers
/// (CSS Backgrounds 4 §2.6), whatever color the text is painted in.
pub(super) fn glyph_mask(content: &Scene) -> Scene {
    let mut commands = Vec::new();
    // The depth inside a layer left out: the mask of a nested text-clipped
    // box, whose glyphs are already in the content that follows it, or a
    // layer that only blurs: an element blurred by its filter, whose glyphs
    // blur away. The glyphs of an element under another filter are
    // kept, unfiltered.
    let only_blurs = |filter: &anyrender::filters::Filter| matches!(filter.nodes(), [node] if matches!(node.effect, FilterEffect::GaussianBlur(_)));
    let mut nested_mask = 0usize;
    for command in &content.commands {
        let kept = match command {
            RenderCommand::PushLayer(layer)
                if nested_mask > 0
                    || layer.blend.compose == Compose::DestIn
                    || layer.filter.as_deref().is_some_and(only_blurs) =>
            {
                nested_mask += 1;
                None
            }
            RenderCommand::PushClipLayer(_) if nested_mask > 0 => {
                nested_mask += 1;
                None
            }
            RenderCommand::PopLayer if nested_mask > 0 => {
                nested_mask -= 1;
                None
            }
            _ if nested_mask > 0 => None,
            // A layer keeps its clip and its opacity, without its blend or
            // filters, so translucent text masks the background partly.
            RenderCommand::PushLayer(layer) => Some(RenderCommand::PushLayer(LayerCommand {
                blend: BlendMode::default(),
                filter: None,
                backdrop_filter: None,
                ..layer.clone()
            })),
            RenderCommand::GlyphRun(run) => Some(RenderCommand::GlyphRun(GlyphRunCommand {
                brush: Paint::Solid(Color::BLACK),
                brush_alpha: 1.0,
                ..run.clone()
            })),
            // A fill that paints nothing still sets the fill rule that the
            // CPU renderer clips the next layer with.
            RenderCommand::Fill(fill) if matches!(fill.brush, Paint::Solid(color) if color.components[3] == 0.0) => {
                Some(command.clone())
            }
            RenderCommand::PushClipLayer(_) | RenderCommand::PopLayer => Some(command.clone()),
            RenderCommand::Fill(_) | RenderCommand::Stroke(_) | RenderCommand::BoxShadow(_) => None,
        };
        commands.extend(kept);
    }
    Scene {
        commands,
        ..Scene::new()
    }
}
