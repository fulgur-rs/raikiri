//! The CSS `transform`, `transform-origin` and `transform-box` of SVG
//! elements, as a host cascade declares them.
//!
//! SVG renderers such as usvg read the `transform` attribute in SVG syntax and
//! resolve `transform-origin` against the nearest viewport only. CSS
//! Transforms 1 §6 resolves both the origin and the percentages of a
//! `translate()` against the element's reference box, which for `fill-box`
//! and `stroke-box` is the element's bounding box. This module measures that
//! box with the SVG reader itself and writes the whole transform, origin
//! included, as one `matrix()` attribute that any SVG reader applies alike.

use std::collections::BTreeMap;
use std::ops::Range;

use super::{SVG_NAMESPACE, SelectorFreezeBudget, SvgError, SvgViewport};

/// The transform properties a host declares for one element. Each holds the
/// declared value text.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct DeclaredTransform {
    transform: Option<String>,
    origin: Option<String>,
    reference: Option<String>,
}

/// The declared transform properties of the elements of one SVG, by element
/// preorder index.
pub(crate) type DeclaredTransforms = BTreeMap<usize, DeclaredTransform>;

/// Records the declaration `raw` named `name` for the element at `index` when
/// it is one of the transform properties, and says whether it was.
pub(crate) fn record(
    declared: &mut DeclaredTransforms,
    index: usize,
    name: &str,
    raw: &str,
) -> bool {
    let field: fn(&mut DeclaredTransform) -> &mut Option<String> =
        if name.eq_ignore_ascii_case("transform") {
            |entry| &mut entry.transform
        } else if name.eq_ignore_ascii_case("transform-origin") {
            |entry| &mut entry.origin
        } else if name.eq_ignore_ascii_case("transform-box") {
            |entry| &mut entry.reference
        } else {
            return false;
        };
    *field(declared.entry(index).or_default()) = Some(declaration_value(raw).to_owned());
    true
}

/// The value of the declaration `raw`, without its name and `!important`.
fn declaration_value(raw: &str) -> &str {
    let value = raw.split_once(':').map_or(raw, |(_, value)| value).trim();
    match value.rfind('!') {
        Some(bang) if value[bang + 1..].trim().eq_ignore_ascii_case("important") => {
            value[..bang].trim_end()
        }
        _ => value,
    }
}

/// A `<length-percentage>` as a percentage of a box side plus a length.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Offset {
    percent: f32,
    px: f32,
}

impl Offset {
    fn resolve(self, start: f32, size: f32) -> f32 {
        start + size * self.percent / 100.0 + self.px
    }
}

/// One function of a transform list.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Function {
    Matrix(usvg::Transform),
    Translate(Offset, Offset),
}

/// The reference box of an element (CSS Transforms 1 §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reference {
    Fill,
    Stroke,
    View,
}

impl Reference {
    /// `content-box` and `border-box` stand for `fill-box` and `stroke-box`
    /// on an SVG element, which has no CSS layout box.
    fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "fill-box" | "content-box" => Self::Fill,
            "stroke-box" | "border-box" => Self::Stroke,
            _ => Self::View,
        }
    }
}

/// What one element needs to have its transform written out.
struct Plan {
    element: usize,
    functions: Vec<Function>,
    origin: (Offset, Offset),
    reference: Reference,
}

/// Writes the declared transforms of the elements of `source` as `matrix()`
/// attributes, each resolved against the element's reference box.
pub(crate) fn resolve(
    source: &str,
    declared: &DeclaredTransforms,
    viewport: SvgViewport,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    if declared.is_empty() {
        return Ok(source.to_owned());
    }
    budget.bytes(source.len())?;
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let elements: Vec<_> = xml.descendants().filter(|node| node.is_element()).collect();
    let mut plans = Vec::new();
    for (&index, declaration) in declared {
        let Some(node) = elements
            .get(index)
            .filter(|node| node.tag_name().namespace() == Some(SVG_NAMESPACE))
        else {
            continue;
        };
        let functions = match &declaration.transform {
            Some(text) => parse_transform_list(text),
            None => node
                .attribute("transform")
                .and_then(|text| text.parse::<svgtypes::Transform>().ok())
                .map(|t| vec![Function::Matrix(svg_matrix(t))]),
        };
        let Some(functions) = functions else {
            continue;
        };
        let origin = match &declaration.origin {
            Some(text) => parse_origin(text),
            None => node
                .attribute("transform-origin")
                .and_then(parse_origin_attribute),
        }
        .unwrap_or((
            Offset {
                percent: 0.0,
                px: 0.0,
            },
            Offset {
                percent: 0.0,
                px: 0.0,
            },
        ));
        let reference = declaration
            .reference
            .as_deref()
            .map_or(Reference::View, Reference::parse);
        plans.push(Plan {
            element: index,
            functions,
            origin,
            reference,
        });
    }
    if plans.is_empty() {
        return Ok(source.to_owned());
    }
    let boxes = measure(source, &elements, &plans, budget)?;
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for (plan, measured) in plans.iter().zip(boxes) {
        let node = elements[plan.element];
        let (x, y, width, height) = match plan.reference {
            Reference::View => view_box(node, viewport),
            _ => measured,
        };
        let origin_x = plan.origin.0.resolve(x, width);
        let origin_y = plan.origin.1.resolve(y, height);
        let mut matrix = usvg::Transform::from_translate(origin_x, origin_y);
        for function in &plan.functions {
            matrix = matrix.pre_concat(match *function {
                Function::Matrix(m) => m,
                Function::Translate(tx, ty) => {
                    usvg::Transform::from_translate(tx.resolve(0.0, width), ty.resolve(0.0, height))
                }
            });
        }
        let matrix = matrix.pre_translate(-origin_x, -origin_y);
        let value = format!(
            "matrix({} {} {} {} {} {})",
            matrix.sx, matrix.ky, matrix.kx, matrix.sy, matrix.tx, matrix.ty
        );
        budget.bytes(value.len().saturating_add(64))?;
        let mut written = false;
        for attribute in node
            .attributes()
            .filter(|attribute| attribute.namespace().is_none())
        {
            if attribute.name() == "transform" {
                edits.push((attribute.range(), format!("transform=\"{value}\"")));
                written = true;
            } else if attribute.name() == "transform-origin" {
                edits.push((attribute.range(), String::new()));
            }
        }
        if !written {
            let at = tag_insertion_point(source, node);
            edits.push((at..at, format!(" transform=\"{value}\"")));
        }
    }
    super::apply_selector_edits(source, edits, budget)
}

/// The offset in the start tag of `node` where an attribute can be added.
/// The parser has read the whole tag, so it always ends.
fn tag_insertion_point(source: &str, node: roxmltree::Node<'_, '_>) -> usize {
    let start = node.range().start;
    let end = super::root_start_tag_end(source, start).unwrap_or(start);
    if end > start && source.as_bytes()[end - 1] == b'/' {
        end - 1
    } else {
        end
    }
}

/// The bounding box of each planned element that takes one as its reference
/// box, in its own user space, read from the SVG reader's tree of a copy of
/// `source` where each such element is named and has no transform of its own.
/// An element the reader draws nothing for has an empty box at the origin.
fn measure(
    source: &str,
    elements: &[roxmltree::Node<'_, '_>],
    plans: &[Plan],
    budget: &mut SelectorFreezeBudget,
) -> Result<Vec<(f32, f32, f32, f32)>, SvgError> {
    let empty = (0.0, 0.0, 0.0, 0.0);
    if plans.iter().all(|plan| plan.reference == Reference::View) {
        return Ok(vec![empty; plans.len()]);
    }
    let base = super::unique_attribute_name(source, "raikiri-transform-box", budget)?;
    let mut edits = Vec::new();
    let mut ids = Vec::with_capacity(plans.len());
    for plan in plans {
        let node = elements[plan.element];
        if plan.reference == Reference::View {
            ids.push(None);
            continue;
        }
        let mut id = None;
        for attribute in node
            .attributes()
            .filter(|attribute| attribute.namespace().is_none())
        {
            match attribute.name() {
                "transform" | "transform-origin" => edits.push((attribute.range(), String::new())),
                "id" if !attribute.value().is_empty() => id = Some(attribute.value().to_owned()),
                _ => {}
            }
        }
        let id = match id {
            Some(id) => id,
            None => {
                let id = format!("{base}-{}", plan.element);
                let at = tag_insertion_point(source, node);
                edits.push((at..at, format!(" id=\"{id}\"")));
                id
            }
        };
        budget.bytes(id.len().saturating_add(64))?;
        ids.push(Some(id));
    }
    let probe = super::apply_selector_edits(source, edits, budget)?;
    let tree = super::parse_tree(&probe)?;
    Ok(plans
        .iter()
        .zip(ids)
        .map(|(plan, id)| {
            id.and_then(|id| {
                tree.node_by_id(&id).map(|node| {
                    let rect = if plan.reference == Reference::Stroke {
                        node.stroke_bounding_box()
                    } else {
                        node.bounding_box()
                    };
                    (rect.x(), rect.y(), rect.width(), rect.height())
                })
            })
            .unwrap_or(empty)
        })
        .collect())
}

/// The nearest SVG viewport of `node` as `x`, `y`, `width` and `height` in
/// the user space the element is drawn in: the `viewBox` of the nearest `svg`
/// element above it, or that element's size without one.
fn view_box(node: roxmltree::Node<'_, '_>, viewport: SvgViewport) -> (f32, f32, f32, f32) {
    let is_svg = |node: &roxmltree::Node<'_, '_>| {
        node.tag_name().namespace() == Some(SVG_NAMESPACE) && node.tag_name().name() == "svg"
    };
    let svg = node.ancestors().skip(1).find(is_svg);
    if let Some(view_box) = svg
        .and_then(|svg| svg.attribute("viewBox"))
        .and_then(|text| text.parse::<svgtypes::ViewBox>().ok())
    {
        return (
            view_box.x as f32,
            view_box.y as f32,
            view_box.w as f32,
            view_box.h as f32,
        );
    }
    // The outermost `svg` element takes the host's viewport, whatever its
    // attributes say.
    let nested = svg.filter(|svg| svg.ancestors().skip(1).any(|above| is_svg(&above)));
    let side = |name: &str, fallback: f32| {
        nested
            .and_then(|svg| svg.attribute(name))
            .and_then(|text| text.parse::<svgtypes::Length>().ok())
            .map_or(fallback, |length| svg_offset(length).resolve(0.0, fallback))
    };
    (
        0.0,
        0.0,
        side("width", viewport.width),
        side("height", viewport.height),
    )
}

/// An SVG `<length>` of a presentation attribute as an offset.
fn svg_offset(length: svgtypes::Length) -> Offset {
    let number = length.number as f32;
    let px = match length.unit {
        svgtypes::LengthUnit::Percent => {
            return Offset {
                percent: number,
                px: 0.0,
            };
        }
        svgtypes::LengthUnit::In => number * 96.0,
        svgtypes::LengthUnit::Cm => number * 96.0 / 2.54,
        svgtypes::LengthUnit::Mm => number * 96.0 / 25.4,
        svgtypes::LengthUnit::Pt => number * 4.0 / 3.0,
        svgtypes::LengthUnit::Pc => number * 16.0,
        _ => number,
    };
    Offset { percent: 0.0, px }
}

fn svg_matrix(t: svgtypes::Transform) -> usvg::Transform {
    usvg::Transform::from_row(
        t.a as f32, t.b as f32, t.c as f32, t.d as f32, t.e as f32, t.f as f32,
    )
}

/// Reads a `transform-origin` presentation attribute by the CSS grammar
/// (CSS Transforms 1 §7): one or two positions, a keyword pair in either
/// order, and an optional `z` length that a flat element has no use for.
/// `None` for an invalid value, which the attribute then does not set.
fn parse_origin_attribute(text: &str) -> Option<(Offset, Offset)> {
    #[derive(Clone, Copy, PartialEq)]
    enum Item {
        Left,
        Right,
        Top,
        Bottom,
        Center,
        Length(Offset),
    }
    let percent = |percent| Offset { percent, px: 0.0 };
    let item = |word: &str| -> Option<Item> {
        Some(match word.to_ascii_lowercase().as_str() {
            "left" => Item::Left,
            "right" => Item::Right,
            "top" => Item::Top,
            "bottom" => Item::Bottom,
            "center" => Item::Center,
            _ => {
                let length = word.parse::<svgtypes::Length>().ok()?;
                if matches!(
                    length.unit,
                    svgtypes::LengthUnit::Em | svgtypes::LengthUnit::Ex
                ) {
                    return None;
                }
                Item::Length(svg_offset(length))
            }
        })
    };
    let horizontal = |item: Item| match item {
        Item::Left => Some(percent(0.0)),
        Item::Center => Some(percent(50.0)),
        Item::Right => Some(percent(100.0)),
        Item::Length(offset) => Some(offset),
        _ => None,
    };
    let vertical = |item: Item| match item {
        Item::Top => Some(percent(0.0)),
        Item::Center => Some(percent(50.0)),
        Item::Bottom => Some(percent(100.0)),
        Item::Length(offset) => Some(offset),
        _ => None,
    };
    let items = text
        .split_ascii_whitespace()
        .map(item)
        .collect::<Option<Vec<_>>>()?;
    let (first, second) = match items[..] {
        [one] => {
            return match one {
                Item::Top | Item::Bottom => Some((percent(50.0), vertical(one)?)),
                _ => Some((horizontal(one)?, percent(50.0))),
            };
        }
        [first, second] => (first, second),
        [first, second, Item::Length(z)] if z.percent == 0.0 => (first, second),
        _ => return None,
    };
    let keyword = |item: Item| !matches!(item, Item::Length(_));
    if let (Some(x), Some(y)) = (horizontal(first), vertical(second)) {
        return Some((x, y));
    }
    // A vertical keyword comes first only before a horizontal keyword.
    if keyword(first) && keyword(second) {
        return Some((horizontal(second)?, vertical(first)?));
    }
    None
}

/// Reads a `transform` list as the host writes it (see the module comment):
/// `none`, or `matrix()`, `translate()`, `scale()`, `rotate()` and `skew()`
/// with every argument given. `None` for any other text.
fn parse_transform_list(text: &str) -> Option<Vec<Function>> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    if parser
        .try_parse(|parser| parser.expect_ident_matching("none"))
        .is_ok()
    {
        return parser.expect_exhausted().ok().map(|()| Vec::new());
    }
    let mut functions = Vec::new();
    while !parser.is_exhausted() {
        let name = parser.expect_function().ok()?.to_ascii_lowercase();
        let function = parser
            .parse_nested_block(|parser| {
                let function = match name.as_str() {
                    "matrix" => {
                        let mut values = [0.0; 6];
                        for (index, value) in values.iter_mut().enumerate() {
                            if index > 0 {
                                parser.expect_comma()?;
                            }
                            *value = parser.expect_number()?;
                        }
                        let [a, b, c, d, e, f] = values;
                        Function::Matrix(usvg::Transform::from_row(a, b, c, d, e, f))
                    }
                    "translate" => {
                        let x = parse_offset(parser)?;
                        parser.expect_comma()?;
                        Function::Translate(x, parse_offset(parser)?)
                    }
                    "scale" => {
                        let x = parser.expect_number()?;
                        parser.expect_comma()?;
                        Function::Matrix(usvg::Transform::from_scale(x, parser.expect_number()?))
                    }
                    "rotate" => {
                        Function::Matrix(usvg::Transform::from_rotate(parse_degrees(parser)?))
                    }
                    "skew" => {
                        let x = parse_degrees(parser)?;
                        parser.expect_comma()?;
                        let y = parse_degrees(parser)?;
                        Function::Matrix(usvg::Transform::from_row(
                            1.0,
                            y.to_radians().tan(),
                            x.to_radians().tan(),
                            1.0,
                            0.0,
                            0.0,
                        ))
                    }
                    _ => return Err(parser.new_custom_error::<(), ()>(())),
                };
                parser.expect_exhausted()?;
                Ok(function)
            })
            .ok()?;
        functions.push(function);
    }
    Some(functions)
}

/// Reads `transform-origin` as the host writes it: two offsets.
fn parse_origin(text: &str) -> Option<(Offset, Offset)> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    let x = parse_offset(&mut parser).ok()?;
    let y = parse_offset(&mut parser).ok()?;
    parser.expect_exhausted().ok()?;
    Some((x, y))
}

/// Reads `Npx`, `N%` or `calc(N% + Npx)`.
fn parse_offset<'i>(
    parser: &mut cssparser::Parser<'i, '_>,
) -> Result<Offset, cssparser::ParseError<'i, ()>> {
    let location = parser.current_source_location();
    match parser.next()?.clone() {
        cssparser::Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("px") => {
            Ok(Offset {
                percent: 0.0,
                px: value,
            })
        }
        cssparser::Token::Percentage { unit_value, .. } => Ok(Offset {
            percent: unit_value * 100.0,
            px: 0.0,
        }),
        cssparser::Token::Function(name) if name.eq_ignore_ascii_case("calc") => parser
            .parse_nested_block(|parser| {
                let percent = parser.expect_percentage()? * 100.0;
                parser.expect_delim('+')?;
                let px = match parser.next()?.clone() {
                    cssparser::Token::Dimension { value, unit, .. }
                        if unit.eq_ignore_ascii_case("px") =>
                    {
                        value
                    }
                    token => return Err(parser.new_unexpected_token_error(token)),
                };
                parser.expect_exhausted()?;
                Ok(Offset { percent, px })
            }),
        token => Err(location.new_unexpected_token_error(token)),
    }
}

/// Reads an angle in `deg`.
fn parse_degrees<'i>(
    parser: &mut cssparser::Parser<'i, '_>,
) -> Result<f32, cssparser::ParseError<'i, ()>> {
    let location = parser.current_source_location();
    match parser.next()?.clone() {
        cssparser::Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("deg") => {
            Ok(value)
        }
        token => Err(location.new_unexpected_token_error(token)),
    }
}

#[cfg(test)]
mod tests;
