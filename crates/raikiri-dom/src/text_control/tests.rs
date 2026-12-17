use super::*;
use crate::layout::ifc::test_support::ahem_fonts;
use raikiri_style::property::{FontOpticalSizing, FontStyle};
use raikiri_style::{ComputedLength, FontFamilyName};
use std::sync::Arc;

/// The control `tag` with the attributes `attrs` is, in a document of its
/// own.
fn control(tag: &str, attrs: &[(&str, &str)]) -> Option<TextControl> {
    let mut document = Document::new();
    let id = document.append_element(None, tag, None::<&str>);
    for (name, value) in attrs {
        document.set_element_attribute(id, *name, *value).unwrap();
    }
    text_control(&document.nodes[id])
}

fn ahem(size: f32) -> ChFontKey {
    ChFontKey::new(
        Arc::new(vec![FontFamilyName::named("Ahem")]),
        ComputedLength(size),
        400.0,
        FontStyle::Normal,
        FontOpticalSizing::Auto,
    )
}

#[test]
fn textarea_takes_cols_and_rows_with_their_defaults() {
    assert_eq!(
        control("textarea", &[]),
        Some(TextControl::MultiLine { cols: 20, rows: 2 })
    );
    assert_eq!(
        control("textarea", &[("cols", "10"), ("rows", " +3")]),
        Some(TextControl::MultiLine { cols: 10, rows: 3 })
    );
    // Zero and values that do not parse take the defaults.
    assert_eq!(
        control("textarea", &[("cols", "0"), ("rows", "x")]),
        Some(TextControl::MultiLine { cols: 20, rows: 2 })
    );
}

#[test]
fn input_takes_size_in_the_states_that_take_typed_text() {
    for kind in [
        None,
        Some("text"),
        Some("PASSWORD"),
        Some("number"),
        Some("bogus"),
    ] {
        let attrs: Vec<_> = kind.map(|kind| ("type", kind)).into_iter().collect();
        assert_eq!(
            control("input", &attrs),
            Some(TextControl::SingleLine { size: 20 }),
            "{kind:?}"
        );
    }
    // Digits are read up to the first other character.
    assert_eq!(
        control("input", &[("size", "5px")]),
        Some(TextControl::SingleLine { size: 5 })
    );
    for kind in ["checkbox", "Hidden", "submit", "range"] {
        assert_eq!(control("input", &[("type", kind)]), None, "{kind}");
    }
    assert_eq!(control("div", &[]), None);
}

#[test]
fn foreign_elements_are_no_text_controls() {
    let mut document = Document::new();
    let id = document.append_element(None, "input", None::<&str>);
    if let NodeData::Element(element) = &mut document.nodes[id].data {
        element.namespace = Some("http://www.w3.org/2000/svg".into());
    }
    assert_eq!(text_control(&document.nodes[id]), None);
}

#[test]
fn non_negative_integers_saturate() {
    assert_eq!(parse_non_negative_integer("99999999999"), Some(u32::MAX));
    assert_eq!(parse_non_negative_integer("\t\n42"), Some(42));
    assert_eq!(parse_non_negative_integer("-1"), None);
    assert_eq!(parse_non_negative_integer(""), None);
}

#[test]
fn single_line_width_is_average_characters_plus_the_widest_one() {
    // Ahem: an average of 982/1000 em and a bounding box one em wide. At
    // 10px both round to 10px, so twenty characters are 200px.
    let sized = natural_size(
        &ahem_fonts(),
        &ahem(10.0),
        &ComputedLineHeight::Normal,
        TextControl::SingleLine { size: 20 },
    );
    assert_eq!(
        sized,
        NaturalSize {
            width: 200.0,
            height: 10.0,
            line: Some((10.0, 8.0)),
        }
    );
    // A taller line centers the text in it.
    let sized = natural_size(
        &ahem_fonts(),
        &ahem(10.0),
        &ComputedLineHeight::Number(2.0),
        TextControl::SingleLine { size: 1 },
    );
    assert_eq!(
        (sized.width, sized.height, sized.line),
        (10.0, 20.0, Some((20.0, 13.0)))
    );
}

#[test]
fn multi_line_width_keeps_room_for_a_scrollbar() {
    let sized = natural_size(
        &ahem_fonts(),
        &ahem(10.0),
        &ComputedLineHeight::Length(ComputedLength(12.0)),
        TextControl::MultiLine { cols: 3, rows: 4 },
    );
    assert_eq!(
        sized,
        NaturalSize {
            width: 45.0,
            height: 48.0,
            line: None,
        }
    );
}

#[test]
fn a_face_without_an_average_takes_the_advance_of_zero() {
    // At size zero the average is zero, which no face may state.
    let sized = natural_size(
        &ahem_fonts(),
        &ahem(0.0),
        &ComputedLineHeight::Normal,
        TextControl::SingleLine { size: 20 },
    );
    assert_eq!((sized.width, sized.height), (0.0, 0.0));
}

#[test]
fn sizes_past_a_signed_32_bit_integer_take_the_default() {
    assert_eq!(
        control("input", &[("size", "2147483648")]),
        Some(TextControl::SingleLine { size: 20 })
    );
    assert_eq!(
        control("input", &[("size", "2147483647")]),
        Some(TextControl::SingleLine { size: 2147483647 })
    );
}

#[test]
fn a_single_line_is_never_shorter_than_a_normal_one() {
    let sized = natural_size(
        &ahem_fonts(),
        &ahem(10.0),
        &ComputedLineHeight::Length(ComputedLength(4.0)),
        TextControl::SingleLine { size: 1 },
    );
    assert_eq!((sized.height, sized.line), (10.0, Some((10.0, 8.0))));
}

/// Lay `document` out's text controls with Ahem, in a fresh cascade.
fn resolve(document: &mut Document) {
    document.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(document);
    let cascade = raikiri_style::cascade(document, &rules).expect("cascade");
    resolve_text_control_sizes(document, &cascade);
}

#[test]
fn an_input_that_takes_another_type_drops_its_line() {
    let mut document = Document::new();
    let root = document.append_element(Some(0), "html", None::<&str>);
    let input = document.append_element(Some(root), "input", Some("font:10px Ahem"));
    // Without fonts nothing is measured.
    resolve(&mut document);
    assert_eq!(document.nodes[input].text_control_line(), None);
    document.set_font_collection(ahem_fonts());
    resolve(&mut document);
    assert_eq!(document.nodes[input].text_control_line(), Some((10.0, 8.0)));
    assert_eq!(
        document.nodes[input].image_intrinsic_size(),
        Some((200.0, 10.0))
    );
    // Measuring again changes nothing.
    resolve(&mut document);
    assert_eq!(
        document.nodes[input].image_intrinsic_size(),
        Some((200.0, 10.0))
    );
    document
        .set_element_attribute(input, "type", "checkbox")
        .unwrap();
    resolve(&mut document);
    assert_eq!(document.nodes[input].text_control_line(), None);
}

#[test]
fn a_vertical_control_runs_its_characters_down() {
    let mut document = Document::new();
    let root = document.append_element(Some(0), "html", None::<&str>);
    let textarea = document.append_element(
        Some(root),
        "textarea",
        Some("font:10px/10px Ahem;writing-mode:vertical-rl"),
    );
    document.set_font_collection(ahem_fonts());
    resolve(&mut document);
    assert_eq!(
        document.nodes[textarea].image_intrinsic_size(),
        Some((20.0, 215.0))
    );
    assert_eq!(document.nodes[textarea].text_control_line(), None);
}

#[test]
fn only_elements_have_a_line() {
    let mut document = Document::new();
    let root = document.append_element(Some(0), "html", None::<&str>);
    let text = document.append_text(root, "x");
    assert_eq!(document.nodes[text].text_control_line(), None);
}
