//! The clip shape, blend mode and filter of the group an element paints its
//! subtree in: `clip-path` (CSS Masking 1 §5.1), `mix-blend-mode` (CSS
//! Compositing and Blending 1 §3.4.1) and `filter` (Filter Effects 1 §5).

use anyrender::filters::{Filter, FilterEffect};
use anyrender::recording::{GlyphRunCommand, LayerCommand, RenderCommand};
use anyrender::{Paint, Scene};
use kurbo::{BezPath, Point, Rect, Shape};
use peniko::{BlendMode, Color, Compose, Fill, Mix};
use raikiri_layout_geometry::Edges;
use raikiri_style::property::{
    BasicShape, BorderShape, BorderShapeBox, BorderShapeItem, ClipPath, CssPosition, FillRule,
    FilterFunction, GeometryBox, Length, MixBlendMode, ShapeRadius, TextShadowColor,
};
use raikiri_style::{
    ComputedBorderRadius, ComputedLength, ComputedLengthPercentage, ComputedValues, ResolveContext,
    resolve_css_position, resolve_length_percentage, resolve_text_shadow_item,
    used_line_height_length,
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
    /// §6.3).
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

/// What resolves the lengths of a `clip-path` shape.
struct Lengths<'a> {
    font_size: ComputedLength,
    /// The used line height that `lh` lengths resolve against.
    line_height: Option<ComputedLength>,
    context: &'a ResolveContext,
}

impl<'a> Lengths<'a> {
    /// The lengths of an element with the style `cv`.
    fn of(cv: &ComputedValues, context: &'a ResolveContext) -> Self {
        Self {
            font_size: cv.font_size,
            line_height: used_line_height_length(cv.line_height, cv.font_size),
            context,
        }
    }

    /// `length` in px, a percentage of `basis`.
    fn px(&self, length: Length, basis: f64) -> f64 {
        let value =
            match resolve_length_percentage(length, self.font_size, self.line_height, self.context)
            {
                ComputedLengthPercentage::Px(px) => f64::from(px),
                ComputedLengthPercentage::Percent(percent) => basis * f64::from(percent) / 100.0,
            };
        if value.is_finite() { value } else { 0.0 }
    }

    /// The point `position` names in `rect`, its center when `None`.
    fn point(&self, position: Option<CssPosition>, rect: Rect) -> Point {
        let Some(position) = position else {
            return rect.center();
        };
        let position =
            resolve_css_position(position, self.font_size, self.line_height, self.context);
        Point::new(
            rect.x0
                + raikiri_dom::image_geometry::position_offset(position.horizontal, rect.width()),
            rect.y0
                + raikiri_dom::image_geometry::position_offset(position.vertical, rect.height()),
        )
    }

    /// The used radius `radius` names along one axis, from `center` to the
    /// sides `near` and `far` of the reference box, a percentage of `basis`.
    fn radius(&self, radius: Option<ShapeRadius>, sides: [f64; 2], basis: f64) -> f64 {
        match radius {
            Some(ShapeRadius::Length(length)) => self.px(length, basis).max(0.0),
            Some(ShapeRadius::FarthestSide) => sides[0].max(sides[1]),
            _ => sides[0].min(sides[1]),
        }
    }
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
    let lengths = Lengths::of(cv, &context);
    basic_shape_path(shape, rect, &lengths, 0.0)
}

/// The paths of the `border-shape` of `cv`, in the coordinates of `boxes`,
/// or `None` for `none` (CSS Borders 4 §6). `root` is the style of the root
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
    let lengths = Lengths::of(cv, &context);
    let path = |item: &BorderShapeItem, reference, shrink| {
        basic_shape_path(&item.shape, boxes.shape_box(reference), &lengths, shrink)
            .unwrap_or_else(|| (BezPath::new(), Fill::NonZero))
    };
    let outer = path(&shapes.outer, shapes.outer_box(), 0.0);
    let inner = shapes
        .inner
        .as_ref()
        .zip(shapes.inner_box())
        .map(|(inner, reference)| path(inner, reference, 0.0));
    // A single shape is stroked along its middle, so the inside edge of the
    // border is half its width inside the shape (CSS Borders 4 §6.2).
    let content = match &inner {
        Some(inner) => inner.clone(),
        None => {
            let width = f64::from(super::border_shape::relevant_side(cv).width().px());
            path(&shapes.outer, shapes.outer_box(), width / 2.0)
        }
    };
    Some(BorderShapePaths {
        outer,
        inner,
        content,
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
}

fn resolve_context(root: &ComputedValues, viewport: (f32, f32)) -> ResolveContext {
    ResolveContext::with_root_line_height(
        root.font_size,
        used_line_height_length(root.line_height, root.font_size),
    )
    .with_viewport(viewport.0, viewport.1)
}

/// The outline of `shape` in the reference box `rect`, and its fill rule, or
/// `None` for a shape that the parser does not produce.
/// The path of `shape` in the reference box `rect`, moved `shrink` inward
/// along its normals. A `path()` does not move.
fn basic_shape_path(
    shape: &BasicShape,
    rect: Rect,
    lengths: &Lengths<'_>,
    shrink: f64,
) -> Option<ClipShape> {
    let (width, height) = (rect.width(), rect.height());
    let path = match shape {
        BasicShape::Inset(inset) => {
            let mut top = lengths.px(inset.top, height);
            let mut bottom = lengths.px(inset.bottom, height);
            let mut left = lengths.px(inset.left, width);
            let mut right = lengths.px(inset.right, width);
            // CSS Shapes 1 §3.1: a pair of insets past the dimension scales
            // down in proportion.
            let fit = |start: &mut f64, end: &mut f64, size: f64| {
                let sum = *start + *end;
                if sum > size && sum > 0.0 {
                    *start *= size / sum;
                    *end *= size / sum;
                }
            };
            fit(&mut top, &mut bottom, height);
            fit(&mut left, &mut right, width);
            let inner = Rect::new(
                rect.x0 + left,
                rect.y0 + top,
                (rect.x1 - right).max(rect.x0 + left),
                (rect.y1 - bottom).max(rect.y0 + top),
            );
            let shrunk = shrink_rect(inner, shrink);
            let radii = inset
                .border_radius
                .as_ref()
                .map_or([[0.0; 2]; 4], |radius| {
                    // Percentages of the radii resolve against the reference
                    // box, as the insets do. A radius without its own vertical
                    // value uses the same length against the height.
                    let horizontal = radius
                        .horizontal
                        .map(|length| lengths.px(length, width) as f32);
                    let vertical = radius
                        .vertical
                        .unwrap_or(radius.horizontal)
                        .map(|length| lengths.px(length, height) as f32);
                    ComputedBorderRadius::elliptical(
                        horizontal.map(ComputedLengthPercentage::Px),
                        vertical.map(ComputedLengthPercentage::Px),
                    )
                    .used(inner.width() as f32, inner.height() as f32)
                    .map(|corner| corner.map(f64::from))
                })
                .map(|corner| corner.map(|radius| (radius - shrink).max(0.0)));
            super::rounded_rect_path(shrunk.x0, shrunk.y0, shrunk.x1, shrunk.y1, radii)
        }
        BasicShape::Circle(circle) => {
            let center = lengths.point(circle.position, rect);
            let horizontal = [(center.x - rect.x0).abs(), (rect.x1 - center.x).abs()];
            let vertical = [(center.y - rect.y0).abs(), (rect.y1 - center.y).abs()];
            let radius = match circle.radius {
                Some(ShapeRadius::Length(length)) => lengths
                    .px(length, width.hypot(height) / std::f64::consts::SQRT_2)
                    .max(0.0),
                Some(ShapeRadius::FarthestSide) => horizontal[0]
                    .max(horizontal[1])
                    .max(vertical[0].max(vertical[1])),
                _ => horizontal[0]
                    .min(horizontal[1])
                    .min(vertical[0].min(vertical[1])),
            };
            kurbo::Circle::new(center, (radius - shrink).max(0.0)).to_path(0.1)
        }
        BasicShape::Ellipse(ellipse) => {
            let center = lengths.point(ellipse.position, rect);
            let radius_x = lengths.radius(
                ellipse.radius_x,
                [(center.x - rect.x0).abs(), (rect.x1 - center.x).abs()],
                width,
            );
            let radius_y = lengths.radius(
                ellipse.radius_y,
                [(center.y - rect.y0).abs(), (rect.y1 - center.y).abs()],
                height,
            );
            // The inner parallel of an ellipse is close to the ellipse with
            // shorter radii.
            let radii = ((radius_x - shrink).max(0.0), (radius_y - shrink).max(0.0));
            kurbo::Ellipse::new(center, radii, 0.0).to_path(0.1)
        }
        BasicShape::Polygon(polygon) => {
            let points: Vec<Point> = polygon
                .points
                .iter()
                .map(|&(x, y)| {
                    Point::new(
                        rect.x0 + lengths.px(x, width),
                        rect.y0 + lengths.px(y, height),
                    )
                })
                .collect();
            let points = shrink_polygon(points, shrink);
            let mut path = BezPath::new();
            for (index, &point) in points.iter().enumerate() {
                if index == 0 {
                    path.move_to(point);
                } else {
                    path.line_to(point);
                }
            }
            path.close_path();
            path
        }
        // `path()` is the last shape that is parsed; a shape the parser
        // does not produce clips nothing.
        shape => {
            // Kept on one line: its `else` only serves shapes that a later
            // parser may add.
            #[rustfmt::skip]
            let BasicShape::Path(path) = shape else { return None };
            // An invalid path string clips everything away, as an empty
            // shape does.
            let mut path = BezPath::from_svg(&path.path).unwrap_or_default();
            path.apply_affine(kurbo::Affine::translate((rect.x0, rect.y0)));
            path
        }
    };
    let rule = match shape {
        BasicShape::Polygon(polygon) => polygon.fill_rule,
        BasicShape::Path(path) => path.fill_rule,
        _ => FillRule::NonZero,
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
/// along it has its inside edge.
pub(super) fn shrink_polygon(points: Vec<Point>, shrink: f64) -> Vec<Point> {
    let mut corners = points;
    corners.dedup();
    if corners.len() > 1 && corners.first() == corners.last() {
        corners.pop();
    }
    if shrink == 0.0 || corners.len() < 3 {
        return corners;
    }
    // Twice the signed area: positive when the inside is on the left of
    // each edge, in the coordinates the points are in.
    let area: f64 = (0..corners.len())
        .map(|index| {
            let (a, b) = (corners[index], corners[(index + 1) % corners.len()]);
            a.to_vec2().cross(b.to_vec2())
        })
        .sum();
    let side = if area < 0.0 { -1.0 } else { 1.0 };
    let count = corners.len();
    // Each edge as a point moved inward and its direction.
    let edges: Vec<(Point, kurbo::Vec2)> = (0..count)
        .map(|index| {
            let (a, b) = (corners[index], corners[(index + 1) % count]);
            let direction = (b - a).normalize();
            let inward = kurbo::Vec2::new(-direction.y, direction.x) * side;
            (a + inward * shrink, direction)
        })
        .collect();
    (0..count)
        .map(|index| {
            let (start, direction) = edges[(index + count - 1) % count];
            let (next, next_direction) = edges[index];
            let cross = direction.cross(next_direction);
            if cross.abs() < 1e-9 {
                // Straight on: the corner moves inward with the edges.
                return next;
            }
            let along = (next - start).cross(next_direction) / cross;
            start + direction * along
        })
        .collect()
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
