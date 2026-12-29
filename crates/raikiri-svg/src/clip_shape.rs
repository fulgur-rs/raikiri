//! CSS basic shapes in the `clip-path` of SVG elements.
//!
//! SVG renderers such as usvg read only a `url()` reference in `clip-path`.
//! CSS Masking 1 §6.1 also lets it take a `<basic-shape>` with an optional
//! `<geometry-box>`, resolved against the element's reference box. This
//! module measures that box with the SVG reader, as the transform reference
//! box is measured, and writes each such clip as a generated `clipPath` in
//! the element's user space that the element then references by `url()`.

use std::collections::BTreeMap;
use std::ops::Range;

use cssparser::{Parser, ParserInput, Token};
use kurbo::{BezPath, Shape as _};

use super::transform_box::{self, Offset, Rect, Reference};
use super::{SVG_NAMESPACE, SelectorFreezeBudget, SvgError, SvgViewport};

/// The radius of a `circle()` or one radius of an `ellipse()`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Radius {
    Length(Offset),
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
}

/// The horizontal and vertical radius of one corner of an `inset()`.
type Corner = (Offset, Offset);

/// A basic shape as this module draws it (CSS Shapes 1 §3.1). `rect()` and
/// `xywh()` are read as the `inset()` they compute to.
#[derive(Debug, Clone, PartialEq)]
enum Shape {
    Circle(Radius, (Offset, Offset)),
    Ellipse(Radius, Radius, (Offset, Offset)),
    /// The top, right, bottom and left insets, and the radii of the top
    /// left, top right, bottom right and bottom left corners.
    Inset([Offset; 4], [Corner; 4]),
    Polygon(bool, Vec<(Offset, Offset)>),
    /// A `path()`, whether it fills by the even-odd rule and its outline,
    /// whose coordinates count from the top left corner of the box.
    Path(bool, BezPath),
}

/// A `clip-path` value that this module draws: a shape and the box it is
/// resolved against.
#[derive(Debug, Clone, PartialEq)]
struct ShapeClip {
    shape: Shape,
    reference: Reference,
}

const ZERO: Offset = Offset {
    percent: 0.0,
    px: 0.0,
};

/// How far the curves of a generated outline may stray from the shape.
const TOLERANCE: f64 = 0.01;

const HALF: Offset = Offset {
    percent: 50.0,
    px: 0.0,
};

/// Writes the basic-shape `clip-path` of each element of `source` as a
/// reference to a generated `clipPath`.
///
/// An element whose shape or box cannot be read here keeps what its source
/// says, which the SVG reader then ignores.
pub(crate) fn resolve(
    source: String,
    viewport: SvgViewport,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    if !source.contains("clip-path") {
        return Ok(source);
    }
    budget.bytes(source.len())?;
    let xml = roxmltree::Document::parse(&source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let elements: Vec<_> = xml.descendants().filter(|node| node.is_element()).collect();
    SelectorFreezeBudget::consume(&mut budget.checks, elements.len())?;
    // The root's own `clip-path` is the host's to apply to its box.
    let clips: BTreeMap<usize, (ShapeClip, Option<bool>)> = elements
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, node)| node.tag_name().namespace() == Some(SVG_NAMESPACE))
        .filter_map(|(index, node)| Some((index, declared_clip(*node)?)))
        .collect();
    if clips.is_empty() {
        return Ok(source);
    }
    // The definitions go last in the root, where they neither take its
    // first-child selectors nor come before what the author drew.
    let root = xml.root_element();
    // A root with an element inside it has an end tag.
    let root_close = source[..root.range().end]
        .rfind("</")
        .unwrap_or(root.range().end);
    let requests: Vec<(usize, Reference)> = clips
        .iter()
        .map(|(&index, (clip, _))| (index, clip.reference))
        .collect();
    // The probe drops the transform of each element it measures, so an
    // element is measured apart from those its box is drawn from: the
    // elements inside it and what a `use` among them draws.
    let indices: Vec<usize> = requests.iter().map(|&(index, _)| index).collect();
    let rounds = transform_box::measurement_rounds(&elements, &indices, budget)?;
    let mut boxes = vec![None; requests.len()];
    for positions in &rounds {
        let round: Vec<_> = positions
            .iter()
            .map(|&position| requests[position])
            .collect();
        // A clip is in the space the element draws its content in, inside
        // the placement of a `use`.
        let measured = transform_box::measure(&source, &elements, &round, viewport, true, budget)?;
        for (&position, measured) in positions.iter().zip(measured) {
            boxes[position] = measured;
        }
    }
    let base = super::unique_attribute_name(&source, "raikiri-clip-shape", budget)?;
    let mut definitions = String::new();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for ((&index, (clip, inline)), measured) in clips.iter().zip(boxes) {
        let node = elements[index];
        let reference = match clip.reference {
            Reference::View => Some(transform_box::view_box(node, viewport)),
            _ => measured,
        };
        let Some(reference) = reference else {
            continue;
        };
        let (path, even_odd) = shape_path(&clip.shape, reference);
        let id = format!("{base}-{index}");
        let rule = if even_odd { "evenodd" } else { "nonzero" };
        // The outline takes nothing from the root or the style sheets that
        // would hide it or change its rule.
        let definition = format!(
            "<clipPath xmlns=\"{SVG_NAMESPACE}\" id=\"{id}\" clipPathUnits=\"userSpaceOnUse\"><path d=\"{}\" style=\"clip-rule:{rule}!important;display:inline!important;visibility:visible!important\"/></clipPath>",
            path.to_svg()
        );
        budget.bytes(definition.len().saturating_add(64))?;
        definitions.push_str(&definition);
        let value = format!("url(#{id})");
        // The reference takes the place of the declaration it stands for, so
        // that it keeps that declaration's precedence. The element declares
        // it in one of them, so one is always there.
        for attribute in node
            .attributes()
            .filter(|attribute| attribute.namespace().is_none())
        {
            match (attribute.name(), inline) {
                ("clip-path", None) => {
                    edits.push((attribute.range(), format!("clip-path=\"{value}\"")));
                }
                ("style", Some(important)) => {
                    budget.bytes(attribute.value().len().saturating_mul(8))?;
                    let style =
                        super::strip_inline_style_properties(attribute.value(), &["clip-path"]);
                    let priority = if *important { "!important" } else { "" };
                    let style = super::append_inline_declarations(
                        &style,
                        &format!("clip-path:{value}{priority}"),
                    );
                    let style = super::escape_xml_attribute(&style);
                    edits.push((attribute.range(), format!("style=\"{style}\"")));
                }
                _ => {}
            }
        }
    }
    if definitions.is_empty() {
        return Ok(source);
    }
    edits.push((root_close..root_close, definitions));
    super::apply_selector_edits(&source, edits, budget)
}

/// The basic-shape `clip-path` that `node` declares, and for one that its
/// `style` attribute declares, whether it is important. The last of the most
/// important valid declarations of `style` wins over the presentation
/// attribute, whether or not it is a basic shape.
fn declared_clip(node: roxmltree::Node<'_, '_>) -> Option<(ShapeClip, Option<bool>)> {
    // The declaration that wins among the valid ones of the `style`
    // attribute: an important one over the rest, else the last. An invalid
    // one is dropped (CSS Syntax 3 §5.4.6), and a valid one this reader
    // leaves to the SVG renderer, such as `none` or `url()`, still wins.
    let mut winner: Option<(Option<ShapeClip>, bool)> = None;
    for declaration in super::css::declarations(node.attribute("style").unwrap_or_default())
        .into_iter()
        .filter(|declaration| declaration.name == "clip-path")
    {
        let clip = match parse_clip_path(declaration.value, false) {
            Some(clip) => Some(clip),
            None if other_clip_value(declaration.value) => None,
            None => continue,
        };
        if winner
            .as_ref()
            .is_none_or(|(_, important)| declaration.important || !important)
        {
            winner = Some((clip, declaration.important));
        }
    }
    match winner {
        Some((clip, important)) => clip.map(|clip| (clip, Some(important))),
        None => Some((parse_clip_path(node.attribute("clip-path")?, true)?, None)),
    }
}

/// Whether `value` is a valid `clip-path` that names no basic shape this
/// reader writes out: `none`, a reference, a shape it leaves to the SVG
/// renderer, a CSS-wide keyword or a value with a variable in it.
fn other_clip_value(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    matches!(
        value.as_str(),
        "none" | "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    ) || ["url(", "shape("]
        .iter()
        .any(|start| value.starts_with(start))
        || value.contains("var(")
}

/// Reads `<basic-shape> || <geometry-box>` (CSS Masking 1 §6.1). A box alone
/// clips to that box. A presentation attribute, read as SVG reads its
/// lengths, takes `unitless` numbers in user units.
fn parse_clip_path(text: &str, unitless: bool) -> Option<ShapeClip> {
    let mut input = ParserInput::new(text);
    let mut input = Parser::new(&mut input);
    let mut shape = None;
    let mut reference = None;
    while !input.is_exhausted() {
        if reference.is_none()
            && let Ok(parsed) = input.try_parse(parse_geometry_box)
        {
            reference = Some(parsed);
        } else if shape.is_none() {
            shape = Some(parse_shape(&mut input, unitless)?);
        } else {
            return None;
        }
    }
    let shape = match (shape, reference) {
        (Some(shape), _) => shape,
        (None, Some(_)) => Shape::Inset([ZERO; 4], [(ZERO, ZERO); 4]),
        (None, None) => return None,
    };
    Some(ShapeClip {
        shape,
        reference: reference.unwrap_or(Reference::Stroke),
    })
}

/// An SVG element has no CSS layout box, so `content-box` and `padding-box`
/// stand for its fill box and `border-box` and `margin-box` for its stroke
/// box (CSS Box 4 §3.2).
fn parse_geometry_box(input: &mut Parser<'_, '_>) -> Result<Reference, ()> {
    let ident = input.expect_ident().map_err(|_| ())?;
    match ident.to_ascii_lowercase().as_str() {
        "fill-box" | "content-box" | "padding-box" => Ok(Reference::Fill),
        "stroke-box" | "border-box" | "margin-box" => Ok(Reference::Stroke),
        "view-box" => Ok(Reference::View),
        _ => Err(()),
    }
}

fn parse_shape(input: &mut Parser<'_, '_>, unitless: bool) -> Option<Shape> {
    let name = input.expect_function().ok()?.to_ascii_lowercase();
    nested(input, |input| shape_arguments(&name, input, unitless)).ok()
}

/// The outline that the path data `data` draws, read as the SVG reader reads
/// it; `None` when any of it is invalid.
fn path_data(data: &str) -> Option<BezPath> {
    use svgtypes::SimplePathSegment as Segment;
    let mut path = BezPath::new();
    for segment in svgtypes::SimplifyingPathParser::from(data) {
        match segment.ok()? {
            Segment::MoveTo { x, y } => path.move_to((x, y)),
            Segment::LineTo { x, y } => path.line_to((x, y)),
            Segment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => path.curve_to((x1, y1), (x2, y2), (x, y)),
            Segment::Quadratic { x1, y1, x, y } => path.quad_to((x1, y1), (x, y)),
            Segment::ClosePath => path.close_path(),
        }
    }
    // Data with no command is invalid (CSS Shapes 1 §3.1).
    (!path.elements().is_empty()).then_some(path)
}

/// Runs `parse` over the block that the function or bracket just read opens.
fn nested<T>(
    input: &mut Parser<'_, '_>,
    parse: impl FnOnce(&mut Parser<'_, '_>) -> Result<T, ()>,
) -> Result<T, ()> {
    input
        .parse_nested_block(|input| parse(input).map_err(|()| input.new_custom_error::<(), ()>(())))
        .map_err(|_| ())
}

/// The arguments of the basic shape function `name`.
fn shape_arguments(name: &str, input: &mut Parser<'_, '_>, unitless: bool) -> Result<Shape, ()> {
    {
        {
            let shape = match name {
                "circle" => {
                    let radius = input.try_parse(|input| parse_radius(input, unitless)).ok();
                    Shape::Circle(
                        radius.unwrap_or(Radius::ClosestSide),
                        parse_at(input, unitless)?,
                    )
                }
                "ellipse" => {
                    // A lone radius is invalid, as Chromium reads it.
                    let radii = match input.try_parse(|input| parse_radius(input, unitless)) {
                        Ok(x) => Some((x, parse_radius(input, unitless)?)),
                        Err(()) => None,
                    };
                    let (x, y) = radii.unwrap_or((Radius::ClosestSide, Radius::ClosestSide));
                    Shape::Ellipse(x, y, parse_at(input, unitless)?)
                }
                "inset" => {
                    let mut sides = vec![parse_offset(input, unitless)?];
                    while sides.len() < 4
                        && let Ok(side) = input.try_parse(|input| parse_offset(input, unitless))
                    {
                        sides.push(side);
                    }
                    let [top, right, bottom, left] = expand(&sides);
                    Shape::Inset([top, right, bottom, left], parse_round(input, unitless)?)
                }
                "rect" => {
                    let mut edges = [None; 4];
                    for edge in &mut edges {
                        *edge = input.try_parse(|input| parse_offset(input, unitless)).ok();
                        if edge.is_none() {
                            input.expect_ident_matching("auto").map_err(|_| ())?;
                        }
                    }
                    let from_end = |edge: Option<Offset>| {
                        edge.map_or(ZERO, |edge| Offset {
                            percent: 100.0 - edge.percent,
                            px: -edge.px,
                        })
                    };
                    let insets = [
                        edges[0].unwrap_or(ZERO),
                        from_end(edges[1]),
                        from_end(edges[2]),
                        edges[3].unwrap_or(ZERO),
                    ];
                    Shape::Inset(insets, parse_round(input, unitless)?)
                }
                "xywh" => {
                    let x = parse_offset(input, unitless)?;
                    let y = parse_offset(input, unitless)?;
                    let width = parse_offset(input, unitless)?;
                    let height = parse_offset(input, unitless)?;
                    if [width, height].iter().any(|&size| negative(size)) {
                        return Err(());
                    }
                    let rest = |start: Offset, size: Offset| Offset {
                        percent: 100.0 - start.percent - size.percent,
                        px: -start.px - size.px,
                    };
                    let insets = [y, rest(x, width), rest(y, height), x];
                    Shape::Inset(insets, parse_round(input, unitless)?)
                }
                "polygon" => {
                    let even_odd = input
                        .try_parse(|input| {
                            let rule = match_ident(input, &["nonzero", "evenodd"])?;
                            input.expect_comma().map_err(|_| ())?;
                            Ok::<_, ()>(rule == 1)
                        })
                        .unwrap_or(false);
                    let points = input
                        .parse_comma_separated(|input| {
                            let point = parse_offset(input, unitless)
                                .and_then(|x| Ok((x, parse_offset(input, unitless)?)));
                            point.map_err(|()| input.new_custom_error::<(), ()>(()))
                        })
                        .map_err(|_| ())?;
                    Shape::Polygon(even_odd, points)
                }
                "path" => {
                    let even_odd = input
                        .try_parse(|input| {
                            let rule = match_ident(input, &["nonzero", "evenodd"])?;
                            input.expect_comma().map_err(|_| ())?;
                            Ok::<_, ()>(rule == 1)
                        })
                        .unwrap_or(false);
                    let data = input.expect_string().map_err(|_| ())?;
                    Shape::Path(even_odd, path_data(data).ok_or(())?)
                }
                _ => return Err(()),
            };
            input.expect_exhausted().map_err(|_| ())?;
            Ok(shape)
        }
    }
}

/// The index in `names` of the identifier that comes next.
fn match_ident(input: &mut Parser<'_, '_>, names: &[&str]) -> Result<usize, ()> {
    let ident = input.expect_ident().map_err(|_| ())?;
    names
        .iter()
        .position(|name| ident.eq_ignore_ascii_case(name))
        .ok_or(())
}

fn parse_radius(input: &mut Parser<'_, '_>, unitless: bool) -> Result<Radius, ()> {
    if let Ok(length) = input.try_parse(|input| parse_offset(input, unitless)) {
        return (!negative(length))
            .then_some(Radius::Length(length))
            .ok_or(());
    }
    let keywords = [
        "closest-side",
        "farthest-side",
        "closest-corner",
        "farthest-corner",
    ];
    Ok(match match_ident(input, &keywords)? {
        0 => Radius::ClosestSide,
        1 => Radius::FarthestSide,
        2 => Radius::ClosestCorner,
        _ => Radius::FarthestCorner,
    })
}

/// `[ at <position> ]?`, the center by default.
fn parse_at(input: &mut Parser<'_, '_>, unitless: bool) -> Result<(Offset, Offset), ()> {
    if input
        .try_parse(|input| input.expect_ident_matching("at"))
        .is_err()
    {
        return Ok((HALF, HALF));
    }
    parse_position(input, unitless)
}

/// A `<position>` of one or two values, keywords in either order.
fn parse_position(input: &mut Parser<'_, '_>, unitless: bool) -> Result<(Offset, Offset), ()> {
    #[derive(Clone, Copy, PartialEq)]
    enum Axis {
        X,
        Y,
        Center,
        Length,
    }
    let component = |input: &mut Parser<'_, '_>| -> Result<(Axis, Offset), ()> {
        if let Ok(offset) = input.try_parse(|input| parse_offset(input, unitless)) {
            return Ok((Axis::Length, offset));
        }
        let percent = |percent| Offset { percent, px: 0.0 };
        Ok(
            match match_ident(input, &["left", "right", "top", "bottom", "center"])? {
                0 => (Axis::X, percent(0.0)),
                1 => (Axis::X, percent(100.0)),
                2 => (Axis::Y, percent(0.0)),
                3 => (Axis::Y, percent(100.0)),
                _ => (Axis::Center, HALF),
            },
        )
    };
    let (first_axis, first) = component(input)?;
    let Ok((second_axis, second)) = input.try_parse(component) else {
        return Ok(if first_axis == Axis::Y {
            (HALF, first)
        } else {
            (first, HALF)
        });
    };
    match (first_axis, second_axis) {
        (Axis::Y, Axis::X | Axis::Center) | (Axis::Center, Axis::X) => Ok((second, first)),
        (Axis::X | Axis::Center | Axis::Length, Axis::Y | Axis::Center | Axis::Length) => {
            Ok((first, second))
        }
        _ => Err(()),
    }
}

/// `[ round <'border-radius'> ]?`, square corners by default.
fn parse_round(input: &mut Parser<'_, '_>, unitless: bool) -> Result<[Corner; 4], ()> {
    if input
        .try_parse(|input| input.expect_ident_matching("round"))
        .is_err()
    {
        return Ok([(ZERO, ZERO); 4]);
    }
    let radii = |input: &mut Parser<'_, '_>| -> Result<[Offset; 4], ()> {
        let mut values = Vec::new();
        while values.len() < 4
            && let Ok(value) = input.try_parse(|input| parse_offset(input, unitless))
        {
            if negative(value) {
                return Err(());
            }
            values.push(value);
        }
        if values.is_empty() {
            return Err(());
        }
        Ok(expand(&values))
    };
    let horizontal = radii(input)?;
    let vertical = if input.try_parse(|input| input.expect_delim('/')).is_ok() {
        radii(input)?
    } else {
        horizontal
    };
    Ok([0, 1, 2, 3].map(|corner| (horizontal[corner], vertical[corner])))
}

/// Whether `offset` is below zero for every box, which a length that may not
/// be negative rejects. A `calc()` that is negative for some boxes only is
/// clamped where it is resolved.
fn negative(offset: Offset) -> bool {
    offset.percent <= 0.0 && offset.px <= 0.0 && (offset.percent < 0.0 || offset.px < 0.0)
}

/// One to four values for the top, right, bottom and left, as the box sides
/// repeat them.
fn expand(values: &[Offset]) -> [Offset; 4] {
    let top = values.first().copied().unwrap_or(ZERO);
    let right = values.get(1).copied().unwrap_or(top);
    let bottom = values.get(2).copied().unwrap_or(top);
    let left = values.get(3).copied().unwrap_or(right);
    [top, right, bottom, left]
}

/// A `<length-percentage>`, a unitless number in user units as an SVG
/// presentation attribute allows, or a `calc()` sum of them. An error for
/// font-relative and other units this module leaves to the reader.
fn parse_offset(input: &mut Parser<'_, '_>, unitless: bool) -> Result<Offset, ()> {
    let token = input.next().map_err(|_| ())?.clone();
    match token {
        Token::Number { value, .. } if unitless || value == 0.0 => Ok(Offset {
            percent: 0.0,
            px: value,
        }),
        Token::Percentage { unit_value, .. } => Ok(Offset {
            percent: unit_value * 100.0,
            px: 0.0,
        }),
        Token::Dimension { value, unit, .. } => {
            let scale = match unit.to_ascii_lowercase().as_str() {
                "px" => 1.0,
                "in" => 96.0,
                "cm" => 96.0 / 2.54,
                "mm" => 96.0 / 25.4,
                "q" => 96.0 / 101.6,
                "pt" => 4.0 / 3.0,
                "pc" => 16.0,
                _ => return Err(()),
            };
            Ok(Offset {
                percent: 0.0,
                px: value * scale,
            })
        }
        Token::Function(name) if name.eq_ignore_ascii_case("calc") => nested(input, |input| {
            let mut sum = parse_offset(input, unitless)?;
            while !input.is_exhausted() {
                let sign = match input.next().map_err(|_| ())? {
                    Token::Delim('+') => 1.0,
                    Token::Delim('-') => -1.0,
                    _ => return Err(()),
                };
                let term = parse_offset(input, unitless)?;
                sum.percent += sign * term.percent;
                sum.px += sign * term.px;
            }
            Ok(sum)
        }),
        _ => Err(()),
    }
}

/// The outline of `shape` in the box `reference`, and whether it fills by
/// the even-odd rule.
fn shape_path(shape: &Shape, reference: Rect) -> (BezPath, bool) {
    let (x, y, width, height) = (
        f64::from(reference.0),
        f64::from(reference.1),
        f64::from(reference.2),
        f64::from(reference.3),
    );
    let resolve = |offset: Offset, start: f64, size: f64| {
        start + size * f64::from(offset.percent) / 100.0 + f64::from(offset.px)
    };
    let center = |(cx, cy): (Offset, Offset)| (resolve(cx, x, width), resolve(cy, y, height));
    // The distances from `at` to the near and far side of the box on one
    // axis.
    let sides = |at: f64, start: f64, size: f64| {
        let (a, b) = ((at - start).abs(), (start + size - at).abs());
        (a.min(b), a.max(b))
    };
    let radius =
        |radius: Radius, (near, far): (f64, f64), across: (f64, f64), basis: f64| match radius {
            Radius::Length(length) => resolve(length, 0.0, basis),
            Radius::ClosestSide => near,
            Radius::FarthestSide => far,
            Radius::ClosestCorner => near.hypot(across.0),
            Radius::FarthestCorner => far.hypot(across.1),
        };
    match shape {
        Shape::Circle(r, at) => {
            let (cx, cy) = center(*at);
            let (sx, sy) = (sides(cx, x, width), sides(cy, y, height));
            let r = match r {
                Radius::ClosestSide => sx.0.min(sy.0),
                Radius::FarthestSide => sx.1.max(sy.1),
                _ => {
                    let basis = width.hypot(height) / std::f64::consts::SQRT_2;
                    radius(*r, sx, sy, basis)
                }
            };
            (
                kurbo::Circle::new((cx, cy), r.max(0.0)).to_path(TOLERANCE),
                false,
            )
        }
        Shape::Ellipse(rx, ry, at) => {
            let (cx, cy) = center(*at);
            let (sx, sy) = (sides(cx, x, width), sides(cy, y, height));
            let rx = radius(*rx, sx, sy, width).max(0.0);
            let ry = radius(*ry, sy, sx, height).max(0.0);
            (
                kurbo::Ellipse::new((cx, cy), (rx, ry), 0.0).to_path(TOLERANCE),
                false,
            )
        }
        Shape::Inset(insets, corners) => (inset_path(insets, corners, reference), false),
        Shape::Polygon(even_odd, points) => {
            let mut path = BezPath::new();
            for (index, &(px, py)) in points.iter().enumerate() {
                let point = (resolve(px, x, width), resolve(py, y, height));
                if index == 0 {
                    path.move_to(point);
                } else {
                    path.line_to(point);
                }
            }
            path.close_path();
            (path, *even_odd)
        }
        Shape::Path(even_odd, path) => {
            let mut path = path.clone();
            path.apply_affine(kurbo::Affine::translate((x, y)));
            (path, *even_odd)
        }
    }
}

/// The outline of an `inset()` in the box `reference`. Insets that overlap
/// on an axis shrink in proportion to meet, and corner radii that overlap
/// shrink together, as border radii do (CSS Backgrounds 3 §5.5).
fn inset_path(insets: &[Offset; 4], corners: &[Corner; 4], reference: Rect) -> BezPath {
    let (x, y, width, height) = (
        f64::from(reference.0),
        f64::from(reference.1),
        f64::from(reference.2),
        f64::from(reference.3),
    );
    let length =
        |offset: Offset, size: f64| size * f64::from(offset.percent) / 100.0 + f64::from(offset.px);
    // Insets may reach outside the box; only radii are clamped at zero.
    let [mut top, mut right, mut bottom, mut left] = [
        length(insets[0], height),
        length(insets[1], width),
        length(insets[2], height),
        length(insets[3], width),
    ];
    if left + right > width {
        let scale = width / (left + right);
        (left, right) = (left * scale, right * scale);
    }
    if top + bottom > height {
        let scale = height / (top + bottom);
        (top, bottom) = (top * scale, bottom * scale);
    }
    let rect = kurbo::Rect::new(x + left, y + top, x + width - right, y + height - bottom);
    let (inner_width, inner_height) = (rect.width(), rect.height());
    // A corner with no curve on one axis is square (CSS Backgrounds 3 §5.1).
    // Percentages are of the reference box, as for the insets.
    let mut radii = corners.map(|(h, v)| {
        let radius = (length(h, width).max(0.0), length(v, height).max(0.0));
        if radius.0 > 0.0 && radius.1 > 0.0 {
            radius
        } else {
            (0.0, 0.0)
        }
    });
    // A side that rounding leaves a hair below zero holds no radius either.
    let fit = |side: f64, a: f64, b: f64| {
        let side = side.max(0.0);
        if a + b > side { side / (a + b) } else { 1.0 }
    };
    let scale = fit(inner_width, radii[0].0, radii[1].0)
        .min(fit(inner_width, radii[3].0, radii[2].0))
        .min(fit(inner_height, radii[0].1, radii[3].1))
        .min(fit(inner_height, radii[1].1, radii[2].1));
    for radius in &mut radii {
        *radius = (radius.0 * scale, radius.1 * scale);
    }
    let [top_left, top_right, bottom_right, bottom_left] = radii;
    let mut path = BezPath::new();
    path.move_to((rect.x0 + top_left.0, rect.y0));
    let quarter = std::f64::consts::FRAC_PI_2;
    // Each corner runs a quarter turn from `start` about `center`, after the
    // straight side that ends where it begins.
    let corner = |path: &mut BezPath, center: (f64, f64), radius: (f64, f64), start: f64| {
        let arc = kurbo::Arc::new(center, radius, start, quarter, 0.0);
        path.line_to((
            center.0 + radius.0 * start.cos(),
            center.1 + radius.1 * start.sin(),
        ));
        if radius.0 > 0.0 {
            arc.to_cubic_beziers(TOLERANCE, |p1, p2, p3| path.curve_to(p1, p2, p3));
        }
    };
    let (x0, y0, x1, y1) = (rect.x0, rect.y0, rect.x1, rect.y1);
    corner(
        &mut path,
        (x1 - top_right.0, y0 + top_right.1),
        top_right,
        -quarter,
    );
    corner(
        &mut path,
        (x1 - bottom_right.0, y1 - bottom_right.1),
        bottom_right,
        0.0,
    );
    corner(
        &mut path,
        (x0 + bottom_left.0, y1 - bottom_left.1),
        bottom_left,
        quarter,
    );
    corner(
        &mut path,
        (x0 + top_left.0, y0 + top_left.1),
        top_left,
        2.0 * quarter,
    );
    path.close_path();
    path
}

#[cfg(test)]
mod tests;
