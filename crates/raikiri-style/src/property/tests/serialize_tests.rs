//! Tests for property value serialization in `serialize.rs`.

use super::*;

#[test]
fn serialize_length_formats_each_unit() {
    assert_eq!(serialize_length(&Length::Px(10.0)), "10px");
    assert_eq!(serialize_length(&Length::Em(1.5)), "1.5em");
    assert_eq!(serialize_length(&Length::Rem(1.0)), "1rem");
    assert_eq!(serialize_length(&Length::Percent(50.0)), "50%");
    assert_eq!(serialize_length(&Length::Pt(12.0)), "12pt");
    assert_eq!(serialize_length(&Length::Ex(1.0)), "1ex");
    assert_eq!(serialize_length(&Length::Rex(1.0)), "1rex");
    assert_eq!(serialize_length(&Length::Ch(1.0)), "1ch");
    assert_eq!(serialize_length(&Length::Rch(1.0)), "1rch");
    assert_eq!(serialize_length(&Length::Ic(1.0)), "1ic");
    assert_eq!(serialize_length(&Length::Ric(1.0)), "1ric");
    assert_eq!(serialize_length(&Length::Cm(1.0)), "1cm");
    assert_eq!(serialize_length(&Length::Mm(1.0)), "1mm");
    assert_eq!(serialize_length(&Length::Q(1.0)), "1q");
    assert_eq!(serialize_length(&Length::In(1.0)), "1in");
    assert_eq!(serialize_length(&Length::Pc(1.0)), "1pc");
    assert_eq!(serialize_length(&Length::Lh(1.0)), "1lh");
    assert_eq!(serialize_length(&Length::Rlh(1.0)), "1rlh");
    assert_eq!(serialize_length(&Length::Vw(1.0)), "1vw");
    assert_eq!(serialize_length(&Length::Vh(1.0)), "1vh");
    assert_eq!(serialize_length(&Length::Vi(1.0)), "1vi");
    assert_eq!(serialize_length(&Length::Vb(1.0)), "1vb");
    assert_eq!(serialize_length(&Length::Vmin(1.0)), "1vmin");
    assert_eq!(serialize_length(&Length::Vmax(1.0)), "1vmax");
}

#[test]
fn serialize_length_formats_negative_and_fractional_values() {
    assert_eq!(serialize_length(&Length::Px(-5.0)), "-5px");
    assert_eq!(serialize_length(&Length::Px(0.0)), "0px");
    assert_eq!(serialize_length(&Length::Percent(33.333332)), "33.3333%");
}

#[test]
fn serialize_length_or_auto_formats_length_and_auto() {
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::Length(Length::Px(10.0))),
        "10px"
    );
    assert_eq!(serialize_length_or_auto(&LengthOrAuto::Auto), "auto");
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::MinContent),
        "min-content"
    );
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::MaxContent),
        "max-content"
    );
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::FitContent),
        "fit-content"
    );
    assert_eq!(serialize_length_or_auto(&LengthOrAuto::Stretch), "stretch");
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::FitContentOf(LengthPercentageOrCalc::Length(
            Length::Percent(50.0)
        ))),
        "fit-content(50%)"
    );
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::FitContentOf(LengthPercentageOrCalc::Calc(
            CalcLengthPercentage {
                percent: 10.0,
                px: 20.0
            }
        ))),
        "fit-content(calc(10% + 20px))"
    );
}

#[test]
fn serialize_length_or_auto_formats_relative_calc_terms_in_canonical_order() {
    let term = |value, unit| RelativeCalcLengthPercentage::from_unit(value, unit).unwrap();
    let calc = term(-2.0, "px")
        .add_scaled(term(50.0, "%"), 1.0)
        .and_then(|calc| calc.add_scaled(term(1.5, "em"), -1.0))
        .unwrap();
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::RelativeCalc(calc)),
        "calc(50% - 1.5em - 2px)"
    );
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::RelativeCalc(term(-10.0, "dvh"))),
        "calc(-10vh)"
    );
    for unit in [
        "em", "ch", "rem", "lh", "rlh", "vw", "vh", "vi", "vb", "vmin", "vmax",
    ] {
        assert_eq!(
            serialize_length_or_auto(&LengthOrAuto::RelativeCalc(term(2.0, unit))),
            format!("calc(2{unit})")
        );
    }
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::RelativeCalc(
            term(50.0, "%").add_scaled(term(1.0, "vw"), 1.0).unwrap()
        )),
        "calc(50% + 1vw)"
    );
    assert_eq!(
        serialize_length_or_auto(&LengthOrAuto::RelativeCalc(
            term(100.0, "vh").add_scaled(term(2.0, "em"), -1.0).unwrap()
        )),
        "calc(-2em + 100vh)"
    );
    assert_eq!(
        serialize_relative_calc_length_percentage(&RelativeCalcLengthPercentage::default()),
        "calc(0px)"
    );
}

#[test]
fn serialize_value_covers_simple_length_variants() {
    assert_eq!(
        serialize_value(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Px(10.0)).into()
        )),
        Some("10px".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::OutlineWidth(Length::Px(2.0))),
        Some("2px".to_owned())
    );
}

#[test]
fn serialize_value_covers_the_contain_intrinsic_lengths() {
    let size = |auto, length| ContainIntrinsicSize { auto, length };
    let px = |value| Some(ContainIntrinsicLength::Length(Length::Px(value)));
    let calc = crate::cascade::parse_relative_calc_length_percentage("calc(2em + 10px)")
        .map(ContainIntrinsicLength::Calc);
    for (value, want) in [
        (size(false, None), "none"),
        (size(true, None), "auto none"),
        (size(false, px(100.0)), "100px"),
        (size(true, px(100.0)), "auto 100px"),
        (size(false, calc), "calc(2em + 10px)"),
        (size(true, calc), "auto calc(2em + 10px)"),
    ] {
        assert_eq!(
            serialize_value(&PropertyValue::ContainIntrinsicWidth(value)),
            Some(want.to_owned())
        );
        assert_eq!(
            serialize_value(&PropertyValue::ContainIntrinsicHeight(value)),
            Some(want.to_owned())
        );
    }
    // The shorthand has no single-value form here, as for `gap`.
    assert_eq!(
        serialize_value(&PropertyValue::ContainIntrinsicSize(
            ContainIntrinsicSizeShorthand {
                width: size(false, None),
                height: size(false, None),
            }
        )),
        None
    );
}

#[test]
fn serialize_value_covers_safe_length_or_auto_variants() {
    assert_eq!(
        serialize_value(&PropertyValue::Top(LengthOrAuto::Auto)),
        Some("auto".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::MarginLeft(LengthOrAuto::Length(
            Length::Percent(10.0)
        ))),
        Some("10%".to_owned())
    );
}

#[test]
fn serialize_value_covers_inset_shorthands() {
    let px = |v| LengthOrAuto::Length(Length::Px(v));
    assert_eq!(
        serialize_value(&PropertyValue::Inset(Box::new(Sides {
            top: px(1.0),
            right: LengthOrAuto::Auto,
            bottom: px(3.0),
            left: LengthOrAuto::Auto,
        }))),
        Some("1px auto 3px".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::InsetInline(StartEnd {
            start: px(1.0),
            end: LengthOrAuto::Auto,
        })),
        Some("1px auto".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::InsetBlock(StartEnd {
            start: LengthOrAuto::Auto,
            end: px(2.0),
        })),
        Some("auto 2px".to_owned())
    );
    // The margin pairs share the arm with the inset pairs.
    assert_eq!(
        serialize_value(&PropertyValue::MarginInline(StartEnd::both(px(4.0)))),
        Some("4px".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::MarginBlock(StartEnd {
            start: px(1.0),
            end: px(2.0),
        })),
        Some("1px 2px".to_owned())
    );
}

#[test]
fn serialize_value_excludes_width_height_min_max_variants() {
    assert_eq!(
        serialize_value(&PropertyValue::Width(LengthOrAuto::Auto)),
        None
    );
    assert_eq!(
        serialize_value(&PropertyValue::Height(LengthOrAuto::Auto)),
        None
    );
    assert_eq!(
        serialize_value(&PropertyValue::MinWidth(LengthOrAuto::Auto)),
        None
    );
    assert_eq!(
        serialize_value(&PropertyValue::MinHeight(LengthOrAuto::Auto)),
        None
    );
    assert_eq!(
        serialize_value(&PropertyValue::MaxWidth(LengthOrAuto::Auto)),
        None
    );
    assert_eq!(
        serialize_value(&PropertyValue::MaxHeight(LengthOrAuto::Auto)),
        None
    );
}

#[test]
fn serialize_value_collapses_sides_by_css_box_model_rules() {
    assert_eq!(
        serialize_value(&PropertyValue::Padding(Box::new(Sides::all(
            LengthPercentageOrCalc::Length(Length::Px(10.0)).into()
        )))),
        Some("10px".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::Padding(Box::new(Sides {
            top: LengthPercentageOrCalc::Length(Length::Px(1.0)).into(),
            right: LengthPercentageOrCalc::Length(Length::Px(2.0)).into(),
            bottom: LengthPercentageOrCalc::Length(Length::Px(1.0)).into(),
            left: LengthPercentageOrCalc::Length(Length::Px(2.0)).into(),
        }))),
        Some("1px 2px".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::Padding(Box::new(Sides {
            top: LengthPercentageOrCalc::Length(Length::Px(1.0)).into(),
            right: LengthPercentageOrCalc::Length(Length::Px(2.0)).into(),
            bottom: LengthPercentageOrCalc::Length(Length::Px(3.0)).into(),
            left: LengthPercentageOrCalc::Length(Length::Px(2.0)).into(),
        }))),
        Some("1px 2px 3px".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::Padding(Box::new(Sides {
            top: LengthPercentageOrCalc::Length(Length::Px(1.0)).into(),
            right: LengthPercentageOrCalc::Length(Length::Px(2.0)).into(),
            bottom: LengthPercentageOrCalc::Length(Length::Px(3.0)).into(),
            left: LengthPercentageOrCalc::Length(Length::Px(4.0)).into(),
        }))),
        Some("1px 2px 3px 4px".to_owned())
    );
}

#[test]
fn serialize_value_collapses_start_end_pairs() {
    assert_eq!(
        serialize_value(&PropertyValue::PaddingInline(StartEnd {
            start: LengthPercentageOrCalc::Length(Length::Px(5.0)).into(),
            end: LengthPercentageOrCalc::Length(Length::Px(5.0)).into(),
        })),
        Some("5px".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::PaddingInline(StartEnd {
            start: LengthPercentageOrCalc::Length(Length::Px(5.0)).into(),
            end: LengthPercentageOrCalc::Length(Length::Px(10.0)).into(),
        })),
        Some("5px 10px".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::MarginBlock(StartEnd {
            start: LengthOrAuto::Auto,
            end: LengthOrAuto::Length(Length::Px(10.0)),
        })),
        Some("auto 10px".to_owned())
    );
}

#[test]
fn serialize_alpha_channel_round_trips_every_u8_through_channel_to_u8() {
    for alpha in 0u8..=255 {
        let serialized = serialize_alpha_channel(alpha);
        let reparsed: f32 = serialized
            .parse()
            .unwrap_or_else(|_| panic!("{serialized:?} should parse as a number"));
        assert_eq!(
            channel_to_u8(reparsed),
            alpha,
            "alpha {alpha} serialized as {serialized:?}, which does not round-trip"
        );
    }
}

#[test]
fn serialize_number_formats_plain_decimals_without_a_leading_dot() {
    assert_eq!(serialize_number(0.5), "0.5");
    assert_eq!(serialize_number(1.0), "1");
    assert_eq!(serialize_number(0.0), "0");
}

#[test]
fn serialize_css_color_formats_opaque_and_translucent() {
    assert_eq!(
        serialize_css_color(&CssColor {
            r: 34,
            g: 51,
            b: 68,
            a: 255
        }),
        "rgb(34, 51, 68)"
    );
    assert_eq!(
        serialize_css_color(&CssColor {
            r: 2,
            g: 3,
            b: 4,
            a: 128
        }),
        "rgba(2, 3, 4, 0.5)"
    );
    assert_eq!(
        serialize_css_color(&CssColor::TRANSPARENT),
        "rgba(0, 0, 0, 0)"
    );
}

#[test]
fn serialize_color_value_echoes_keyword_syntax_lowercased() {
    assert_eq!(
        serialize_color_value("color", "currentColor"),
        Some("currentcolor".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "transparent"),
        Some("transparent".to_owned())
    );
    assert_eq!(
        serialize_color_value("background-color", "teal"),
        Some("teal".to_owned())
    );
    assert_eq!(
        serialize_color_value("border-top-color", "red"),
        Some("red".to_owned())
    );
}

#[test]
fn serialize_color_value_canonicalizes_legacy_functional_syntax() {
    assert_eq!(
        serialize_color_value("color", "#234"),
        Some("rgb(34, 51, 68)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "rgb(100%, 0%, 0%)"),
        Some("rgb(255, 0, 0)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "hsl(120, 100%, 50%)"),
        Some("rgb(0, 255, 0)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "hsla(120, 100%, 50%, 0.25)"),
        Some("rgba(0, 255, 0, 0.25)".to_owned())
    );
    assert_eq!(
        serialize_color_value("text-decoration-color", "rgba(2, 3, 4, 50%)"),
        Some("rgba(2, 3, 4, 0.5)".to_owned())
    );
}

#[test]
fn serialize_color_value_returns_none_for_modern_functional_syntax() {
    // lab()/lch()/oklab()/oklch() are covered by
    // serialize_color_value_handles_lab_plain_values and friends —
    // color()/color-mix()/color-layers()/light-dark()/contrast-color()
    // remain out of scope (Phase2b's non-goals, see the design spec).
    assert_eq!(
        serialize_color_value("background-color", "color(srgb 1 0 0)"),
        None
    );
    assert_eq!(
        serialize_color_value("color", "color-mix(in srgb, red, blue)"),
        None
    );
}

#[test]
fn serialize_color_value_returns_none_for_relative_color_syntax_under_a_legacy_function_name() {
    // A `from` clause can appear inside `rgb()`/`hsl()`/etc. too (CSS
    // Color 4's relative color syntax) — its resolved value must
    // serialize back through the origin's own notation, not through
    // `rgb()`/`rgba()`, so this must stay unserialized just like the
    // other modern-syntax cases above.
    assert_eq!(
        serialize_color_value("background-color", "rgb(from contrast-color(blue) r g b)"),
        None
    );
    assert_eq!(
        serialize_color_value("color", "rgb(from alpha(from currentcolor / 0.5) r g b)"),
        None
    );
}

#[test]
fn serialize_color_value_returns_none_for_names_it_does_not_own() {
    assert_eq!(serialize_color_value("width", "10px"), None);
}

#[test]
fn serialize_value_defers_border_color_shorthand() {
    assert_eq!(
        serialize_value(&PropertyValue::BorderColor(Sides {
            top: BorderColor::CurrentColor,
            right: BorderColor::CurrentColor,
            bottom: BorderColor::CurrentColor,
            left: BorderColor::CurrentColor,
        })),
        None
    );
}

#[test]
fn serialize_color_value_collapses_border_color_shorthand_by_box_model_rules() {
    assert_eq!(
        serialize_color_value("border-color", "currentcolor"),
        Some("currentcolor".to_owned())
    );
    assert_eq!(
        serialize_color_value("border-color", "currentColor"),
        Some("currentcolor".to_owned())
    );
    assert_eq!(
        serialize_color_value("border-color", "red yellow green blue"),
        Some("red yellow green blue".to_owned())
    );
    assert_eq!(
        serialize_color_value("border-color", "red green"),
        Some("red green".to_owned())
    );
    // 3 authored components (top, right, bottom) with left implied
    // equal to right: the resolved sides are red/green/red/green,
    // which collapses further to the 2-value form since top == bottom
    // and right == left too.
    assert_eq!(
        serialize_color_value("border-color", "red green red"),
        Some("red green".to_owned())
    );
    // 3 authored components that do NOT collapse further stay 3-value.
    assert_eq!(
        serialize_color_value("border-color", "red green blue"),
        Some("red green blue".to_owned())
    );
}

#[test]
fn serialize_color_value_splits_border_color_components_paren_aware() {
    // A naive whitespace split would misread `rgb(0 0 255)`'s internal
    // spaces as component boundaries.
    assert_eq!(
        serialize_color_value("border-color", "rgb(0 0 255) red"),
        Some("rgb(0, 0, 255) red".to_owned())
    );
}

#[test]
fn serialize_color_value_returns_none_for_border_color_with_a_modern_component() {
    // lab() is now supported (Phase2b) — use a function still out of
    // scope (color-mix()) so this keeps testing "an unsupported modern
    // component anywhere in the shorthand forces None for the whole
    // value."
    assert_eq!(
        serialize_color_value("border-color", "red color-mix(in srgb, red, blue)"),
        None
    );
}

#[test]
fn serialize_color_value_handles_lab_plain_values() {
    assert_eq!(
        serialize_color_value("color", "lab(0 0 0)"),
        Some("lab(0 0 0)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "lab(-40 0 0)"),
        Some("lab(0 0 0)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "lab(400 0 10/50%)"),
        Some("lab(100 0 10 / 0.5)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "lab(50% 50% -20%)"),
        Some("lab(50 62.5 -25)".to_owned())
    );
}

#[test]
fn serialize_color_value_handles_oklab_scale_factors() {
    assert_eq!(
        serialize_color_value("color", "oklab(50% 50% -20%)"),
        Some("oklab(0.5 0.2 -0.08)".to_owned())
    );
}

#[test]
fn serialize_color_value_handles_lch_chroma_and_hue() {
    assert_eq!(
        serialize_color_value("color", "lch(20 -20 0)"),
        Some("lch(20 0 0)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "lch(10 20 380deg)"),
        Some("lch(10 20 20)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "lch(10 20 -700deg)"),
        Some("lch(10 20 20)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "lch(10 20 1.28rad)"),
        Some("lch(10 20 73.3386)".to_owned())
    );
    // A unitless hue number still needs [0, 360) normalization — the
    // grammar treats it as degrees even without the `deg` suffix.
    assert_eq!(
        serialize_color_value("color", "lch(10 20 -700)"),
        Some("lch(10 20 20)".to_owned())
    );
    assert_eq!(
        serialize_color_value("color", "lch(0.5 -20% -20)"),
        Some("lch(0.5 0 340)".to_owned())
    );
}

#[test]
fn serialize_color_value_keeps_calc_folded_hue_unnormalized_with_its_deg_unit() {
    // Unlike a bare hue, a calc()-authored one is neither scaled nor
    // range-normalized — it folds to a plain evaluated number, keeping
    // `deg` only because an actual Angle operand (`20deg`) was present.
    assert_eq!(
        serialize_color_value(
            "color",
            "lch(calc(-50 * 3) calc(0.5 + 1) calc(-20deg * 2) / calc(-0.5 * 2))"
        ),
        Some("lch(calc(-150) calc(1.5) calc(-40deg) / calc(-1))".to_owned())
    );
    // A calc() hue with no Angle operand anywhere keeps no unit at all.
    assert_eq!(
        serialize_color_value("color", "lch(none 20 calc(0.5))"),
        Some("lch(none 20 calc(0.5))".to_owned())
    );
}

#[test]
fn serialize_color_value_handles_oklch_scale_factors() {
    assert_eq!(
        serialize_color_value("color", "oklch(20% 60% 10/0.5)"),
        Some("oklch(0.2 0.24 10 / 0.5)".to_owned())
    );
}

#[test]
fn serialize_color_value_preserves_none_in_lab_family() {
    assert_eq!(
        serialize_color_value("color", "lab(none 20 calc(0.5))"),
        Some("lab(none 20 calc(0.5))".to_owned())
    );
}

#[test]
fn serialize_color_value_folds_and_reorders_calc_in_lab_family() {
    assert_eq!(
        serialize_color_value(
            "color",
            "lab(calc(50 * 3) calc(0.5 - 1) calc(1.5) / calc(-0.5 + 1))"
        ),
        Some("lab(calc(150) calc(-0.5) calc(1.5) / calc(0.5))".to_owned())
    );
    assert_eq!(
        serialize_color_value(
            "color",
            "lab(calc(50 + (sign(1em - 10px) * 10)) 30 50 / 50%)"
        ),
        Some("lab(calc(50 + (10 * sign(1em - 10px))) 30 50 / 0.5)".to_owned())
    );
}

#[test]
fn serialize_color_value_returns_none_for_relative_lab_syntax() {
    assert_eq!(
        serialize_color_value("color", "lab(from red 50 20 10)"),
        None
    );
}

#[test]
fn computed_only_values_serialize_with_shared_css_number_formatting() {
    use crate::{
        ComputedLength, ComputedLetterSpacing, ComputedTabSize, ComputedTextDecorationThickness,
        ComputedTextIndent, ComputedTextUnderlineOffset,
    };
    use cssparser::ToCss as _;

    let mixed = CalcLengthPercentage {
        percent: 10.0,
        px: -2.0,
    };
    assert_eq!(ComputedLetterSpacing::Px(1.5).to_css_string(), "1.5px");
    assert_eq!(
        ComputedLetterSpacing::Percent(110.0).to_css_string(),
        "110%"
    );
    assert_eq!(
        ComputedLetterSpacing::Calc(mixed).to_css_string(),
        "calc(10% - 2px)"
    );
    assert_eq!(
        ComputedTextIndent::Px(1.2345678).to_css_string(),
        "1.23457px"
    );
    assert_eq!(ComputedTextIndent::Percent(5.0).to_css_string(), "5%");
    assert_eq!(
        ComputedTextIndent::Calc(mixed).to_css_string(),
        "calc(10% - 2px)"
    );
    assert_eq!(ComputedTextUnderlineOffset::Auto.to_css_string(), "auto");
    assert_eq!(
        ComputedTextUnderlineOffset::Length(ComputedLength(3.0)).to_css_string(),
        "3px"
    );
    assert_eq!(
        ComputedTextUnderlineOffset::Percent(10.0).to_css_string(),
        "10%"
    );
    assert_eq!(
        ComputedTextUnderlineOffset::Calc(mixed).to_css_string(),
        "calc(10% - 2px)"
    );
    assert_eq!(
        ComputedTextDecorationThickness::Auto.to_css_string(),
        "auto"
    );
    assert_eq!(
        ComputedTextDecorationThickness::FromFont.to_css_string(),
        "from-font"
    );
    assert_eq!(
        ComputedTextDecorationThickness::Length(ComputedLength(2.0)).to_css_string(),
        "2px"
    );
    assert_eq!(ComputedTabSize::Number(4.0).to_css_string(), "4");
    assert_eq!(
        ComputedTabSize::Length(ComputedLength(12.5)).to_css_string(),
        "12.5px"
    );
    assert_eq!(
        CssColor {
            r: 1,
            g: 2,
            b: 3,
            a: 255
        }
        .to_css_string(),
        "rgb(1, 2, 3)"
    );
    assert_eq!(
        CssColor {
            r: 1,
            g: 2,
            b: 3,
            a: 128
        }
        .to_css_string(),
        "rgba(1, 2, 3, 0.5)"
    );
}

#[test]
fn numbers_outside_i32_keep_their_value_instead_of_saturating() {
    assert_eq!(serialize_number(4.0), "4");
    assert_eq!(serialize_number(2.9), "2.9");
    // The largest f32 below 2^31 and i32::MIN still print as integers.
    assert_eq!(serialize_number(2147483520.0), "2147483520");
    assert_eq!(serialize_number(-2147483648.0), "-2147483648");
    // Past the i32 range every digit is kept, without clamping or exponent form.
    assert_eq!(serialize_number(2147483648.0), "2147483648");
    assert_eq!(serialize_number(3.0e9), "3000000000");
    assert_eq!(serialize_number(-3.0e9), "-3000000000");
    assert_eq!(serialize_length(&Length::Px(1.0e10)), "10000000000px");
    assert_eq!(serialize_length(&Length::Percent(3.0e9)), "3000000000%");
}

#[test]
fn percentages_format_their_own_number_without_scaling_error() {
    use cssparser::ToCss as _;

    // Formatting `value / 100` and scaling it back up rounds 1.562525 down.
    assert_eq!(serialize_length(&Length::Percent(1.562525)), "1.56253%");
    assert_eq!(serialize_length(&Length::Percent(12.5)), "12.5%");
    assert_eq!(serialize_length(&Length::Percent(-10.0)), "-10%");
    assert_eq!(
        crate::ComputedLetterSpacing::Percent(1.562525).to_css_string(),
        "1.56253%"
    );
}

#[test]
fn serialize_value_canonicalizes_single_keyword_properties() {
    // Each entry is (property name, mixed-case input, canonical serialization).
    // Parsing is ASCII case-insensitive, so serialization must be the
    // canonical lowercase keyword rather than an echo of the raw input.
    // Every variant of these 18 properties round-trips through its keyword
    // table with no legacy remap (see the arm comment in `serialize_value`),
    // so no variant is excluded here.
    let cases = [
        ("text-align", "CENTER", "center"),
        ("text-align", "Match-Parent", "match-parent"),
        ("text-align", "JUSTIFY-ALL", "justify-all"),
        ("direction", "RTL", "rtl"),
        ("word-break", "Break-All", "break-all"),
        ("word-break", "BREAK-WORD", "break-word"),
        ("overflow-wrap", "ANYWHERE", "anywhere"),
        ("white-space", "PRE-WRAP", "pre-wrap"),
        ("white-space", "Break-Spaces", "break-spaces"),
        ("white-space-collapse", "Preserve-Breaks", "preserve-breaks"),
        ("text-wrap-mode", "NOWRAP", "nowrap"),
        ("text-wrap-style", "BALANCE", "balance"),
        ("hyphens", "MANUAL", "manual"),
        ("line-break", "STRICT", "strict"),
        ("text-justify", "Inter-Word", "inter-word"),
        // `distribute` keeps its legacy keyword at the specified-value layer;
        // the computed layer remaps it to `inter-character`.
        ("text-justify", "DISTRIBUTE", "distribute"),
        ("text-align-last", "JUSTIFY", "justify"),
        ("text-group-align", "CENTER", "center"),
        ("text-combine-upright", "ALL", "all"),
        ("text-orientation", "UPRIGHT", "upright"),
        ("unicode-bidi", "Bidi-Override", "bidi-override"),
        ("unicode-bidi", "Isolate-Override", "isolate-override"),
        ("unicode-bidi", "PLAINTEXT", "plaintext"),
        ("font-variant-caps", "Small-Caps", "small-caps"),
        ("font-variant-caps", "ALL-PETITE-CAPS", "all-petite-caps"),
        ("writing-mode", "Vertical-RL", "vertical-rl"),
        ("writing-mode", "SIDEWAYS-LR", "sideways-lr"),
    ];
    for (name, input, expected) in cases {
        let value =
            parse_entire(input, name).unwrap_or_else(|| panic!("{name}: {input:?} should parse"));
        assert_eq!(
            serialize_value(&value),
            Some(expected.to_owned()),
            "{name}: {input:?}"
        );
    }
}

#[test]
fn serialize_value_normalizes_text_transform_component_order() {
    // `text-transform` accepts its case/width components in any order; the
    // serialization is always the table order (case, `full-width`,
    // `full-size-kana`).
    let cases = [
        ("NONE", "none"),
        ("Capitalize", "capitalize"),
        ("FULL-WIDTH CAPITALIZE", "capitalize full-width"),
        ("Full-Size-Kana Uppercase", "uppercase full-size-kana"),
        (
            "full-size-kana full-width lowercase",
            "lowercase full-width full-size-kana",
        ),
        ("MATH-AUTO", "math-auto"),
    ];
    for (input, expected) in cases {
        let value = parse_entire(input, "text-transform")
            .unwrap_or_else(|| panic!("text-transform: {input:?} should parse"));
        assert_eq!(
            serialize_value(&value),
            Some(expected.to_owned()),
            "text-transform: {input:?}"
        );
    }
}

#[test]
fn negative_zero_serializes_without_a_sign() {
    use cssparser::ToCss as _;

    assert_eq!(serialize_number(-0.0), "0");
    assert_eq!(serialize_length(&Length::Px(-0.0)), "0px");
    assert_eq!(serialize_length(&Length::Percent(-0.0)), "0%");
    assert_eq!(crate::ComputedLength(-0.0).to_css_string(), "0px");
}

#[test]
fn serialize_value_writes_border_image_longhands() {
    let slice = BorderImageSlice {
        offsets: Sides {
            top: BorderImageSliceOffset::Number(10.0),
            right: BorderImageSliceOffset::Percent(20.0),
            bottom: BorderImageSliceOffset::Number(10.0),
            left: BorderImageSliceOffset::Percent(20.0),
        },
        fill: true,
    };
    assert_eq!(
        serialize_value(&PropertyValue::BorderImageSlice(slice)),
        Some("10 20% fill".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::BorderImageSlice(BorderImageSlice::INITIAL)),
        Some("100%".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::BorderImageWidth(Box::new(Sides {
            top: BorderImageWidthSide::LengthPercentage(LengthPercentageOrCalc::Length(
                Length::Px(1.0)
            )),
            right: BorderImageWidthSide::Number(2.0),
            bottom: BorderImageWidthSide::Auto,
            left: BorderImageWidthSide::Number(2.0),
        }))),
        Some("1px 2 auto".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::BorderImageOutset(Sides {
            top: BorderImageOutsetSide::Length(Length::Em(1.0)),
            right: BorderImageOutsetSide::Number(0.5),
            bottom: BorderImageOutsetSide::Length(Length::Em(1.0)),
            left: BorderImageOutsetSide::Number(0.5),
        })),
        Some("1em 0.5".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::BorderImageRepeat(
            BorderImageRepeat::INITIAL
        )),
        Some("stretch".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::BorderImageRepeat(BorderImageRepeat {
            horizontal: BorderImageRepeatKeyword::Round,
            vertical: BorderImageRepeatKeyword::Space,
        })),
        Some("round space".to_owned())
    );
    assert_eq!(
        serialize_value(&PropertyValue::BorderImageSource(BackgroundImage::None)),
        None
    );
}

#[test]
fn serialize_value_formats_sizing_lengths() {
    let length = Length::Px(0.0);
    for value in [
        PropertyValue::Width(LengthOrAuto::Length(length)),
        PropertyValue::Height(LengthOrAuto::Length(length)),
        PropertyValue::MinWidth(LengthOrAuto::Length(length)),
        PropertyValue::MinHeight(LengthOrAuto::Length(length)),
        PropertyValue::MaxWidth(LengthOrAuto::Length(length)),
        PropertyValue::MaxHeight(LengthOrAuto::Length(length)),
        PropertyValue::InlineSize(LengthOrAuto::Length(length)),
        PropertyValue::BlockSize(LengthOrAuto::Length(length)),
    ] {
        assert_eq!(serialize_value(&value).as_deref(), Some("0px"), "{value:?}");
    }
}

#[test]
fn serialize_value_formats_flex_factors_as_numbers() {
    assert_eq!(
        serialize_value(&PropertyValue::FlexGrow(1.5)).as_deref(),
        Some("1.5")
    );
    assert_eq!(
        serialize_value(&PropertyValue::FlexShrink(0.0)).as_deref(),
        Some("0")
    );
}

#[test]
fn serialize_value_formats_font_family_lists() {
    let families = |list: Vec<FontFamilyName>| PropertyValue::FontFamily(Arc::new(list));
    assert_eq!(
        serialize_value(&families(vec![
            FontFamilyName::named("Times New Roman"),
            FontFamilyName::generic("SERIF"),
        ]))
        .as_deref(),
        Some("Times New Roman, serif")
    );
    // Names that would not read back as the same identifiers are quoted.
    for (name, expected) in [
        ("serif", "\"serif\""),
        ("Inherit", "\"Inherit\""),
        ("caption", "\"caption\""),
        ("Status-Bar", "\"Status-Bar\""),
        ("a  b", "\"a  b\""),
        ("1st", "\"1st\""),
        ("x\"y", "\"x\\\"y\""),
    ] {
        assert_eq!(
            serialize_value(&families(vec![FontFamilyName::named(name)])).as_deref(),
            Some(expected),
            "{name}"
        );
    }
}

#[test]
fn background_layer_lists_serialize_canonically() {
    let serialized =
        |name: &str, source: &str| serialize_value(&parse_entire(source, name).expect("parses"));
    for (name, source, expected) in [
        (
            "background-repeat",
            "repeat repeat, no-repeat repeat",
            "repeat, repeat-y",
        ),
        (
            "background-repeat",
            "repeat no-repeat, space round",
            "repeat-x, space round",
        ),
        (
            "background-attachment",
            "scroll, fixed, local",
            "scroll, fixed, local",
        ),
        (
            "background-clip",
            "text border-area, padding-box",
            "border-area text, padding-box",
        ),
        (
            "background-origin",
            "content-box, border-box",
            "content-box, border-box",
        ),
        (
            "background-blend-mode",
            "NORMAL, Luminosity, color-dodge",
            "normal, luminosity, color-dodge",
        ),
        (
            "background-size",
            "auto auto, 10px, cover",
            "auto, 10px auto, cover",
        ),
        ("background-size", "auto 1px, contain", "auto 1px, contain"),
        (
            "mask-size",
            "auto auto, 10px, cover",
            "auto, 10px auto, cover",
        ),
        (
            "mask-repeat",
            "repeat-x, space round",
            "repeat-x, space round",
        ),
        (
            "mask-origin",
            "CONTENT-BOX, view-box",
            "content-box, view-box",
        ),
        ("mask-clip", "no-clip, fill-box", "no-clip, fill-box"),
        ("mask-composite", "Add, exclude", "add, exclude"),
        (
            "mask-mode",
            "luminance, match-source",
            "luminance, match-source",
        ),
    ] {
        assert_eq!(
            serialized(name, source).as_deref(),
            Some(expected),
            "{name}: {source:?}"
        );
    }
}

#[test]
fn border_image_math_functions_keep_their_specified_text() {
    // Out-of-range math clamps at computed-value time, so the specified
    // value keeps its text, which the CSSOM echoes back.
    for (property, source) in [
        ("border-image-slice", "calc(-1) 4"),
        ("border-image-slice", "calc(-1) calc(-10%) max(-5, -2) 4"),
        ("border-image-width", "calc(-1) calc(-5px) calc(-10%) 2"),
        ("border-image-width", "calc(-1)"),
        ("border-image-outset", "calc(-5px) 1"),
    ] {
        let mut input = cssparser::ParserInput::new(source);
        let mut parser = cssparser::Parser::new(&mut input);
        let value = parse_value(property, &mut parser);
        assert!(
            matches!(&value, Some(PropertyValue::Deferred(deferred)) if deferred.value == source),
            "{property}: {value:?}"
        );
    }
}

#[test]
fn svg_presentation_values_serialize_to_their_validated_text() {
    for (property, source, expected) in [
        ("fill", "RED", "rgba(255,0,0,1)"),
        ("stroke", "url(#g) none", "url(\"#g\") none"),
        ("fill-opacity", "50%", "0.5"),
        ("stroke-opacity", "2", "1"),
        ("stroke-width", "3PX", "3px"),
        ("fill-rule", "EvenOdd", "evenodd"),
        ("clip-rule", "nonzero", "nonzero"),
        ("stroke-linecap", "ROUND", "round"),
        ("stroke-linejoin", "arcs", "miter"),
        ("stroke-miterlimit", "2.50", "2.5"),
        ("stroke-dasharray", "4px, 2 50%", "4px 2 50%"),
        ("stroke-dashoffset", "-1EM", "-1em"),
        ("x", "-1EM", "-1em"),
        ("y", "50%", "50%"),
        ("cx", "3PX", "3px"),
        ("cy", "0", "0"),
        ("r", "2.50PT", "2.5pt"),
        ("rx", "AUTO", "auto"),
        ("ry", "4px", "4px"),
        ("d", "PATH('M0 0')", "path(\"M0 0\")"),
    ] {
        let mut input = cssparser::ParserInput::new(source);
        let mut parser = cssparser::Parser::new(&mut input);
        let value = parse_value(property, &mut parser).expect(source);
        assert_eq!(serialize_value(&value).as_deref(), Some(expected));
    }
}

#[test]
fn serialize_value_writes_comparison_paddings() {
    let mut input = cssparser::ParserInput::new("max(3px, 5%)");
    let math = crate::property::LengthMath::parse(&mut cssparser::Parser::new(&mut input))
        .expect("a comparison");
    let side = PaddingValue::Math(math);
    assert_eq!(
        serialize_value(&PropertyValue::PaddingLeft(side.clone())).as_deref(),
        Some("max(3px, 5%)")
    );
    assert_eq!(
        serialize_value(&PropertyValue::Padding(Box::new(Sides::all(side.clone())))).as_deref(),
        Some("max(3px, 5%)")
    );
    assert_eq!(
        serialize_value(&PropertyValue::PaddingInline(StartEnd::both(side))).as_deref(),
        Some("max(3px, 5%)")
    );
}
