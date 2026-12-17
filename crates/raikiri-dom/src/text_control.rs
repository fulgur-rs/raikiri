//! Natural sizes of text entry controls.
//!
//! A `<textarea>` and an `<input>` that takes typed text have no content to
//! size them by: their size comes from their attributes and their font
//! (HTML Standard §15.5.4 and §15.5.15). The width of a single-line control
//! is `size` average characters, and that of a multi-line one `cols`
//! average characters, with the room browsers keep beside the text for a
//! vertical scrollbar; the height is one line, or `rows` lines. This is the
//! natural (content-box) size; the control's padding and border are added by
//! layout around it.

use raikiri_style::{CascadeResult, ChFontKey, ComputedLineHeight};
use shodo::font::FontCollection;

use crate::document::Document;
use crate::node::{Node, NodeData};

/// Width browsers keep beside the text of a multi-line control for its
/// vertical scrollbar (its `overflow` is `auto`), which they include in its
/// natural width.
const MULTI_LINE_SCROLLBAR_WIDTH: f32 = 15.0;

/// How a text control is sized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextControl {
    /// An `<input>` in a typed-text state: `size` characters on one line.
    SingleLine { size: u32 },
    /// A `<textarea>`: `cols` characters on each of `rows` lines.
    MultiLine { cols: u32, rows: u32 },
}

/// The text control `node` is, or `None` when it is no text control.
///
/// The `<input>` states that take typed text are Text, Search, Telephone,
/// URL, Email, Password and Number; a missing or unknown `type` is the Text
/// state (HTML Standard §4.10.5). The attributes follow the rules for
/// parsing non-negative integers, and a value that is not above zero, or is
/// past the largest a signed 32-bit integer holds, takes the default: `size` 20 (§4.10.5.3.2), `cols` 20 and `rows` 2
/// (§4.10.11). The Number state does not take `size`, and keeps the
/// default.
pub(crate) fn text_control(node: &Node) -> Option<TextControl> {
    if node.namespace_uri().is_some() {
        return None;
    }
    let positive = |name: &str, default: u32| {
        node.attribute(name)
            .and_then(parse_non_negative_integer)
            .filter(|&value| value > 0 && value <= i32::MAX as u32)
            .unwrap_or(default)
    };
    match node.tag_name()? {
        "textarea" => Some(TextControl::MultiLine {
            cols: positive("cols", 20),
            rows: positive("rows", 2),
        }),
        "input" if takes_typed_text(node.attribute("type")) => Some(TextControl::SingleLine {
            size: if node
                .attribute("type")
                .is_some_and(|kind| kind.eq_ignore_ascii_case("number"))
            {
                20
            } else {
                positive("size", 20)
            },
        }),
        _ => None,
    }
}

/// Whether an `<input>` with the `type` attribute `kind` takes typed text.
fn takes_typed_text(kind: Option<&str>) -> bool {
    const OTHER_STATES: &[&str] = &[
        "hidden",
        "date",
        "month",
        "week",
        "time",
        "datetime-local",
        "range",
        "color",
        "checkbox",
        "radio",
        "file",
        "submit",
        "image",
        "reset",
        "button",
    ];
    kind.is_none_or(|kind| {
        !OTHER_STATES
            .iter()
            .any(|state| state.eq_ignore_ascii_case(kind))
    })
}

/// The HTML rules for parsing non-negative integers: leading ASCII
/// whitespace and a `+` are skipped, and the digits that follow are the
/// value, whatever comes after them. Values past `u32::MAX` saturate.
fn parse_non_negative_integer(value: &str) -> Option<u32> {
    let value = value.trim_start_matches([' ', '\t', '\n', '\x0C', '\r']);
    let value = value.strip_prefix('+').unwrap_or(value);
    let digits = value.bytes().take_while(u8::is_ascii_digit);
    let mut parsed = None;
    for digit in digits {
        let next = parsed.unwrap_or(0u32);
        parsed = Some(
            next.saturating_mul(10)
                .saturating_add(u32::from(digit - b'0')),
        );
    }
    parsed
}

/// Give every text control of `document` its natural size, from its
/// attributes and the font its computed style in `cascade` selects in the
/// document's fonts, and a single-line control the line its text sits on.
/// Does nothing before the document has fonts.
pub(crate) fn resolve_text_control_sizes(document: &mut Document, cascade: &CascadeResult) {
    let Some(fonts) = document.font_collection().cloned() else {
        return;
    };
    let mut sizes = Vec::new();
    for (id, node) in document.nodes.iter().enumerate() {
        let NodeData::Element(element) = &node.data else {
            continue;
        };
        let sized = text_control(node)
            .zip(cascade.computed.get(id))
            .map(|(control, cv)| {
                let key = ChFontKey::new(
                    cv.font_family.clone(),
                    cv.font_size,
                    cv.font_weight,
                    cv.font_style,
                    cv.font_optical_sizing,
                );
                let sized = natural_size(&fonts, &key, &cv.line_height, control);
                // The natural size is physical: a vertical control's
                // characters run down its height.
                let (width, height) = if cv.cssom_writing_mode.is_vertical() {
                    (sized.height, sized.width)
                } else {
                    (sized.width, sized.height)
                };
                (raikiri_traits::IntrinsicBox::new(width, height), sized.line)
            });
        // An element that is no longer a text control keeps no line; its
        // natural size is the other passes' to give.
        let (natural, line) = match sized {
            Some((natural, line)) => (Some(natural), line),
            None => (element.image_intrinsic_size, None),
        };
        if element.image_intrinsic_size != natural || element.text_control_line != line {
            sizes.push((id, natural, line));
        }
    }
    if sizes.is_empty() {
        return;
    }
    for (id, natural, line) in sizes {
        if let NodeData::Element(element) = &mut document.nodes[id].data {
            element.image_intrinsic_size = natural;
            element.text_control_line = line;
        }
    }
    document.invalidate_layout_cache();
}

/// The natural size of a text control, and the line of a single-line one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct NaturalSize {
    width: f32,
    height: f32,
    /// The height of the line and the distance from its top to the baseline.
    line: Option<(f32, f32)>,
}

/// The natural size of `control` in the font `key`, with the computed
/// `line_height`.
///
/// The width is that of the characters, the average character width (see
/// [`crate::layout::ifc::ch::control_font_metrics`]) times their count
/// rounded up, to which a single-line control adds the difference between
/// the widest character and that average, and a multi-line one the room of
/// its scrollbar. The text sits in the middle of its line, as on any line.
fn natural_size(
    fonts: &FontCollection,
    key: &ChFontKey,
    line_height: &ComputedLineHeight,
    control: TextControl,
) -> NaturalSize {
    let size = key.size.0;
    let metrics = crate::layout::ifc::ch::control_font_metrics(fonts, key);
    let normal = crate::layout::measure_normal_line_height(fonts, key).unwrap_or(size * 1.2);
    let line = match line_height {
        ComputedLineHeight::Normal => normal,
        ComputedLineHeight::Number(factor) => factor * size,
        ComputedLineHeight::Length(length) => length.0,
    };
    match control {
        TextControl::SingleLine { size: chars } => {
            // The line of a single-line control is never shorter than a
            // `normal` one.
            let line = line.max(normal);
            let text = (metrics.average * chars as f32).ceil();
            let widest = metrics
                .widest
                .map_or(0.0, |widest| widest - metrics.average);
            let baseline = (line - metrics.ascent - metrics.descent) / 2.0 + metrics.ascent;
            NaturalSize {
                width: text + widest,
                height: line,
                line: Some((line, baseline)),
            }
        }
        TextControl::MultiLine { cols, rows } => NaturalSize {
            width: (metrics.average * cols as f32).ceil() + MULTI_LINE_SCROLLBAR_WIDTH,
            height: line * rows as f32,
            line: None,
        },
    }
}

#[cfg(test)]
mod tests;
