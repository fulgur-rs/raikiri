//! Tests for the visual-effect property parsers in `parse/visual.rs`.

use super::*;

// ── visibility (CSS Display 3 §4) ──
//
// Value grammar (spec verbatim): `visible | hidden | collapse`. This
// crate implements all 3 keywords (`Visibility` doc's "Scope carving"
// section — `collapse`'s formatting-context-specific space-saving effect
// is unimplemented, but the keyword itself is fully accepted). Initial:
// visible / Inherited: yes / Computed value: as specified.

#[test]
fn visibility_parse_all_keywords() {
    assert_eq!(
        parse("visible", "visibility"),
        Some(PropertyValue::Visibility(Visibility::Visible))
    );
    assert_eq!(
        parse("hidden", "visibility"),
        Some(PropertyValue::Visibility(Visibility::Hidden))
    );
    assert_eq!(
        parse("collapse", "visibility"),
        Some(PropertyValue::Visibility(Visibility::Collapse))
    );
}

#[test]
fn visibility_is_case_insensitive() {
    assert_eq!(
        parse("VISIBLE", "visibility"),
        Some(PropertyValue::Visibility(Visibility::Visible))
    );
    assert_eq!(
        parse("Hidden", "visibility"),
        Some(PropertyValue::Visibility(Visibility::Hidden))
    );
    assert_eq!(
        parse("Collapse", "visibility"),
        Some(PropertyValue::Visibility(Visibility::Collapse))
    );
}

#[test]
fn visibility_rejects_unknown_keyword() {
    assert_eq!(parse("bogus", "visibility"), None);
}

#[test]
fn visibility_preserves_css_wide_defaulting_markers() {
    for kw in ["inherit", "initial", "unset", "revert", "revert-layer"] {
        assert!(matches!(
            parse(kw, "visibility"),
            Some(PropertyValue::Deferred(_))
        ));
    }
}

#[test]
fn visibility_rejects_non_ident() {
    assert_eq!(parse("16px", "visibility"), None);
    assert_eq!(parse(r#""hidden""#, "visibility"), None);
}

#[test]
fn visibility_key_maps_to_visibility_property_key() {
    let v = PropertyValue::Visibility(Visibility::Visible);
    assert_eq!(v.key(), PropertyKey::Visibility);
    let v = PropertyValue::Visibility(Visibility::Hidden);
    assert_eq!(v.key(), PropertyKey::Visibility);
    let v = PropertyValue::Visibility(Visibility::Collapse);
    assert_eq!(v.key(), PropertyKey::Visibility);
}

// ── parse_url_value helper ────────────────────
//
// CSS Values 4 §4.4 <url> value type
// (<https://www.w3.org/TR/css-values-4/#urls>): exercise the shared helper
// directly, without the property dispatcher (`parse_value`). Independently of
// the `background-image` call path, check the helper's grammar boundaries
// (unquoted/quoted forms, rejection of `<url-modifier>`, etc.)
// (the same fixture pattern as direct `parse_length_value` helper tests).

fn parse_url(source: &str) -> Option<String> {
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    parse_url_value(&mut parser)
}

#[test]
fn url_value_accepts_unquoted_form() {
    // unquoted `<url-token>` form — see `parse_url_value` doc.
    assert_eq!(parse_url("url(foo.png)"), Some("foo.png".to_string()));
}

#[test]
fn url_value_accepts_quoted_form() {
    // quoted `url( <string> )` function-token form — see
    // `parse_url_value` doc.
    assert_eq!(parse_url("url(\"foo.png\")"), Some("foo.png".to_string()));
}

#[test]
fn url_value_accepts_quoted_form_with_single_quotes() {
    // CSS Syntax 3 `<string-token>` accepts either `"` or `'` as the
    // quote character; `<string>` inside `url()` does too.
    assert_eq!(parse_url("url('foo.png')"), Some("foo.png".to_string()));
}

#[test]
fn url_value_rejects_css_wide_keywords() {
    // CSS-wide keywords do not match any alternative in the `<url>` grammar
    // (see the `parse_url_value` doc).
    for keyword in ["inherit", "initial", "unset", "revert", "revert-layer"] {
        assert_eq!(parse_url(keyword), None, "{keyword}");
    }
}

#[test]
fn url_value_rejects_bare_string_without_url_wrapper() {
    // bare `<string>` (no `url()` wrapper) — @import-only legacy
    // allowance, not part of the general `<url>` value type. See
    // `parse_url_value` doc.
    assert_eq!(parse_url("\"foo.png\""), None);
}

#[test]
fn url_value_rejects_non_url_ident() {
    assert_eq!(parse_url("foo"), None);
}

#[test]
fn url_value_rejects_empty_input() {
    assert_eq!(parse_url(""), None);
}

#[test]
fn url_value_rejects_number() {
    assert_eq!(parse_url("42"), None);
}

#[test]
fn url_value_rejects_url_with_modifier() {
    // `url()` with `<url-modifier>` (such as `crossorigin()`) is unsupported,
    // see `parse_url_value` doc for the block-exhaustion mechanism.
    assert_eq!(parse_url("url(\"foo.png\" crossorigin)"), None);
}

// ── background-repeat (CSS Backgrounds 3 §2.4) ──

#[test]
fn background_repeat_parse_single_keyword_applies_to_both_axes() {
    for (source, keyword) in [
        ("repeat", BackgroundRepeatKeyword::Repeat),
        ("space", BackgroundRepeatKeyword::Space),
        ("round", BackgroundRepeatKeyword::Round),
        ("no-repeat", BackgroundRepeatKeyword::NoRepeat),
    ] {
        // cov:ignore: the failure-message branch of this `assert_eq!`
        // only executes when the assertion fails; it passes here, so
        // llvm-cov reports the macro's condition-false region as an
        // uncovered added line even though the assertion itself runs
        // and does its job.
        assert_eq!(
            parse(source, "background-repeat"),
            Some(PropertyValue::BackgroundRepeat(Arc::from([
                BackgroundRepeat {
                    x: keyword,
                    y: keyword,
                }
            ]))),
            "{source}"
        );
    }
}

#[test]
fn background_repeat_parse_repeat_x_and_repeat_y() {
    assert_eq!(
        parse("repeat-x", "background-repeat"),
        Some(PropertyValue::BackgroundRepeat(Arc::from([
            BackgroundRepeat {
                x: BackgroundRepeatKeyword::Repeat,
                y: BackgroundRepeatKeyword::NoRepeat,
            }
        ])))
    );
    assert_eq!(
        parse("repeat-y", "background-repeat"),
        Some(PropertyValue::BackgroundRepeat(Arc::from([
            BackgroundRepeat {
                x: BackgroundRepeatKeyword::NoRepeat,
                y: BackgroundRepeatKeyword::Repeat,
            }
        ])))
    );
}

#[test]
fn background_repeat_parse_two_keyword_form() {
    assert_eq!(
        parse("space round", "background-repeat"),
        Some(PropertyValue::BackgroundRepeat(Arc::from([
            BackgroundRepeat {
                x: BackgroundRepeatKeyword::Space,
                y: BackgroundRepeatKeyword::Round,
            }
        ])))
    );
}

#[test]
fn background_repeat_is_case_insensitive() {
    assert_eq!(
        parse("REPEAT-X", "background-repeat"),
        Some(PropertyValue::BackgroundRepeat(Arc::from([
            BackgroundRepeat {
                x: BackgroundRepeatKeyword::Repeat,
                y: BackgroundRepeatKeyword::NoRepeat,
            }
        ])))
    );
    assert_eq!(
        parse("No-Repeat", "background-repeat"),
        Some(PropertyValue::BackgroundRepeat(Arc::from([
            BackgroundRepeat {
                x: BackgroundRepeatKeyword::NoRepeat,
                y: BackgroundRepeatKeyword::NoRepeat,
            }
        ])))
    );
}

#[test]
fn background_repeat_keeps_css_wide_keyword() {
    assert_css_wide_keywords_deferred("background-repeat");
}

#[test]
fn background_repeat_rejects_unknown_keyword() {
    assert_eq!(parse("stretch", "background-repeat"), None);
    assert_eq!(parse("16px", "background-repeat"), None);
}

#[test]
fn background_repeat_key_maps_to_background_repeat_property_key() {
    let v = PropertyValue::BackgroundRepeat(Arc::from([BackgroundRepeat {
        x: BackgroundRepeatKeyword::Repeat,
        y: BackgroundRepeatKeyword::Repeat,
    }]));
    assert_eq!(v.key(), PropertyKey::BackgroundRepeat);
}

// ── background-attachment (CSS Backgrounds 3 §2.5) ──

#[test]
fn background_attachment_parse_all_three_keywords() {
    assert_eq!(
        parse("scroll", "background-attachment"),
        Some(PropertyValue::BackgroundAttachment(Arc::from([
            BackgroundAttachment::Scroll
        ])))
    );
    assert_eq!(
        parse("fixed", "background-attachment"),
        Some(PropertyValue::BackgroundAttachment(Arc::from([
            BackgroundAttachment::Fixed
        ])))
    );
    assert_eq!(
        parse("local", "background-attachment"),
        Some(PropertyValue::BackgroundAttachment(Arc::from([
            BackgroundAttachment::Local
        ])))
    );
}

#[test]
fn background_attachment_is_case_insensitive() {
    assert_eq!(
        parse("FIXED", "background-attachment"),
        Some(PropertyValue::BackgroundAttachment(Arc::from([
            BackgroundAttachment::Fixed
        ])))
    );
}

#[test]
fn background_attachment_keeps_css_wide_keyword() {
    assert_css_wide_keywords_deferred("background-attachment");
}

#[test]
fn background_attachment_rejects_unknown_keyword() {
    assert_eq!(parse("static", "background-attachment"), None);
}

#[test]
fn background_attachment_key_maps_to_background_attachment_property_key() {
    let v = PropertyValue::BackgroundAttachment(Arc::from([BackgroundAttachment::Scroll]));
    assert_eq!(v.key(), PropertyKey::BackgroundAttachment);
}

// ── background-clip (CSS Backgrounds 3 §2.7) / background-origin (§2.8) ──

#[test]
fn background_clip_parse_all_three_keywords() {
    assert_eq!(
        parse("border-box", "background-clip"),
        Some(PropertyValue::BackgroundClip(Arc::from([
            VisualBox::BorderBox
        ])))
    );
    assert_eq!(
        parse("padding-box", "background-clip"),
        Some(PropertyValue::BackgroundClip(Arc::from([
            VisualBox::PaddingBox
        ])))
    );
    assert_eq!(
        parse("content-box", "background-clip"),
        Some(PropertyValue::BackgroundClip(Arc::from([
            VisualBox::ContentBox
        ])))
    );
}

#[test]
fn background_origin_parse_all_three_keywords() {
    assert_eq!(
        parse("border-box", "background-origin"),
        Some(PropertyValue::BackgroundOrigin(Arc::from([
            VisualBox::BorderBox
        ])))
    );
    assert_eq!(
        parse("padding-box", "background-origin"),
        Some(PropertyValue::BackgroundOrigin(Arc::from([
            VisualBox::PaddingBox
        ])))
    );
    assert_eq!(
        parse("content-box", "background-origin"),
        Some(PropertyValue::BackgroundOrigin(Arc::from([
            VisualBox::ContentBox
        ])))
    );
}

#[test]
fn background_clip_and_origin_are_case_insensitive() {
    assert_eq!(
        parse("BORDER-BOX", "background-clip"),
        Some(PropertyValue::BackgroundClip(Arc::from([
            VisualBox::BorderBox
        ])))
    );
    assert_eq!(
        parse("Padding-Box", "background-origin"),
        Some(PropertyValue::BackgroundOrigin(Arc::from([
            VisualBox::PaddingBox
        ])))
    );
}

#[test]
fn background_clip_keeps_css_wide_keyword() {
    assert_css_wide_keywords_deferred("background-clip");
}

#[test]
fn background_origin_keeps_css_wide_keyword() {
    assert_css_wide_keywords_deferred("background-origin");
}

#[test]
fn background_shorthand_keeps_css_wide_keyword() {
    assert_css_wide_keywords_deferred("background");
}

#[test]
fn background_origin_rejects_unknown_keyword() {
    assert_eq!(parse("fill-box", "background-origin"), None);
    assert_eq!(parse("16px", "background-origin"), None);
}

#[test]
fn background_clip_key_maps_to_background_clip_property_key() {
    let v = PropertyValue::BackgroundClip(Arc::from([VisualBox::BorderBox]));
    assert_eq!(v.key(), PropertyKey::BackgroundClip);
}

#[test]
fn background_origin_key_maps_to_background_origin_property_key() {
    let v = PropertyValue::BackgroundOrigin(Arc::from([VisualBox::PaddingBox]));
    assert_eq!(v.key(), PropertyKey::BackgroundOrigin);
}

// ── background-size (CSS Backgrounds 3 §2.9) ──

#[test]
fn background_size_parse_cover_and_contain() {
    assert_eq!(
        parse("cover", "background-size"),
        Some(PropertyValue::BackgroundSize(Arc::from([
            BackgroundSize::Cover
        ])))
    );
    assert_eq!(
        parse("contain", "background-size"),
        Some(PropertyValue::BackgroundSize(Arc::from([
            BackgroundSize::Contain
        ])))
    );
}

#[test]
fn background_size_parse_single_value_fills_auto_for_second_axis() {
    // spec verbatim: "If only one value is given the second is assumed
    // to be auto." — NOT a duplicate of the first value (unlike
    // `border-radius`'s 1-4 value fill rule).
    assert_eq!(
        parse("50%", "background-size"),
        Some(PropertyValue::BackgroundSize(Arc::from([
            BackgroundSize::Explicit {
                width: LengthOrAuto::Length(Length::Percent(50.0)),
                height: LengthOrAuto::Auto,
            }
        ])))
    );
}

#[test]
fn background_size_parse_two_values() {
    assert_eq!(
        parse("100px 50%", "background-size"),
        Some(PropertyValue::BackgroundSize(Arc::from([
            BackgroundSize::Explicit {
                width: LengthOrAuto::Length(Length::Px(100.0)),
                height: LengthOrAuto::Length(Length::Percent(50.0)),
            }
        ])))
    );
}

#[test]
fn background_size_parse_auto_auto() {
    assert_eq!(
        parse("auto auto", "background-size"),
        Some(PropertyValue::BackgroundSize(Arc::from([
            BackgroundSize::Explicit {
                width: LengthOrAuto::Auto,
                height: LengthOrAuto::Auto,
            }
        ])))
    );
    // single bare `auto` also fills the second axis with `auto`.
    assert_eq!(
        parse("auto", "background-size"),
        Some(PropertyValue::BackgroundSize(Arc::from([
            BackgroundSize::Explicit {
                width: LengthOrAuto::Auto,
                height: LengthOrAuto::Auto,
            }
        ])))
    );
}

#[test]
fn background_size_rejects_negative_length() {
    // `<length-percentage [0,∞]>` — negative values are grammar-invalid.
    assert_eq!(parse("-10px", "background-size"), None);
    // A present-but-invalid 2nd axis is not the same as an *omitted*
    // 2nd axis: `parse_background_size_axis` rejects `-10px` and the
    // wrapping `try_parse` rewinds, so the token survives as leftover
    // for the caller's `expect_exhausted` (`rule.rs`) to drop the whole
    // declaration — `parse` alone (no exhaustion check) would otherwise
    // silently observe only the 1st axis and default the 2nd to `auto`.
    assert_eq!(parse_entire("10px -10px", "background-size"), None);
}

#[test]
fn background_size_rejects_negative_percentage() {
    // Sibling of `background_size_rejects_negative_length` — the
    // `[0,∞]` bound applies to the whole `<length-percentage>`, not
    // just its `<length>` alternative. `Length::payload` extracts the
    // numeric payload uniformly across `Length` variants including
    // `Percent`, so `parse_background_size_axis`'s `>= 0.0` gate
    // covers this case identically.
    assert_eq!(parse("-10%", "background-size"), None);
}

#[test]
fn background_size_accepts_percentage() {
    assert_eq!(
        parse("10%", "background-size"),
        Some(PropertyValue::BackgroundSize(Arc::from([
            BackgroundSize::Explicit {
                width: LengthOrAuto::Length(Length::Percent(10.0)),
                height: LengthOrAuto::Auto,
            }
        ])))
    );
}

#[test]
fn background_size_keeps_css_wide_keyword() {
    assert_css_wide_keywords_deferred("background-size");
}

#[test]
fn background_size_rejects_unknown_unit() {
    assert_eq!(parse("10cqw", "background-size"), None);
}

#[test]
fn background_size_key_maps_to_background_size_property_key() {
    let v = PropertyValue::BackgroundSize(Arc::from([BackgroundSize::Cover]));
    assert_eq!(v.key(), PropertyKey::BackgroundSize);
}

// ── background-position / `<position>` (CSS Backgrounds 3 §2.6) ──
//
// `<position>` grammar has 3 overlapping alternatives (`CssPosition`
// doc) — the test names below reference which alternative/branch each
// input exercises so a future regression is easy to localize.

#[test]
fn background_position_parse_single_keyword() {
    // 1st alternative, bare keyword — the other axis defaults to
    // `center`.
    assert_eq!(
        parse("center", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            }
        ])))
    );
    assert_eq!(
        parse("left", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            }
        ])))
    );
    assert_eq!(
        parse("right", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(100.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            }
        ])))
    );
    assert_eq!(
        parse("top", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(0.0)),
            }
        ])))
    );
    assert_eq!(
        parse("bottom", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(100.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_single_length_percentage() {
    // 1st alternative, bare `<length-percentage>` — always horizontal,
    // vertical defaults to `center`.
    assert_eq!(
        parse("25%", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(25.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_two_bare_length_percentages() {
    // 2nd alternative: `[left|center|right|<LP>] [top|center|bottom|<LP>]`
    // — strict horizontal-then-vertical order, no reordering.
    assert_eq!(
        parse("10px 20px", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Px(10.0)),
                vertical: CssPositionOffset::Start(Length::Px(20.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_two_keywords_reordered() {
    // 3rd alternative (`&&`, either order) — `top left` and `left top`
    // must produce the identical result.
    let expected = PropertyValue::BackgroundPosition(Arc::from([CssPosition {
        horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
        vertical: CssPositionOffset::Start(Length::Percent(0.0)),
    }]));
    assert_eq!(
        parse("left top", "background-position"),
        Some(expected.clone())
    );
    assert_eq!(parse("top left", "background-position"), Some(expected));
}

#[test]
fn background_position_parse_center_with_single_edge_keyword_either_order() {
    // `center` is ambiguous until the other token disambiguates it
    // (`parse_position_branch3` doc) — both orders must agree.
    let expected = PropertyValue::BackgroundPosition(Arc::from([CssPosition {
        horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
        vertical: CssPositionOffset::Start(Length::Percent(50.0)),
    }]));
    assert_eq!(
        parse("center left", "background-position"),
        Some(expected.clone())
    );
    assert_eq!(parse("left center", "background-position"), Some(expected));
}

#[test]
fn background_position_parse_keyword_then_bare_length_percentage() {
    // "left 10px" — `left` fills the horizontal slot (0%, no attached
    // offset — the 3rd alternative's `left <length-percentage>?`
    // greedily tries to consume `10px` as an offset first, but then
    // has nothing left for the mandatory vertical group and fails as a
    // whole; the 2nd alternative matches instead, treating `10px` as
    // the bare vertical value). See `parse_bg_position` doc.
    assert_eq!(
        parse("left 10px", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
                vertical: CssPositionOffset::Start(Length::Px(10.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_right_10px_is_not_an_edge_offset() {
    // The well-known 2-value gotcha: "right 10px" does NOT mean "10px
    // from the right edge" — with only 2 tokens the 3rd alternative
    // (edge-offset form) cannot satisfy its mandatory vertical group,
    // so the 2nd alternative wins: horizontal = `right` (100%),
    // vertical = the bare `10px`. The edge-offset reading requires a
    // 3rd token (see `background_position_parse_edge_offset_three_values`).
    assert_eq!(
        parse("right 10px", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(100.0)),
                vertical: CssPositionOffset::Start(Length::Px(10.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_edge_offset_three_values() {
    // 3rd alternative, 3 tokens: an offset attached to one edge, the
    // other axis a bare `center`.
    assert_eq!(
        parse("right 10px center", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::End(Length::Px(10.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_edge_offset_four_values() {
    // 3rd alternative, 4 tokens, both axes carrying an explicit offset
    // — matches CSS Backgrounds 3 §2.6's own worked example verbatim
    // ("a 10px upward offset from the bottom and 20px leftward offset
    // from the right edge").
    assert_eq!(
        parse("bottom 10px right 20px", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::End(Length::Px(20.0)),
                vertical: CssPositionOffset::End(Length::Px(10.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_edge_offset_missing_offset_defaults_to_zero() {
    // 3rd alternative, 3 tokens: the edge with no attached offset
    // defaults to `0` — `right` alone normalizes to `Start(100%)`
    // (`normalize_css_position_offset` collapses a percentage `End`
    // back to `Start`).
    assert_eq!(
        parse("bottom 10px right", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(100.0)),
                vertical: CssPositionOffset::End(Length::Px(10.0)),
            }
        ])))
    );
}

#[test]
fn background_position_accepts_negative_length_offset() {
    // Unlike `background-size`, `<position>`'s `<length-percentage>`
    // has no `[0,∞]` restriction — negative offsets are spec-valid
    // ("outward" offsets, per the propdef's offset-computation prose).
    assert_eq!(
        parse("bottom -10px right -20px", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::End(Length::Px(-20.0)),
                vertical: CssPositionOffset::End(Length::Px(-10.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_edge_offset_percentage_normalizes_non_zero() {
    // `normalize_css_position_offset` folds `End(Percent(p))` back to
    // `Start(Percent(100.0 - p))` — the other tests above only exercise
    // this at `p = 0` (`right` alone, via
    // `background_position_parse_edge_offset_missing_offset_defaults_to_zero`).
    // A non-zero `p` proves the subtraction itself, not just the
    // identity case. `right 30%` measures 30% in from the right edge,
    // which is the same physical point as 70% in from the left edge —
    // the two are interchangeable because both `Start` and `End`
    // percentages share the same basis (CSS Backgrounds 3 §2.6:
    // "refer to size of background positioning area minus size of
    // background image"), whatever that basis resolves to, so
    // `100% - 30% = 70%` lands on the correct point without this
    // helper itself needing to know that basis.
    assert_eq!(
        parse("right 30% center", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(70.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_branch2_vertical_keywords_with_bare_horizontal_length() {
    // "<LP> top|center|bottom" only reaches the 2nd alternative's
    // vertical keyword arms (`parse_position_branch2_vertical`) when
    // the horizontal side is a bare `<length-percentage>` — every
    // keyword-pair input elsewhere in this file (`"left top"` etc.) is
    // claimed by the 3rd (edge-offset) alternative first, since that
    // one is tried before the 2nd (`parse_bg_position` doc).
    assert_eq!(
        parse("10px top", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Px(10.0)),
                vertical: CssPositionOffset::Start(Length::Percent(0.0)),
            }
        ])))
    );
    assert_eq!(
        parse("10px center", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Px(10.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            }
        ])))
    );
    assert_eq!(
        parse("10px bottom", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Px(10.0)),
                vertical: CssPositionOffset::Start(Length::Percent(100.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_branch2_horizontal_center_with_bare_vertical_length() {
    // Sibling of the test above, horizontal side of the 2nd
    // alternative: "center <LP>" reaches `parse_position_branch2_horizontal`'s
    // `center` arm — every other `center`-with-keyword input in this
    // file is claimed by the 3rd alternative first.
    assert_eq!(
        parse("center 10px", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Px(10.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_edge_keyword_then_center() {
    // "top center" — the 3rd alternative's vertical-edge-first branch
    // (`top` matches `parse_position_vertical_edge`) leaves `center`
    // for the mandatory horizontal group, reaching
    // `parse_position_horizontal_group`'s own `center` arm (distinct
    // from the ambiguous-`center`-first branch exercised by
    // `background_position_parse_center_with_single_edge_keyword_either_order`,
    // which starts from `center` rather than ending on it).
    assert_eq!(
        parse("top center", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(0.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_center_then_vertical_edge() {
    // "center top" — `parse_position_branch3`'s ambiguous-`center`
    // branch resolves by trying the vertical edge first; distinct from
    // `background_position_parse_center_with_single_edge_keyword_either_order`,
    // which only ever pairs `center` with a *horizontal* edge (`left`).
    assert_eq!(
        parse("center top", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(0.0)),
            }
        ])))
    );
}

#[test]
fn background_position_parse_center_center() {
    // "center center" — `parse_position_branch3`'s ambiguous-`center`
    // branch falls through both the vertical-edge and horizontal-edge
    // attempts before matching the explicit trailing `center` ident.
    assert_eq!(
        parse("center center", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                vertical: CssPositionOffset::Start(Length::Percent(50.0)),
            }
        ])))
    );
}

#[test]
fn background_position_rejects_two_horizontal_keywords() {
    // "left right" — after `left` fills the horizontal slot, `right`
    // has nowhere to go in any alternative and is left as unconsumed
    // trailing garbage.
    assert_eq!(parse_entire("left right", "background-position"), None);
}

#[test]
fn background_position_rejects_two_vertical_keywords() {
    assert_eq!(parse_entire("top bottom", "background-position"), None);
}

#[test]
fn background_position_rejects_trailing_garbage() {
    // "left center 20px" — 2 tokens fully satisfy the 3rd alternative
    // (`left`, `center`), leaving `20px` as leftover with no
    // preceding edge keyword to attach to.
    assert_eq!(
        parse_entire("left center 20px", "background-position"),
        None
    );
}

#[test]
fn background_position_is_case_insensitive() {
    assert_eq!(
        parse("TOP LEFT", "background-position"),
        Some(PropertyValue::BackgroundPosition(Arc::from([
            CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
                vertical: CssPositionOffset::Start(Length::Percent(0.0)),
            }
        ])))
    );
}

/// A position offset that picks `non_negative` for a free space of zero or
/// more and `negative` for a negative free space.
fn compared(non_negative: f32, negative: f32) -> CssPositionOffset {
    CssPositionOffset::Compared(ComparedPercentage {
        non_negative,
        negative,
    })
}

/// The one position of a parsed `background-position`.
fn only_background_position(source: &str) -> Option<CssPosition> {
    match parse(source, "background-position")? {
        PropertyValue::BackgroundPosition(positions) => {
            assert_eq!(positions.len(), 1, "{source}");
            Some(positions[0])
        }
        other => panic!("{source}: {other:?}"),
    }
}

/// The offsets of a parsed `background-position-x`.
fn background_position_x(source: &str) -> Option<Vec<CssPositionOffset>> {
    match parse(source, "background-position-x")? {
        PropertyValue::BackgroundPositionX(offsets) => Some(offsets.to_vec()),
        other => panic!("{source}: {other:?}"),
    }
}

/// The offsets of a parsed `background-position-y`.
fn background_position_y(source: &str) -> Option<Vec<CssPositionOffset>> {
    match parse(source, "background-position-y")? {
        PropertyValue::BackgroundPositionY(offsets) => Some(offsets.to_vec()),
        other => panic!("{source}: {other:?}"),
    }
}

#[test]
fn background_position_x_reads_an_edge_and_an_offset_per_layer() {
    let start = |length| CssPositionOffset::Start(length);
    let percent = |value| start(Length::Percent(value));
    assert_eq!(background_position_x("left"), Some(vec![percent(0.0)]));
    assert_eq!(background_position_x("center"), Some(vec![percent(50.0)]));
    assert_eq!(background_position_x("right"), Some(vec![percent(100.0)]));
    assert_eq!(background_position_x("-20%"), Some(vec![percent(-20.0)]));
    assert_eq!(
        background_position_x("10px"),
        Some(vec![start(Length::Px(10.0))])
    );
    assert_eq!(
        background_position_x("left -20%"),
        Some(vec![percent(-20.0)])
    );
    // An offset in px stays measured from the end edge; a percentage is
    // folded into the start edge.
    assert_eq!(
        background_position_x("right 10px"),
        Some(vec![CssPositionOffset::End(Length::Px(10.0))])
    );
    assert_eq!(
        background_position_x("RIGHT 25%"),
        Some(vec![percent(75.0)])
    );
    assert_eq!(
        background_position_x("center, left, 5px"),
        Some(vec![percent(50.0), percent(0.0), start(Length::Px(5.0))])
    );
}

#[test]
fn background_position_y_reads_an_edge_and_an_offset_per_layer() {
    let percent = |value| CssPositionOffset::Start(Length::Percent(value));
    assert_eq!(background_position_y("top"), Some(vec![percent(0.0)]));
    assert_eq!(background_position_y("center"), Some(vec![percent(50.0)]));
    assert_eq!(background_position_y("bottom"), Some(vec![percent(100.0)]));
    assert_eq!(
        background_position_y("bottom 10px"),
        Some(vec![CssPositionOffset::End(Length::Px(10.0))])
    );
    assert_eq!(
        background_position_y("top 3em, 25%"),
        Some(vec![
            CssPositionOffset::Start(Length::Em(3.0)),
            percent(25.0)
        ])
    );
}

#[test]
fn background_position_axes_reject_the_keywords_of_the_other_axis() {
    // The invalid cases of css-backgrounds/parsing/background-position-x-
    // invalid.html and -y-invalid.html that the grammar can decide.
    for invalid in [
        "top",
        "bottom",
        "center 10px",
        "20% left",
        "right left",
        "left, center right",
        "",
    ] {
        assert_eq!(background_position_x(invalid), None, "x: {invalid}");
    }
    for invalid in [
        "left",
        "right",
        "center 10px",
        "20% top",
        "bottom top",
        "top, center bottom",
        "",
    ] {
        assert_eq!(background_position_y(invalid), None, "y: {invalid}");
    }
}

#[test]
fn background_position_axes_keep_a_percentage_comparison() {
    assert_eq!(
        background_position_x("min(0%, 100%)"),
        Some(vec![compared(0.0, 100.0)])
    );
    // After an edge keyword the comparison is measured from that edge.
    assert_eq!(
        background_position_y("bottom max(10%, 20%)"),
        Some(vec![compared(80.0, 90.0)])
    );
}

#[test]
fn background_position_keeps_a_percentage_comparison_until_the_free_space_is_known() {
    // The two positions of css-backgrounds/background-position-negative-
    // percentage-comparison.html. A 100px image in a 50px area leaves -50px
    // of free space, where `100%` is the smaller position, so `min(0%, 100%)`
    // is `100%` there and `max(0%, 100%)` is `0%`.
    assert_eq!(
        only_background_position("min(0%, 100%) max(0%, 100%)"),
        Some(CssPosition {
            horizontal: compared(0.0, 100.0),
            vertical: compared(100.0, 0.0),
        })
    );
}

#[test]
fn background_position_percentage_comparison_nests_and_ignores_case() {
    // `max(10%, 20%)` is 20% for a free space of zero or more and 10%
    // below it; `min` then flips them again.
    assert_eq!(
        only_background_position("MIN(0%, Max(10%, 20%)) 0%"),
        Some(CssPosition {
            horizontal: compared(0.0, 10.0),
            vertical: CssPositionOffset::Start(Length::Percent(0.0)),
        })
    );
}

#[test]
fn background_position_clamp_of_percentages_is_max_of_min_and_value() {
    // `clamp(10%, 50%, 90%)` is `max(10%, min(50%, 90%))`. For a negative
    // free space the bounds swap sides: 10% is the larger length and wins
    // over the smaller 90%, as a lower bound above the upper bound does.
    assert_eq!(
        only_background_position("clamp(10%, 50%, 90%) 0%"),
        Some(CssPosition {
            horizontal: compared(50.0, 10.0),
            vertical: CssPositionOffset::Start(Length::Percent(0.0)),
        })
    );
}

#[test]
fn background_position_percentage_comparison_sums_inside_and_around_functions() {
    // Both signs add the same terms around a comparison.
    assert_eq!(
        only_background_position("calc(min(0%, 100%) + 10%) calc((max(0%, 100%)) - 10%)"),
        Some(CssPosition {
            horizontal: compared(10.0, 110.0),
            vertical: compared(90.0, -10.0),
        })
    );
    // A sum inside the function, without `calc()`.
    assert_eq!(
        only_background_position("min(5% + 5%, 100% - 50%) 0%"),
        Some(CssPosition {
            horizontal: compared(10.0, 50.0),
            vertical: CssPositionOffset::Start(Length::Percent(0.0)),
        })
    );
}

#[test]
fn background_position_percentage_comparison_after_an_edge_is_measured_from_that_edge() {
    // `right min(0%, 100%)` is `100% - min(0%, 100%)` from the left edge.
    assert_eq!(
        only_background_position("right min(0%, 100%) top"),
        Some(CssPosition {
            horizontal: compared(100.0, 0.0),
            vertical: CssPositionOffset::Start(Length::Percent(0.0)),
        })
    );
    assert_eq!(
        only_background_position("left bottom max(10%, 20%)"),
        Some(CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
            vertical: compared(80.0, 90.0),
        })
    );
}

#[test]
fn background_position_percentage_comparison_with_one_result_is_a_plain_percentage() {
    // The same winner for both signs of the free space needs no comparison.
    assert_eq!(
        only_background_position("min(25%, 25%) calc(min(25%, 25%) + 50%)"),
        Some(CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(25.0)),
            vertical: CssPositionOffset::Start(Length::Percent(75.0)),
        })
    );
}

#[test]
fn background_position_percentage_comparison_in_each_layer() {
    let Some(PropertyValue::BackgroundPosition(positions)) =
        parse("0% 0%, min(0%, 100%) 50%", "background-position")
    else {
        panic!("expected two layers");
    };
    assert_eq!(positions.len(), 2);
    assert_eq!(
        positions[0],
        CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
            vertical: CssPositionOffset::Start(Length::Percent(0.0)),
        }
    );
    assert_eq!(positions[1].horizontal, compared(0.0, 100.0));
}

#[test]
fn background_shorthand_keeps_a_percentage_comparison_in_its_position() {
    let Some(PropertyValue::Background(shorthand)) = parse(
        "url(a.png) min(0%, 100%) max(0%, 100%) no-repeat",
        "background",
    ) else {
        panic!("expected the shorthand");
    };
    assert_eq!(shorthand.layers.len(), 1);
    assert_eq!(
        shorthand.layers[0].position,
        CssPosition {
            horizontal: compared(0.0, 100.0),
            vertical: compared(100.0, 0.0),
        }
    );
}

#[test]
fn background_position_percentage_comparison_rejects_what_it_cannot_read() {
    // A missing, extra or empty operand makes the declaration invalid.
    for invalid in [
        "min() 0%",
        "clamp(0%, 50%) 0%",
        "clamp(0%, 50%, 90%, 100%) 0%",
        "min(0% 100%) 0%",
        "max(0%,, 100%) 0%",
        // `+` and `-` need whitespace around them.
        "calc(10%+5%) 0%",
        "calc(10% -5%) 0%",
        "calc(min(0%, 100%)+ 10%) 0%",
        "calc(10% +min(0%, 100%)) 0%",
        "calc(10% +(5%)) 0%",
    ] {
        assert_eq!(parse(invalid, "background-position"), None, "{invalid}");
    }
}

#[test]
fn background_position_percentage_comparison_leaves_other_math_to_the_generic_path() {
    // Neither the lengths nor a product are read here, so the position is
    // parsed after the math simplifier folds them as before.
    assert_eq!(
        only_background_position("min(10px, 20px) 5%"),
        only_background_position("10px 5%")
    );
    assert_eq!(
        only_background_position("calc(2 * 10%) 0%"),
        only_background_position("20% 0%")
    );
    assert_eq!(parse("min(0%, 10) 0%", "background-position"), None);
}

#[test]
fn background_position_percentage_comparison_ignores_values_without_a_position() {
    // A property whose grammar yields neither a position list nor the
    // `background` shorthand never carries a comparison.
    assert_eq!(
        parse_background_position_comparison("background-color", "red"),
        None
    );
}

#[test]
fn background_position_percentage_comparison_stops_at_the_nesting_limit() {
    let depth = crate::MAX_CSS_NESTING_DEPTH + 2;
    let nested = format!("{}0%{} 0%", "min(".repeat(depth), ")".repeat(depth));
    assert_eq!(
        parse_background_position_comparison("background-position", &nested),
        None
    );
    let parenthesised = format!("calc({}0%{}) 0%", "(".repeat(depth), ")".repeat(depth));
    assert_eq!(
        parse_background_position_comparison("background-position", &parenthesised),
        None
    );
}

#[test]
fn background_position_percentage_comparison_stops_at_a_sum_that_overflows() {
    // The sum leaves the finite range for both signs, as does a token that
    // is already out of range.
    for overflow in [
        "calc(min(0%, 3e38%) + 3e38%) 0%",
        "calc(3e38% + 3e38%) 0%",
        "min(0%, 1e40%) 0%",
    ] {
        assert_eq!(
            parse_background_position_comparison("background-position", overflow),
            None,
            "{overflow}"
        );
    }
}

#[test]
fn background_position_keeps_css_wide_keyword() {
    assert_css_wide_keywords_deferred("background-position");
}

#[test]
fn background_position_key_maps_to_background_position_property_key() {
    let v = PropertyValue::BackgroundPosition(Arc::from([CssPosition {
        horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
        vertical: CssPositionOffset::Start(Length::Percent(0.0)),
    }]));
    assert_eq!(v.key(), PropertyKey::BackgroundPosition);
}

// ── background-image (CSS Backgrounds and Borders 3 §2.3) ──

#[test]
fn background_image_parse_none() {
    assert_eq!(
        parse("none", "background-image"),
        Some(PropertyValue::BackgroundImage(Arc::from([
            BackgroundImage::None
        ])))
    );
}

#[test]
fn background_image_parse_url_unquoted_form() {
    assert_eq!(
        parse("url(foo.png)", "background-image"),
        Some(PropertyValue::BackgroundImage(Arc::from([
            BackgroundImage::Url("foo.png".into())
        ])))
    );
}

#[test]
fn background_image_parse_url_quoted_form() {
    assert_eq!(
        parse("url(\"foo.png\")", "background-image"),
        Some(PropertyValue::BackgroundImage(Arc::from([
            BackgroundImage::Url("foo.png".into())
        ])))
    );
}

#[test]
fn background_image_is_case_insensitive() {
    // The `none` keyword is ASCII case-insensitive (as in other keyword-only
    // properties; see the `REPEAT-X`/`No-Repeat` tests for `background-repeat`).
    assert_eq!(
        parse("NONE", "background-image"),
        Some(PropertyValue::BackgroundImage(Arc::from([
            BackgroundImage::None
        ])))
    );
}

// ── background-image: image-set() (CSS Images 4 §2.4) ──

/// The images a parsed `background-image` holds, one per layer.
fn background_images(source: &str) -> Option<Vec<BackgroundImage>> {
    match parse(source, "background-image") {
        Some(PropertyValue::BackgroundImage(images)) => Some(images.to_vec()),
        Some(_) => panic!("background-image parsed to another property"),
        None => None,
    }
}

/// The one image a parsed `background-image` holds, as the option an
/// `image-set()` chose: its density is left out (see
/// `image_set_keeps_the_density_of_the_option_it_chose`).
fn background_image(source: &str) -> Option<BackgroundImage> {
    let mut images = background_images(source)?;
    assert_eq!(images.len(), 1, "{source}");
    images.pop().map(|image| match image {
        BackgroundImage::DensityUrl { url, .. } => BackgroundImage::Url(url),
        other => other,
    })
}

#[test]
fn image_set_keeps_the_density_of_the_option_it_chose() {
    let chosen = |source: &str| {
        let images = background_images(source).expect("parses");
        assert_eq!(images.len(), 1, "{source}");
        (images[0].url().cloned(), images[0].density().dppx())
    };
    assert_eq!(
        chosen("image-set(url(a.png) 1x, url(b.png) 2x)"),
        (Some("a.png".into()), 1.0)
    );
    assert_eq!(
        chosen("image-set(url(c.png) 3x, url(b.png) 2x)"),
        (Some("b.png".into()), 2.0)
    );
    assert_eq!(
        chosen("image-set(url(a.png) 192dpi)"),
        (Some("a.png".into()), 2.0)
    );
    assert_eq!(
        chosen("image-set(url(a.png) 0.5x)"),
        (Some("a.png".into()), 0.5)
    );
}

fn url_image(url: &str) -> Option<BackgroundImage> {
    Some(BackgroundImage::Url(url.into()))
}

#[test]
fn image_set_with_one_option_stands_for_its_image() {
    assert_eq!(
        background_image("image-set(url(a.png) 1x)"),
        url_image("a.png")
    );
    assert_eq!(
        background_image("image-set(url(\"a.png\") 1x)"),
        url_image("a.png")
    );
}

#[test]
fn image_set_resolution_defaults_to_one_x() {
    assert_eq!(
        background_image("image-set(url(a.png), url(b.png) 2x)"),
        url_image("a.png")
    );
    // A lone option is chosen whatever its density.
    assert_eq!(
        background_image("image-set(url(a.png) 0.5x)"),
        url_image("a.png")
    );
}

#[test]
fn image_set_picks_the_smallest_density_at_or_above_one_x() {
    assert_eq!(
        background_image("image-set(url(a.png) 1x, url(b.png) 2x)"),
        url_image("a.png")
    );
    assert_eq!(
        background_image("image-set(url(b.png) 2x, url(a.png) 1x)"),
        url_image("a.png")
    );
    assert_eq!(
        background_image("image-set(url(c.png) 3x, url(b.png) 2x, url(a.png) 0.5x)"),
        url_image("b.png")
    );
}

#[test]
fn image_set_without_an_option_at_one_x_picks_the_largest_density() {
    assert_eq!(
        background_image("image-set(url(a.png) 0.25x, url(b.png) 0.5x, url(c.png) 0.1x)"),
        url_image("b.png")
    );
}

#[test]
fn image_set_picks_the_first_written_of_equal_densities() {
    assert_eq!(
        background_image("image-set(url(a.png) 1x, url(b.png) 1x)"),
        url_image("a.png")
    );
    assert_eq!(
        background_image("image-set(url(a.png) 2x, url(b.png) 2x)"),
        url_image("a.png")
    );
    assert_eq!(
        background_image("image-set(url(a.png) 0.5x, url(b.png) 0.5x)"),
        url_image("a.png")
    );
}

#[test]
fn image_set_resolution_units_convert_to_dppx() {
    // 96dpi and 1dppx are the same density, as are 192dpi and 2x.
    assert_eq!(
        background_image("image-set(url(a.png) 192dpi, url(b.png) 96dpi)"),
        url_image("b.png")
    );
    assert_eq!(
        background_image("image-set(url(a.png) 1dppx, url(b.png) 1x)"),
        url_image("a.png")
    );
    // 37dpcm is about 0.98dppx, just under 1x; 40dpcm is about 1.06dppx.
    assert_eq!(
        background_image("image-set(url(a.png) 37dpcm, url(b.png) 2x)"),
        url_image("b.png")
    );
    assert_eq!(
        background_image("image-set(url(a.png) 40dpcm, url(b.png) 2x)"),
        url_image("a.png")
    );
    // Units are ASCII case-insensitive.
    assert_eq!(
        background_image("image-set(url(a.png) 2X, url(b.png) 1DPPX)"),
        url_image("b.png")
    );
}

#[test]
fn image_set_option_with_zero_resolution_is_never_selected() {
    assert_eq!(
        background_image("image-set(url(a.png) 0x, url(b.png) 2x)"),
        url_image("b.png")
    );
    assert_eq!(
        background_image("image-set(url(a.png) 0x)"),
        Some(BackgroundImage::None)
    );
}

#[test]
fn image_set_with_a_negative_resolution_is_invalid() {
    assert_eq!(background_images("image-set(url(a.png) -1x)"), None);
    assert_eq!(
        background_images("image-set(url(a.png) 1x, url(b.png) -2x)"),
        None
    );
}

#[test]
fn image_set_type_skips_formats_the_engine_does_not_decode() {
    assert_eq!(
        background_image("image-set(url(a.png) 1x type(\"image/png\"))"),
        url_image("a.png")
    );
    assert_eq!(
        background_image(
            "image-set(url(a.avif) 1x type('image/avif'), url(b.png) 2x type('image/png'))"
        ),
        url_image("b.png")
    );
    assert_eq!(
        background_image("image-set(url(a.avif) 1x type('image/avif'))"),
        Some(BackgroundImage::None)
    );
    for media_type in [
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
        "image/svg+xml",
        "IMAGE/PNG",
    ] {
        assert_eq!(
            background_image(&format!("image-set(url(a) type('{media_type}'))")),
            url_image("a"),
            "{media_type}"
        );
    }
}

#[test]
fn image_set_type_and_resolution_come_in_either_order_but_only_once() {
    assert_eq!(
        background_image("image-set(url(a.png) type('image/png') 2x, url(b.png) 1x)"),
        url_image("b.png")
    );
    assert_eq!(background_images("image-set(url(a.png) 1x 2x)"), None);
    assert_eq!(
        background_images("image-set(url(a.png) type('image/png') type('image/png'))"),
        None
    );
    assert_eq!(
        background_images("image-set(url(a.png) type(image/png))"),
        None
    );
    assert_eq!(
        background_images("image-set(url(a.png) type('image/png' 'image/gif'))"),
        None
    );
}

#[test]
fn image_set_resolution_may_be_a_math_function() {
    assert_eq!(
        background_image("image-set(url(a.png) calc(0.5x * 2), url(b.png) 2x)"),
        url_image("a.png")
    );
    assert_eq!(
        background_image("image-set(url(a.png) calc(0.25x * 2), url(b.png) 2x)"),
        url_image("b.png")
    );
}

#[test]
fn image_set_accepts_a_bare_string_as_a_url() {
    assert_eq!(
        background_image("image-set(\"a.png\" 1x, 'b.png' 2x)"),
        url_image("a.png")
    );
    assert_eq!(background_image("image-set(\"a.png\")"), url_image("a.png"));
}

#[test]
fn image_set_option_can_be_a_gradient() {
    let Some(BackgroundImage::Gradient(gradient)) =
        background_image("image-set(linear-gradient(red, blue) 1x)")
    else {
        panic!("expected a gradient");
    };
    assert!(matches!(&*gradient, Gradient::Linear(_)));
    let Some(BackgroundImage::Gradient(gradient)) =
        background_image("image-set(url(a.png) 2x, conic-gradient(red, blue) 1x)")
    else {
        panic!("expected a gradient");
    };
    assert!(matches!(&*gradient, Gradient::Conic(_)));
}

#[test]
fn image_set_has_a_webkit_prefixed_alias() {
    assert_eq!(
        background_image("-webkit-image-set(url(a.png) 1x, url(b.png) 2x)"),
        url_image("a.png")
    );
    assert_eq!(
        background_image("IMAGE-SET(url(a.png) 1x)"),
        url_image("a.png")
    );
}

#[test]
fn image_set_rejects_what_its_grammar_does_not_allow() {
    for invalid in [
        "image-set()",
        "image-set(1x)",
        "image-set(url(a.png) 1x,)",
        "image-set(,url(a.png) 1x)",
        "image-set(url(a.png) 1x url(b.png) 2x)",
        "image-set(url(a.png) 1px)",
        "image-set(url(a.png) 1)",
        "image-set(image-set(url(a.png) 1x) 1x)",
        "image-set(none)",
        "image-set(url(a.png) 1x) url(b.png)",
        "image-sets(url(a.png) 1x)",
    ] {
        assert_eq!(background_images(invalid), None, "{invalid}");
    }
}

#[test]
fn image_set_is_one_layer_of_the_background_image_list() {
    assert_eq!(
        background_images("image-set(url(a.png) 1x, url(b.png) 2x), url(c.png), none"),
        Some(vec![
            BackgroundImage::Url("a.png".into()),
            BackgroundImage::Url("c.png".into()),
            BackgroundImage::None,
        ])
    );
}

#[test]
fn image_set_is_accepted_by_the_other_image_properties() {
    assert_eq!(
        parse("image-set(url(a.png) 1x)", "border-image-source"),
        Some(PropertyValue::BorderImageSource(BackgroundImage::Url(
            "a.png".into()
        )))
    );
    assert_eq!(
        parse(
            "image-set(url(a.png) 1x type('image/avif'))",
            "border-image-source"
        ),
        Some(PropertyValue::BorderImageSource(BackgroundImage::None))
    );
    assert_eq!(
        parse("image-set(url(a.png) 1x)", "mask-image"),
        Some(PropertyValue::MaskImage(std::sync::Arc::from([
            BackgroundImage::Url("a.png".into())
        ])))
    );
}

#[test]
fn image_set_is_accepted_by_the_background_shorthand() {
    let Some(PropertyValue::Background(background)) = parse(
        "image-set(url(a.png) 1x, url(b.png) 2x) no-repeat",
        "background",
    ) else {
        panic!("expected the background shorthand");
    };
    assert_eq!(
        background.layers[0].image,
        BackgroundImage::Url("a.png".into())
    );
}

// ── background-image: <gradient> (CSS Images 4 §3) ──

const RED: CssColor = CssColor {
    r: 255,
    g: 0,
    b: 0,
    a: 255,
};
const BLUE: CssColor = CssColor {
    r: 0,
    g: 0,
    b: 255,
    a: 255,
};

fn gradient_stop(color: CssColor, position: Option<Length>) -> GradientColorStop {
    GradientColorStop {
        color: GradientStopColor::Resolved(color),
        position: position.map(LengthPercentageOrCalc::Length),
        hint: None,
    }
}

fn percent(value: f32) -> LengthPercentageOrCalc {
    LengthPercentageOrCalc::Length(Length::Percent(value))
}

fn srgb_shorter() -> GradientColorInterpolation {
    GradientColorInterpolation {
        color_space: MixColorSpace::Srgb,
        hue_method: HueInterpolationMethod::Shorter,
        follows_current_color: false,
    }
}

/// The gradient a parsed `background-image` holds, if it holds one.
fn background_gradient(value: &Option<PropertyValue>) -> Option<&Gradient> {
    match value {
        Some(PropertyValue::BackgroundImage(images)) => match &images[..] {
            [BackgroundImage::Gradient(gradient)] => Some(&**gradient),
            _ => None,
        },
        _ => None,
    }
}

fn expect_linear_gradient(value: Option<PropertyValue>) -> LinearGradient {
    match background_gradient(&value) {
        Some(Gradient::Linear(g)) => g.clone(),
        // cov:ignore: this branch only executes when a caller's `parse(...)`
        // unexpectedly fails to produce a linear gradient — every call site
        // below passes, so llvm-cov reports this panic arm as an uncovered
        // added line even though the successful branch above (and therefore
        // this helper itself) is exercised by every one of those call sites.
        other => panic!("expected a linear gradient BackgroundImage, got {other:?}"),
    }
}

fn expect_radial_gradient(value: Option<PropertyValue>) -> RadialGradient {
    match background_gradient(&value) {
        Some(Gradient::Radial(g)) => g.clone(),
        // cov:ignore: same reasoning as `expect_linear_gradient`'s panic arm.
        other => panic!("expected a radial gradient BackgroundImage, got {other:?}"),
    }
}

fn expect_conic_gradient(value: Option<PropertyValue>) -> ConicGradient {
    match background_gradient(&value) {
        Some(Gradient::Conic(g)) => g.clone(),
        // cov:ignore: same reasoning as `expect_linear_gradient`'s panic arm.
        other => panic!("expected a conic gradient BackgroundImage, got {other:?}"),
    }
}

#[test]
fn background_image_parses_linear_gradient_with_default_direction_and_interpolation() {
    // No direction, no `in ...` clause — both defaults (`to bottom` / `sRGB`
    // for legacy colors) are baked in.
    assert_eq!(
        parse("linear-gradient(red, blue)", "background-image"),
        Some(PropertyValue::BackgroundImage(Arc::from([
            BackgroundImage::Gradient(Arc::new(Gradient::Linear(LinearGradient {
                repeating: false,
                direction: LinearGradientDirection::Side(SideOrCorner {
                    horizontal: None,
                    vertical: Some(VerticalSide::Bottom),
                }),
                interpolation: srgb_shorter(),
                stops: Arc::new(vec![gradient_stop(RED, None), gradient_stop(BLUE, None),]),
            })))
        ])))
    );
}

#[test]
fn background_image_parses_repeating_linear_gradient_sets_repeating_flag() {
    let g = expect_linear_gradient(parse(
        "repeating-linear-gradient(red, blue)",
        "background-image",
    ));
    assert!(g.repeating);
}

#[test]
fn background_image_parses_linear_gradient_angle_direction() {
    let g = expect_linear_gradient(parse(
        "linear-gradient(45deg, red, blue)",
        "background-image",
    ));
    assert_eq!(g.direction, LinearGradientDirection::Angle(Angle(45.0)));
}

#[test]
fn background_image_parses_linear_gradient_unitless_zero_angle() {
    // `<angle> | <zero>` — legacy bare `0` is valid (`parse_angle` doc).
    let g = expect_linear_gradient(parse("linear-gradient(0, red, blue)", "background-image"));
    assert_eq!(g.direction, LinearGradientDirection::Angle(Angle(0.0)));
}

#[test]
fn background_image_rejects_linear_gradient_bare_nonzero_number_as_angle() {
    // Unlike `<zero>`, a bare non-zero number is not a valid `<angle>`.
    assert_eq!(
        parse("linear-gradient(45, red, blue)", "background-image"),
        None
    );
}

#[test]
fn background_image_rejects_linear_gradient_unrecognized_angle_unit() {
    assert_eq!(
        parse("linear-gradient(45xyz, red, blue)", "background-image"),
        None
    );
}

#[test]
fn background_image_parses_linear_gradient_angle_overflow_saturates_to_f32_max() {
    // `1e40turn` overflows f32 only *after* the `* 360.0` unit
    // conversion — same "convert, then saturate" policy `parse_length_value`
    // uses for percentages (`parse_angle` doc's "overflow saturation"
    // note).
    let g = expect_linear_gradient(parse(
        "linear-gradient(1e40turn, red, blue)",
        "background-image",
    ));
    assert_eq!(g.direction, LinearGradientDirection::Angle(Angle(f32::MAX)));
}

#[test]
fn background_image_parses_conic_gradient_stop_percentage_overflow_saturates_to_f32_max() {
    let g = expect_conic_gradient(parse("conic-gradient(red 1e40%, blue)", "background-image"));
    assert_eq!(
        g.stops[0].position,
        Some(AnglePercentage::Percent(f32::MAX))
    );
}

#[test]
fn background_image_parses_linear_gradient_to_bottom_explicit() {
    // Explicit `to bottom` — exercises `parse_vertical_side`'s `bottom`
    // arm directly, distinct from the same *value* reached via the
    // omitted-direction default (`..._with_default_direction_and_interpolation`).
    let g = expect_linear_gradient(parse(
        "linear-gradient(to bottom, red, blue)",
        "background-image",
    ));
    assert_eq!(
        g.direction,
        LinearGradientDirection::Side(SideOrCorner {
            horizontal: None,
            vertical: Some(VerticalSide::Bottom),
        })
    );
}

#[test]
fn background_image_rejects_linear_gradient_bare_to_keyword() {
    // `to` with no side-or-corner keyword following it — `parse_side_or_corner`
    // rejects when neither axis matched.
    assert_eq!(
        parse("linear-gradient(to, red, blue)", "background-image"),
        None
    );
}

#[test]
fn background_image_rejects_linear_gradient_side_followed_by_non_side_keyword() {
    // `right` matches the horizontal axis; `center` matches neither axis
    // of `parse_vertical_side`, exercising its rejection arm before the
    // whole declaration fails on the missing comma.
    assert_eq!(
        parse(
            "linear-gradient(to right center, red, blue)",
            "background-image"
        ),
        None
    );
}

#[test]
fn background_image_rejects_conic_gradient_single_stop() {
    // `<angular-color-stop-list>` requires 2+ stops, same as
    // `GradientColorStop`'s linear/radial sibling.
    assert_eq!(parse("conic-gradient(red)", "background-image"), None);
}

#[test]
fn background_image_parses_linear_gradient_side_and_corner_any_order() {
    // `[left | right] || [top | bottom]` — keyword order doesn't matter.
    let to_top_left = parse(
        "linear-gradient(to top left, red, blue)",
        "background-image",
    );
    let to_left_top = parse(
        "linear-gradient(to left top, red, blue)",
        "background-image",
    );
    let expected = Some(PropertyValue::BackgroundImage(Arc::from([
        BackgroundImage::Gradient(Arc::new(Gradient::Linear(LinearGradient {
            repeating: false,
            direction: LinearGradientDirection::Side(SideOrCorner {
                horizontal: Some(HorizontalSide::Left),
                vertical: Some(VerticalSide::Top),
            }),
            interpolation: srgb_shorter(),
            stops: Arc::new(vec![gradient_stop(RED, None), gradient_stop(BLUE, None)]),
        }))),
    ])));
    assert_eq!(to_top_left, expected);
    assert_eq!(to_left_top, expected);
}

#[test]
fn background_image_parses_linear_gradient_stop_positions() {
    let g = expect_linear_gradient(parse(
        "linear-gradient(red 10%, blue 90%)",
        "background-image",
    ));
    assert_eq!(
        *g.stops,
        vec![
            gradient_stop(RED, Some(Length::Percent(10.0))),
            gradient_stop(BLUE, Some(Length::Percent(90.0))),
        ]
    );
}

#[test]
fn background_image_gradient_stop_accepts_currentcolor() {
    let g = expect_linear_gradient(parse(
        "linear-gradient(currentcolor, blue)",
        "background-image",
    ));
    assert_eq!(g.stops[0].color, GradientStopColor::CurrentColor);
}

#[test]
fn background_image_rejects_linear_gradient_single_stop() {
    // CSS Images 3 baseline grammar requires 2+ stops (`BackgroundImage`
    // doc's scope-carving note — Level 4's single-stop relaxation is
    // deferred).
    assert_eq!(parse("linear-gradient(red)", "background-image"), None);
}

#[test]
fn background_image_parses_a_linear_gradient_transition_hint_onto_the_next_stop() {
    let g = expect_linear_gradient(parse(
        "linear-gradient(red 0%, 25%, blue 100%)",
        "background-image",
    ));
    let hint = Some(percent(25.0));
    assert_eq!(g.stops.len(), 2);
    assert_eq!(g.stops[0].hint, None);
    assert_eq!(g.stops[1].hint, hint);
    assert_eq!(g.stops[1].position, Some(percent(100.0)));
}

#[test]
fn background_image_parses_hints_between_unpositioned_stops_and_in_every_gap() {
    let g = expect_linear_gradient(parse(
        "linear-gradient(red, 25%, blue, 4px, lime, green)",
        "background-image",
    ));
    let hints: Vec<_> = g.stops.iter().map(|stop| stop.hint).collect();
    assert_eq!(
        hints,
        [
            None,
            Some(percent(25.0)),
            Some(LengthPercentageOrCalc::Length(Length::Px(4.0))),
            None
        ]
    );
    assert!(g.stops.iter().all(|stop| stop.position.is_none()));
}

#[test]
fn background_image_parses_a_calc_transition_hint() {
    let g = expect_linear_gradient(super::box_model_tests::parse_grammar(
        "linear-gradient(red, calc(10% + 20px), blue)",
        "background-image",
    ));
    assert_eq!(
        g.stops[1].hint,
        Some(LengthPercentageOrCalc::Calc(CalcLengthPercentage {
            percent: 10.0,
            px: 20.0
        }))
    );
}

#[test]
fn background_image_parses_a_transition_hint_of_a_radial_gradient() {
    let g = expect_radial_gradient(parse(
        "radial-gradient(circle, red 0%, 25%, blue 100%)",
        "background-image",
    ));
    assert_eq!(g.stops[1].hint, Some(percent(25.0)));
}

#[test]
fn background_image_parses_a_transition_hint_of_a_conic_gradient() {
    let g = expect_conic_gradient(parse(
        "conic-gradient(red, 25%, blue 50%, 270deg, lime)",
        "background-image",
    ));
    assert_eq!(g.stops[0].hint, None);
    assert_eq!(g.stops[1].hint, Some(AnglePercentage::Percent(25.0)));
    assert_eq!(g.stops[2].hint, Some(AnglePercentage::Angle(Angle(270.0))));
}

#[test]
fn background_image_keeps_the_conic_hint_on_the_first_of_two_positions() {
    let g = expect_conic_gradient(parse(
        "conic-gradient(red, 10%, blue 20% 40%, lime)",
        "background-image",
    ));
    let hints: Vec<_> = g.stops.iter().map(|stop| stop.hint).collect();
    assert_eq!(
        hints,
        [None, Some(AnglePercentage::Percent(10.0)), None, None]
    );
}

#[test]
fn background_image_rejects_a_transition_hint_without_a_stop_on_both_sides() {
    for gradient in [
        // First and last entries must be stops.
        "linear-gradient(50%, red, blue)",
        "linear-gradient(red, blue, 50%)",
        // Two hints in a row.
        "linear-gradient(red, 30%, 60%, blue)",
        // A hint is a bare position, not a stop that lost its color.
        "linear-gradient(red, 30% 60%, blue)",
        "linear-gradient(red, blue 30%, 60%)",
        "conic-gradient(50%, red, blue)",
        "conic-gradient(red, blue, 50%)",
        "conic-gradient(red, 10%, 20%, blue)",
        // A single stop with a hint is still a single stop.
        "linear-gradient(red, 50%)",
        "conic-gradient(red, 50%)",
    ] {
        assert_eq!(parse(gradient, "background-image"), None, "{gradient}");
    }
}

#[test]
fn background_image_rejects_a_conic_hint_that_is_not_an_angle_or_percentage() {
    assert_eq!(
        parse("conic-gradient(red, 10px, blue)", "background-image"),
        None
    );
}

#[test]
fn background_image_parses_linear_gradient_color_interpolation_method() {
    let g = expect_linear_gradient(parse(
        "linear-gradient(in oklch longer hue, red, blue)",
        "background-image",
    ));
    assert_eq!(
        g.interpolation,
        GradientColorInterpolation {
            color_space: MixColorSpace::Oklch,
            hue_method: HueInterpolationMethod::Longer,
            follows_current_color: false,
        }
    );
}

/// The color space a gradient written as `function(<stops>)` interpolates in.
fn default_interpolation_space(function: &str, stops: &str) -> MixColorSpace {
    let value = parse(&format!("{function}({stops})"), "background-image");
    let gradient = background_gradient(&value).expect("the callers pass gradients that parse");
    match gradient {
        Gradient::Linear(g) => g.interpolation.color_space,
        Gradient::Radial(g) => g.interpolation.color_space,
        Gradient::Conic(g) => g.interpolation.color_space,
    }
}

#[test]
fn a_gradient_of_legacy_colors_interpolates_in_srgb_when_no_space_is_given() {
    for stops in [
        "#e53935, #1e88e5",
        "crimson, dodgerblue",
        "rgb(229, 57, 53), rgb(30, 136, 229)",
        "rgb(229 57 53), rgba(30 136 229 / 50%)",
        "hsl(1, 77%, 55%), hsla(208 79% 51% / 0.5)",
        "hwb(1 21% 10%), hwb(208 12% 10%)",
        "transparent, #1e88e5",
        "currentcolor, #1e88e5",
        "red 0%, 30%, blue 80%, #fff",
        "light-dark(#e53935, oklch(0.6 0.2 25)), #1e88e5",
        "contrast-color(#e53935), #1e88e5",
        "alpha(from #e53935 / 0.5), #1e88e5",
        "HIGHLIGHT, Canvas",
    ] {
        for function in [
            "linear-gradient",
            "repeating-linear-gradient",
            "radial-gradient",
            "conic-gradient",
        ] {
            assert_eq!(
                default_interpolation_space(function, stops),
                MixColorSpace::Srgb,
                "{function}({stops})"
            );
        }
    }
}

#[test]
fn a_gradient_with_a_color_in_a_modern_syntax_interpolates_in_oklab_when_no_space_is_given() {
    for stops in [
        "color(srgb 0.9 0.2 0.2), #1e88e5",
        "#e53935, color(display-p3 0.2 0.5 0.85)",
        "oklch(0.6 0.2 25), #1e88e5",
        "#e53935, oklab(0.6 -0.03 -0.17)",
        "lab(50% 60 40), #1e88e5",
        "#e53935, lch(55% 60 270)",
        "#e53935, color-mix(in srgb, #1e88e5, #1e88e5)",
        "#e53935 10%, 40%, #1e88e5, oklch(0.6 0.2 25)",
        "rgb(from #e53935 r g b), #1e88e5",
        "hsl(from #e53935 h s l), #1e88e5",
        "#e53935, rgb(none 136 229)",
        "hsl(none 77% 55%), #1e88e5",
        "#e53935, hwb(208 12% 10% / none)",
        "light-dark(oklch(0.6 0.2 25), #000), #1e88e5",
        "alpha(from oklch(0.6 0.2 25) / 0.5), #1e88e5",
    ] {
        for function in ["linear-gradient", "radial-gradient", "conic-gradient"] {
            assert_eq!(
                default_interpolation_space(function, stops),
                MixColorSpace::Oklab,
                "{function}({stops})"
            );
        }
    }
}

#[test]
fn a_gradient_stop_nested_deeper_than_colors_may_be_is_rejected() {
    // The stop is classified before it is parsed, and neither follows a color
    // past the depth the color parser reads.
    for (open, close) in [("alpha(from ", ")"), ("light-dark(", ", red)")] {
        let depth = MAX_COLOR_MIX_NESTING_DEPTH + 1;
        let stop = format!("{}red{}", open.repeat(depth), close.repeat(depth));
        assert_eq!(
            parse(
                &format!("linear-gradient({stop}, blue)"),
                "background-image"
            ),
            None,
            "{open}"
        );
    }
}

/// The interpolation a gradient written as `function(<stops>)` parses to.
fn parsed_interpolation(function: &str, stops: &str) -> GradientColorInterpolation {
    let value = parse(&format!("{function}({stops})"), "background-image");
    match background_gradient(&value).expect("the callers pass gradients that parse") {
        Gradient::Linear(g) => g.interpolation,
        Gradient::Radial(g) => g.interpolation,
        Gradient::Conic(g) => g.interpolation,
    }
}

#[test]
fn a_currentcolor_stop_among_legacy_colors_leaves_the_default_space_to_the_color() {
    // The stop takes the syntax of the element's `color`, which is not known
    // here: the space stays sRGB meanwhile and the gradient says so.
    for stops in [
        "currentcolor, #1e88e5",
        "#e53935, CurrentColor",
        r"curren\74 color, transparent",
        "red 0%, 30%, currentcolor 80%, #fff",
        "currentcolor, currentcolor",
        "light-dark(currentcolor, red), #1e88e5",
        "rgb(from #e53935 r g b) , currentcolor",
    ] {
        for function in [
            "linear-gradient",
            "repeating-linear-gradient",
            "radial-gradient",
            "conic-gradient",
        ] {
            let interpolation = parsed_interpolation(function, stops);
            let modern = stops.starts_with("rgb(from");
            assert_eq!(
                interpolation.color_space,
                if modern {
                    MixColorSpace::Oklab
                } else {
                    MixColorSpace::Srgb
                },
                "{function}({stops})"
            );
            assert_eq!(
                interpolation.follows_current_color, !modern,
                "{function}({stops})"
            );
        }
    }
}

#[test]
fn no_other_gradient_leaves_its_default_space_open() {
    for stops in [
        // No `currentcolor` stop.
        "#e53935, #1e88e5",
        "oklch(0.6 0.2 25), #1e88e5",
        // Another stop settles it in Oklab.
        "currentcolor, oklch(0.6 0.2 25)",
        "color-mix(in srgb, currentcolor, red), #1e88e5",
        // The space is given.
        "in srgb, currentcolor, #1e88e5",
        "in oklab, currentcolor, #1e88e5",
    ] {
        for function in ["linear-gradient", "radial-gradient", "conic-gradient"] {
            assert!(
                !parsed_interpolation(function, stops).follows_current_color,
                "{function}({stops})"
            );
        }
    }
}

#[test]
fn a_space_given_in_a_gradient_wins_over_the_color_syntax_of_its_stops() {
    assert_eq!(
        default_interpolation_space("linear-gradient", "in oklab, #e53935, #1e88e5"),
        MixColorSpace::Oklab
    );
    assert_eq!(
        default_interpolation_space("radial-gradient", "in srgb, oklch(0.6 0.2 25), #1e88e5"),
        MixColorSpace::Srgb
    );
    assert_eq!(
        default_interpolation_space("conic-gradient", "in lab, #e53935, #1e88e5"),
        MixColorSpace::Lab
    );
}

#[test]
fn background_image_rejects_hue_method_on_non_polar_interpolation_space() {
    // `<hue-interpolation-method>` is only valid for a polar `<color-space>`
    // (`Lch`/`Oklch`) — same rule `color-mix()` already enforces.
    assert_eq!(
        parse(
            "linear-gradient(in srgb longer hue, red, blue)",
            "background-image"
        ),
        None
    );
}

#[test]
fn background_image_rejects_unimplemented_interpolation_color_space() {
    // `hsl`/`hwb`/`xyz` family have no `<color>` function parser in this
    // crate (`MixColorSpace` doc's scope-carving note), so they aren't
    // offered as gradient interpolation spaces either.
    assert_eq!(
        parse("linear-gradient(in hsl, red, blue)", "background-image"),
        None
    );
}

#[test]
fn background_image_parses_linear_gradient_direction_and_interpolation_together_either_order() {
    // CSS Images 4 §3.1.1's own worked example, plus the reverse
    // ordering — the `||` combinator in `[ [ <angle> | <zero> | to
    // <side-or-corner> ] || <color-interpolation-method> ]?` permits
    // either order, exercising both branches of
    // `parse_linear_gradient_body`'s any-order loop in one gradient
    // rather than direction-only and interpolation-only separately.
    let direction_first = expect_linear_gradient(parse(
        "linear-gradient(in lab to right, #F01, #081)",
        "background-image",
    ));
    let interpolation_first = expect_linear_gradient(parse(
        "linear-gradient(to right in lab, #F01, #081)",
        "background-image",
    ));
    let expected_direction = LinearGradientDirection::Side(SideOrCorner {
        horizontal: Some(HorizontalSide::Right),
        vertical: None,
    });
    let expected_interpolation = GradientColorInterpolation {
        color_space: MixColorSpace::Lab,
        hue_method: HueInterpolationMethod::Shorter,
        follows_current_color: false,
    };
    assert_eq!(direction_first.direction, expected_direction);
    assert_eq!(direction_first.interpolation, expected_interpolation);
    assert_eq!(interpolation_first.direction, expected_direction);
    assert_eq!(interpolation_first.interpolation, expected_interpolation);
}

#[test]
fn background_image_rejects_radial_gradient_bare_percentage_size() {
    // CSS Images 3 §3.2.1: "Percentages are not allowed here" for the
    // circle-radius `<length [0,∞]>` alternative — a bare `50%` (no
    // second value) doesn't match the 2-value ellipse form either, so
    // `parse_radial_size` has no alternative left to try.
    assert_eq!(
        parse("radial-gradient(50%, red, blue)", "background-image"),
        None
    );
}

#[test]
fn background_image_rejects_radial_gradient_position_before_shape() {
    // CSS Images 4 §3.2.1's `[ <radial-shape> || <radial-size> ]? [ at
    // <position> ]?` is a *sequence* of two groups — `at <position>`
    // may only follow the shape/size group, never precede it.
    // `parse_radial_shape_size_position_group` claims `at center` as a
    // position-only match, leaving `circle` as an unconsumed leftover
    // token that fails the subsequent `expect_comma()`.
    assert_eq!(
        parse(
            "radial-gradient(at center circle, red, blue)",
            "background-image"
        ),
        None
    );
}

#[test]
fn background_image_rejects_conic_gradient_position_before_from_angle() {
    // Angular sibling of `..._rejects_radial_gradient_position_before_shape`
    // — CSS Images 4 §3.3.1's `[ from [...] ]? [ at <position> ]?` is
    // likewise a sequence, `from` before `at`.
    assert_eq!(
        parse(
            "conic-gradient(at center from 45deg, red, blue)",
            "background-image"
        ),
        None
    );
}

#[test]
fn background_image_parses_radial_gradient_with_default_shape_size_and_position() {
    // No shape/size/position/interpolation — `ellipse farthest-corner at
    // center` / `sRGB` for legacy colors are all defaults.
    assert_eq!(
        parse("radial-gradient(red, blue)", "background-image"),
        Some(PropertyValue::BackgroundImage(Arc::from([
            BackgroundImage::Gradient(Arc::new(Gradient::Radial(RadialGradient {
                repeating: false,
                shape: RadialShape::Ellipse,
                size: RadialSize::Extent(RadialExtent::FarthestCorner),
                position: CssPosition {
                    horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                    vertical: CssPositionOffset::Start(Length::Percent(50.0)),
                },
                interpolation: srgb_shorter(),
                stops: Arc::new(vec![gradient_stop(RED, None), gradient_stop(BLUE, None)]),
            })))
        ])))
    );
}

#[test]
fn background_image_parses_repeating_radial_gradient_sets_repeating_flag() {
    let g = expect_radial_gradient(parse(
        "repeating-radial-gradient(red, blue)",
        "background-image",
    ));
    assert!(g.repeating);
}

#[test]
fn background_image_parses_radial_gradient_circle_with_explicit_length() {
    // Spec's own CSS Images 3 §3.2.1 example.
    let g = expect_radial_gradient(parse(
        "radial-gradient(5em circle at top left, yellow, blue)",
        "background-image",
    ));
    assert_eq!(g.shape, RadialShape::Circle);
    assert_eq!(g.size, RadialSize::Circle(Length::Em(5.0).into()));
    assert_eq!(
        g.position,
        CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
            vertical: CssPositionOffset::Start(Length::Percent(0.0)),
        }
    );
}

#[test]
fn background_image_parses_radial_gradient_ellipse_with_two_lengths() {
    let g = expect_radial_gradient(parse(
        "radial-gradient(20px 30px, red, blue)",
        "background-image",
    ));
    assert_eq!(g.shape, RadialShape::Ellipse);
    assert_eq!(
        g.size,
        RadialSize::Ellipse(Length::Px(20.0).into(), Length::Px(30.0).into())
    );
}

#[test]
fn background_image_keeps_mixed_calc_stop_positions_and_radii() {
    let g = expect_linear_gradient(super::box_model_tests::parse_grammar(
        "linear-gradient(red calc(50% + 10px), blue calc(100% - 1em))",
        "background-image",
    ));
    assert_eq!(
        g.stops[0].position,
        Some(LengthPercentageOrCalc::Calc(CalcLengthPercentage {
            percent: 50.0,
            px: 10.0
        }))
    );
    assert!(matches!(
        g.stops[1].position,
        Some(LengthPercentageOrCalc::RelativeCalc(_))
    ));
    let g = expect_radial_gradient(super::box_model_tests::parse_grammar(
        "radial-gradient(calc(10% + 1em) calc(50% - 4px), red, blue)",
        "background-image",
    ));
    assert_eq!(g.shape, RadialShape::Ellipse);
    let RadialSize::Ellipse(rx, ry) = g.size else {
        panic!("expected an ellipse size"); // cov:ignore: the parse above yields an ellipse
    };
    assert!(matches!(rx, LengthPercentageOrCalc::RelativeCalc(_)));
    assert_eq!(
        ry,
        LengthPercentageOrCalc::Calc(CalcLengthPercentage {
            percent: 50.0,
            px: -4.0
        })
    );
    let g = expect_radial_gradient(super::box_model_tests::parse_grammar(
        "radial-gradient(calc(1em + 2px), red, blue)",
        "background-image",
    ));
    assert_eq!(g.shape, RadialShape::Circle);
    assert!(matches!(
        g.size,
        RadialSize::Circle(LengthPercentageOrCalc::RelativeCalc(_))
    ));
    // A circle radius is a `<length>`, so a percentage term is invalid.
    for size in ["calc(10% + 1em)", "calc(10% - 10% + 5px)", "calc(0% + 1em)"] {
        assert_eq!(
            super::box_model_tests::parse_grammar(
                &format!("radial-gradient(circle {size}, red, blue)"),
                "background-image"
            ),
            None,
            "{size}"
        );
    }
}

#[test]
fn background_image_parses_radial_gradient_bare_length_with_no_shape_keyword_infers_circle() {
    // Shape omitted + a single bare `<length>` (no percentage) — defaults
    // to circle (CSS Images 3 §3.2.1's "a single `<length>`" rule),
    // distinct from `..._circle_with_explicit_length` above (which
    // spells `circle` explicitly and exercises a different
    // `resolve_radial_shape_and_size` arm).
    let g = expect_radial_gradient(parse(
        "radial-gradient(5px at center, red, blue)",
        "background-image",
    ));
    assert_eq!(g.shape, RadialShape::Circle);
    assert_eq!(g.size, RadialSize::Circle(Length::Px(5.0).into()));
}

#[test]
fn background_image_parses_radial_gradient_extent_keyword_infers_ellipse() {
    // Shape omitted + `<radial-extent>` keyword (not "a single <length>")
    // — defaults to ellipse (CSS Images 3 §3.2.1).
    let g = expect_radial_gradient(parse(
        "radial-gradient(closest-side, red, blue)",
        "background-image",
    ));
    assert_eq!(g.shape, RadialShape::Ellipse);
    assert_eq!(g.size, RadialSize::Extent(RadialExtent::ClosestSide));
}

#[test]
fn background_image_parses_radial_gradient_explicit_shape_with_extent_keyword() {
    // Explicit shape keyword *and* explicit extent keyword together —
    // distinct `resolve_radial_shape_and_size` arm from both the
    // shape-omitted case above and the shape-alone case below.
    let g = expect_radial_gradient(parse(
        "radial-gradient(circle closest-side, red, blue)",
        "background-image",
    ));
    assert_eq!(g.shape, RadialShape::Circle);
    assert_eq!(g.size, RadialSize::Extent(RadialExtent::ClosestSide));
}

#[test]
fn background_image_parses_radial_gradient_explicit_ellipse_shape_with_two_lengths() {
    // Explicit `ellipse` shape keyword *and* explicit 2-length size
    // together — the sibling combination to
    // `..._circle_with_explicit_length` (`circle` + single length).
    let g = expect_radial_gradient(parse(
        "radial-gradient(ellipse 20px 30px, red, blue)",
        "background-image",
    ));
    assert_eq!(g.shape, RadialShape::Ellipse);
    assert_eq!(
        g.size,
        RadialSize::Ellipse(Length::Px(20.0).into(), Length::Px(30.0).into())
    );
}

#[test]
fn background_image_parses_radial_gradient_shape_keyword_alone_defaults_to_farthest_corner() {
    // Explicit shape keyword, no size at all — `farthest-corner` default
    // still applies (distinct from the fully-omitted default test above,
    // which never names a shape keyword).
    let g = expect_radial_gradient(parse(
        "radial-gradient(circle, red, blue)",
        "background-image",
    ));
    assert_eq!(g.shape, RadialShape::Circle);
    assert_eq!(g.size, RadialSize::Extent(RadialExtent::FarthestCorner));
}

#[test]
fn background_image_parses_radial_gradient_explicit_color_interpolation_method() {
    let g = expect_radial_gradient(parse(
        "radial-gradient(in oklch, red, blue)",
        "background-image",
    ));
    assert_eq!(
        g.interpolation,
        GradientColorInterpolation {
            color_space: MixColorSpace::Oklch,
            hue_method: HueInterpolationMethod::Shorter,
            follows_current_color: false,
        }
    );
}

#[test]
fn background_image_rejects_radial_gradient_circle_shape_with_ellipse_size() {
    // `circle` + a 2-length-percentage (ellipse-only) size is an invalid
    // combination (CSS Images 3 §3.2.1's expanded grammar).
    assert_eq!(
        parse(
            "radial-gradient(circle 20px 30px, red, blue)",
            "background-image"
        ),
        None
    );
}

#[test]
fn background_image_rejects_radial_gradient_negative_length() {
    assert_eq!(
        parse(
            "radial-gradient(circle -5px, red, blue)",
            "background-image"
        ),
        None
    );
}

#[test]
fn background_image_parses_linear_gradient_double_position_stop_as_solid_band() {
    // `<length-percentage>{1,2}` (CSS Images 4 §3.5.1): one authored stop
    // with two positions expands into two stops sharing the color, and the
    // hint in front of it stays with the first of the two.
    let gradient = expect_linear_gradient(parse(
        "repeating-linear-gradient(45deg, #eee 0 8px, 10px, #fff 8px 16px)",
        "background-image",
    ));
    let positions: Vec<_> = gradient.stops.iter().map(|stop| stop.position).collect();
    let px = |value| Some(LengthPercentageOrCalc::Length(Length::Px(value)));
    assert_eq!(positions, vec![px(0.0), px(8.0), px(8.0), px(16.0)]);
    let hints: Vec<_> = gradient.stops.iter().map(|stop| stop.hint).collect();
    assert_eq!(hints, vec![None, None, px(10.0), None]);
    assert_eq!(gradient.stops[0].color, gradient.stops[1].color);
    assert_eq!(gradient.stops[2].color, gradient.stops[3].color);
}

#[test]
fn background_image_accepts_one_double_position_stop_as_the_whole_list() {
    // After the expansion the list has its two stops.
    let gradient =
        expect_radial_gradient(parse("radial-gradient(red 10% 20%)", "background-image"));
    assert_eq!(gradient.stops.len(), 2);
    assert_eq!(gradient.stops[0].color, gradient.stops[1].color);
}

#[test]
fn background_image_rejects_three_positions_or_a_lone_single_stop() {
    assert_eq!(
        parse("linear-gradient(red 10% 20% 30%, blue)", "background-image"),
        None
    );
    assert_eq!(parse("linear-gradient(red 10%)", "background-image"), None);
}

#[test]
fn background_image_parses_conic_gradient_double_angle_stop_as_solid_band() {
    // Double angles form a solid band: one authored stop expands into two
    // single-position stops sharing the color, as linear and radial
    // double positions do.
    let gradient = expect_conic_gradient(parse(
        "conic-gradient(red 0deg 90deg, blue)",
        "background-image",
    ));
    assert_eq!(gradient.stops.len(), 3);
    assert_eq!(
        gradient.stops[0].position,
        Some(AnglePercentage::Angle(Angle(0.0)))
    );
    assert_eq!(
        gradient.stops[1].position,
        Some(AnglePercentage::Angle(Angle(90.0)))
    );
    assert_eq!(gradient.stops[2].position, None);
}

#[test]
fn background_image_parses_conic_gradient_with_default_angle_and_position() {
    assert_eq!(
        parse("conic-gradient(red, blue)", "background-image"),
        Some(PropertyValue::BackgroundImage(Arc::from([
            BackgroundImage::Gradient(Arc::new(Gradient::Conic(ConicGradient {
                repeating: false,
                angle: Angle(0.0),
                position: CssPosition {
                    horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
                    vertical: CssPositionOffset::Start(Length::Percent(50.0)),
                },
                interpolation: srgb_shorter(),
                stops: Arc::new(vec![
                    AngularColorStop {
                        color: GradientStopColor::Resolved(RED),
                        position: None,
                        hint: None,
                    },
                    AngularColorStop {
                        color: GradientStopColor::Resolved(BLUE),
                        position: None,
                        hint: None,
                    },
                ]),
            })))
        ])))
    );
}

#[test]
fn background_image_parses_repeating_conic_gradient_sets_repeating_flag() {
    let g = expect_conic_gradient(parse(
        "repeating-conic-gradient(gold, #f06 20deg)",
        "background-image",
    ));
    assert!(g.repeating);
}

#[test]
fn background_image_parses_conic_gradient_from_angle_and_position() {
    let g = expect_conic_gradient(parse(
        "conic-gradient(from 45deg at 25% 40%, white, black)",
        "background-image",
    ));
    assert_eq!(g.angle, Angle(45.0));
    assert_eq!(
        g.position,
        CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(25.0)),
            vertical: CssPositionOffset::Start(Length::Percent(40.0)),
        }
    );
}

#[test]
fn background_image_parses_conic_gradient_stop_with_percentage_position() {
    let g = expect_conic_gradient(parse(
        "conic-gradient(#f06 0%, gold 100%)",
        "background-image",
    ));
    assert_eq!(g.stops[0].position, Some(AnglePercentage::Percent(0.0)));
}

#[test]
fn background_image_parses_conic_gradient_stop_with_angle_position() {
    let g = expect_conic_gradient(parse(
        "conic-gradient(#f06 0deg, gold 1turn)",
        "background-image",
    ));
    assert_eq!(
        g.stops[1].position,
        Some(AnglePercentage::Angle(Angle(360.0)))
    );
}

#[test]
fn background_image_parses_conic_gradient_explicit_color_interpolation_method() {
    let g = expect_conic_gradient(parse(
        "conic-gradient(in oklch, red, blue)",
        "background-image",
    ));
    assert_eq!(
        g.interpolation,
        GradientColorInterpolation {
            color_space: MixColorSpace::Oklch,
            hue_method: HueInterpolationMethod::Shorter,
            follows_current_color: false,
        }
    );
}

#[test]
fn background_image_rejects_bare_string_without_url_wrapper() {
    // `<image>` includes only `<url> | <gradient>`, not a bare `<string>`;
    // see the same section of the `parse_url_value` doc (a regression check
    // like `content_bare_string_is_still_literal_not_image`).
    assert_eq!(parse("\"foo.png\"", "background-image"), None);
}

#[test]
fn background_image_keeps_css_wide_keyword() {
    assert_css_wide_keywords_deferred("background-image");
}

#[test]
fn background_image_rejects_unknown_keyword() {
    assert_eq!(parse("foo", "background-image"), None);
}

#[test]
fn background_image_key_maps_to_background_image_property_key() {
    let v = PropertyValue::BackgroundImage(Arc::from([BackgroundImage::None]));
    assert_eq!(v.key(), PropertyKey::BackgroundImage);
}

// ── background-* comma-separated layer lists (CSS Backgrounds 3 §2.1) ──

#[test]
fn background_longhands_accept_comma_separated_layer_lists() {
    // Every per-layer longhand takes `<item>#`: one item per layer.
    let cases: &[(&str, &str)] = &[
        ("background-repeat", "repeat, no-repeat"),
        ("background-attachment", "scroll, fixed"),
        ("background-clip", "border-box, padding-box"),
        ("background-origin", "padding-box, content-box"),
        ("background-size", "cover, contain"),
        ("background-position", "left top, right bottom"),
        ("background-image", "url(a.png), url(b.png)"),
        ("background-blend-mode", "multiply, normal"),
    ];
    for (name, source) in cases {
        let len = match parse_entire(source, name) {
            Some(PropertyValue::BackgroundRepeat(list)) => list.len(),
            Some(PropertyValue::BackgroundAttachment(list)) => list.len(),
            Some(PropertyValue::BackgroundClip(list) | PropertyValue::BackgroundOrigin(list)) => {
                list.len()
            }
            Some(PropertyValue::BackgroundSize(list)) => list.len(),
            Some(PropertyValue::BackgroundPosition(list)) => list.len(),
            Some(PropertyValue::BackgroundImage(list)) => list.len(),
            Some(PropertyValue::BackgroundBlendMode(list)) => list.len(),
            other => panic!("{name}: {source:?} parsed to {other:?}"),
        };
        assert_eq!(len, 2, "{name}: {source:?}");
    }
}

#[test]
fn background_longhands_reject_empty_and_invalid_list_items() {
    // An empty item, or one item that is invalid, drops the declaration.
    let cases: &[(&str, &str)] = &[
        ("background-repeat", "repeat,"),
        ("background-repeat", ", repeat"),
        ("background-attachment", "scroll,, fixed"),
        ("background-clip", "border-box, bogus"),
        ("background-size", "cover contain, auto"),
        ("background-position", "left top, middle"),
        ("background-image", "none, auto"),
        ("background-blend-mode", "auto"),
        ("background-blend-mode", "normal luminosity"),
        ("background-blend-mode", "multiply,"),
    ];
    for (name, source) in cases {
        assert_eq!(parse_entire(source, name), None, "{name}: {source:?}");
    }
}

#[test]
fn background_image_lists_mix_none_urls_and_gradients() {
    for (source, kinds) in [
        ("none, url(b.png)", ["none", "url"]),
        ("url(a.png), none", ["url", "none"]),
        ("none, none", ["none", "none"]),
        (
            "linear-gradient(red, blue), url(b.png)",
            ["gradient", "url"],
        ),
        (
            "url(a.png), linear-gradient(red, blue)",
            ["url", "gradient"],
        ),
    ] {
        let Some(PropertyValue::BackgroundImage(images)) = parse_entire(source, "background-image")
        else {
            panic!("background-image: {source:?} should parse");
        };
        let got: Vec<&str> = images
            .iter()
            .map(|image| match image {
                BackgroundImage::None => "none",
                BackgroundImage::Url(_) => "url",
                _ => "gradient",
            })
            .collect();
        assert_eq!(got, kinds, "{source:?}");
    }
}

#[test]
fn background_clip_accepts_border_area_and_text_in_either_order() {
    let clip = |source| match parse_entire(source, "background-clip") {
        Some(PropertyValue::BackgroundClip(list)) => Some(list.to_vec()),
        _ => None,
    };
    assert_eq!(clip("border-area"), Some(vec![VisualBox::BorderArea]));
    assert_eq!(clip("text"), Some(vec![VisualBox::Text]));
    assert_eq!(
        clip("border-area text"),
        Some(vec![VisualBox::BorderAreaText])
    );
    assert_eq!(
        clip("TEXT border-area"),
        Some(vec![VisualBox::BorderAreaText])
    );
    assert_eq!(
        clip("border-area text, content-box"),
        Some(vec![VisualBox::BorderAreaText, VisualBox::ContentBox])
    );
    assert_eq!(clip("text text"), None);
    assert_eq!(clip("border-area border-area"), None);
    assert_eq!(clip("border-box text"), None);
}

#[test]
fn background_origin_rejects_clip_only_keywords() {
    for source in [
        "border-area",
        "text",
        "border-area text",
        "border-box, text",
    ] {
        assert_eq!(
            parse_entire(source, "background-origin"),
            None,
            "background-origin: {source:?}"
        );
    }
}

// ── `background` shorthand (CSS Backgrounds and Borders 3 §2.10) ──

fn expect_background(value: Option<PropertyValue>) -> BackgroundShorthand {
    match value {
        Some(PropertyValue::Background(shorthand)) => *shorthand,
        // cov:ignore: this branch only executes when a caller's
        // `parse(..., "background")` unexpectedly fails to parse or
        // parses to the wrong variant; every call site in this test
        // module passes valid `background` shorthand input, so the
        // panic never fires while the tests pass.
        other => panic!("expected PropertyValue::Background, got {other:?}"),
    }
}

/// Spec §2.10 verbatim first worked example: "In the first rule …, only
/// a value for background-color has been given and the other individual
/// properties are set to their initial values." — `body { background:
/// red }` is spec-equivalent to setting all 8 longhands, 7 of them to
/// their initial value.
#[test]
fn background_shorthand_color_only_fills_the_other_7_with_initial_values() {
    let got = expect_background(parse("red", "background"));
    assert_eq!(
        got,
        BackgroundShorthand {
            color_expression: None,
            color: CssColor {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            },
            layers: Box::new([BackgroundLayerSpec {
                image: BackgroundImage::None,
                repeat: BackgroundRepeat {
                    x: BackgroundRepeatKeyword::Repeat,
                    y: BackgroundRepeatKeyword::Repeat,
                },
                attachment: BackgroundAttachment::Scroll,
                position: CssPosition {
                    horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
                    vertical: CssPositionOffset::Start(Length::Percent(0.0)),
                },
                size: BackgroundSize::Explicit {
                    width: LengthOrAuto::Auto,
                    height: LengthOrAuto::Auto,
                },
                // 0 `<visual-box>` occurrence: the 2 longhands fall back to
                // their own (different) initial values, not to each other.
                clip: VisualBox::BorderBox,
                origin: VisualBox::PaddingBox,
            }]),
        }
    );
}

/// Spec §2.10 verbatim second worked example: `p { background:
/// url("chess.png") 40% / 10em gray round fixed border-box; }` is
/// spec-equivalent to `background-color: gray; background-position: 40%
/// 50%; background-size: 10em auto; background-repeat: round;
/// background-clip: border-box; background-origin: border-box;
/// background-attachment: fixed; background-image: url(chess.png)`.
/// Single `<visual-box>` occurrence (`border-box`) sets **both**
/// origin and clip to it.
#[test]
fn background_shorthand_spec_example_url_position_size_color_repeat_attachment_box() {
    let got = expect_background(parse(
        "url(\"chess.png\") 40% / 10em gray round fixed border-box",
        "background",
    ));
    assert_eq!(
        got.layers[0].image,
        BackgroundImage::Url("chess.png".into())
    );
    assert_eq!(
        got.layers[0].position,
        CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(40.0)),
            vertical: CssPositionOffset::Start(Length::Percent(50.0)),
        }
    );
    assert_eq!(
        got.layers[0].size,
        BackgroundSize::Explicit {
            width: LengthOrAuto::Length(Length::Em(10.0)),
            height: LengthOrAuto::Auto,
        }
    );
    assert_eq!(
        got.color,
        CssColor {
            r: 128,
            g: 128,
            b: 128,
            a: 255
        }
    );
    assert_eq!(
        got.layers[0].repeat,
        BackgroundRepeat {
            x: BackgroundRepeatKeyword::Round,
            y: BackgroundRepeatKeyword::Round,
        }
    );
    assert_eq!(got.layers[0].attachment, BackgroundAttachment::Fixed);
    assert_eq!(got.layers[0].clip, VisualBox::BorderBox);
    assert_eq!(got.layers[0].origin, VisualBox::BorderBox);
}

/// Spec §2.10 verbatim third worked example: `div { background:
/// padding-box url(paper.jpg) white center }` is spec-equivalent to
/// `background-color: white; background-image: url(paper.jpg);
/// background-repeat: repeat; background-attachment: scroll;
/// background-position: center; background-clip: padding-box;
/// background-origin: padding-box; background-size: auto auto`. Also
/// exercises `||` reordering: the `<visual-box>` component appears
/// *before* the image/color components in this example.
#[test]
fn background_shorthand_spec_example_box_before_image_and_color() {
    let got = expect_background(parse(
        "padding-box url(paper.jpg) white center",
        "background",
    ));
    assert_eq!(got.layers[0].clip, VisualBox::PaddingBox);
    assert_eq!(got.layers[0].origin, VisualBox::PaddingBox);
    assert_eq!(
        got.layers[0].image,
        BackgroundImage::Url("paper.jpg".into())
    );
    assert_eq!(
        got.color,
        CssColor {
            r: 255,
            g: 255,
            b: 255,
            a: 255
        }
    );
    assert_eq!(
        got.layers[0].position,
        CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
            vertical: CssPositionOffset::Start(Length::Percent(50.0)),
        }
    );
    assert_eq!(
        got.layers[0].repeat,
        BackgroundRepeat {
            x: BackgroundRepeatKeyword::Repeat,
            y: BackgroundRepeatKeyword::Repeat,
        }
    );
    assert_eq!(got.layers[0].attachment, BackgroundAttachment::Scroll);
    assert_eq!(
        got.layers[0].size,
        BackgroundSize::Explicit {
            width: LengthOrAuto::Auto,
            height: LengthOrAuto::Auto,
        }
    );
}

/// Spec §2.10's 2nd worked example (`E { background: #CCC
/// url("metal.jpg") top left / 100% auto no-repeat}`), single-layer
/// portion only — this crate does not accept the spec's other example
/// (`background: url(a.png) top left no-repeat, …`, comma-separated
/// multi-layer, see `background_shorthand_rejects_comma_separated_multi_layer`
/// below). `top left` (keyword reordering, only reachable via
/// `parse_bg_position`'s `&&` branch — CSS Position 3 §2's
/// non-reordering 2-value form rejects `top` in the horizontal slot)
/// immediately followed by `/ 100% auto` exercises the atomic
/// position+size `||` component with a non-trivial position.
#[test]
fn background_shorthand_reordered_position_before_slash_size() {
    let got = expect_background(parse(
        "#CCC url(\"metal.jpg\") top left / 100% auto no-repeat",
        "background",
    ));
    assert_eq!(
        got.color,
        CssColor {
            r: 204,
            g: 204,
            b: 204,
            a: 255
        }
    );
    assert_eq!(
        got.layers[0].image,
        BackgroundImage::Url("metal.jpg".into())
    );
    assert_eq!(
        got.layers[0].position,
        CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
            vertical: CssPositionOffset::Start(Length::Percent(0.0)),
        }
    );
    assert_eq!(
        got.layers[0].size,
        BackgroundSize::Explicit {
            width: LengthOrAuto::Length(Length::Percent(100.0)),
            height: LengthOrAuto::Auto,
        }
    );
    assert_eq!(
        got.layers[0].repeat,
        BackgroundRepeat {
            x: BackgroundRepeatKeyword::NoRepeat,
            y: BackgroundRepeatKeyword::NoRepeat,
        }
    );
}

/// 2 distinct `<visual-box>` occurrences: first sets `background-origin`,
/// second sets `background-clip` (spec §2.10 verbatim, [`BackgroundShorthand`]
/// doc). Neither of the spec's own worked examples exercises 2
/// *different* values (its only 2-occurrence-adjacent example still
/// repeats the same keyword), so this is a crate-authored regression check
/// for the origin-then-clip assignment order specifically.
#[test]
fn background_shorthand_two_distinct_visual_boxes_assign_origin_then_clip() {
    let got = expect_background(parse("content-box border-box", "background"));
    assert_eq!(got.layers[0].origin, VisualBox::ContentBox);
    assert_eq!(got.layers[0].clip, VisualBox::BorderBox);
}

/// `<bg-position>`'s 3-4 value edge-offset form (`CssPosition` doc's
/// `parse_bg_position` — branch3) immediately followed by another `||`
/// component. Unlike the longhand `background-position` parse path
/// (where leftover tokens always mean rejection via `expect_exhausted`),
/// the shorthand loop hands leftover tokens to the *next* component —
/// this pins that `bottom 10px right 20px` stops exactly at its own 4
/// tokens and does not swallow `no-repeat`.
#[test]
fn background_shorthand_edge_offset_position_stops_before_next_component() {
    let got = expect_background(parse("bottom 10px right 20px no-repeat", "background"));
    assert_eq!(
        got.layers[0].position,
        CssPosition {
            horizontal: CssPositionOffset::End(Length::Px(20.0)),
            vertical: CssPositionOffset::End(Length::Px(10.0)),
        }
    );
    assert_eq!(
        got.layers[0].repeat,
        BackgroundRepeat {
            x: BackgroundRepeatKeyword::NoRepeat,
            y: BackgroundRepeatKeyword::NoRepeat,
        }
    );
}

/// spec `||` grammar: "one or more of them must occur" — 0 component is
/// invalid.
#[test]
fn background_shorthand_rejects_empty_value() {
    assert_eq!(parse("", "background"), None);
}

/// An unrecognized ident matches no component's grammar at all (not
/// `none`/`url()`/gradient, not a `<repeat-style>`/`<attachment>`/
/// `<visual-box>` keyword, not a `<position>` keyword, not a named
/// color) — same "0 component" rejection as the empty-value case above.
#[test]
fn background_shorthand_rejects_unknown_keyword() {
    assert_eq!(parse("bogus", "background"), None);
}

/// spec §2.10's `<bg-layer>#? , <final-bg-layer>` grammar: comma-separated
/// layers (the spec's own 4th example, `background: url(a.png) top left
/// no-repeat, url(b.png) center / 100% 100% no-repeat, url(c.png) white`).
#[test]
fn background_shorthand_parses_comma_separated_layers() {
    let got = expect_background(parse_entire(
        "url(a.png) top left no-repeat, url(b.png) center / 100% 100% no-repeat, url(c.png) white",
        "background",
    ));
    assert_eq!(got.layers.len(), 3);
    assert_eq!(got.layers[0].image, BackgroundImage::Url("a.png".into()));
    assert_eq!(got.layers[1].image, BackgroundImage::Url("b.png".into()));
    assert_eq!(got.layers[2].image, BackgroundImage::Url("c.png".into()));
    assert_eq!(
        got.layers[1].size,
        BackgroundSize::Explicit {
            width: LengthOrAuto::Length(Length::Percent(100.0)),
            height: LengthOrAuto::Length(Length::Percent(100.0)),
        }
    );
    // Omitted components take the initial value per layer.
    assert_eq!(got.layers[2].repeat, BackgroundLayerSpec::initial().repeat);
    assert_eq!(
        got.color,
        CssColor {
            r: 255,
            g: 255,
            b: 255,
            a: 255
        }
    );
}

/// "A color is permitted in `<final-bg-layer>`, but not in `<bg-layer>`."
#[test]
fn background_shorthand_rejects_a_color_outside_the_final_layer() {
    assert_eq!(parse_entire("red, url(a.png)", "background"), None);
    assert_eq!(parse_entire("red, green", "background"), None);
    assert!(parse_entire("url(a.png), red", "background").is_some());
    assert_eq!(parse_entire("url(a.png),", "background"), None);
    assert_eq!(parse_entire(", url(a.png)", "background"), None);
}

/// CSS Backgrounds 4 §2.10: `border-area` (alone or with `text`) sets the
/// clip and makes the origin `border-box`.
#[test]
fn background_shorthand_border_area_sets_border_box_origin() {
    let boxes = |source| {
        let got = expect_background(parse_entire(source, "background"));
        (got.layers[0].origin, got.layers[0].clip)
    };
    assert_eq!(
        boxes("border-area"),
        (VisualBox::BorderBox, VisualBox::BorderArea)
    );
    assert_eq!(
        boxes("border-area text"),
        (VisualBox::BorderBox, VisualBox::BorderAreaText)
    );
    assert_eq!(boxes("text"), (VisualBox::BorderBox, VisualBox::Text));
    assert_eq!(
        boxes("url(a.png) text"),
        (VisualBox::BorderBox, VisualBox::Text)
    );
    assert_eq!(
        boxes("content-box border-area"),
        (VisualBox::ContentBox, VisualBox::BorderArea)
    );
    assert_eq!(
        boxes("border-box content-box"),
        (VisualBox::BorderBox, VisualBox::ContentBox)
    );
    assert!(parse_entire("border-area text", "background").is_some());
    assert_eq!(
        parse_entire("text border-area url(a.png) text", "background"),
        None
    );
}

/// `||` semantics: each component at most once. A 2nd `<repeat-style>`
/// token has nowhere to go (the `repeat` slot is already filled by the
/// first `repeat`, and `repeat-x` matches no other slot) — leftover,
/// declaration dropped.
#[test]
fn background_shorthand_rejects_repeated_repeat_style_component() {
    assert_eq!(parse_entire("repeat repeat-x", "background"), None);
}

/// `<visual-box>` may occur at most **twice** (spec §2.10 verbatim, "If
/// two values are present…" — never 3). A 3rd occurrence is leftover.
#[test]
fn background_shorthand_rejects_a_third_visual_box_occurrence() {
    assert_eq!(
        parse_entire("border-box padding-box content-box", "background"),
        None
    );
}

/// A `/` component followed by an unparseable `<bg-size>` does not
/// silently drop just the size — `parse_background_position_and_size`'s
/// inner `try_parse` rewinds the whole `/ <bg-size>` attempt (position
/// succeeds alone, size stays absent), leaving `/ bogus` as leftover
/// that matches no other `||` component, so the whole declaration is
/// dropped rather than falling back to the shorthand's `auto auto` size
/// fill.
#[test]
fn background_shorthand_rejects_slash_with_invalid_size() {
    assert_eq!(parse_entire("center / bogus", "background"), None);
}

#[test]
fn background_shorthand_rejects_size_without_a_preceding_position() {
    // The `<bg-position> [ / <bg-size> ]?` slot is atomic — `<bg-size>`
    // is a "then"-clause of a leading `<bg-position>`, never a
    // standalone `||` component on its own (`parse_background_shorthand`
    // doc's grammar section). `/ 100% auto` has no position to attach
    // to, so the leading `/` matches no slot at all and is dropped as
    // leftover, same as `center / bogus` above but exercising the
    // "no position present" edge rather than "position present, size
    // invalid".
    assert_eq!(parse_entire("/ 100% auto", "background"), None);
}

#[test]
fn background_shorthand_key_maps_to_background_property_key() {
    let v = PropertyValue::Background(Box::new(BackgroundShorthand {
        color_expression: None,
        color: CssColor::TRANSPARENT,
        layers: Box::new([BackgroundLayerSpec {
            image: BackgroundImage::None,
            repeat: BackgroundRepeat {
                x: BackgroundRepeatKeyword::Repeat,
                y: BackgroundRepeatKeyword::Repeat,
            },
            attachment: BackgroundAttachment::Scroll,
            position: CssPosition {
                horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
                vertical: CssPositionOffset::Start(Length::Percent(0.0)),
            },
            size: BackgroundSize::Explicit {
                width: LengthOrAuto::Auto,
                height: LengthOrAuto::Auto,
            },
            clip: VisualBox::BorderBox,
            origin: VisualBox::PaddingBox,
        }]),
    }));
    assert_eq!(v.key(), PropertyKey::Background);
}

// ── object-fit (CSS Images Module Level 3 §5.1) ──

#[test]
fn object_fit_parse_all_five_keywords() {
    assert_eq!(
        parse("fill", "object-fit"),
        Some(PropertyValue::ObjectFit(ObjectFit::Fill))
    );
    assert_eq!(
        parse("contain", "object-fit"),
        Some(PropertyValue::ObjectFit(ObjectFit::Contain))
    );
    assert_eq!(
        parse("cover", "object-fit"),
        Some(PropertyValue::ObjectFit(ObjectFit::Cover))
    );
    assert_eq!(
        parse("none", "object-fit"),
        Some(PropertyValue::ObjectFit(ObjectFit::None))
    );
    assert_eq!(
        parse("scale-down", "object-fit"),
        Some(PropertyValue::ObjectFit(ObjectFit::ScaleDown))
    );
}

#[test]
fn object_fit_is_case_insensitive() {
    assert_eq!(
        parse("SCALE-DOWN", "object-fit"),
        Some(PropertyValue::ObjectFit(ObjectFit::ScaleDown))
    );
}

#[test]
fn object_fit_retains_css_wide_keywords_for_defaulting() {
    assert_css_wide_keywords_deferred("object-fit");
}

#[test]
fn object_fit_rejects_unknown_keyword() {
    assert_eq!(parse("stretch", "object-fit"), None);
    assert_eq!(parse("16px", "object-fit"), None);
}

#[test]
fn object_fit_key_maps_to_object_fit_property_key() {
    let v = PropertyValue::ObjectFit(ObjectFit::Fill);
    assert_eq!(v.key(), PropertyKey::ObjectFit);
}

// ── object-position (CSS Images Module Level 3 §5.2) ──
//
// `object-position` uses `parse_position_strict`, not
// `parse_bg_position` (`CssPosition` doc's Grammar section) — its Value
// is plain `<position>` (CSS Values 4 §8.3), not `<bg-position>`
// (`<bg-position>` is `background-position`'s own extension, CSS
// Backgrounds 3 §2.6). The `background_position_*` tests above check
// `<bg-position>` coverage (they exercise `parse_bg_position`, which
// *does* accept the 3-value edge-offset form `<bg-position>` adds on top
// of `<position>`) — that is NOT full `<position>` coverage, since the
// 3-value form is exactly what plain `<position>` disallows. These tests
// confirm both: the `object-position` name wires into
// `parse_position_strict` and into its own distinct
// `PropertyValue`/`PropertyKey` (`object_position_parse_reuses_position_grammar`),
// and that the 3-value form specific to `<bg-position>` is rejected
// (`object_position_rejects_bg_position_only_3_value_edge_offset_forms`).

#[test]
fn object_position_parse_reuses_position_grammar() {
    // 1st alternative, bare keyword pair.
    assert_eq!(
        parse("top", "object-position"),
        Some(PropertyValue::ObjectPosition(CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
            vertical: CssPositionOffset::Start(Length::Percent(0.0)),
        }))
    );
    // 3rd alternative (`&&`, either order) — `top left` and `left top`
    // both parse.
    let expected = PropertyValue::ObjectPosition(CssPosition {
        horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
        vertical: CssPositionOffset::Start(Length::Percent(0.0)),
    });
    assert_eq!(parse("left top", "object-position"), Some(expected.clone()));
    assert_eq!(parse("top left", "object-position"), Some(expected));
    // 2nd alternative, bare `<length-percentage>` pair.
    assert_eq!(
        parse("10px 20%", "object-position"),
        Some(PropertyValue::ObjectPosition(CssPosition {
            horizontal: CssPositionOffset::Start(Length::Px(10.0)),
            vertical: CssPositionOffset::Start(Length::Percent(20.0)),
        }))
    );
    // 4-value edge-offset form — both axes carry an offset, so this is
    // valid for plain `<position>` too (`<position-four>`,
    // `parse_position_branch3_strict` doc's "Why" section), unlike the
    // 3-value forms `object_position_rejects_bg_position_only_3_value_edge_offset_forms`
    // pins as rejected. Both this and the next case start with a
    // vertical edge (`bottom`/`top`), so they exercise the
    // vertical-exclusive-first branch of `parse_position_branch3_strict`;
    // the horizontal-exclusive-first branch (symmetric offset case with
    // `h_offset == v_offset == true` accepted via horizontal-edge
    // priority) is pinned separately below.
    assert_eq!(
        parse("bottom 10px right 20px", "object-position"),
        Some(PropertyValue::ObjectPosition(CssPosition {
            horizontal: CssPositionOffset::End(Length::Px(20.0)),
            vertical: CssPositionOffset::End(Length::Px(10.0)),
        }))
    );
    // Same 4-value form with the other vertical edge — also
    // vertical-exclusive-first, not a distinct branch from the case
    // above (both start with `bottom`/`top`; `&&` allows either order
    // but both orders here are still vertical-first).
    assert_eq!(
        parse("top 10px left 20px", "object-position"),
        Some(PropertyValue::ObjectPosition(CssPosition {
            horizontal: CssPositionOffset::Start(Length::Px(20.0)),
            vertical: CssPositionOffset::Start(Length::Px(10.0)),
        }))
    );
    // Horizontal-edge-first 4-value form — exercises the
    // horizontal-exclusive-first branch of `parse_position_branch3_strict`
    // (the symmetric `h_offset == v_offset == true` accept path where
    // horizontal edge wins). Distinct from the two vertical-first cases
    // above.
    assert_eq!(
        parse("right 20px bottom 10px", "object-position"),
        Some(PropertyValue::ObjectPosition(CssPosition {
            horizontal: CssPositionOffset::End(Length::Px(20.0)),
            vertical: CssPositionOffset::End(Length::Px(10.0)),
        }))
    );
    // Ambiguous `center` leading, paired with a bare (offset-less)
    // vertical keyword — exercises `parse_position_branch3_strict`'s
    // ambiguous-`center` branch success arm (`center` and the other
    // axis both carry no offset, so it's symmetric and accepted).
    assert_eq!(
        parse("center bottom", "object-position"),
        Some(PropertyValue::ObjectPosition(CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
            vertical: CssPositionOffset::Start(Length::Percent(100.0)),
        }))
    );
    // Ambiguous `center` leading, paired with a bare (offset-less)
    // horizontal keyword — `parse_position_vertical_edge` fails on
    // `left` (not `top`/`bottom`), falling to the horizontal-edge-
    // after-center check; symmetric (both sides offset-less) so
    // accepted. Distinct code path from `center bottom` above (which
    // never reaches the horizontal-edge-after-center check at all) and
    // from `center right 10px`
    // (`object_position_rejects_bg_position_only_3_value_edge_offset_forms`,
    // which takes the same path but with an offset present).
    assert_eq!(
        parse("center left", "object-position"),
        Some(PropertyValue::ObjectPosition(CssPosition {
            horizontal: CssPositionOffset::Start(Length::Percent(0.0)),
            vertical: CssPositionOffset::Start(Length::Percent(50.0)),
        }))
    );
}

/// `<bg-position>` (CSS Backgrounds 3 §2.6) extends plain `<position>`
/// (CSS Values 4 §8.3) with a 3-value edge-offset form — offset
/// authored on exactly one of the two edge-keyword groups, the other
/// axis a bare keyword/`center`. That spec explicitly calls this out:
/// "For 3-value productions (which are not valid in `<position>`)".
/// `object-position`'s Value is `<position>`, not `<bg-position>`
/// (CSS Images 3 §5.2), so this asymmetric form must be rejected —
/// `parse_position_branch3_strict` doc's "Why" section. All 5 inputs
/// here have offset on exactly one axis; contrast with
/// `object_position_parse_reuses_position_grammar`'s
/// `bottom 10px right 20px` (offset on both axes, still valid).
///
/// Uses `parse_entire`, not the bare `parse` helper: once
/// `parse_position_branch3_strict` rejects the asymmetric 3rd
/// alternative, `parse_position_strict`'s fallback to the 2nd/1st
/// alternative (shared with `parse_bg_position`, `CssPosition` doc's
/// Grammar section) greedily matches a *prefix* of these 3-token inputs
/// (e.g. `right 10px center` → 2nd alternative consumes `right 10px`,
/// leaving `center` over) — same "prefix match, caller enforces full
/// consumption" contract every multi-token value in this crate relies on
/// (`rule::DeclParser`'s `expect_exhausted`, mirrored here by
/// `parse_entirely`). The bare `parse` helper does not enforce that, so
/// it would see the prefix's `Some(..)` and miss the leftover.
#[test]
fn object_position_rejects_bg_position_only_3_value_edge_offset_forms() {
    for source in [
        "right 10px center",
        "right 10px top",
        "bottom 10px right",
        "left 5% center",
        "center bottom 10px",
        // Ambiguous `center` leading, followed by an offset-bearing
        // horizontal edge (`parse_position_vertical_edge` fails on
        // `right`/`left`, falling to the horizontal-edge-after-center
        // check) — same asymmetric shape, distinct code path from
        // `center bottom 10px` above (which hits the vertical-edge-
        // after-center check instead).
        "center right 10px",
    ] {
        assert_eq!(parse_entire(source, "object-position"), None, "{source}");
    }
}

#[test]
fn object_position_retains_css_wide_keywords_for_defaulting() {
    assert_css_wide_keywords_deferred("object-position");
}

#[test]
fn object_position_key_maps_to_object_position_property_key() {
    let v = PropertyValue::ObjectPosition(CssPosition {
        horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
        vertical: CssPositionOffset::Start(Length::Percent(50.0)),
    });
    assert_eq!(v.key(), PropertyKey::ObjectPosition);
}

// ── opacity (CSS Color 4 §3.3) ──────────────────────────────────────

#[test]
fn opacity_parse_number() {
    assert_eq!(parse("0.5", "opacity"), Some(PropertyValue::Opacity(0.5)));
    assert_eq!(parse("1", "opacity"), Some(PropertyValue::Opacity(1.0)));
    assert_eq!(parse("0", "opacity"), Some(PropertyValue::Opacity(0.0)));
}

#[test]
fn opacity_parse_percentage() {
    assert_eq!(parse("50%", "opacity"), Some(PropertyValue::Opacity(0.5)));
    assert_eq!(parse("100%", "opacity"), Some(PropertyValue::Opacity(1.0)));
    assert_eq!(parse("0%", "opacity"), Some(PropertyValue::Opacity(0.0)));
}

#[test]
fn opacity_out_of_range_values_are_preserved_unclamped_at_parse_time() {
    // CSS Color 4 §3.3: "Opacity values outside the range `[0, 1]` are not
    // invalid, and are preserved in specified values, but are clamped to
    // the range `[0, 1]` in computed values." — the parser (specified
    // layer) must NOT clamp; that is `SpecifiedValues::absolutize_with`'s
    // job (phase 3), pinned separately in `specified.rs`/`cascade.rs`.
    assert_eq!(parse("2", "opacity"), Some(PropertyValue::Opacity(2.0)));
    assert_eq!(parse("-0.5", "opacity"), Some(PropertyValue::Opacity(-0.5)));
    assert_eq!(parse("150%", "opacity"), Some(PropertyValue::Opacity(1.5)));
}

#[test]
fn opacity_zero_mantissa_huge_exponent_resolves_to_zero_but_preserves_infinity() {
    // `0 * 10^999` collapses to `0.0 * f32::INFINITY` = NaN internally
    // during cssparser's tokenizer computation (module doc's
    // "Numeric-token NaN stabilization" section), but
    // `expect_number_stable`/`expect_percentage_stable` (which
    // `parse_opacity_value` acquires its value through) recover the
    // spec-correct `0.0` before `parse_opacity_value`'s `!is_nan()`
    // guard ever runs — so `opacity: 0e999` parses successfully to
    // `PropertyValue::Opacity(0.0)`, not `None` (this is the
    // most-visible regression case the fix targets: without it, this
    // declaration used to be dropped and fall back to the initial
    // `1.0`, making a fully-transparent `0e999` render fully opaque).
    assert_eq!(parse("0e999", "opacity"), Some(PropertyValue::Opacity(0.0)));
    assert_eq!(
        parse("0e999%", "opacity"),
        Some(PropertyValue::Opacity(0.0))
    );

    // `+Inf`/`-Inf` are a *different* hazard class — a spec-valid
    // `<number>` overflow (not a NaN collapse) that the phase-3 clamp
    // handles correctly (`f32::clamp` maps either to `1.0`/`0.0`), so
    // the parser must NOT reject them here — doing so would drop the
    // whole declaration and wrongly fall back to the initial `1.0`
    // instead of clamping to `0.0` for a huge negative literal (this
    // was a regression in an earlier iteration of this guard, which
    // used `is_finite()` and rejected these too).
    assert_eq!(
        parse("1e40", "opacity"),
        Some(PropertyValue::Opacity(f32::INFINITY))
    );
    assert_eq!(
        parse("-1e40", "opacity"),
        Some(PropertyValue::Opacity(f32::NEG_INFINITY))
    );

    // Percentage branch: cssparser 0.37.0 tokenizes `<percentage>` by
    // parsing the numeric part as `f64` then dividing by `100.0` *in
    // `f64`* before casting to `f32`, so `1e40%` becomes `1e38` as
    // `f32` (finite — `1e40 / 100 = 1e38 < f32::MAX ≈ 3.4e38`) and does
    // NOT overflow to `Infinity`. The first exponent that does overflow
    // through this path is `1e41%` (`1e41 / 100 = 1e39 > f32::MAX` →
    // `Infinity`). Pin both signs to cover `!is_nan()` passthrough for
    // the percentage branch specifically (the existing `0e999%` case
    // only exercises the `NaN` rejection path, not this `Infinity`
    // passthrough).
    assert_eq!(
        parse("1e41%", "opacity"),
        Some(PropertyValue::Opacity(f32::INFINITY))
    );
    assert_eq!(
        parse("-1e41%", "opacity"),
        Some(PropertyValue::Opacity(f32::NEG_INFINITY))
    );
}

#[test]
fn opacity_rejects_non_number_percentage_tokens() {
    for source in ["auto", "none", "opaque"] {
        assert_eq!(parse(source, "opacity"), None, "{source}");
    }
}

#[test]
fn opacity_preserves_css_wide_defaulting_markers() {
    for keyword in ["inherit", "initial", "unset", "revert", "revert-layer"] {
        assert!(
            matches!(parse(keyword, "opacity"), Some(PropertyValue::Deferred(_))),
            "{keyword}"
        );
    }
}

#[test]
fn opacity_key_maps_to_opacity_property_key() {
    let v = PropertyValue::Opacity(0.5);
    assert_eq!(v.key(), PropertyKey::Opacity);
}

// ── box-decoration-break (CSS Fragmentation 3 §5.4) ─────────────────

#[test]
fn box_decoration_break_parse_keywords() {
    assert_eq!(
        parse("slice", "box-decoration-break"),
        Some(PropertyValue::BoxDecorationBreak(
            crate::property::BoxDecorationBreak::Slice
        ))
    );
    assert_eq!(
        parse("clone", "box-decoration-break"),
        Some(PropertyValue::BoxDecorationBreak(
            crate::property::BoxDecorationBreak::Clone
        ))
    );
    assert_eq!(parse("copy", "box-decoration-break"), None);
    assert_eq!(parse_entire("slice clone", "box-decoration-break"), None);
}

// ── isolation (CSS Compositing and Blending Level 1 §3.4.2) ─────────

#[test]
fn isolation_parse_keywords() {
    assert_eq!(
        parse("auto", "isolation"),
        Some(PropertyValue::Isolation(Isolation::Auto))
    );
    assert_eq!(
        parse("isolate", "isolation"),
        Some(PropertyValue::Isolation(Isolation::Isolate))
    );
}

#[test]
fn isolation_rejects_unknown_keyword() {
    for source in ["none", "isolated"] {
        assert_eq!(parse(source, "isolation"), None, "{source}");
    }
}

#[test]
fn isolation_rejects_trailing_garbage() {
    // `parse_isolation` itself only consumes one ident token — a second
    // keyword is leftover input the property parser doesn't reject on
    // its own (this crate's convention: the declaration-level
    // `expect_exhausted` check, exercised here via `parse_entire`,
    // drops the whole declaration instead — same shape as
    // `mix_blend_mode_rejects_trailing_garbage` below).
    assert_eq!(parse_entire("auto isolate", "isolation"), None);
}

#[test]
fn isolation_retains_css_wide_keywords_for_defaulting() {
    assert_css_wide_keywords_deferred("isolation");
}

#[test]
fn isolation_key_maps_to_isolation_property_key() {
    let v = PropertyValue::Isolation(Isolation::Isolate);
    assert_eq!(v.key(), PropertyKey::Isolation);
}

// ── transform-box (CSS Transforms 1 §6) ─────────────────────────────

#[test]
fn transform_box_parses_every_keyword() {
    for (source, value) in [
        ("content-box", TransformBox::ContentBox),
        ("border-box", TransformBox::BorderBox),
        ("FILL-BOX", TransformBox::FillBox),
        ("stroke-box", TransformBox::StrokeBox),
        ("view-box", TransformBox::ViewBox),
    ] {
        let parsed = parse_entire(source, "transform-box");
        assert_eq!(parsed, Some(PropertyValue::TransformBox(value)), "{source}");
        let parsed = parsed.unwrap();
        assert_eq!(parsed.key(), PropertyKey::TransformBox);
        assert_eq!(
            serialize_value(&parsed).as_deref(),
            Some(source.to_ascii_lowercase().as_str())
        );
    }
    assert_css_wide_keywords_deferred("transform-box");
}

#[test]
fn transform_box_rejects_other_boxes_and_extra_tokens() {
    for source in [
        "padding-box",
        "margin-box",
        "none",
        "1px",
        "fill-box view-box",
    ] {
        assert_eq!(parse_entire(source, "transform-box"), None, "{source}");
    }
}

#[test]
fn transform_box_maps_fill_box_to_the_content_box_of_a_css_box() {
    assert!(TransformBox::ContentBox.uses_content_box());
    assert!(TransformBox::FillBox.uses_content_box());
    for value in [
        TransformBox::BorderBox,
        TransformBox::StrokeBox,
        TransformBox::ViewBox,
    ] {
        assert!(!value.uses_content_box(), "{value:?}");
    }
}

// ── contain (CSS Containment 2 §2) ──────────────────────────────────

#[test]
fn contain_parses_single_keywords_and_combinations() {
    for (source, expected) in [
        ("none", Contain::NONE),
        ("strict", Contain::STRICT),
        ("content", Contain::CONTENT),
        ("layout", Contain::LAYOUT),
        ("PAINT", Contain::PAINT),
        ("paint layout", Contain::PAINT.union(Contain::LAYOUT)),
        (
            "inline-size style",
            Contain::INLINE_SIZE.union(Contain::STYLE),
        ),
        ("size layout style paint", Contain::STRICT),
    ] {
        assert_eq!(
            parse_entire(source, "contain"),
            Some(PropertyValue::Contain(expected)),
            "{source}"
        );
    }
}

#[test]
fn contain_rejects_invalid_combinations() {
    for source in [
        "",
        "none layout",
        "layout none",
        "strict paint",
        "layout layout",
        "size inline-size",
        "inline-size size",
        "auto",
        "layout, paint",
    ] {
        assert_eq!(parse_entire(source, "contain"), None, "{source}");
    }
}

#[test]
fn contain_turns_on_positioned_containment_with_layout_or_paint() {
    assert!(Contain::CONTENT.contains_positioned_descendants());
    assert!(Contain::PAINT.contains_positioned_descendants());
    assert!(
        !Contain::SIZE
            .union(Contain::STYLE)
            .contains_positioned_descendants()
    );
}

// ── will-change (CSS Will Change 1 §3) ──────────────────────────────

#[test]
fn will_change_reduces_features_to_containing_block_effects() {
    for (source, expected) in [
        ("auto", WillChange::AUTO),
        ("scroll-position, contents", WillChange::AUTO),
        ("opacity", WillChange::BACKDROP_ROOT),
        ("Clip-Path, mask-border", WillChange::BACKDROP_ROOT),
        ("position", WillChange::POSITION),
        ("Transform", WillChange::TRANSFORM),
        ("perspective", WillChange::TRANSFORM),
        ("backdrop-filter", WillChange::FILTER),
        ("contain", WillChange::CONTAIN),
        (
            "position, filter",
            WillChange::POSITION.union(WillChange::FILTER),
        ),
    ] {
        assert_eq!(
            parse_entire(source, "will-change"),
            Some(PropertyValue::WillChange(expected)),
            "{source}"
        );
    }
    let both = WillChange::POSITION.union(WillChange::CONTAIN);
    assert!(both.contains(WillChange::CONTAIN));
    assert!(!both.contains(WillChange::TRANSFORM));
}

#[test]
fn will_change_rejects_excluded_keywords_and_bad_lists() {
    for source in [
        "",
        "none",
        "all",
        "will-change",
        "auto, transform",
        "transform, auto",
        "transform, inherit",
        "default, transform",
        "transform,",
        "transform opacity",
        "1px",
    ] {
        assert_eq!(parse_entire(source, "will-change"), None, "{source}");
    }
}

// ── mix-blend-mode (CSS Compositing and Blending Level 1 §3.4.1) ────

#[test]
fn mix_blend_mode_parse_all_16_keywords() {
    let cases = [
        ("normal", MixBlendMode::Normal),
        ("multiply", MixBlendMode::Multiply),
        ("screen", MixBlendMode::Screen),
        ("overlay", MixBlendMode::Overlay),
        ("darken", MixBlendMode::Darken),
        ("lighten", MixBlendMode::Lighten),
        ("color-dodge", MixBlendMode::ColorDodge),
        ("color-burn", MixBlendMode::ColorBurn),
        ("hard-light", MixBlendMode::HardLight),
        ("soft-light", MixBlendMode::SoftLight),
        ("difference", MixBlendMode::Difference),
        ("exclusion", MixBlendMode::Exclusion),
        ("hue", MixBlendMode::Hue),
        ("saturation", MixBlendMode::Saturation),
        ("color", MixBlendMode::Color),
        ("luminosity", MixBlendMode::Luminosity),
    ];
    for (source, expected) in cases {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            parse(source, "mix-blend-mode"),
            Some(PropertyValue::MixBlendMode(expected)),
            "{source}"
        );
    }
}

#[test]
fn mix_blend_mode_rejects_unknown_keyword() {
    for source in ["hsl", "blend"] {
        assert_eq!(parse(source, "mix-blend-mode"), None, "{source}");
    }
}

#[test]
fn mix_blend_mode_rejects_trailing_garbage() {
    // Same shape as `isolation_rejects_trailing_garbage` — a second
    // keyword is leftover input for the declaration-level
    // `expect_exhausted` check to drop, not something
    // `parse_mix_blend_mode` itself rejects.
    assert_eq!(parse_entire("normal multiply", "mix-blend-mode"), None);
}

#[test]
fn mix_blend_mode_retains_css_wide_keywords_for_defaulting() {
    assert_css_wide_keywords_deferred("mix-blend-mode");
}

#[test]
fn mix_blend_mode_key_maps_to_mix_blend_mode_property_key() {
    let v = PropertyValue::MixBlendMode(MixBlendMode::Multiply);
    assert_eq!(v.key(), PropertyKey::MixBlendMode);
}

// ── mask-image (CSS Masking Level 1 §7.1) ────────────────────────────

#[test]
fn mask_image_parse_none() {
    assert_eq!(
        parse("none", "mask-image"),
        Some(PropertyValue::MaskImage(std::sync::Arc::from([
            MaskImage::None
        ])))
    );
}

#[test]
fn mask_image_parse_url_unquoted_form() {
    assert_eq!(
        parse("url(mask.svg#m)", "mask-image"),
        Some(PropertyValue::MaskImage(std::sync::Arc::from([
            MaskImage::Url("mask.svg#m".into())
        ])))
    );
}

#[test]
fn mask_image_parse_url_quoted_form() {
    assert_eq!(
        parse("url(\"mask.svg#m\")", "mask-image"),
        Some(PropertyValue::MaskImage(std::sync::Arc::from([
            MaskImage::Url("mask.svg#m".into())
        ])))
    );
}

#[test]
fn mask_image_parse_gradient_reuses_the_shared_gradient_parser() {
    // grammar-shape reuse check (`parse_mask_image` doc) — the gradient
    // internals themselves are already exhaustively covered by
    // `background-image`'s own gradient tests, so this only confirms
    // the `<gradient>` alternative is reachable through `mask-image`.
    assert!(matches!(
        parse("linear-gradient(red, blue)", "mask-image"),
        Some(PropertyValue::MaskImage(images))
            if matches!(&*images, [MaskImage::Gradient(gradient)] if matches!(**gradient, Gradient::Linear(_)))
    ));
}

#[test]
fn mask_image_is_case_insensitive() {
    assert_eq!(
        parse("NONE", "mask-image"),
        Some(PropertyValue::MaskImage(std::sync::Arc::from([
            MaskImage::None
        ])))
    );
}

#[test]
fn mask_image_retains_css_wide_keywords_for_defaulting() {
    assert_css_wide_keywords_deferred("mask-image");
}

#[test]
fn mask_image_key_maps_to_mask_image_property_key() {
    let v = PropertyValue::MaskImage(std::sync::Arc::from([MaskImage::None]));
    assert_eq!(v.key(), PropertyKey::MaskImage);
}

// ── clip-path (CSS Masking Level 1 §5.1) ─────────────────────────────

#[test]
fn clip_path_parse_none() {
    assert_eq!(
        parse("none", "clip-path"),
        Some(PropertyValue::ClipPath(ClipPath::None))
    );
}

#[test]
fn clip_path_parse_url() {
    assert_eq!(
        parse("url(#my-clip)", "clip-path"),
        Some(PropertyValue::ClipPath(ClipPath::Url(
            "#my-clip".to_string()
        )))
    );
}

#[test]
fn clip_path_parse_url_quoted_form() {
    assert_eq!(
        parse("url(\"#my-clip\")", "clip-path"),
        Some(PropertyValue::ClipPath(ClipPath::Url(
            "#my-clip".to_string()
        )))
    );
}

#[test]
fn clip_path_parse_all_7_geometry_box_keywords() {
    let cases = [
        ("border-box", GeometryBox::BorderBox),
        ("padding-box", GeometryBox::PaddingBox),
        ("content-box", GeometryBox::ContentBox),
        ("margin-box", GeometryBox::MarginBox),
        ("fill-box", GeometryBox::FillBox),
        ("stroke-box", GeometryBox::StrokeBox),
        ("view-box", GeometryBox::ViewBox),
    ];
    for (source, expected) in cases {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            parse(source, "clip-path"),
            Some(PropertyValue::ClipPath(ClipPath::GeometryBox(expected))),
            "{source}"
        );
    }
}

#[test]
fn clip_path_parses_basic_shapes() {
    // Basic shapes per CSS Shapes Module Level 1 §3.1 — spot check that
    // each of the 5 functions is accepted and lands as ClipPath::BasicShape.
    let cases = [
        "circle(50%)",
        "ellipse(50% 50%)",
        "inset(10px)",
        "polygon(0 0, 100% 0, 100% 100%)",
        "path('M0 0 L10 10')",
    ];
    for source in cases {
        let parsed = parse(source, "clip-path");
        assert!(
            matches!(
                parsed,
                Some(PropertyValue::ClipPath(ClipPath::BasicShape { .. }))
            ),
            "expected BasicShape for {source}, got {parsed:?}"
        );
    }
}

#[test]
fn clip_path_basic_shape_with_geometry_box() {
    // The basic-shape / geometry-box pair — either order.
    let a = parse("circle(50%) border-box", "clip-path");
    assert!(matches!(
        a,
        Some(PropertyValue::ClipPath(ClipPath::BasicShape {
            geometry_box: Some(GeometryBox::BorderBox),
            ..
        }))
    ));
    let b = parse("border-box circle(50%)", "clip-path");
    assert!(matches!(
        b,
        Some(PropertyValue::ClipPath(ClipPath::BasicShape {
            geometry_box: Some(GeometryBox::BorderBox),
            ..
        }))
    ));
    // Also check with padding-box + ellipse at center
    let c = parse("ellipse(50% 50% at center) padding-box", "clip-path");
    assert!(matches!(
        c,
        Some(PropertyValue::ClipPath(ClipPath::BasicShape {
            geometry_box: Some(GeometryBox::PaddingBox),
            ..
        }))
    ));
}

#[test]
fn clip_path_inset_round_and_polygon_fill_rule() {
    assert!(matches!(
        parse("inset(10px 20px round 5px)", "clip-path"),
        Some(PropertyValue::ClipPath(ClipPath::BasicShape { .. }))
    ));
    assert!(matches!(
        parse("polygon(evenodd, 0 0, 100% 0, 100% 100%)", "clip-path"),
        Some(PropertyValue::ClipPath(ClipPath::BasicShape { .. }))
    ));
    assert!(matches!(
        parse("path(evenodd, 'M0 0 L10 10 Z')", "clip-path"),
        Some(PropertyValue::ClipPath(ClipPath::BasicShape { .. }))
    ));
}

#[test]
fn clip_path_inset_vertical_radius_and_polygon_round() {
    for source in [
        "inset(10px round 5px / 8px)",
        "inset(10px round 5px 6px / 7px 8px 9px 10px)",
        "polygon(round 4px, 0 0, 100% 0, 100% 100%)",
        "polygon(evenodd, round 4px, 0 0, 100% 0, 100% 100%)",
    ] {
        assert!(
            matches!(
                parse(source, "clip-path"),
                Some(PropertyValue::ClipPath(ClipPath::BasicShape { .. }))
            ),
            "{source}"
        );
    }
    for source in [
        "inset(10px round 5px / -8px)",
        "polygon(round -4px, 0 0, 100% 0, 100% 100%)",
    ] {
        assert_eq!(parse(source, "clip-path"), None, "{source}");
    }
}

#[test]
fn clip_path_rect_and_xywh_keep_their_edges() {
    let shape = |source: &str| match parse(source, "clip-path") {
        Some(PropertyValue::ClipPath(ClipPath::BasicShape { shape, .. })) => Some(*shape),
        _ => None,
    };
    let Some(BasicShape::Rect(rect)) = shape("rect(10px auto 50% 2em round 4px)") else {
        panic!("rect() parses");
    };
    assert_eq!(
        (rect.top, rect.right, rect.bottom, rect.left),
        (
            Some(Length::Px(10.0)),
            None,
            Some(Length::Percent(50.0)),
            Some(Length::Em(2.0))
        )
    );
    assert!(rect.border_radius.is_some());
    let Some(BasicShape::Xywh(xywh)) = shape("xywh(0 1% 20px 30px)") else {
        panic!("xywh() parses");
    };
    assert_eq!(
        (xywh.x, xywh.y, xywh.width, xywh.height),
        (
            Length::Px(0.0),
            Length::Percent(1.0),
            Length::Px(20.0),
            Length::Px(30.0)
        )
    );
    assert_eq!(xywh.border_radius, None);
    // Each needs all four values, and the size of an `xywh()` cannot be
    // negative or `auto`.
    for source in [
        "rect(1px 2px 3px)",
        "rect(1px 2px 3px 4px 5px)",
        "rect(1px 2px 3px 4px round)",
        "xywh(1px 2px -3px 4px)",
        "xywh(1px 2px 3px auto)",
        "xywh(1px 2px 3px)",
    ] {
        assert_eq!(shape(source), None, "{source}");
    }
}

#[test]
fn clip_path_radii_take_the_corner_keywords() {
    let shape = |source: &str| match parse(source, "clip-path") {
        Some(PropertyValue::ClipPath(ClipPath::BasicShape { shape, .. })) => Some(*shape),
        _ => None,
    };
    let Some(BasicShape::Circle(circle)) = shape("circle(closest-corner)") else {
        panic!("circle() parses");
    };
    assert_eq!(circle.radius, Some(ShapeRadius::ClosestCorner));
    let Some(BasicShape::Ellipse(ellipse)) = shape("ellipse(farthest-corner closest-corner)")
    else {
        panic!("ellipse() parses");
    };
    assert_eq!(
        (ellipse.radius_x, ellipse.radius_y),
        (
            Some(ShapeRadius::FarthestCorner),
            Some(ShapeRadius::ClosestCorner)
        )
    );
    // An ellipse takes both radii or none.
    assert_eq!(shape("ellipse(closest-side)"), None);
    assert_eq!(shape("ellipse(3% at 100% 0%)"), None);
}

#[test]
fn clip_path_circle_ellipse_position_variants() {
    // circle with position, ellipse with at center, plain circle()
    for source in [
        "circle(at center)",
        "circle(closest-side at 10px 20%)",
        "ellipse(closest-side farthest-side at center)",
        "circle()",
        "ellipse()",
    ] {
        let parsed = parse(source, "clip-path");
        assert!(
            matches!(
                parsed,
                Some(PropertyValue::ClipPath(ClipPath::BasicShape { .. }))
            ),
            "{source}"
        );
    }
}

#[test]
fn clip_path_rejects_invalid_basic_shapes() {
    // Negative radius, empty inset, empty polygon should drop.
    for source in [
        "circle(-10px)",
        "inset()",
        "polygon()",
        "path()",
        "circle(50% 50% 50%)",
        "inset(10px unknown)",
    ] {
        assert_eq!(parse(source, "clip-path"), None, "{source}");
    }
}

#[test]
fn clip_path_is_case_insensitive() {
    assert_eq!(
        parse("NONE", "clip-path"),
        Some(PropertyValue::ClipPath(ClipPath::None))
    );
    assert_eq!(
        parse("BORDER-BOX", "clip-path"),
        Some(PropertyValue::ClipPath(ClipPath::GeometryBox(
            GeometryBox::BorderBox
        )))
    );
}

#[test]
fn clip_path_retains_css_wide_keywords_for_defaulting() {
    assert_css_wide_keywords_deferred("clip-path");
}

#[test]
fn clip_path_key_maps_to_clip_path_property_key() {
    let v = PropertyValue::ClipPath(ClipPath::None);
    assert_eq!(v.key(), PropertyKey::ClipPath);
}

// ── transform (CSS Transforms Level 1 §4/§9.1) ───────────────────────

fn expect_transform(value: Option<PropertyValue>) -> Vec<TransformFunction> {
    match value {
        Some(PropertyValue::Transform(v)) => (*v).clone(),
        // cov:ignore: this branch only executes when a caller's
        // `parse(...)` unexpectedly fails to produce a Transform value
        // — every call site below passes.
        other => panic!("expected a Transform PropertyValue, got {other:?}"),
    }
}

#[test]
fn transform_parse_none() {
    assert_eq!(
        parse("none", "transform"),
        Some(PropertyValue::Transform(empty_transform_list()))
    );
}

#[test]
fn transform_parse_matrix() {
    assert_eq!(
        expect_transform(parse("matrix(1, 2, 3, 4, 5, 6)", "transform")),
        vec![TransformFunction::Matrix([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])]
    );
}

#[test]
fn transform_matrix_requires_all_6_arguments() {
    for source in [
        "matrix()",
        "matrix(1, 2, 3, 4, 5)",
        "matrix(1, 2, 3, 4, 5, 6, 7)",
    ] {
        assert_eq!(parse(source, "transform"), None, "{source}");
    }
}

#[test]
fn transform_parse_translate_both_axes() {
    assert_eq!(
        expect_transform(parse("translate(10px, 20%)", "transform")),
        vec![TransformFunction::Translate(
            LengthPercentageOrCalc::Length(Length::Px(10.0)),
            LengthPercentageOrCalc::Length(Length::Percent(20.0))
        )]
    );
}

#[test]
fn transform_translate_single_argument_defaults_ty_to_0() {
    // CSS Transforms Level 1 §9.1: the omitted 2nd argument of
    // `translate()` defaults to `0` (`parse_translate_args` doc).
    assert_eq!(
        expect_transform(parse("translate(10px)", "transform")),
        vec![TransformFunction::Translate(
            LengthPercentageOrCalc::Length(Length::Px(10.0)),
            LengthPercentageOrCalc::Length(Length::Px(0.0))
        )]
    );
}

#[test]
fn transform_translate_keeps_a_mixed_calc() {
    let functions = expect_transform(super::box_model_tests::parse_grammar(
        "translate(calc(10% + 5px), calc(1em - 50%)) translateX(calc(100% - 2px))",
        "transform",
    ));
    assert_eq!(functions.len(), 2);
    let TransformFunction::Translate(tx, ty) = functions[0] else {
        panic!("translate, got {:?}", functions[0]);
    };
    assert_eq!(
        tx,
        LengthPercentageOrCalc::Calc(CalcLengthPercentage {
            percent: 10.0,
            px: 5.0
        })
    );
    assert!(matches!(ty, LengthPercentageOrCalc::RelativeCalc(_)));
    assert_eq!(
        functions[1],
        TransformFunction::TranslateX(LengthPercentageOrCalc::Calc(CalcLengthPercentage {
            percent: 100.0,
            px: -2.0
        }))
    );
}

#[test]
fn transform_translate_requires_at_least_1_argument() {
    assert_eq!(parse("translate()", "transform"), None);
}

#[test]
fn transform_parse_translate_x_and_y() {
    assert_eq!(
        expect_transform(parse("translateX(5px)", "transform")),
        vec![TransformFunction::TranslateX(
            LengthPercentageOrCalc::Length(Length::Px(5.0))
        )]
    );
    assert_eq!(
        expect_transform(parse("translateY(50%)", "transform")),
        vec![TransformFunction::TranslateY(
            LengthPercentageOrCalc::Length(Length::Percent(50.0))
        )]
    );
}

#[test]
fn transform_translate_x_and_y_require_exactly_1_argument() {
    for source in ["translateX()", "translateY()"] {
        assert_eq!(parse(source, "transform"), None, "{source}");
    }
}

#[test]
fn transform_parse_scale_both_arguments() {
    assert_eq!(
        expect_transform(parse("scale(2, 3)", "transform")),
        vec![TransformFunction::Scale(2.0, 3.0)]
    );
}

#[test]
fn transform_scale_single_argument_copies_sx_into_sy() {
    // CSS Transforms Level 1 §9.1: the omitted 2nd argument of
    // `scale()` copies the 1st, unlike `translate()`/`skew()`'s
    // "defaults to 0" (`parse_scale_args` doc).
    assert_eq!(
        expect_transform(parse("scale(2)", "transform")),
        vec![TransformFunction::Scale(2.0, 2.0)]
    );
}

#[test]
fn transform_scale_requires_at_least_1_argument() {
    assert_eq!(parse("scale()", "transform"), None);
}

#[test]
fn transform_parse_scale_x_and_y() {
    assert_eq!(
        expect_transform(parse("scaleX(2)", "transform")),
        vec![TransformFunction::ScaleX(2.0)]
    );
    assert_eq!(
        expect_transform(parse("scaleY(3)", "transform")),
        vec![TransformFunction::ScaleY(3.0)]
    );
}

#[test]
fn transform_parse_rotate() {
    assert_eq!(
        expect_transform(parse("rotate(45deg)", "transform")),
        vec![TransformFunction::Rotate(Angle(45.0))]
    );
}

#[test]
fn transform_rotate_accepts_unitless_zero() {
    // CSS Values 4 §7.1's `<zero>` legacy allowance — `rotate(0)`.
    assert_eq!(
        expect_transform(parse("rotate(0)", "transform")),
        vec![TransformFunction::Rotate(Angle(0.0))]
    );
}

#[test]
fn transform_rotate_rejects_unitless_nonzero() {
    assert_eq!(parse("rotate(45)", "transform"), None);
}

#[test]
fn transform_parse_skew_both_arguments() {
    assert_eq!(
        expect_transform(parse("skew(10deg, 20deg)", "transform")),
        vec![TransformFunction::Skew(Angle(10.0), Angle(20.0))]
    );
}

#[test]
fn transform_skew_single_argument_defaults_second_to_0deg() {
    // Same "defaults to 0" shape as `translate()`, unlike `scale()`'s
    // "copies the 1st" (`parse_skew_args` doc).
    assert_eq!(
        expect_transform(parse("skew(30deg)", "transform")),
        vec![TransformFunction::Skew(Angle(30.0), Angle(0.0))]
    );
}

#[test]
fn transform_parse_skew_x_and_y() {
    assert_eq!(
        expect_transform(parse("skewX(10deg)", "transform")),
        vec![TransformFunction::SkewX(Angle(10.0))]
    );
    assert_eq!(
        expect_transform(parse("skewY(20deg)", "transform")),
        vec![TransformFunction::SkewY(Angle(20.0))]
    );
}

#[test]
fn transform_parse_multiple_functions_space_separated() {
    assert_eq!(
        expect_transform(parse("rotate(45deg) scale(2)", "transform")),
        vec![
            TransformFunction::Rotate(Angle(45.0)),
            TransformFunction::Scale(2.0, 2.0),
        ]
    );
}

#[test]
fn transform_rejects_comma_separated_functions() {
    // `<transform-list> = <transform-function>[+]` is whitespace-
    // separated, not comma-separated (`parse_transform` doc) — a
    // comma between functions is leftover input for the
    // declaration-level `expect_exhausted` check to drop.
    assert_eq!(parse_entire("rotate(1deg), scale(2)", "transform"), None);
}

#[test]
fn transform_rejects_3d_functions() {
    // V2 (3D transform, CSS Transforms Level 1 §10) is out of scope
    // (`TransformFunction` doc's Non-goal note) — these function names
    // are simply unrecognized.
    for source in [
        "translate3d(1px, 2px, 3px)",
        "rotate3d(1, 0, 0, 45deg)",
        "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1)",
        "perspective(100px)",
    ] {
        assert_eq!(parse(source, "transform"), None, "{source}");
    }
}

#[test]
fn transform_rejects_unknown_function() {
    assert_eq!(parse("frobnicate(1px)", "transform"), None);
}

#[test]
fn transform_retains_css_wide_keywords_for_defaulting() {
    assert_css_wide_keywords_deferred("transform");
}

#[test]
fn transform_origin_and_box_shadow_retain_css_wide_keywords_for_defaulting() {
    assert_css_wide_keywords_deferred("transform-origin");
    assert_css_wide_keywords_deferred("box-shadow");
}

#[test]
fn transform_matrix_zero_mantissa_huge_exponent_argument_resolves_to_zero() {
    // `0e999` collapses to `NaN` internally during cssparser
    // tokenization (module doc's "Numeric-token NaN stabilization"
    // section), but `expect_number_stable` (which `parse_transform_number`
    // acquires its value through) recovers the spec-correct `0.0`
    // before `parse_transform_number`'s `!is_nan()` guard ever runs —
    // unlike ordinary magnitude overflow (`1e40`, preserved as `+Inf`
    // below), this is not a hazard `matrix()` rejects.
    assert_eq!(
        expect_transform(parse("matrix(0e999, 0, 0, 1, 0, 0)", "transform")),
        vec![TransformFunction::Matrix([0.0, 0.0, 0.0, 1.0, 0.0, 0.0])]
    );
}

#[test]
fn transform_matrix_preserves_infinity_argument() {
    // `1e40` overflows to `+Inf` — a spec-valid `<number>` this crate
    // preserves (no range restriction on `matrix()`'s arguments),
    // unlike the NaN case above (`parse_transform_number` doc).
    assert_eq!(
        expect_transform(parse("matrix(1e40, 0, 0, 1, 0, 0)", "transform")),
        vec![TransformFunction::Matrix([
            f32::INFINITY,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0
        ])]
    );
}

#[test]
fn transform_translate_zero_mantissa_huge_exponent_length_resolves_to_zero() {
    // Same recovery as the `matrix()` case above, through
    // `parse_transform_length_percentage` / `parse_length_value` /
    // `next_numeric_stable` — `translate(0e999px)`'s omitted 2nd
    // argument defaults to `Length::Px(0.0)` (`parse_translate_args`
    // doc), same as the (now also `0.0`, not rejected) 1st.
    assert_eq!(
        expect_transform(parse("translate(0e999px)", "transform")),
        vec![TransformFunction::Translate(
            LengthPercentageOrCalc::Length(Length::Px(0.0)),
            LengthPercentageOrCalc::Length(Length::Px(0.0))
        )]
    );
}

#[test]
fn transform_rotate_zero_mantissa_huge_exponent_angle_resolves_to_zero() {
    // Same recovery as above, through `parse_angle_reject_nan` /
    // `parse_angle` / `next_numeric_stable`.
    assert_eq!(
        expect_transform(parse("rotate(0e999deg)", "transform")),
        vec![TransformFunction::Rotate(Angle(0.0))]
    );
}

#[test]
fn transform_key_maps_to_transform_property_key() {
    let v = PropertyValue::Transform(empty_transform_list());
    assert_eq!(v.key(), PropertyKey::Transform);
}

// ── filter (CSS Filter Effects Level 1 §5/§6) ────────────────────────

fn expect_filter(value: Option<PropertyValue>) -> Vec<FilterFunction> {
    match value {
        Some(PropertyValue::Filter(v)) => (*v).clone(),
        // cov:ignore: same reasoning as `expect_transform`'s panic arm.
        other => panic!("expected a Filter PropertyValue, got {other:?}"),
    }
}

#[test]
fn filter_parse_none() {
    assert_eq!(
        parse("none", "filter"),
        Some(PropertyValue::Filter(empty_filter_list()))
    );
}

#[test]
fn backdrop_filter_parses_the_filter_grammar() {
    assert_eq!(
        parse("none", "backdrop-filter"),
        Some(PropertyValue::BackdropFilter(empty_filter_list()))
    );
    assert_eq!(
        parse("invert(1) blur(2px)", "backdrop-filter"),
        Some(PropertyValue::BackdropFilter(Arc::new(vec![
            FilterFunction::Invert(1.0),
            FilterFunction::Blur(Length::Px(2.0)),
        ])))
    );
}

#[test]
fn filter_parse_blur_with_argument() {
    assert_eq!(
        expect_filter(parse("blur(5px)", "filter")),
        vec![FilterFunction::Blur(Length::Px(5.0))]
    );
}

#[test]
fn filter_blur_omitted_argument_defaults_to_0px() {
    assert_eq!(
        expect_filter(parse("blur()", "filter")),
        vec![FilterFunction::Blur(Length::Px(0.0))]
    );
}

#[test]
fn filter_blur_rejects_negative_length() {
    assert_eq!(parse("blur(-5px)", "filter"), None);
}

#[test]
fn filter_blur_rejects_percentage() {
    // `blur(<length>?)` — no `<percentage>` alternative.
    assert_eq!(parse("blur(50%)", "filter"), None);
}

/// Alias for the per-function name/constructor tables in
/// `filter_parse_amount_functions_with_argument` and
/// `filter_amount_functions_preserve_over_100_percent_unclamped`; it
/// avoids clippy `type_complexity` (not a semantically new type; follow
/// the `RadialShapeSizePositionGroup` convention).
type FilterAmountCtorCase = (&'static str, fn(f32) -> FilterFunction);

#[test]
fn filter_parse_amount_functions_with_argument() {
    let cases: [FilterAmountCtorCase; 6] = [
        ("brightness", FilterFunction::Brightness),
        ("contrast", FilterFunction::Contrast),
        ("grayscale", FilterFunction::Grayscale),
        ("invert", FilterFunction::Invert),
        ("saturate", FilterFunction::Saturate),
        ("sepia", FilterFunction::Sepia),
    ];
    for (name, ctor) in cases {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            expect_filter(parse(&format!("{name}(0.5)"), "filter")),
            vec![ctor(0.5)],
            "{name}"
        );
        // `<number-percentage>` — percentage alternative.
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            expect_filter(parse(&format!("{name}(50%)"), "filter")),
            vec![ctor(0.5)],
            "{name}%"
        );
    }
    // `opacity()` is tested separately (`filter_opacity_function_...`)
    // to avoid a same-name clash with the `PropertyValue::Opacity`
    // property in this table's `ctor` type.
}

#[test]
fn filter_opacity_function_parses_and_is_distinct_from_the_opacity_property() {
    assert_eq!(
        expect_filter(parse("opacity(0.5)", "filter")),
        vec![FilterFunction::Opacity(0.5)]
    );
}

#[test]
fn filter_amount_functions_omitted_argument_defaults_to_1() {
    for name in [
        "brightness",
        "contrast",
        "grayscale",
        "invert",
        "opacity",
        "saturate",
        "sepia",
    ] {
        let source = format!("{name}()");
        let functions = expect_filter(parse(&source, "filter"));
        assert_eq!(functions.len(), 1, "{name}");
        let amount = match functions[0] {
            FilterFunction::Brightness(v)
            | FilterFunction::Contrast(v)
            | FilterFunction::Grayscale(v)
            | FilterFunction::Invert(v)
            | FilterFunction::Opacity(v)
            | FilterFunction::Saturate(v)
            | FilterFunction::Sepia(v) => v,
            // cov:ignore: unreachable given the `name` list above only
            // dispatches to the 7 arms this match already covers.
            ref other => panic!("unexpected filter function {other:?}"),
        };
        assert_eq!(amount, 1.0, "{name}");
    }
}

#[test]
fn filter_amount_functions_reject_negative() {
    for name in [
        "brightness",
        "contrast",
        "grayscale",
        "invert",
        "opacity",
        "saturate",
        "sepia",
    ] {
        let source = format!("{name}(-0.5)");
        assert_eq!(parse(&source, "filter"), None, "{source}");
    }
}

#[test]
fn filter_amount_functions_preserve_over_100_percent_unclamped() {
    // CSS Filter Effects Level 1 §6.1: values over 100% are allowed
    // for every one of the 7 amount functions — for
    // `grayscale()`/`invert()`/`opacity()`/`sepia()` specifically, the
    // spec adds "but UAs must clamp the values to 1" as a
    // **rendering-time** obligation, not a specified/computed-value
    // transform (`filter`'s own Computed value is "as specified",
    // `FilterFunction` doc's "Range restriction is reject, not clamp"
    // section) — so this crate preserves the raw value unclamped,
    // deferring the clamp to a future paint-side consumer.
    let cases: [FilterAmountCtorCase; 7] = [
        ("brightness", FilterFunction::Brightness),
        ("contrast", FilterFunction::Contrast),
        ("grayscale", FilterFunction::Grayscale),
        ("invert", FilterFunction::Invert),
        ("opacity", FilterFunction::Opacity),
        ("saturate", FilterFunction::Saturate),
        ("sepia", FilterFunction::Sepia),
    ];
    for (name, ctor) in cases {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            expect_filter(parse(&format!("{name}(2)"), "filter")),
            vec![ctor(2.0)],
            "{name}"
        );
    }
}

#[test]
fn filter_amount_functions_zero_mantissa_huge_exponent_resolves_to_zero() {
    // `0e999` collapses to `NaN` internally (same cssparser tokenizer
    // hazard as `transform`'s numeric arguments), but
    // `expect_number_stable`/`expect_percentage_stable` (which
    // `parse_filter_amount` acquires its value through) recover the
    // spec-correct `0.0` before `parse_filter_amount`'s `v >= 0.0`
    // check ever runs — so it accepts `0.0` normally instead of
    // incidentally rejecting `NaN` (`parse_filter_amount` doc's "No
    // separate `!is_nan()` guard is needed" section).
    assert_eq!(
        expect_filter(parse("brightness(0e999)", "filter")),
        vec![FilterFunction::Brightness(0.0)]
    );
    assert_eq!(
        expect_filter(parse("brightness(0e999%)", "filter")),
        vec![FilterFunction::Brightness(0.0)]
    );
}

#[test]
fn filter_parse_hue_rotate_with_argument() {
    assert_eq!(
        expect_filter(parse("hue-rotate(90deg)", "filter")),
        vec![FilterFunction::HueRotate(Angle(90.0))]
    );
}

#[test]
fn filter_hue_rotate_omitted_argument_defaults_to_0deg() {
    assert_eq!(
        expect_filter(parse("hue-rotate()", "filter")),
        vec![FilterFunction::HueRotate(Angle(0.0))]
    );
}

#[test]
fn filter_hue_rotate_accepts_unitless_zero() {
    assert_eq!(
        expect_filter(parse("hue-rotate(0)", "filter")),
        vec![FilterFunction::HueRotate(Angle(0.0))]
    );
}

#[test]
fn filter_hue_rotate_is_not_normalized_beyond_360deg() {
    // CSS Filter Effects Level 1 §6.1: "Implementations must not
    // normalize this value" — `810deg` stays `810.0`, matching
    // `Angle` doc's own "no normalization" policy.
    assert_eq!(
        expect_filter(parse("hue-rotate(810deg)", "filter")),
        vec![FilterFunction::HueRotate(Angle(810.0))]
    );
}

#[test]
fn filter_hue_rotate_zero_mantissa_huge_exponent_angle_resolves_to_zero() {
    // Same recovery as `transform_rotate_zero_mantissa_huge_exponent_angle_resolves_to_zero`
    // — `hue-rotate()` shares `parse_angle_reject_nan` with `rotate()`.
    assert_eq!(
        expect_filter(parse("hue-rotate(0e999deg)", "filter")),
        vec![FilterFunction::HueRotate(Angle(0.0))]
    );
}

#[test]
fn filter_parse_drop_shadow_full_form() {
    assert_eq!(
        expect_filter(parse("drop-shadow(red 1px 2px 3px)", "filter")),
        vec![FilterFunction::DropShadow(TextShadowItem {
            offset_x: crate::property::TextShadowLength::Length(Length::Px(1.0)),
            offset_y: crate::property::TextShadowLength::Length(Length::Px(2.0)),
            blur_radius: crate::property::TextShadowLength::Length(Length::Px(3.0)),
            color: TextShadowColor::Resolved(RED),
        })]
    );
}

#[test]
fn filter_drop_shadow_omitted_color_defaults_to_currentcolor() {
    assert_eq!(
        expect_filter(parse("drop-shadow(1px 2px)", "filter")),
        vec![FilterFunction::DropShadow(TextShadowItem {
            offset_x: crate::property::TextShadowLength::Length(Length::Px(1.0)),
            offset_y: crate::property::TextShadowLength::Length(Length::Px(2.0)),
            blur_radius: crate::property::TextShadowLength::Length(Length::Px(0.0)),
            color: TextShadowColor::CurrentColor,
        })]
    );
}

#[test]
fn filter_drop_shadow_requires_at_least_the_2_offset_lengths() {
    assert_eq!(parse("drop-shadow(red)", "filter"), None);
    assert_eq!(parse("drop-shadow()", "filter"), None);
}

#[test]
fn filter_drop_shadow_third_length_rejects_negative() {
    // Standard deviation (3rd length) is non-negative — "Values are
    // interpreted as for box-shadow" (`FilterFunction::DropShadow`
    // doc), same as box-shadow's own blur-radius restriction.
    assert_eq!(parse("drop-shadow(1px 2px -3px)", "filter"), None);
}

#[test]
fn filter_drop_shadow_zero_mantissa_huge_exponent_offset_resolves_to_zero() {
    // `0e999` collapses to `NaN` internally during tokenization, but
    // `next_numeric_stable` recovers the spec-correct `0.0` before
    // `parse_shadow_length_reject_nan`'s `!is_nan()` guard ever runs —
    // `parse_drop_shadow_args` inherits this through its verbatim
    // reuse of `parse_text_shadow_item`, same shape as
    // `transform_translate_zero_mantissa_huge_exponent_length_resolves_to_zero`.
    assert_eq!(
        expect_filter(parse("drop-shadow(0e999px 2px)", "filter")),
        vec![FilterFunction::DropShadow(TextShadowItem {
            offset_x: crate::property::TextShadowLength::Length(Length::Px(0.0)),
            offset_y: crate::property::TextShadowLength::Length(Length::Px(2.0)),
            blur_radius: crate::property::TextShadowLength::Length(Length::Px(0.0)),
            color: TextShadowColor::CurrentColor,
        })]
    );
}

#[test]
fn filter_drop_shadow_offset_infinity_passes_through_unclamped() {
    // `+Inf`/`-Inf` are a *different* hazard class from `0e999`'s NaN
    // collapse above (ordinary `<number>` magnitude overflow, not a
    // `0 * Infinity` collapse) — legitimate, if extreme, `<length>`
    // values per CSS Values 4 §5, so unlike NaN they must NOT be
    // rejected here (see the `parse_shadow_length_reject_nan` doc).
    assert_eq!(
        expect_filter(parse("drop-shadow(1e40px 2px)", "filter")),
        vec![FilterFunction::DropShadow(TextShadowItem {
            offset_x: crate::property::TextShadowLength::Length(Length::Px(f32::INFINITY)),
            offset_y: crate::property::TextShadowLength::Length(Length::Px(2.0)),
            blur_radius: crate::property::TextShadowLength::Length(Length::Px(0.0)),
            color: TextShadowColor::CurrentColor,
        })]
    );
    assert_eq!(
        expect_filter(parse("drop-shadow(-1e40px 2px)", "filter")),
        vec![FilterFunction::DropShadow(TextShadowItem {
            offset_x: crate::property::TextShadowLength::Length(Length::Px(f32::NEG_INFINITY)),
            offset_y: crate::property::TextShadowLength::Length(Length::Px(2.0)),
            blur_radius: crate::property::TextShadowLength::Length(Length::Px(0.0)),
            color: TextShadowColor::CurrentColor,
        })]
    );
}

#[test]
fn filter_parse_url() {
    assert_eq!(
        expect_filter(parse("url(#my-filter)", "filter")),
        vec![FilterFunction::Url("#my-filter".to_string())]
    );
}

#[test]
fn filter_parse_url_quoted_form() {
    assert_eq!(
        expect_filter(parse("url(\"#my-filter\")", "filter")),
        vec![FilterFunction::Url("#my-filter".to_string())]
    );
}

#[test]
fn filter_parse_mixed_url_and_function_list() {
    assert_eq!(
        expect_filter(parse("url(#f) blur(2px)", "filter")),
        vec![
            FilterFunction::Url("#f".to_string()),
            FilterFunction::Blur(Length::Px(2.0)),
        ]
    );
}

#[test]
fn filter_parse_multiple_functions_space_separated() {
    assert_eq!(
        expect_filter(parse("blur(1px) blur(2px)", "filter")),
        vec![
            FilterFunction::Blur(Length::Px(1.0)),
            FilterFunction::Blur(Length::Px(2.0)),
        ]
    );
}

#[test]
fn filter_rejects_comma_separated_functions() {
    // Same whitespace-only shape as `transform` — see
    // `transform_rejects_comma_separated_functions`.
    assert_eq!(parse_entire("blur(1px), blur(2px)", "filter"), None);
}

#[test]
fn filter_rejects_unknown_function() {
    assert_eq!(parse("frobnicate(1px)", "filter"), None);
}

#[test]
fn filter_retains_css_wide_keywords_for_defaulting() {
    assert_css_wide_keywords_deferred("filter");
}

#[test]
fn filter_key_maps_to_filter_property_key() {
    let v = PropertyValue::Filter(empty_filter_list());
    assert_eq!(v.key(), PropertyKey::Filter);
}

#[test]
fn transform_origin_accepts_axis_keywords_lengths_and_optional_z_length() {
    for value in [
        "0 0",
        "101px 51px",
        "50% 51px",
        "101px 50%",
        "left",
        "top",
        "center",
        "top right",
        "left 10px",
        "20% bottom",
        "left top 2em",
        "center center -10px",
    ] {
        assert!(parse(value, "transform-origin").is_some(), "{value}");
    }
    for value in [
        "",
        "10px top left",
        "right 10px bottom 20px",
        "left top 10%",
        "center center 1px 2px",
        "bottom 10px",
        "none",
        "top bogus",
    ] {
        assert!(parse(value, "transform-origin").is_none(), "{value}");
    }
}

/// The color of the first stop of a parsed `linear-gradient()`.
fn first_linear_stop_color(css: &str) -> GradientStopColor {
    match parse(css, "background-image") {
        Some(PropertyValue::BackgroundImage(layers)) => match &layers[0] {
            BackgroundImage::Gradient(gradient) => match &**gradient {
                Gradient::Linear(linear) => linear.stops[0].color,
                other => panic!("expected a linear gradient, got {other:?}"),
            },
            other => panic!("expected a gradient, got {other:?}"),
        },
        other => panic!("expected a background image, got {other:?}"),
    }
}

#[test]
fn gradient_stops_outside_the_srgb_gamut_keep_their_own_coordinates() {
    let GradientStopColor::Unbounded(color) =
        first_linear_stop_color("linear-gradient(lch(50% 100% 90deg), red)")
    else {
        panic!("an out-of-gamut lch() stop should stay unbounded");
    };
    assert_eq!(color.space, MixColorSpace::Lch);
    assert_eq!(color.components[0], 50.0);
    assert_eq!(color.components[1], 150.0);
    assert!((color.components[2] - 90.0).abs() < 1e-3);
    assert_eq!(color.alpha, 1.0);
    // The 8-bit fallback is the clipped color.
    assert_eq!(color.srgb.a, 255);

    for (css, space) in [
        ("oklch(60% 0.4 30deg)", MixColorSpace::Oklch),
        ("lab(50% 120 0)", MixColorSpace::Lab),
        ("oklab(60% 0.4 0)", MixColorSpace::Oklab),
        ("color(srgb 1.2 0 0)", MixColorSpace::Srgb),
        ("color(srgb-linear 1.5 0 0)", MixColorSpace::SrgbLinear),
    ] {
        let source = format!("linear-gradient({css}, red)");
        match first_linear_stop_color(&source) {
            GradientStopColor::Unbounded(color) => assert_eq!(color.space, space, "{css}"),
            other => panic!("{css}: expected an unbounded stop, got {other:?}"),
        }
    }
}

#[test]
fn rgb_gradient_stops_inside_the_gamut_stay_8_bit() {
    for css in [
        "rgb(119 119 119)",
        "color(srgb-linear 0.1845 0.1845 0.1845)",
    ] {
        assert_eq!(
            first_linear_stop_color(&format!("linear-gradient({css}, red)")),
            GradientStopColor::Resolved(CssColor {
                r: 119,
                g: 119,
                b: 119,
                a: 255,
            }),
            "{css}"
        );
    }
}

#[test]
fn lab_like_gradient_stops_keep_their_coordinates_inside_the_gamut() {
    // A polar gradient takes a low-chroma stop's hue from the space it is
    // written in, which the 8-bit color no longer tells.
    let gray = CssColor {
        r: 119,
        g: 119,
        b: 119,
        a: 255,
    };
    assert_eq!(
        first_linear_stop_color("linear-gradient(lch(50% 0 0deg), red)"),
        GradientStopColor::Unbounded(UnboundedColor {
            space: MixColorSpace::Lch,
            components: [50.0, 0.0, 0.0],
            alpha: 1.0,
            srgb: gray,
        })
    );
    // At the lightness boundary without chroma, the 8-bit colors are black
    // and white.
    for (css, channel) in [("lab(0% 0 0)", 0), ("lab(100% 0 0)", 255)] {
        let GradientStopColor::Unbounded(color) =
            first_linear_stop_color(&format!("linear-gradient({css}, red)"))
        else {
            panic!("{css} lost its coordinates");
        };
        assert_eq!(color.space, MixColorSpace::Lab, "{css}");
        assert_eq!(
            color.srgb,
            CssColor {
                r: channel,
                g: channel,
                b: channel,
                a: 255,
            },
            "{css}"
        );
    }
}

#[test]
fn gradient_stops_at_a_lightness_boundary_keep_their_own_coordinates() {
    // The 8-bit color of such a stop is the black or white of the boundary,
    // but the gradient interpolates from the coordinates (CSS Color 4 §12):
    // `lab(0% 125 125)` is not neutral black to the colors it mixes with.
    for (css, space, components, drawn) in [
        (
            "lab(0% 125 125)",
            MixColorSpace::Lab,
            [0.0, 125.0, 125.0],
            0,
        ),
        (
            "lab(100% 100 -100)",
            MixColorSpace::Lab,
            [100.0, 100.0, -100.0],
            255,
        ),
        (
            "lab(150% 125 125)",
            MixColorSpace::Lab,
            [100.0, 125.0, 125.0],
            255,
        ),
        (
            "oklab(0% 0.3 0.3)",
            MixColorSpace::Oklab,
            [0.0, 0.3, 0.3],
            0,
        ),
        (
            "oklab(100% 0.3 0.3)",
            MixColorSpace::Oklab,
            [1.0, 0.3, 0.3],
            255,
        ),
    ] {
        let source = format!("linear-gradient({css}, red)");
        let GradientStopColor::Unbounded(color) = first_linear_stop_color(&source) else {
            panic!("{css}: a boundary stop outside the gamut should stay unbounded");
        };
        assert_eq!(color.space, space, "{css}");
        for (got, want) in color.components.iter().zip(components) {
            assert!((got - want).abs() < 1e-3, "{css}: {:?}", color.components);
        }
        assert_eq!(
            color.srgb,
            CssColor {
                r: drawn,
                g: drawn,
                b: drawn,
                a: 255,
            },
            "{css}"
        );
    }
    // The polar form keeps its hue in degrees.
    let GradientStopColor::Unbounded(color) =
        first_linear_stop_color("linear-gradient(lch(100% 150 40deg), red)")
    else {
        panic!("an lch() boundary stop outside the gamut should stay unbounded");
    };
    assert_eq!(color.space, MixColorSpace::Lch);
    assert_eq!(color.components[0], 100.0);
    assert_eq!(color.components[1], 150.0);
    assert!((color.components[2] - 40.0).abs() < 1e-3);
}

#[test]
fn gradient_stops_too_far_outside_the_gamut_are_clipped_when_parsed() {
    // Coordinates this large would overflow interpolation, so the stop keeps
    // only its clipped 8-bit color.
    for css in [
        "color(srgb 3e38 0 0)",
        "color(srgb -3e38 0 0)",
        "color(srgb 2e6 0 0)",
    ] {
        let source = format!("linear-gradient({css}, red)");
        assert!(
            matches!(
                first_linear_stop_color(&source),
                GradientStopColor::Resolved(_)
            ),
            "{css}"
        );
    }
    // Large but finite channels keep their coordinates.
    assert!(matches!(
        first_linear_stop_color("linear-gradient(color(srgb 2000 0 0), red)"),
        GradientStopColor::Unbounded(_)
    ));
    // Hues are kept in [0, 360).
    let GradientStopColor::Unbounded(color) =
        first_linear_stop_color("linear-gradient(lch(50% 100% 3690deg), red)")
    else {
        panic!("an out-of-gamut lch() stop should stay unbounded");
    };
    assert!((color.components[2] - 90.0).abs() < 1e-2);
}

#[test]
fn image_rendering_accepts_exactly_one_scaling_keyword() {
    for value in ["auto", "SmOoTh", "high-quality", "crisp-edges", "pixelated"] {
        assert!(parse_entire(value, "image-rendering").is_some(), "{value}");
    }
    for value in ["", "smooth pixelated", "nearest", "1"] {
        assert!(parse_entire(value, "image-rendering").is_none());
    }
}

// ── translate / rotate / scale (CSS Transforms Level 2 §5.1) ─────────

fn px(v: f32) -> LengthPercentageOrCalc {
    LengthPercentageOrCalc::Length(Length::Px(v))
}

#[test]
fn translate_parses_one_two_or_three_values() {
    assert_eq!(
        parse("none", "translate"),
        Some(PropertyValue::Translate(None))
    );
    assert_eq!(
        parse("10px", "translate"),
        Some(PropertyValue::Translate(Some(
            TransformFunction::Translate(px(10.0), px(0.0))
        )))
    );
    assert_eq!(
        parse("10px 20%", "translate"),
        Some(PropertyValue::Translate(Some(
            TransformFunction::Translate(
                px(10.0),
                LengthPercentageOrCalc::Length(Length::Percent(20.0))
            )
        )))
    );
    // The Z length is dropped: rendering is two-dimensional.
    assert_eq!(
        parse("10px 20px 30px", "translate"),
        Some(PropertyValue::Translate(Some(
            TransformFunction::Translate(px(10.0), px(20.0))
        )))
    );
}

#[test]
fn translate_rejects_a_percentage_z_and_extra_values() {
    for source in [
        "10px 20px 30%",
        "10px 20px 30px 40px",
        "none 10px",
        "red",
        "",
    ] {
        assert_eq!(parse_entire(source, "translate"), None, "{source}");
    }
}

#[test]
fn rotate_keeps_rotations_about_the_z_axis() {
    let rotate = |deg| {
        Some(PropertyValue::Rotate(Some(TransformFunction::Rotate(
            Angle(deg),
        ))))
    };
    assert_eq!(parse("none", "rotate"), Some(PropertyValue::Rotate(None)));
    assert_eq!(parse("45deg", "rotate"), rotate(45.0));
    assert_eq!(parse("z 45deg", "rotate"), rotate(45.0));
    assert_eq!(parse("45deg Z", "rotate"), rotate(45.0));
    assert_eq!(parse("0 0 2 45deg", "rotate"), rotate(45.0));
    // A negative Z axis turns the other way.
    assert_eq!(parse("45deg 0 0 -1", "rotate"), rotate(-45.0));
}

#[test]
fn rotate_flattens_rotations_about_other_axes() {
    let matrix = |source| match parse(source, "rotate") {
        Some(PropertyValue::Rotate(Some(TransformFunction::Matrix(m)))) => m,
        other => panic!("{source}: {other:?}"),
    };
    // About X, the flattened element only shrinks vertically by cos(60deg).
    let [a, b, c, d, e, f] = matrix("x 60deg");
    for (got, want) in [(a, 1.0), (b, 0.0), (c, 0.0), (d, 0.5), (e, 0.0), (f, 0.0)] {
        assert!((got - want).abs() < 1e-6, "{got} {want}");
    }
    let [a, _, _, d, ..] = matrix("0 2 0 60deg");
    assert!((a - 0.5).abs() < 1e-6 && (d - 1.0).abs() < 1e-6, "{a} {d}");
    let [a, b, c, d, ..] = matrix("y 180deg");
    assert!((a + 1.0).abs() < 1e-6 && b.abs() < 1e-6 && c.abs() < 1e-6 && (d - 1.0).abs() < 1e-6);
    // A zero axis vector is the identity.
    assert_eq!(
        parse("0 0 0 45deg", "rotate"),
        Some(PropertyValue::Rotate(Some(TransformFunction::Rotate(
            Angle(0.0)
        ))))
    );
}

#[test]
fn rotate_rejects_a_unitless_angle_and_a_missing_angle() {
    for source in [
        "0",
        "z 0",
        "w 45deg",
        "z",
        "0 0 1",
        "45deg 30deg",
        "z z 45deg",
        "0 0 45deg",
    ] {
        assert_eq!(parse_entire(source, "rotate"), None, "{source}");
    }
}

#[test]
fn scale_parses_numbers_and_percentages() {
    let scale = |x, y| Some(PropertyValue::Scale(Some(TransformFunction::Scale(x, y))));
    assert_eq!(parse("none", "scale"), Some(PropertyValue::Scale(None)));
    assert_eq!(parse("2", "scale"), scale(2.0, 2.0));
    assert_eq!(parse("50% 3", "scale"), scale(0.5, 3.0));
    assert_eq!(parse("2 3 4", "scale"), scale(2.0, 3.0));
    // A Z factor of 0 still hides the element, so the 2D factors collapse.
    assert_eq!(parse("1 1 0", "scale"), scale(0.0, 0.0));
    for source in ["2 3 4 5", "2px", "none 2", ""] {
        assert_eq!(parse_entire(source, "scale"), None, "{source}");
    }
}

#[test]
fn individual_transform_values_map_to_their_keys() {
    assert_eq!(PropertyValue::Translate(None).key(), PropertyKey::Translate);
    assert_eq!(PropertyValue::Rotate(None).key(), PropertyKey::Rotate);
    assert_eq!(PropertyValue::Scale(None).key(), PropertyKey::Scale);
    assert_eq!(
        property_key_for_name("translate"),
        Some(PropertyKey::Translate)
    );
    assert_eq!(property_key_for_name("rotate"), Some(PropertyKey::Rotate));
    assert_eq!(property_key_for_name("scale"), Some(PropertyKey::Scale));
}

// ── shape-outside, shape-margin, shape-image-threshold (CSS Shapes 1 §6) ──

#[test]
fn shape_outside_parses_shapes_boxes_and_images() {
    let shape = |source: &str| match parse(source, "shape-outside") {
        Some(PropertyValue::ShapeOutside(value)) => Some(value),
        _ => None,
    };
    assert_eq!(shape("none"), Some(ShapeOutside::None));
    for &shape_box in ShapeBox::ALL {
        assert_eq!(
            shape(shape_box.as_css_str()),
            Some(ShapeOutside::Box(shape_box))
        );
    }
    for source in ["circle(10px) border-box", "border-box circle(10px)"] {
        let Some(ShapeOutside::Shape { reference, .. }) = shape(source) else {
            panic!("{source}");
        };
        assert_eq!(reference, Some(ShapeBox::BorderBox), "{source}");
    }
    assert!(matches!(
        shape("path(evenodd, 'M0 0 H10 V10 Z')"),
        Some(ShapeOutside::Shape {
            reference: None,
            ..
        })
    ));
    assert!(matches!(shape("url(a.png)"), Some(ShapeOutside::Image(_))));
    // `fill-box` is not a `<shape-box>`, and a path needs path data.
    for source in [
        "fill-box",
        "path('')",
        "path(' ')",
        "path(, 'M0 0')",
        "path(evenodd, 'not-a-path')",
        "path(evenodd 'M0 0')",
    ] {
        assert_eq!(shape(source), None, "{source}");
    }
}

#[test]
fn shape_margin_and_threshold_parse_their_ranges() {
    assert_eq!(
        parse("10%", "shape-margin"),
        Some(PropertyValue::ShapeMargin(Length::Percent(10.0)))
    );
    assert_eq!(parse("-1px", "shape-margin"), None);
    assert_eq!(
        parse("2", "shape-image-threshold"),
        Some(PropertyValue::ShapeImageThreshold(1.0))
    );
    assert_eq!(
        parse("-0.5", "shape-image-threshold"),
        Some(PropertyValue::ShapeImageThreshold(0.0))
    );
}

#[test]
fn shape_outside_lengths_resolve_against_font_and_viewport() {
    let ctx = crate::ResolveContext::initial().with_viewport(1000.0, 500.0);
    let font_size = crate::resolve::ComputedLength(10.0);
    let resolve = |source: &str| {
        let Some(PropertyValue::ShapeOutside(ShapeOutside::Shape { shape, .. })) =
            parse(source, "shape-outside")
        else {
            panic!("{source}");
        };
        crate::resolve::resolve_basic_shape(*shape, font_size, None, &ctx)
    };
    let px = Length::Px;
    let BasicShape::Inset(inset) = resolve("inset(1em 2vw 10% 0 round 1vh / 2em)") else {
        panic!("inset");
    };
    assert_eq!(
        (inset.top, inset.right, inset.bottom, inset.left),
        (px(10.0), px(20.0), Length::Percent(10.0), px(0.0))
    );
    let radii = inset.border_radius.expect("round");
    assert_eq!(radii.horizontal, [px(5.0); 4]);
    assert_eq!(radii.vertical, Some([px(20.0); 4]));
    let BasicShape::Circle(circle) = resolve("circle(2em at 1vw 50%)") else {
        panic!("circle");
    };
    assert_eq!(circle.radius, Some(ShapeRadius::Length(px(20.0))));
    assert!(circle.position.is_some());
    let BasicShape::Ellipse(ellipse) = resolve("ellipse(closest-side 3em)") else {
        panic!("ellipse");
    };
    assert_eq!(
        (ellipse.radius_x, ellipse.radius_y),
        (
            Some(ShapeRadius::ClosestSide),
            Some(ShapeRadius::Length(px(30.0)))
        )
    );
    let BasicShape::Polygon(polygon) = resolve("polygon(1em 2vw, 50% 0)") else {
        panic!("polygon");
    };
    assert_eq!(
        polygon.points,
        vec![(px(10.0), px(20.0)), (Length::Percent(50.0), px(0.0))]
    );
    assert!(matches!(resolve("path('M0 0 H10')"), BasicShape::Path(_)));
    let BasicShape::Rect(rect) = resolve("rect(1em auto 10% 2vw round 1em)") else {
        panic!("rect");
    };
    assert_eq!(
        (rect.top, rect.right, rect.bottom, rect.left),
        (
            Some(px(10.0)),
            None,
            Some(Length::Percent(10.0)),
            Some(px(20.0))
        )
    );
    assert_eq!(rect.border_radius.expect("round").horizontal, [px(10.0); 4]);
    let BasicShape::Xywh(xywh) = resolve("xywh(1em 2vw 50% 3em)") else {
        panic!("xywh");
    };
    assert_eq!(
        (xywh.x, xywh.y, xywh.width, xywh.height),
        (px(10.0), px(20.0), Length::Percent(50.0), px(30.0))
    );
}

// ── mask shorthand (CSS Masking 1 §7.10) ─────────────────────────────

fn mask_layers(css: &str) -> Option<Vec<crate::property::MaskLayerSpec>> {
    match parse(css, "mask")? {
        PropertyValue::Mask(shorthand) => Some(shorthand.layers.into_vec()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn mask_shorthand_reads_every_component_in_any_order() {
    use crate::property::{MaskBox, MaskComposite, MaskLayerSpec, MaskMode};
    let layers =
        mask_layers("luminance subtract content-box repeat-x 10px 20px / 5px url(m.png), alpha")
            .unwrap();
    let initial = MaskLayerSpec::initial();
    let first = &layers[0];
    assert_eq!(first.image, MaskImage::Url("m.png".into()));
    assert_eq!(
        first.position,
        CssPosition {
            horizontal: CssPositionOffset::Start(Length::Px(10.0)),
            vertical: CssPositionOffset::Start(Length::Px(20.0)),
        }
    );
    assert_ne!(first.size, initial.size);
    assert_ne!(first.repeat, initial.repeat);
    assert_eq!(
        (first.origin, first.clip),
        (MaskBox::ContentBox, MaskBox::ContentBox)
    );
    assert_eq!(first.composite, MaskComposite::Subtract);
    assert_eq!(first.mode, MaskMode::Luminance);
    assert_eq!(
        layers[1],
        MaskLayerSpec {
            mode: MaskMode::Alpha,
            ..MaskLayerSpec::initial()
        }
    );
}

#[test]
fn mask_shorthand_boxes_set_the_origin_then_the_clip() {
    use crate::property::MaskBox;
    let layers =
        mask_layers("padding-box no-clip, no-clip, fill-box stroke-box, no-clip view-box").unwrap();
    assert_eq!(
        (layers[0].origin, layers[0].clip),
        (MaskBox::PaddingBox, MaskBox::NoClip)
    );
    assert_eq!(
        (layers[1].origin, layers[1].clip),
        (MaskBox::BorderBox, MaskBox::NoClip)
    );
    assert_eq!(
        (layers[2].origin, layers[2].clip),
        (MaskBox::FillBox, MaskBox::StrokeBox)
    );
    assert_eq!(
        (layers[3].origin, layers[3].clip),
        (MaskBox::ViewBox, MaskBox::NoClip)
    );
}

#[test]
fn mask_shorthand_rejects_invalid_layers() {
    for css in [
        "no-clip no-clip",
        "border-box border-box border-box",
        "none none",
        "",
    ] {
        assert_eq!(parse(css, "mask"), None, "{css}");
    }
}

#[test]
fn mask_shorthand_sets_each_longhand_by_layer() {
    let Some(PropertyValue::Mask(shorthand)) = parse("none intersect, url(a.png)", "mask") else {
        panic!()
    };
    assert_eq!(
        shorthand.longhand(PropertyKey::MaskComposite),
        Some(PropertyValue::MaskComposite(std::sync::Arc::from([
            crate::property::MaskComposite::Intersect,
            crate::property::MaskComposite::Add,
        ])))
    );
    assert_eq!(shorthand.longhand(PropertyKey::Color), None);
    assert_eq!(PropertyValue::Mask(shorthand).key(), PropertyKey::Mask);
}

#[test]
fn mask_position_takes_no_three_value_form() {
    assert_eq!(parse("left 4px top", "mask-position"), None);
    assert_eq!(parse("url(a.png) left 4px top", "mask"), None);
    assert!(parse("left 4px top 2px, center", "mask-position").is_some());
}

// ── corner-shape (CSS Borders 4 §5.1) ───────────────────────────────

#[test]
fn corner_shape_longhands_parse_every_shape() {
    for (source, value, serialized) in [
        ("round", CornerShape::Round, "round"),
        ("SCOOP", CornerShape::Scoop, "scoop"),
        ("bevel", CornerShape::Bevel, "bevel"),
        ("notch", CornerShape::Notch, "notch"),
        ("square", CornerShape::Square, "square"),
        ("squircle", CornerShape::Squircle, "squircle"),
        (
            "superellipse(3)",
            CornerShape::Superellipse(3.0),
            "superellipse(3)",
        ),
        (
            "superellipse(-0.5)",
            CornerShape::Superellipse(-0.5),
            "superellipse(-0.5)",
        ),
        (
            "Superellipse(infinity)",
            CornerShape::Superellipse(f32::INFINITY),
            "superellipse(infinity)",
        ),
        (
            "superellipse(-INFINITY)",
            CornerShape::Superellipse(f32::NEG_INFINITY),
            "superellipse(-infinity)",
        ),
    ] {
        for (name, wrap) in [
            (
                "corner-top-left-shape",
                PropertyValue::CornerTopLeftShape as fn(_) -> _,
            ),
            ("corner-top-right-shape", PropertyValue::CornerTopRightShape),
            (
                "corner-bottom-right-shape",
                PropertyValue::CornerBottomRightShape,
            ),
            (
                "corner-bottom-left-shape",
                PropertyValue::CornerBottomLeftShape,
            ),
        ] {
            let parsed = parse_entire(source, name);
            assert_eq!(parsed, Some(wrap(value)), "{name}: {source}");
            assert_eq!(
                serialize_value(&parsed.unwrap()).as_deref(),
                Some(serialized)
            );
        }
    }
    assert_css_wide_keywords_deferred("corner-top-left-shape");
}

#[test]
fn corner_shape_rejects_other_values() {
    for source in [
        "none",
        "1px",
        "superellipse()",
        "superellipse(1 2)",
        "superellipse(auto)",
        "superellipse(1px)",
        "bevel(1)",
        "round round",
    ] {
        assert_eq!(
            parse_entire(source, "corner-top-left-shape"),
            None,
            "{source}"
        );
    }
    for source in ["", "round round round round round", "round 1px"] {
        assert_eq!(parse_entire(source, "corner-shape"), None, "{source}");
    }
}

#[test]
fn corner_shape_shorthand_copies_missing_corners_and_serializes_shortest() {
    use CornerShape::{Bevel, Notch, Round, Scoop};
    for (source, shapes, serialized) in [
        ("bevel", [Bevel; 4], "bevel"),
        ("bevel scoop", [Bevel, Scoop, Bevel, Scoop], "bevel scoop"),
        (
            "bevel scoop notch",
            [Bevel, Scoop, Notch, Scoop],
            "bevel scoop notch",
        ),
        (
            "bevel scoop notch round",
            [Bevel, Scoop, Notch, Round],
            "bevel scoop notch round",
        ),
        ("bevel bevel bevel bevel", [Bevel; 4], "bevel"),
        (
            "round scoop round scoop",
            [Round, Scoop, Round, Scoop],
            "round scoop",
        ),
    ] {
        let parsed = parse_entire(source, "corner-shape");
        assert_eq!(parsed, Some(PropertyValue::CornerShape(shapes)), "{source}");
        assert_eq!(
            serialize_value(&parsed.unwrap()).as_deref(),
            Some(serialized)
        );
    }
    assert_css_wide_keywords_deferred("corner-shape");
}

#[test]
fn a_superellipse_computes_to_the_keyword_of_its_parameter() {
    for (parameter, keyword) in [
        (1.0, CornerShape::Round),
        (-1.0, CornerShape::Scoop),
        (0.0, CornerShape::Bevel),
        (f32::NEG_INFINITY, CornerShape::Notch),
        (f32::INFINITY, CornerShape::Square),
        (2.0, CornerShape::Squircle),
    ] {
        assert_eq!(CornerShape::Superellipse(parameter).computed(), keyword);
        assert_eq!(keyword.parameter(), parameter);
    }
    assert_eq!(
        CornerShape::Superellipse(3.0).computed(),
        CornerShape::Superellipse(3.0)
    );
}

// ── border-shape (CSS Borders 4 §7) ──

fn border_shapes(source: &str) -> BorderShapes {
    let value = parse_entire(source, "border-shape");
    // Kept on one line: its `else` runs only when the test fails.
    #[rustfmt::skip]
    let Some(PropertyValue::BorderShape(BorderShape::Shapes(shapes))) = value else { panic!("{source}") };
    *shapes
}

#[test]
fn border_shape_parses_none() {
    assert_eq!(
        parse_entire("none", "border-shape"),
        Some(PropertyValue::BorderShape(BorderShape::None))
    );
}

#[test]
fn border_shape_single_shape_defaults_to_the_half_border_box() {
    let shapes = border_shapes("circle(50%)");
    assert!(matches!(shapes.outer.shape, BasicShape::Circle(_)));
    assert_eq!(shapes.outer.reference, None);
    assert!(shapes.inner.is_none());
    assert_eq!(shapes.outer_box(), BorderShapeBox::HalfBorderBox);
    assert_eq!(shapes.inner_box(), None);
}

#[test]
fn border_shape_two_shapes_default_to_the_border_and_padding_boxes() {
    let shapes = border_shapes("inset(2px) circle()");
    assert!(matches!(shapes.outer.shape, BasicShape::Inset(_)));
    assert!(matches!(
        shapes.inner.as_ref().map(|inner| &inner.shape),
        Some(BasicShape::Circle(_))
    ));
    assert_eq!(
        shapes.outer_box(),
        BorderShapeBox::Geometry(GeometryBox::BorderBox)
    );
    assert_eq!(
        shapes.inner_box(),
        Some(BorderShapeBox::Geometry(GeometryBox::PaddingBox))
    );
}

#[test]
fn border_shape_takes_a_reference_box_after_each_shape() {
    let shapes = border_shapes("circle() half-border-box ellipse() Content-Box");
    assert_eq!(shapes.outer_box(), BorderShapeBox::HalfBorderBox);
    assert_eq!(
        shapes.inner_box(),
        Some(BorderShapeBox::Geometry(GeometryBox::ContentBox))
    );
}

#[test]
fn border_shape_rejects_other_values() {
    for source in [
        "circle() circle() circle()",
        "circle() nowhere",
        "border-box",
        "half-border-box circle()",
        "",
    ] {
        assert_eq!(parse_entire(source, "border-shape"), None, "{source}");
    }
}
