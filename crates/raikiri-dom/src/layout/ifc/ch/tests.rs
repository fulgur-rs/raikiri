use super::*;
use crate::layout::ifc::test_support::ahem_fonts;
use raikiri_style::property::{FontOpticalSizing, FontStyle as CssFontStyle};
use raikiri_style::{ComputedLength, FontFamilyName};
use shodo::font::{FontCollection, FontOptions};
use shodo::limits::Limits;
use std::sync::Arc;

const CANVAS_TEST: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/CanvasTest-nospace.ttf"
));

fn key(family: &[&str], size: f32) -> ChFontKey {
    ChFontKey::new(
        Arc::new(
            family
                .iter()
                .map(|name| FontFamilyName::named(*name))
                .collect(),
        ),
        ComputedLength(size),
        400.0,
        CssFontStyle::Normal,
        FontOpticalSizing::Auto,
    )
}

fn empty_collection() -> FontCollection {
    FontCollection::with_options(
        &Limits::default(),
        FontOptions {
            system_fonts: false,
            ..Default::default()
        },
    )
}

#[test]
fn ch_is_the_zero_advance_of_the_selected_face() {
    // Ahem draws every glyph one em wide.
    assert_eq!(ch_advance(&ahem_fonts(), &key(&["Ahem"], 10.0)), 10.0);
    assert_eq!(ch_advance(&ahem_fonts(), &key(&["Ahem"], 24.0)), 24.0);
}

#[test]
fn ch_takes_the_first_family_that_has_a_face() {
    // The first family is not registered, so the second decides.
    assert_eq!(
        ch_advance(&ahem_fonts(), &key(&["NoSuchFace", "Ahem"], 10.0)),
        10.0
    );
}

#[test]
fn ch_falls_back_to_half_an_em_without_a_face() {
    assert_eq!(ch_advance(&empty_collection(), &key(&["Ahem"], 10.0)), 5.0);
}

#[test]
fn ch_falls_back_to_half_an_em_when_the_face_has_no_zero() {
    // CanvasTestNoSpace is registered and is the selected face, but it has no
    // `0`, so `ch` is half an em (CSS Values 4 §6.1.1).
    let canvas = empty_collection();
    canvas
        .register(CANVAS_TEST.to_vec())
        .expect("register the canvas font");
    assert_eq!(ch_advance(&canvas, &key(&["CanvasTestNoSpace"], 10.0)), 5.0);
}

#[test]
fn normal_line_height_measures_the_first_face_even_without_a_space() {
    // CanvasTestNoSpace has no U+0020, but the engine still sets a `normal`
    // line in it as the first family's face, so `lh` measures it too rather
    // than the next family's Ahem.
    let fonts = empty_collection();
    fonts
        .register(CANVAS_TEST.to_vec())
        .expect("register the canvas font");
    fonts
        .register(crate::layout::ifc::test_support::AHEM.to_vec())
        .expect("register Ahem");
    let canvas = key(&["CanvasTestNoSpace"], 20.0);
    let measured = measure_normal_line_height(&fonts, &canvas).expect("a face");
    assert_eq!(
        measure_normal_line_height(&fonts, &key(&["CanvasTestNoSpace", "Ahem"], 20.0)),
        Some(measured)
    );
    assert_ne!(
        measure_normal_line_height(&fonts, &key(&["Ahem"], 20.0)),
        Some(measured)
    );
}

#[test]
fn control_metrics_round_the_face_average_and_widest_widths() {
    // Ahem states an average of 982/1000 em and a bounding box one em wide.
    let metrics = control_font_metrics(&ahem_fonts(), &key(&["Ahem"], 13.0));
    assert_eq!(metrics.average, 13.0);
    assert_eq!(metrics.widest, Some(13.0));
    let metrics = control_font_metrics(&ahem_fonts(), &key(&["Ahem"], 25.0));
    assert_eq!((metrics.average, metrics.widest), (25.0, Some(25.0)));
}

#[test]
fn control_metrics_without_a_face_take_half_an_em_and_split_the_size() {
    let metrics = control_font_metrics(&empty_collection(), &key(&["Ahem"], 10.0));
    assert_eq!(
        metrics,
        ControlFontMetrics {
            average: 5.0,
            widest: None,
            ascent: 8.0,
            descent: 2.0,
        }
    );
}
