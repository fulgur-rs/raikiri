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
    BasicShape, ClipPath, CssPosition, FillRule, FilterFunction, GeometryBox, Length, MixBlendMode,
    ShapeRadius, TextShadowColor,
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

    /// The shape of the box `geometry_box` names, with the corners the
    /// border radius gives that box (CSS Backgrounds 3 §4.3).
    fn rounded(&self, geometry_box: GeometryBox) -> BezPath {
        let border_box = self.border_box;
        let radii = self
            .border_radius
            .used(border_box.width() as f32, border_box.height() as f32)
            .map(|corner| corner.map(f64::from));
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

/// The `filter` of `cv` as the filter of the layer its group paints in, the
/// functions applied one after the other (Filter Effects 1 §5), with lengths
/// in the space of the element. `None` when it has no filter, or when the
/// chain references an SVG filter, which is not supported: a reference to a
/// filter that does not exist leaves the element unfiltered, which is also
/// what this draws. `bounds` is the part of the element's space that can
/// show; the filter region is `bounds` grown by the reach of the functions.
pub(super) fn css_filter(
    cv: &ComputedValues,
    root: &ComputedValues,
    viewport: (f32, f32),
    bounds: Rect,
) -> Option<Arc<Filter>> {
    if cv.filter.is_empty() {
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
    let effects = cv
        .filter
        .iter()
        .map(|function| {
            Some(match function {
                FilterFunction::Blur(length) => {
                    let px =
                        resolve_length_percentage(*length, cv.font_size, line_height, &context);
                    #[rustfmt::skip]
                    let ComputedLengthPercentage::Px(px) = px else { return None };
                    FilterEffect::blur(px.max(0.0))
                }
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
                    let shadow =
                        resolve_text_shadow_item(*shadow, cv.font_size, line_height, &context);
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
            })
        })
        .collect::<Option<Vec<_>>>()?;
    // The region also clips what the effects read, so it takes in what lies
    // within their reach of `bounds` on every side: an offset shadow can
    // move content from beyond the far edge onto it.
    let reach = crate::filter_raster::device_reach(
        &Filter::linear_list(effects.clone(), bounds),
        kurbo::Affine::IDENTITY,
    );
    Some(Arc::new(Filter::linear_list(
        effects,
        bounds.inflate(reach, reach),
    )))
}

/// What resolves the lengths of a `clip-path` shape.
struct Lengths<'a> {
    font_size: ComputedLength,
    /// The used line height that `lh` lengths resolve against.
    line_height: Option<ComputedLength>,
    context: &'a ResolveContext,
}

impl Lengths<'_> {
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
    let context = ResolveContext::with_root_line_height(
        root.font_size,
        used_line_height_length(root.line_height, root.font_size),
    )
    .with_viewport(viewport.0, viewport.1);
    let lengths = Lengths {
        font_size: cv.font_size,
        line_height: used_line_height_length(cv.line_height, cv.font_size),
        context: &context,
    };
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
                });
            super::rounded_rect_path(inner.x0, inner.y0, inner.x1, inner.y1, radii)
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
            kurbo::Circle::new(center, radius).to_path(0.1)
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
            kurbo::Ellipse::new(center, (radius_x, radius_y), 0.0).to_path(0.1)
        }
        BasicShape::Polygon(polygon) => {
            let mut path = BezPath::new();
            for (index, &(x, y)) in polygon.points.iter().enumerate() {
                let point = Point::new(
                    rect.x0 + lengths.px(x, width),
                    rect.y0 + lengths.px(y, height),
                );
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

/// The outline of the SVG `clipPath` element of `document` that the
/// `clip-path` reference `url` names, for a box of `width` by `height` at the
/// origin. Only a reference to an element of the same document is followed;
/// a reference to nothing, or to an element that is no `clipPath`, clips
/// nothing (CSS Masking 1 §5.1).
pub(super) fn svg_clip_outline(
    document: &raikiri_dom::Document,
    url: &str,
    width: f64,
    height: f64,
) -> Option<ClipShape> {
    const SVG_NS: &str = "http://www.w3.org/2000/svg";
    let id = url.strip_prefix('#')?;
    let is_svg = |node: &raikiri_dom::Node, tag: &str| {
        node.tag_name() == Some(tag) && node.namespace_uri() == Some(SVG_NS)
    };
    let mut stack = vec![document.root_index()];
    let clip = std::iter::from_fn(|| {
        let id = stack.pop()?;
        if let Some(node) = document.get_node(id) {
            stack.extend(node.children.iter().rev());
        }
        Some(id)
    })
    .find(|&node_id| {
        document
            .get_node(node_id)
            .is_some_and(|node| node.attribute("id") == Some(id))
    })?;
    if !document
        .get_node(clip)
        .is_some_and(|node| is_svg(node, "clipPath"))
    {
        return None;
    }
    let svg = document.ancestors(clip).find(|&ancestor| {
        document
            .get_node(ancestor)
            .is_some_and(|node| is_svg(node, "svg"))
    })?;
    let source = document.serialize_svg_subtree(svg).ok().flatten()?;
    // An empty box has no bounding box for `objectBoundingBox` units to map
    // onto, and they clip everything away. Units of `userSpaceOnUse` do not
    // depend on the size of the box: any size outlines them.
    let (width, height) = if width > 0.0 && height > 0.0 {
        (width, height)
    } else if document.get_node(clip)?.attribute("clipPathUnits") == Some("objectBoundingBox") {
        return Some((BezPath::new(), Fill::NonZero));
    } else {
        (1.0, 1.0)
    };
    // The parser leaves out a box that a clip path without shapes clips:
    // all of it is clipped away.
    let outline = raikiri_svg::clip_path_outline(&source, id, width as f32, height as f32).ok()?;
    Some(outline.map_or((BezPath::new(), Fill::NonZero), |outline| {
        (
            outline.path,
            if outline.even_odd {
                Fill::EvenOdd
            } else {
                Fill::NonZero
            },
        )
    }))
}

#[cfg(test)]
mod tests;

/// The glyphs of `content` as a mask: its text runs in opaque black, under
/// the clips and opacity groups they were painted in, and nothing else
/// (blurred text shadows are left out). A
/// `background-clip: text` layer shows only where the mask covers
/// (CSS Backgrounds 4 §2.6), whatever color the text is painted in.
pub(super) fn glyph_mask(content: &Scene) -> Scene {
    let mut commands = Vec::new();
    // The depth inside a layer left out: the mask of a nested text-clipped
    // box, whose glyphs are already in the content that follows it, or a
    // layer that only blurs, which holds the blurred shadow of text rather
    // than the text itself (or an element blurred by its filter, whose
    // glyphs blur away). The glyphs of an element under another filter are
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
            RenderCommand::PushClipLayer(_) | RenderCommand::PushMaskLayer(_)
                if nested_mask > 0 =>
            {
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
            RenderCommand::PushClipLayer(_)
            | RenderCommand::PushMaskLayer(_)
            | RenderCommand::PopLayer => Some(command.clone()),
            RenderCommand::Fill(_) | RenderCommand::Stroke(_) | RenderCommand::BoxShadow(_) => None,
        };
        commands.extend(kept);
    }
    Scene {
        commands,
        ..Scene::new()
    }
}
