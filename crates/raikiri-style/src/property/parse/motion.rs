//! Parsers for the CSS Motion Path 1 longhands
//! <https://www.w3.org/TR/motion-1/>.

use cssparser::{ParseError, Parser, Token};

use crate::property::types::*;

use super::visual::{
    parse_basic_shape, parse_geometry_box, parse_position_strict, parse_rotate_angle,
    parse_transform_length_percentage, parse_url_value,
};

/// `<coord-box> = content-box | padding-box | border-box | fill-box |
/// stroke-box | view-box` (CSS Box 4 §3.1): a `<geometry-box>` other than
/// `margin-box`.
fn parse_coord_box(input: &mut Parser<'_, '_>) -> Option<GeometryBox> {
    input
        .try_parse(|i| {
            parse_geometry_box(i)
                .filter(|geometry_box| *geometry_box != GeometryBox::MarginBox)
                .ok_or(())
        })
        .ok()
}

/// `ray( <angle> && <ray-size>? && contain? && [at <position>]? )` (CSS
/// Motion Path 1 §2.1.1), the function token included.
fn parse_ray(input: &mut Parser<'_, '_>) -> Option<RayFunction> {
    input
        .try_parse(|i| -> Result<RayFunction, ParseError<'_, ()>> {
            i.expect_function_matching("ray")?;
            i.parse_nested_block(|i| parse_ray_arguments(i).ok_or_else(|| i.new_custom_error(())))
        })
        .ok()
}

fn parse_ray_arguments(input: &mut Parser<'_, '_>) -> Option<RayFunction> {
    let (mut angle, mut size, mut contain, mut position) = (None, None, false, None);
    while !input.is_exhausted() {
        if angle.is_none()
            && let Ok(value) = input.try_parse(parse_rotate_angle)
        {
            angle = Some(value);
        } else if !contain
            && input
                .try_parse(|i| i.expect_ident_matching("contain"))
                .is_ok()
        {
            contain = true;
        } else if position.is_none() && input.try_parse(|i| i.expect_ident_matching("at")).is_ok() {
            position = Some(parse_position_strict(input)?);
        } else if size.is_none() {
            let ident = input.expect_ident().ok()?;
            size = Some(RaySize::from_css_ident(ident)?);
        } else {
            return None;
        }
    }
    Some(RayFunction {
        angle: angle?,
        size: size.unwrap_or(RaySize::ClosestSide),
        contain,
        position,
    })
}

/// `offset-path: none | <offset-path> || <coord-box>` (CSS Motion Path 1
/// §2.1), with `<offset-path> = <ray()> | <url> | <basic-shape>`.
pub(super) fn parse_offset_path(input: &mut Parser<'_, '_>) -> Option<OffsetPath> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(OffsetPath::None);
    }
    let leading_box = parse_coord_box(input);
    // An invalid `path()` makes the whole value invalid, not a lone box.
    let path = match parse_offset_path_path(input) {
        Some(None) => return None,
        Some(Some(path)) => Some(OffsetPathFunction::Shape(BasicShape::Path(PathShape {
            fill_rule: FillRule::NonZero,
            path,
        }))),
        None => parse_offset_path_function(input),
    };
    let coord_box = leading_box.or_else(|| parse_coord_box(input));
    match path {
        Some(OffsetPathFunction::Ray(ray)) => Some(OffsetPath::Ray { ray, coord_box }),
        Some(OffsetPathFunction::Shape(shape)) => Some(OffsetPath::Shape {
            shape: Box::new(shape),
            coord_box,
        }),
        Some(OffsetPathFunction::Url(url)) => Some(OffsetPath::Url { url, coord_box }),
        None => coord_box.map(OffsetPath::CoordBox),
    }
}

/// The `<offset-path>` part of `offset-path`.
enum OffsetPathFunction {
    Ray(RayFunction),
    Shape(BasicShape),
    Url(String),
}

/// `ray()`, a `<basic-shape>` other than `path()`, or a `<url>`.
fn parse_offset_path_function(input: &mut Parser<'_, '_>) -> Option<OffsetPathFunction> {
    if let Some(ray) = parse_ray(input) {
        return Some(OffsetPathFunction::Ray(ray));
    }
    if let Ok(shape) = input.try_parse(|i| parse_basic_shape(i).ok_or(())) {
        return Some(OffsetPathFunction::Shape(shape));
    }
    input
        .try_parse(|i| parse_url_value(i).ok_or(()))
        .ok()
        .map(OffsetPathFunction::Url)
}

/// `path(<string>)` as `offset-path` takes it: `None` when the next value is
/// not a `path()`, `Some(None)` when it is one that is invalid. A fill rule
/// has no use on a motion path, so it is not allowed (CSS Motion Path 1
/// §2.1), and path data with an error or no segment at all describes no
/// path.
fn parse_offset_path_path(input: &mut Parser<'_, '_>) -> Option<Option<String>> {
    let start = input.state();
    let is_path = input
        .expect_function()
        .is_ok_and(|name| name.eq_ignore_ascii_case("path"));
    if !is_path {
        input.reset(&start);
        return None;
    }
    let data = input
        .parse_nested_block(|i| -> Result<String, ParseError<'_, ()>> {
            Ok(i.expect_string()?.to_string())
        })
        .ok();
    Some(data.filter(|data| {
        let mut segments = svgtypes::PathParser::from(data.as_str()).peekable();
        segments.peek().is_some() && segments.all(|segment| segment.is_ok())
    }))
}

/// `offset-distance: <length-percentage>` (CSS Motion Path 1 §2.3).
pub(super) fn parse_offset_distance(input: &mut Parser<'_, '_>) -> Option<LengthPercentageOrCalc> {
    parse_transform_length_percentage(input)
}

/// `offset-position: normal | auto | <position>` (CSS Motion Path 1 §2.2).
pub(super) fn parse_offset_position(input: &mut Parser<'_, '_>) -> Option<OffsetPosition> {
    if input
        .try_parse(|i| i.expect_ident_matching("normal"))
        .is_ok()
    {
        return Some(OffsetPosition::Normal);
    }
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Some(OffsetPosition::Auto);
    }
    parse_position_strict(input).map(OffsetPosition::Position)
}

/// `offset-anchor: auto | <position>` (CSS Motion Path 1 §2.5).
pub(super) fn parse_offset_anchor(input: &mut Parser<'_, '_>) -> Option<OffsetAnchor> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Some(OffsetAnchor::Auto);
    }
    parse_position_strict(input).map(OffsetAnchor::Position)
}

/// `offset-rotate: [auto | reverse] || <angle>` (CSS Motion Path 1 §2.4).
pub(super) fn parse_offset_rotate(input: &mut Parser<'_, '_>) -> Option<OffsetRotate> {
    let (mut mode, mut angle) = (None, None);
    while !input.is_exhausted() {
        if angle.is_none()
            && let Ok(value) = input.try_parse(parse_rotate_angle)
        {
            angle = Some(value);
            continue;
        }
        if mode.is_some() {
            return None;
        }
        let token = input.next().ok()?.clone();
        mode = Some(match token {
            Token::Ident(ident) if ident.eq_ignore_ascii_case("auto") => OffsetRotateMode::Auto,
            Token::Ident(ident) if ident.eq_ignore_ascii_case("reverse") => {
                OffsetRotateMode::Reverse
            }
            _ => return None,
        });
    }
    if mode.is_none() && angle.is_none() {
        return None;
    }
    Some(OffsetRotate {
        mode: mode.unwrap_or(OffsetRotateMode::Fixed),
        angle: angle.unwrap_or(Angle(0.0)),
    })
}
