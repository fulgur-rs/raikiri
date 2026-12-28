//! Verification tests for `@page` cascade order.
//!
//! Spec anchors:
//! - CSS Paged Media L3 §"Cascading and page context" —
//!   <https://www.w3.org/TR/css-page-3/#cascading-and-page-context>
//! - CSS Cascading L4 §"Cascade Origin" —
//!   <https://www.w3.org/TR/css-cascade-4/#cascade-origin>
//!
//! Test naming mirrors `cascade::tests` (sibling convention).
//!
//! **Note on a source of confusion elsewhere**: some prose elsewhere
//! says "Author !important > UA !important > Author normal > UA normal",
//! which contradicts CSS Cascading L4 §"Cascade Origin" (Important order:
//! Author < User < UA — UA-important wins). The correct order
//! (`UA_imp` > `Author_imp`, exact `cascade_rank` values shift as origin
//! tiers are added over time — see that function's doc) is spec-correct
//! and matches `cascade_rank` and the existing style-rule test
//! `cascade::tests::important_ua_beats_important_author_display`.
//! Implementation follows the spec; this test asserts UA `!important` wins.

use super::*;
use crate::computed::{ContentSizeKeyword, INITIAL_FONT_SIZE_PX};
use crate::property::{
    AlignSelfValue, BackgroundAttachment, BackgroundImage, BackgroundLayerSpec, BackgroundRepeat,
    BackgroundRepeatKeyword, BackgroundShorthand, BackgroundSize, Border, BorderCollapseValue,
    BorderColor, BorderRadius, BorderSpacingValue, BoxDecorationBreak, BoxShadowItem, BoxSizing,
    BreakBetween, BreakInside, CalcLengthPercentage, CaptionSideValue, ClearValue, ClipPath,
    ColumnCountValue, ColumnFillValue, ColumnWidthValue, ColumnsShorthand, ContainIntrinsicLength,
    ContainIntrinsicSize, ContainIntrinsicSizeShorthand, ContentAlignmentValue, ContentComponent,
    CssColor, CssPosition, CssPositionOffset, CssWideKeyword, CustomProperty, Direction,
    DisplayValue, EmptyCellsValue, FilterFunction, FlexBasisValue, FlexDirectionValue, FlexFlow,
    FlexShorthand, FlexWrapValue, FloatValue, FontFeatureSetting, FontFeatureSettings, FontKerning,
    FontLanguageOverride, FontOpticalSizing, FontPaletteValue, FontShorthand, FontShorthandSize,
    FontStyle, FontSynthesisValue, FontVariantCaps, FontVariantEastAsian, FontVariantEmoji,
    FontVariantLigatures, FontVariantNumeric, FontVariantPosition, FontVariationSetting,
    FontVariationSettings, FontWeightValue, GapShorthand, GeometryBox, GridAreaShorthand,
    GridAutoFlowValue, GridInflexibleBreadth, GridLineShorthand, GridLineValue, GridRepeatCount,
    GridShorthand, GridTemplateAreaEntry, GridTemplateAreas, GridTemplateAreasValue,
    GridTemplateTracks, GridTrackBreadth, GridTrackList, GridTrackListComponent, GridTrackRepeat,
    GridTrackSize, HangingPunctuation, HyphenateCharacter, HyphenateLimitChars,
    HyphenateLimitCharsValue, Hyphens, Isolation, Length, LengthOrAuto, LengthOrNormal,
    LengthPercentageCalc, LetterSpacingValue, LineBreak, LineHeight, ListStylePosition,
    ListStyleType, MaskImage, MixBlendMode, ObjectFit, Outline, OutlineColor, OutlineStyle,
    OverflowValue, OverflowWrap, OverflowXY, PageValue, PlaceContentShorthand, PlaceItemsShorthand,
    PlaceSelfShorthand, PositionValue, RelativeFontSize, RubyPosition, SelfAlignmentValue,
    StartEnd, TabSize, TableLayoutValue, TextAlign, TextAlignAll, TextAlignLast, TextAutospace,
    TextCombineUpright, TextDecorationColor, TextDecorationInset, TextDecorationLine,
    TextDecorationShorthand, TextDecorationSkipInk, TextDecorationSkipSpaces, TextDecorationStyle,
    TextDecorationThickness, TextEmphasisFill, TextEmphasisHEdge, TextEmphasisPosition,
    TextEmphasisShape, TextEmphasisShorthand, TextEmphasisStyle, TextEmphasisVEdge,
    TextIndentLength, TextIndentValue, TextJustify, TextOrientation, TextShadowColor,
    TextShadowItem, TextSpacingShorthand, TextSpacingTrim, TextTransform, TextUnderlineOffset,
    TextUnderlinePosition, TextWrapMode, TextWrapStyle, TransformFunction, UnicodeBidi,
    VerticalAlign, Visibility, VisualBox, WhiteSpace, WhiteSpaceCollapse, WordBreak,
    WordSpaceTransform, WordSpacingValue, WritingMode, ZIndexValue,
};
use crate::property::{LengthPercentageOrCalc, PaddingValue};
use crate::resolve::{ComputedLength, ComputedLineHeight};
use crate::resolve::{ComputedLengthPercentageOrAuto, ComputedLengthPercentageOrCalc};
use crate::ruletree::build_rule_tree;
use crate::test_dom::TestDoc;
use std::sync::Arc;

#[test]
fn invalid_or_never_matching_paper_query_arms_keep_page_size() {
    for prelude in [
        "print, (width:red)",
        "print, (width:clamp(1px))",
        "print, (width:1px/2)",
        "print, (device-width:1px/2)",
        "print, projection and (width:1px)",
    ] {
        let result = page(
            &format!("@media {prelude}{{@page{{size:300px 200px;margin:10px}}}}"),
            &ComputedValues::initial(),
        );
        assert_eq!(
            result.size(),
            Some(PageSize::Lengths {
                width: Length::Px(300.0),
                height: Length::Px(200.0)
            }),
            "{prelude}"
        );
    }
}

const RED: CssColor = CssColor {
    r: 255,
    g: 0,
    b: 0,
    a: 255,
};

#[test]
fn page_and_margin_currentcolor_keep_the_inherited_syntax_class() {
    for modern in [false, true] {
        let mut root = ComputedValues::initial();
        root.color = RED;
        root.color_modern = modern;
        for page_color in [
            "",
            "color:currentcolor;",
            "color:light-dark(currentcolor,blue);",
            "color:inherit;",
            "color:unset;",
            "color:var(--missing);",
        ] {
            let result = page(
                &format!("@page{{{page_color}@top-center{{content:'X';color:currentcolor}}}}"),
                &root,
            );
            let rule = result
                .cascade_margin_box(PageMarginBoxSlot::TopCenter)
                .unwrap();
            let computed = result.margin_box_style(&rule, None);
            assert_eq!(computed.color, RED, "{page_color}");
            assert_eq!(
                computed.color_modern, modern,
                "{page_color}, inherited modern={modern}"
            );
        }
    }
}

fn page_image_interpolation(
    image: &BackgroundImage,
) -> crate::property::GradientColorInterpolation {
    use crate::property::Gradient;
    let BackgroundImage::Gradient(gradient) = image else {
        panic!("expected gradient")
    };
    match &**gradient {
        Gradient::Linear(g) => g.interpolation,
        Gradient::Radial(g) => g.interpolation,
        Gradient::Conic(g) => g.interpolation,
    }
}

#[test]
fn page_images_settle_currentcolor_interpolation_without_margin_rules() {
    use crate::property::MixColorSpace;
    for (color, default_space) in [
        ("red", MixColorSpace::Srgb),
        ("color(srgb 1 0 0)", MixColorSpace::Oklab),
    ] {
        for (image, explicit_space) in [
            ("linear-gradient(currentcolor,blue)", None),
            ("radial-gradient(currentcolor,blue)", None),
            ("conic-gradient(currentcolor,blue)", None),
            ("image-set(linear-gradient(currentcolor,blue) 1x)", None),
            (
                "linear-gradient(in srgb,currentcolor,blue)",
                Some(MixColorSpace::Srgb),
            ),
            (
                "linear-gradient(in oklab,currentcolor,blue)",
                Some(MixColorSpace::Oklab),
            ),
            (
                "linear-gradient(currentcolor,color(srgb 0 0 1))",
                Some(MixColorSpace::Oklab),
            ),
        ] {
            let result = page(
                &format!("@page{{color:{color};background-image:{image};border-image:{image} 1}}"),
                &ComputedValues::initial(),
            );
            for image in [
                match &result.declarations()[&PropertyKey::BackgroundImage] {
                    PropertyValue::BackgroundImage(images) => &images[0],
                    other => panic!("expected background, got {other:?}"),
                },
                match &result.declarations()[&PropertyKey::BorderImageSource] {
                    PropertyValue::BorderImageSource(image) => image,
                    other => panic!("expected border image, got {other:?}"),
                },
            ] {
                let interpolation = page_image_interpolation(image);
                assert_eq!(
                    interpolation.color_space,
                    explicit_space.unwrap_or(default_space),
                    "{color}, {image:?}"
                );
                assert!(!interpolation.follows_current_color);
            }
        }
    }
}

#[test]
fn margin_color_syntax_obeys_overrides_defaulting_and_invalid_values() {
    use crate::property::MixColorSpace;
    for (page_color, inherited_modern) in [("red", false), ("color(srgb 1 0 0)", true)] {
        for (margin_color, modern) in [
            ("red", false),
            ("color(srgb 1 0 0)", true),
            ("currentcolor", inherited_modern),
            ("light-dark(currentcolor,blue)", inherited_modern),
            ("inherit", inherited_modern),
            ("unset", inherited_modern),
            ("initial", false),
            ("revert", inherited_modern),
            ("var(--missing)", inherited_modern),
        ] {
            for image in [
                "linear-gradient(currentcolor,blue)",
                "radial-gradient(currentcolor,blue)",
                "conic-gradient(currentcolor,blue)",
                "image-set(linear-gradient(currentcolor,blue) 1x)",
            ] {
                let result = page(
                    &format!(
                        "@page{{color:{page_color};@top-center{{content:'X';color:{margin_color};background-image:{image};border-image:{image} 1}}}}"
                    ),
                    &ComputedValues::initial(),
                );
                let rule = result
                    .cascade_margin_box(PageMarginBoxSlot::TopCenter)
                    .unwrap();
                let computed = result.margin_box_style(&rule, None);
                assert_eq!(
                    computed.color_modern, modern,
                    "page={page_color}, margin={margin_color}"
                );
                let expected = if modern {
                    MixColorSpace::Oklab
                } else {
                    MixColorSpace::Srgb
                };
                for image in [
                    &computed.background_layers()[0].image,
                    &computed.border_image.source,
                ] {
                    let interpolation = page_image_interpolation(image);
                    assert_eq!(
                        interpolation.color_space, expected,
                        "page={page_color}, margin={margin_color}"
                    );
                    assert!(!interpolation.follows_current_color);
                }
            }
        }
    }
}

#[test]
fn page_border_gradient_stops_keep_page_and_root_font_bases() {
    use crate::property::Gradient;
    let mut root = ComputedValues::initial();
    root.font_size = ComputedLength(10.0);
    root.line_height = ComputedLineHeight::Number(3.0);
    for (unit, pixels) in [("1em", 20.0), ("1rem", 10.0), ("1lh", 40.0), ("1rlh", 30.0)] {
        let result = page(
            &format!(
                "@page{{font-size:20px;line-height:2;color:color(srgb 1 0 0);border-image:linear-gradient(currentcolor {unit},blue) 1}}"
            ),
            &root,
        );
        let image = result.border_image().unwrap();
        let BackgroundImage::Gradient(gradient) = image.source else {
            panic!("expected gradient")
        };
        let Gradient::Linear(gradient) = &*gradient else {
            panic!("expected linear gradient")
        };
        assert_eq!(
            gradient.stops[0].position,
            Some(LengthPercentageOrCalc::Length(Length::Px(pixels))),
            "{unit}"
        );
    }
}

#[test]
fn page_context_currentcolor_uses_page_color() {
    let mut root = ComputedValues::initial();
    root.color = BLUE;
    let result = page(
        "@page { color: color-mix(in srgb, currentcolor, red); background-color: currentcolor }",
        &root,
    );
    let purple = CssColor {
        r: 128,
        g: 0,
        b: 128,
        a: 255,
    };
    assert_eq!(
        result.declarations.get(&PropertyKey::Color),
        Some(&PropertyValue::ModernColor(purple))
    );
    assert_eq!(
        result.declarations.get(&PropertyKey::BackgroundColor),
        Some(&PropertyValue::BackgroundColor(purple))
    );
}

#[test]
fn margin_context_currentcolor_resolves_after_its_own_color() {
    for (declarations, expected) in [
        ("background-color:currentcolor;color:blue", BLUE),
        ("color:blue;background-color:currentcolor", BLUE),
        (
            "background-color:currentcolor;color:color-mix(in srgb,currentcolor,blue)",
            CssColor {
                r: 128,
                g: 0,
                b: 128,
                a: 255,
            },
        ),
    ] {
        let result = page(
            &format!("@page{{color:red;@top-center{{content:'X';{declarations}}}}}"),
            &ComputedValues::initial(),
        );
        let margin = result
            .cascade_margin_box(PageMarginBoxSlot::TopCenter)
            .unwrap();
        assert!(
            margin
                .declarations
                .iter()
                .any(|declaration| declaration.value.element_color() == Some(expected))
        );
        assert!(
            margin
                .declarations
                .iter()
                .any(|declaration| declaration.value == PropertyValue::BackgroundColor(expected))
        );
    }
    let result = page(
        "@page{@top-center{content:'X';background-color:currentcolor}}",
        &ComputedValues::initial(),
    );
    let margin = result
        .cascade_margin_box(PageMarginBoxSlot::TopCenter)
        .unwrap();
    assert!(margin.declarations.iter().any(|declaration| declaration.value == PropertyValue::BackgroundColor(CssColor::BLACK)));
}

#[test]
fn margin_background_inherits_the_page_color_expression() {
    for (page_background, expected) in [
        ("currentcolor", BLUE),
        (
            "color-mix(in srgb,currentcolor,white)",
            CssColor {
                r: 128,
                g: 128,
                b: 255,
                a: 255,
            },
        ),
    ] {
        let result = page(
            &format!(
                "@page{{color:red;background:{page_background};@top-center{{content:'X';color:blue;background-color:inherit}}}}"
            ),
            &ComputedValues::initial(),
        );
        let margin = result
            .cascade_margin_box(PageMarginBoxSlot::TopCenter)
            .unwrap();
        assert!(
            margin
                .declarations
                .iter()
                .any(|declaration| declaration.value == PropertyValue::BackgroundColor(expected)),
            "{page_background}: {:?}, page source: {:?}",
            margin.declarations,
            result.margin_box_inheritance.background_color_expression
        );
    }
}

#[test]
fn root_page_and_margin_keep_inherited_background_color_symbolic() {
    let mut root = ComputedValues::initial();
    root.color = RED;
    root.background_color = RED;
    root.background_color_expression = Some("currentcolor".into());
    let result = page(
        "@page{color:blue;background-color:inherit;@top-center{content:'X';color:green;background-color:inherit}}",
        &root,
    );
    assert_eq!(
        result.declarations.get(&PropertyKey::BackgroundColor),
        Some(&PropertyValue::BackgroundColor(BLUE))
    );
    let margin = result
        .cascade_margin_box(PageMarginBoxSlot::TopCenter)
        .unwrap();
    assert!(
        margin
            .declarations
            .iter()
            .any(|declaration| declaration.value == PropertyValue::BackgroundColor(GREEN))
    );
    for defaulting in ["initial", "unset"] {
        let result = page(
            &format!(
                "@page{{color:blue;background-color:inherit;@top-center{{content:'X';color:green;background-color:{defaulting}}}}}"
            ),
            &root,
        );
        let margin = result
            .cascade_margin_box(PageMarginBoxSlot::TopCenter)
            .unwrap();
        assert!(
            margin
                .declarations
                .iter()
                .any(|declaration| declaration.value
                    == PropertyValue::BackgroundColor(CssColor::TRANSPARENT))
        );
    }
}

#[test]
fn margin_box_font_size_lh_uses_page_line_height_and_rlh_uses_root() {
    let root = ComputedValues {
        font_size: ComputedLength(10.0),
        line_height: ComputedLineHeight::Length(ComputedLength(20.0)),
        ..ComputedValues::initial()
    };

    for (font_size, expected) in [("1lh", 40.0), ("calc(1lh + 1px)", 41.0), ("1rlh", 20.0)] {
        let result = page(
            &format!(
                "@page {{ line-height: 40px; @top-center {{ content: 'x'; font-size: {font_size} }} }}"
            ),
            &root,
        );
        let rule = result
            .cascade_margin_box(PageMarginBoxSlot::TopCenter)
            .expect("top-center margin box");
        assert_eq!(
            result.margin_box_style(&rule, None).font_size,
            ComputedLength(expected),
            "font-size: {font_size}",
        );
    }
}

const BLUE: CssColor = CssColor {
    r: 0,
    g: 0,
    b: 255,
    a: 255,
};
const GREEN: CssColor = CssColor {
    r: 0,
    g: 128,
    b: 0,
    a: 255,
};

fn color_of(result: &PageCascadeResult) -> Option<CssColor> {
    match result.declarations().get(&PropertyKey::Color) {
        Some(PropertyValue::Color(c)) => Some(*c),
        _ => None,
    }
}

#[test]
fn cascade_page_empty_rule_tree_returns_empty() {
    let tree = RuleTree::empty();
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert!(result.declarations().is_empty());
}

#[test]
fn cascade_page_default_selector_matches_every_page() {
    // `@page { color: red }` has an empty prelude → matches every page.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { color: red }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(RED));
}

#[test]
fn cascade_page_descriptor_size_uses_page_selector_specificity() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { size: 300px 50px }", Origin::Author);
    tree.add_stylesheet("@page :first { size: 400px 60px }", Origin::Author);
    let query = PageContextQuery {
        is_first: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(400.0),
            height: Length::Px(60.0),
        })
    );
}

#[test]
fn cascade_page_descriptor_size_uses_important_and_source_order() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { size: 300px !important }", Origin::Author);
    tree.add_stylesheet("@page { size: 400px }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(300.0),
            height: Length::Px(300.0),
        })
    );

    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { size: 300px }", Origin::Author);
    tree.add_stylesheet("@page { size: 400px }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(400.0),
            height: Length::Px(400.0),
        })
    );
}

#[test]
fn cascade_page_descriptor_marks_bleed_and_margin_boxes_are_exposed() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
            "@page { marks: crop cross; bleed: 6pt; @top-left { content: \"A\" } @top-left { content: \"B\" } }",
            Origin::Author,
        );
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(
        result.marks(),
        Some(PageMarks::Marks {
            crop: true,
            cross: true
        })
    );
    assert_eq!(result.bleed(), Some(PageBleed::Length(Length::Px(8.0))));
    assert_eq!(result.margin_boxes().len(), 2);
    assert_eq!(result.margin_boxes()[0].slot, PageMarginBoxSlot::TopLeft);
    assert_eq!(result.margin_boxes()[1].slot, PageMarginBoxSlot::TopLeft);
    assert_eq!(result.margin_boxes()[0].declarations.len(), 1);
    assert_eq!(result.margin_boxes()[1].declarations.len(), 1);
}

#[test]
fn cascade_page_orientation_descriptor_follows_page_selector_cascade() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { page-orientation: rotate-left } @page :first { page-orientation: ROTATE-RIGHT } \
         @page { page-orientation: sideways } @page { page-orientation: upright extra }",
        Origin::Author,
    );
    let first = PageContextQuery {
        is_first: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &first, PageInheritance::LegacyInitialValues);
    assert_eq!(result.page_orientation(), Some(PageRotation::RotateRight));
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(result.page_orientation(), Some(PageRotation::RotateLeft));

    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { margin: 0 }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(result.page_orientation(), None);
}

#[test]
fn cascade_page_margin_box_source_order_and_selector_metadata_are_retained() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { @top-left { content: \"A\" } }", Origin::Author);
    tree.add_stylesheet(
        "@page :first { @top-left { content: \"B\" } }",
        Origin::Author,
    );
    let query = PageContextQuery {
        is_first: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    let boxes = result.margin_boxes();
    assert_eq!(boxes.len(), 2);
    assert!(boxes[0].source_order < boxes[1].source_order);
    assert_eq!(boxes[0].specificity, (0, 0, 0));
    assert_eq!(boxes[1].specificity, (0, 1, 0));
    assert_eq!(boxes[0].origin, Origin::Author);
    assert_eq!(boxes[1].origin, Origin::Author);
}

#[test]
fn cascade_page_descriptor_named_and_auto_values_stay_typed() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { size: A4 landscape; bleed: auto }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(
        result.size(),
        Some(PageSize::Named {
            keyword: Some(PageSizeKeyword::A4),
            orientation: Some(PageOrientation::Landscape),
        })
    );
    assert_eq!(result.bleed(), Some(PageBleed::Auto));
}

#[test]
fn cascade_page_descriptor_relative_size_uses_page_font_size() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { font-size: 20px; size: 2em 3em }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(40.0),
            height: Length::Px(60.0),
        })
    );
}

#[test]
fn cascade_page_named_rule_does_not_apply_to_unnamed_page() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page my-cover { color: red }", Origin::Author);
    let query = PageContextQuery {
        page_name: None,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert!(color_of(&result).is_none());
}

// ── Verification 1: origin cascade (Author > UA for normal) ─────────────
// Spec: CSS Cascading L4 §"Cascade Origin" — Normal author declarations
// beat normal user-agent declarations.

#[test]
fn cascade_page_author_normal_beats_ua_normal() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { color: red }", Origin::UserAgent);
    tree.add_stylesheet("@page { color: blue }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(BLUE));
}

#[test]
fn cascade_page_author_normal_beats_ua_normal_regardless_of_stylesheet_add_order() {
    // Author added first, UA second — origin rank (not source order) still
    // makes Author win because UA-normal rank < Author-normal rank
    // (`cascade_rank` doc has the exact values).
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { color: blue }", Origin::Author);
    tree.add_stylesheet("@page { color: red }", Origin::UserAgent);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(BLUE));
}

// ── Verification 2: !important reversal (UA-important > Author-important) ─
// Spec: CSS Cascading L4 §"Cascade Origin". See module docstring for the
// task-prose divergence note.

#[test]
fn cascade_page_important_ua_beats_important_author() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { color: red !important }", Origin::UserAgent);
    tree.add_stylesheet("@page { color: blue !important }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(RED));
}

#[test]
fn cascade_page_important_author_beats_normal_ua_and_author() {
    // rank(Author, important) > rank(Author, normal) > rank(UA, normal)
    // (`cascade_rank` doc has the exact values).
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { color: green }", Origin::UserAgent);
    tree.add_stylesheet("@page { color: blue }", Origin::Author);
    tree.add_stylesheet("@page { color: red !important }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(RED));
}

// ── Verification 3: pseudo-page specificity (:first > :left) ─────────────
// Spec: `@page :first` = (0,1,0), `@page :left` = (0,0,1). (0,1,0) > (0,0,1).

#[test]
fn cascade_page_first_beats_left_by_specificity() {
    // Query is both :first AND :left (first page happens to also be a
    // left/verso page). Both rules match; :first must win.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page :left { color: red } @page :first { color: blue }",
        Origin::Author,
    );
    let query = PageContextQuery {
        is_first: true,
        is_left: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(BLUE));
}

#[test]
fn cascade_page_first_beats_left_regardless_of_source_order() {
    // Reverse source order — specificity (rank tier 2) still dominates
    // source order (rank tier 3).
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page :first { color: blue } @page :left { color: red }",
        Origin::Author,
    );
    let query = PageContextQuery {
        is_first: true,
        is_left: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(BLUE));
}

// ── Verification 4: named ident selectivity (named > unnamed) ────────────
// Spec: `@page named` = (1,0,0), `@page` = (0,0,0). (1,0,0) > (0,0,0).

#[test]
fn cascade_page_named_ident_beats_unnamed() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: red } @page cover { color: blue }",
        Origin::Author,
    );
    let query = PageContextQuery {
        page_name: Some(Atom::from("cover")),
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(BLUE));
}

#[test]
fn cascade_page_named_ident_case_sensitive() {
    // Cover (rule) vs cover (query) — <custom-ident> is case-sensitive
    // per CSS Values L4 §4.2, so the rule must NOT match. Falls back
    // to the unnamed rule.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: red } @page Cover { color: blue }",
        Origin::Author,
    );
    let query = PageContextQuery {
        page_name: Some(Atom::from("cover")),
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(RED));
}

#[test]
fn cascade_page_named_ident_auto_never_matches_reserved_keyword() {
    // CSS Paged Media L3 §"Page selectors" (`#page-selectors`):
    //   "A page type name of auto (ASCII case-insensitive) does not
    //    make the rule invalid, but must never match."
    // Even with `query.page_name = Some("auto")` — the strongest form
    // of the rule where a naive byte-equality compare would match —
    // the `@page auto` rule must be excluded from the cascade, so the
    // unnamed fallback (red) wins over the named-auto rule (blue).
    // This is the "rule was excluded" proof shape.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: red } @page auto { color: blue }",
        Origin::Author,
    );
    let query = PageContextQuery {
        page_name: Some(Atom::from("auto")),
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(RED));
}

#[test]
fn cascade_page_named_ident_auto_case_insensitive_reserved_keyword() {
    // Same spec sentence, ASCII case-insensitive half: `Auto` and
    // `AUTO` are equally reserved and must never match. Every named
    // rule below is excluded, so the unnamed fallback (red) wins
    // regardless of the query's own casing.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: red } \
             @page Auto { color: blue } \
             @page AUTO { color: green }",
        Origin::Author,
    );
    let query = PageContextQuery {
        page_name: Some(Atom::from("Auto")),
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(RED));
}

// ── Verification 5: named-page cascade produces named-page declarations ──
// Verification target: `(page_name=Some("landscape_a3"), page_index=0,
// is_first=true)` — the winning declarations must come from the named-page
// rule. Property proxy: `color` (already supported, and cascaded through
// `PageCascadeResult`). `size` is parsed now (`PageRule::size_declarations`
// / `PageSize`) but has no cascade winner-selection wired yet, so it
// isn't a usable proxy for *this* test's specificity-tie-break target;
// `margin` *is* both parsed and cascaded but `color` keeps this test
// focused on selector specificity rather than on length resolution, which
// the phase 3 tests cover. The named-page
// rule wins because its specificity `(1, 1, 0)` beats every non-named
// alternative under the L3 §"Cascading and page context" tuple.

#[test]
fn cascade_page_named_page_first_page_declarations_win_over_alternatives() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: red } \
             @page :first { color: green } \
             @page landscape_a3:first { color: blue } \
             @page other-page { color: red }",
        Origin::Author,
    );
    let query = PageContextQuery {
        page_name: Some(Atom::from("landscape_a3")),
        is_first: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(BLUE));
}

// ── Additional coverage: OR over entries, AND over pseudos, source order ─

#[test]
fn cascade_page_comma_list_or_semantics() {
    // `@page :first, :left` — comma-separated list is OR. Only :left
    // matches this query, but the rule still contributes.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page :first, :left { color: blue }", Origin::Author);
    let query = PageContextQuery {
        is_left: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(BLUE));
}

#[test]
fn cascade_page_compound_pseudo_and_semantics_requires_all_match() {
    // `@page :first:left` — compound AND. Query has :first only.
    // Rule does NOT match — falls back to nothing (no rule applies).
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page :first:left { color: blue }", Origin::Author);
    let query = PageContextQuery {
        is_first: true,
        is_left: false,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert!(color_of(&result).is_none());
}

#[test]
fn cascade_page_compound_pseudo_matches_when_all_conditions_true() {
    // Same rule, now query has both is_first + is_left.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page :first:left { color: blue }", Origin::Author);
    let query = PageContextQuery {
        is_first: true,
        is_left: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(BLUE));
}

#[test]
fn cascade_page_source_order_tiebreak_later_wins() {
    // Two rules of equal (rank, specificity) — later source_order wins
    // per CSS Cascading L4 §6.1
    // <https://www.w3.org/TR/css-cascade-4/#cascade-sort> "Order of
    // Appearance", sibling of style-rule
    // `cascade::tests::source_order_tiebreak_later_wins`.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page :first { color: red } @page :first { color: blue }",
        Origin::Author,
    );
    let query = PageContextQuery {
        is_first: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(BLUE));
}

#[test]
fn cascade_page_later_duplicate_in_same_rule_wins() {
    // Sibling of `cascade::tests::later_duplicate_in_same_rule_wins`:
    // within a single rule, later declarations of the same property win.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { color: red; color: blue }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(BLUE));
}

#[test]
fn cascade_page_specificity_examples_from_spec() {
    // Directly encode the spec's own examples:
    //   @page { }        → (0,0,0)
    //   @page :left { }  → (0,0,1)
    //   @page :first { } → (0,1,0)
    //   @page artsy { }  → (1,0,0)
    // Winner order: artsy > :first > :left > default when all match.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: red } \
             @page :left { color: red } \
             @page :first { color: red } \
             @page artsy { color: blue }",
        Origin::Author,
    );
    let query = PageContextQuery {
        page_name: Some(Atom::from("artsy")),
        is_first: true,
        is_left: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(BLUE));
}

#[test]
fn cascade_page_blank_pseudo_contributes_to_g_component() {
    // `:blank` counts toward `g` (same tier as `:first`) per L3 spec.
    // `@page :blank` = (0,1,0) > `@page :left` = (0,0,1).
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page :left { color: red } @page :blank { color: blue }",
        Origin::Author,
    );
    let query = PageContextQuery {
        is_left: true,
        is_blank: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(BLUE));
}

#[test]
fn cascade_page_right_pseudo_contributes_to_h_component() {
    // `:right` = (0,0,1) — same tier as `:left`. Source order tiebreak.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page :right { color: red }", Origin::Author);
    let query = PageContextQuery {
        is_right: true,
        ..Default::default()
    };
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(color_of(&result), Some(RED));
}

#[test]
fn cascade_page_specificity_ordering_derived_ord() {
    // Direct assertion on the `PageSpecificity` `Ord` derivation ensures
    // the derive-order (f, g, h) matches the spec's tuple ordering.
    let default_spec = PageSpecificity { f: 0, g: 0, h: 0 };
    let left = PageSpecificity { f: 0, g: 0, h: 1 };
    let first = PageSpecificity { f: 0, g: 1, h: 0 };
    let named = PageSpecificity { f: 1, g: 0, h: 0 };
    assert!(default_spec < left);
    assert!(left < first);
    assert!(first < named);
}

#[test]
fn cascade_page_multiple_properties_all_win_independently() {
    // Regression: winner selection is per-property. Two rules setting
    // different properties both contribute.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: red } @page { font-weight: 700 }",
        Origin::Author,
    );
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(RED));
    assert_eq!(
        result.declarations().get(&PropertyKey::FontWeight),
        Some(&PropertyValue::FontWeight(FontWeightValue::Absolute(700.0)))
    );
}

#[test]
fn cascade_page_font_variation_settings_canonicalizes_computed_value() {
    let root = ComputedValues::initial();
    let result = page(
        "@page { font-variation-settings: \"wght\" 700, \"wdth\" 200, \"wght\" 640 }",
        &root,
    );

    assert_eq!(
        result
            .declarations()
            .get(&PropertyKey::FontVariationSettings),
        Some(&PropertyValue::FontVariationSettings(
            FontVariationSettings::Settings(
                vec![
                    FontVariationSetting {
                        tag: "wdth".into(),
                        value: 200.0,
                    },
                    FontVariationSetting {
                        tag: "wght".into(),
                        value: 640.0,
                    },
                ]
                .into()
            )
        ))
    );
}

#[test]
fn cascade_page_font_feature_settings_canonicalizes_computed_value() {
    let root = ComputedValues::initial();
    let result = page(
        r#"@page { font-feature-settings: "kern" 1, "liga" 0, "kern" 0 }"#,
        &root,
    );

    assert_eq!(
        result.declarations().get(&PropertyKey::FontFeatureSettings),
        Some(&PropertyValue::FontFeatureSettings(
            FontFeatureSettings::Features(
                vec![
                    FontFeatureSetting {
                        tag: *b"kern",
                        value: 0,
                    },
                    FontFeatureSetting {
                        tag: *b"liga",
                        value: 0,
                    },
                ]
                .into()
            )
        ))
    );
}

#[test]
fn cascade_page_margin_box_declarations_do_not_enter_the_page_context_cascade() {
    // `PageCascadeResult`'s doc states the margin-box at-rules are
    // "similarly absent" from a `cascade_page` result — this pins that
    // claim directly. A `@top-left` block declaring `color: blue` must
    // not affect (nor even appear alongside) the page context's own
    // `color: red` — the two are separate declaration bags
    // (`PageRule::declarations` vs `PageRule::margin_box_rules`), and
    // only the former is cascaded by this function. This is the
    // invariant a future margin-box cascade integration must preserve: the
    // page context's own cascade result must stay unaffected by what a
    // nested margin-box at-rule declares.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: red; @top-left { color: blue } }",
        Origin::Author,
    );
    // Confirm the `@top-left { color: blue }` block was actually parsed
    // and kept (not silently dropped) before asserting it stays out of
    // the cascade result below — otherwise a regression that dropped
    // margin-box at-rules entirely would make this test pass for the
    // wrong reason.
    assert_eq!(tree.page_rules[0].margin_box_rules.len(), 1);
    assert_eq!(
        tree.page_rules[0].margin_box_rules[0].slot,
        PageMarginBoxSlot::TopLeft
    );
    assert_eq!(tree.page_rules[0].margin_box_rules[0].declarations.len(), 1);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(RED));
}

// ── page context inheritance: relative font-weight resolution ───────────
//
// CSS Paged Media 3 §6 "Page Properties"
// <https://www.w3.org/TR/css-page-3/#page-properties>:
//   "As with elements in the document, both the page context and the margin
//    context have a computed value for every property … page-margin boxes
//    inherit from the page context. The page context inherits from the root
//    element. However, since the previous revision of CSS Paged Media Level
//    3 did not specify this point, an implementation that sets inherited
//    properties in the page context to their initial values (as for the root
//    element) is also conformant …"
//
// Table rows come from CSS Fonts 4 §2.2.1 "Relative Weights"
// <https://www.w3.org/TR/css-fonts-4/#relative-weights>; the table itself is
// pinned exhaustively by `cascade::tests::
// font_weight_bolder_lighter_table_all_six_rows`. What these tests check is the
// **integration**: that `cascade_page` resolves against its `PageInheritance`
// argument at all, and which weight it uses as the inherited value
// (before
// this was wired up, `FontWeightValue::Bolder` parked unresolved in the public
// `declarations` map).

/// The two inheritance variants produce distinct results for relative
/// font weights under the same page rule.
#[test]
fn cascade_page_from_root_and_legacy_initial_values_diverge_for_relative_font_weight() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { font-weight: bolder }", Origin::Author);
    let root = root_with_weight(700.0);

    let from_root = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
    );
    let legacy = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );

    assert_eq!(
        from_root.declarations().get(&PropertyKey::FontWeight),
        Some(&PropertyValue::FontWeight(FontWeightValue::Absolute(900.0))),
        "`FromRoot(700)` must resolve `bolder` against the supplied root weight"
    );
    assert_eq!(
        legacy.declarations().get(&PropertyKey::FontWeight),
        Some(&PropertyValue::FontWeight(FontWeightValue::Absolute(700.0))),
        "`LegacyInitialValues` must resolve `bolder` against the initial \
             weight (400), not the root's 700"
    );
}

/// Root [`ComputedValues`] with `font-weight: w`, everything else initial.
fn root_with_weight(w: f32) -> ComputedValues {
    ComputedValues {
        font_weight: w,
        ..ComputedValues::initial()
    }
}

/// Cascade `@page { font-weight: <decl> }` with `inheritance` as the page
/// context's inheritance parent and return the resolved absolute weight
/// from `declarations`. `PageInheritance::LegacyInitialValues` selects the
/// L3 legacy exception (resolution against the initial values — see
/// [`PageInheritance`]).
///
/// Panics unless the winner is an already-resolved `Absolute` — a relative
/// keyword surviving into the public map is exactly the regression
/// documented above.
fn page_font_weight(decl: &str, inheritance: PageInheritance<'_>) -> f32 {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(&format!("@page {{ font-weight: {decl} }}"), Origin::Author);
    let result = cascade_page(&tree, &PageContextQuery::default(), inheritance);
    match result.declarations().get(&PropertyKey::FontWeight) {
        Some(PropertyValue::FontWeight(FontWeightValue::Absolute(w))) => *w,
        Some(other) => panic!(
            "regression: an unresolved font-weight value \
                 reached the public PageCascadeResult.declarations — expected \
                 FontWeight(Absolute(_)), got {other:?}"
        ),
        None => panic!(
            "no font-weight winner in PageCascadeResult.declarations for \
                 `@page {{ font-weight: {decl} }}` — the declaration failed to \
                 parse or the cascade dropped it (this is *not* the \
                 relative-font-weight resolution path)"
        ),
    }
}

#[test]
fn cascade_page_font_weight_bolder_resolves_against_root_computed_weight() {
    // All six `bolder` rows of the CSS Fonts 4 §2.2.1 table, selected by the
    // *root element's* computed weight (the page context's inheritance
    // parent per CSS Page 3 §6).
    let bolder = |root_w| {
        page_font_weight(
            "bolder",
            PageInheritance::FromRoot(&root_with_weight(root_w)),
        )
    };
    assert_eq!(bolder(50.0), 400.0, "w < 100 row");
    assert_eq!(bolder(100.0), 400.0, "100 <= w < 350 row");
    assert_eq!(bolder(400.0), 700.0, "350 <= w < 550 row");
    assert_eq!(bolder(700.0), 900.0, "550 <= w < 750 row");
    assert_eq!(bolder(800.0), 900.0, "750 <= w < 900 row");
    assert_eq!(
        bolder(1000.0),
        1000.0,
        "900 <= w row is no-change: must stay 1000, not clamp to 900"
    );
}

#[test]
fn cascade_page_font_weight_lighter_resolves_against_root_computed_weight() {
    // Same six rows, `lighter` column.
    let lighter = |root_w| {
        page_font_weight(
            "lighter",
            PageInheritance::FromRoot(&root_with_weight(root_w)),
        )
    };
    assert_eq!(
        lighter(50.0),
        50.0,
        "w < 100 row is no-change: must stay 50, not rise to 100"
    );
    assert_eq!(lighter(100.0), 100.0, "100 <= w < 350 row");
    assert_eq!(lighter(400.0), 100.0, "350 <= w < 550 row");
    assert_eq!(lighter(700.0), 400.0, "550 <= w < 750 row");
    assert_eq!(lighter(800.0), 700.0, "750 <= w < 900 row");
    assert_eq!(lighter(1000.0), 700.0, "900 <= w row");
}

// ── font-size in the page context ───────────────────────────────────────
//
// CSS Page 3 §6 "Page Properties"
// <https://www.w3.org/TR/css-page-3/#page-properties> verbatim: "When used
// on the font-size property in the page context, they are relative to the
// font-size of the root element." `resolve_against_inherited` resolves it
// so the public `declarations` map carries an absolute `Length::Px`.

/// Cascade `@page { font-size: <decl> }` and return the resolved px value.
/// `PageInheritance::LegacyInitialValues` selects the L3 legacy exception
/// (resolution against the initial values — see [`PageInheritance`]).
///
/// Panics unless the winner is an already-absolutized `Length::Px` — a
/// font-relative unit surviving into the public map is the same class of
/// regression documented above for `FontWeightValue::Bolder`.
fn page_font_size_px(decl: &str, inheritance: PageInheritance<'_>) -> f32 {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(&format!("@page {{ font-size: {decl} }}"), Origin::Author);
    let result = cascade_page(&tree, &PageContextQuery::default(), inheritance);
    match result.declarations().get(&PropertyKey::FontSize) {
        Some(PropertyValue::FontSize(Length::Px(v))) => *v,
        Some(other) => panic!(
            "an unresolved font-size value reached the public \
                 PageCascadeResult.declarations — expected FontSize(Px(_)), \
                 got {other:?}"
        ),
        None => panic!(
            "no font-size winner in PageCascadeResult.declarations for \
                 `@page {{ font-size: {decl} }}`"
        ),
    }
}

/// Root [`ComputedValues`] with `font-size: px`, everything else initial.
fn root_with_font_size(px: f32) -> ComputedValues {
    ComputedValues {
        font_size: ComputedLength(px),
        ..ComputedValues::initial()
    }
}

/// The page context's `font-size` for `@page { <decls> }`, as the public declaration map and the
/// margin-box inheritance carry it.
fn page_font_size_with(decls: &str) -> f32 {
    page_font_size_over(&ComputedValues::initial(), decls)
}

/// [`page_font_size_with`] for a page whose root element computed to `root`.
fn page_font_size_over(root: &ComputedValues, decls: &str) -> f32 {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(&format!("@page {{ {decls} }}"), Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(root),
    );
    match result.declarations().get(&PropertyKey::FontSize) {
        Some(PropertyValue::FontSize(Length::Px(v))) => *v,
        other => panic!("expected FontSize(Px(_)), got {other:?}"),
    }
}

/// The root of `html { font-family: monospace }`: a keyword-derived `medium`
/// size when `keyword` is set, otherwise an explicit `font-size: <px>`.
fn monospace_root(px: f32, keyword: bool) -> ComputedValues {
    ComputedValues {
        font_family: Arc::new(vec![crate::property::FontFamilyName::generic("monospace")]),
        font_size: ComputedLength(px),
        font_size_keyword: keyword.then_some(crate::computed::FontSizeKeywordInfo::MEDIUM),
        font_size_keyword_basis: ComputedLength(px),
        ..ComputedValues::initial()
    }
}

#[test]
fn cascade_page_font_size_keyword_uses_the_monospace_medium() {
    // `medium` is 13px for the generic `monospace` family, so a keyword-derived
    // size scales that instead of 16px (`FontSizeKeywordInfo`).
    assert_eq!(
        page_font_size_with("font-family: monospace; font-size: 0.7em"),
        13.0 * 0.7
    );
    assert_eq!(
        page_font_size_with("font-family: monospace; font-size: 50%"),
        6.5
    );
    assert_eq!(
        page_font_size_with("font-family: monospace; font-size: medium"),
        13.0
    );
    assert_eq!(
        page_font_size_with("font-family: monospace; font-size: larger"),
        13.0 * 1.2
    );
    // Sizes that are not keyword-derived, and families that are not the lone
    // generic `monospace`, keep their pixels.
    assert_eq!(
        page_font_size_with("font-family: monospace; font-size: 20px"),
        20.0
    );
    assert_eq!(
        page_font_size_with("font-family: monospace, serif; font-size: 0.5em"),
        8.0
    );
    assert_eq!(page_font_size_with("font-size: 0.5em"), 8.0);
}

#[test]
fn cascade_page_font_size_keyword_follows_the_family_it_inherits() {
    use crate::property::AbsoluteFontSize;
    let small = AbsoluteFontSize::Small.px_for_medium(13.0);
    // The page inherits `monospace` from the root and declares only the size:
    // a keyword size is a multiple of the monospace `medium`, as on an element.
    for root in [monospace_root(13.0, true), monospace_root(20.0, false)] {
        assert_eq!(page_font_size_over(&root, "font-size: medium"), 13.0);
        assert_eq!(page_font_size_over(&root, "font-size: small"), small);
        assert_eq!(page_font_size_over(&root, "font-size: 12px"), 12.0);
    }
    // `em` and `%` scale the root's own size, keyword-derived or not.
    assert_eq!(
        page_font_size_over(&monospace_root(13.0, true), "font-size: 0.5em"),
        6.5
    );
    assert_eq!(
        page_font_size_over(&monospace_root(20.0, false), "font-size: 0.5em"),
        10.0
    );
    // Changing to another family goes back to the 16px `medium`.
    assert_eq!(
        page_font_size_over(
            &monospace_root(13.0, true),
            "font-family: serif; font-size: medium"
        ),
        16.0
    );
    // A family that leaves the size as phase 2 computed it adds no declaration.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { font-family: monospace }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&monospace_root(20.0, false)),
    );
    assert_eq!(result.declarations().get(&PropertyKey::FontSize), None);
}

#[test]
fn cascade_page_undeclared_font_size_stays_absent_but_follows_the_monospace_medium() {
    // The inherited `medium` becomes the monospace one, and `em` follows it,
    // but the declaration map still lists only what the page declared.
    for decls in [
        "font-family: monospace; padding-top: 1em",
        "font-family: monospace; font-size: var(--missing); padding-top: 1em",
    ] {
        let mut tree = RuleTree::empty();
        tree.add_stylesheet(&format!("@page {{ {decls} }}"), Origin::Author);
        let result = cascade_page(
            &tree,
            &PageContextQuery::default(),
            PageInheritance::FromRoot(&ComputedValues::initial()),
        );
        assert_eq!(
            result.declarations().get(&PropertyKey::FontSize),
            None,
            "{decls}"
        );
        assert_eq!(
            result.declarations().get(&PropertyKey::PaddingTop),
            Some(&PropertyValue::PaddingTop(
                LengthPercentageOrCalc::Length(Length::Px(13.0)).into()
            )),
            "{decls}"
        );
    }
}

/// The `font-size` of the `@top-center` box of `@page { <page>; @top-center {
/// content: 'x'; <margin> } }`.
fn margin_box_font_size_with(root: &ComputedValues, page: &str, margin: &str) -> f32 {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        &format!("@page {{ {page}; @top-center {{ content: 'x'; {margin} }} }}"),
        Origin::Author,
    );
    let page = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(root),
    );
    let rule = page
        .cascade_margin_box(PageMarginBoxSlot::TopCenter)
        .expect("top-center margin box");
    page.margin_box_style(&rule, None).font_size.0
}

#[test]
fn margin_box_rescales_a_keyword_page_font_size_when_it_changes_family() {
    let initial = ComputedValues::initial();
    // The page's `0.7em` of the monospace `medium` stays keyword-derived, so a
    // margin box back on a 16px-`medium` family rescales it, as a child
    // element would.
    assert_eq!(
        margin_box_font_size_with(
            &initial,
            "font-family: monospace; font-size: 0.7em",
            "font-family: serif"
        ),
        16.0 * 0.7
    );
    assert_eq!(
        margin_box_font_size_with(&initial, "font-family: monospace; font-size: 0.7em", ""),
        13.0 * 0.7
    );
    // The same holds when the keyword size is the same as phase 2 computed.
    assert_eq!(
        margin_box_font_size_with(
            &monospace_root(13.0, true),
            "font-size: 0.5em",
            "font-family: serif"
        ),
        8.0
    );
    // An explicit pixel size has no keyword to rescale.
    assert_eq!(
        margin_box_font_size_with(
            &initial,
            "font-family: monospace; font-size: 20px",
            "font-family: serif"
        ),
        20.0
    );
    // `inherit` and `unset` keep the keyword too; `initial` is the 16px `medium`.
    for keyword in ["inherit", "unset"] {
        assert_eq!(
            margin_box_font_size_with(
                &initial,
                "font-family: monospace; font-size: 0.7em",
                &format!("font-family: serif; font-size: {keyword}")
            ),
            16.0 * 0.7,
            "{keyword}"
        );
    }
    assert_eq!(
        margin_box_font_size_with(
            &initial,
            "font-family: monospace; font-size: 0.7em",
            "font-family: serif; font-size: initial"
        ),
        16.0
    );
}

#[test]
fn margin_box_inherits_the_monospace_keyword_page_font_size() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { font-family: monospace; font-size: 0.5em; \
         @top-center { content: 'x'; padding-top: 2em } }",
        Origin::Author,
    );
    let page = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&ComputedValues::initial()),
    );
    let rule = page
        .cascade_margin_box(PageMarginBoxSlot::TopCenter)
        .expect("top-center margin box");
    let style = page.margin_box_style(&rule, None);
    assert_eq!(style.font_size.0, 6.5);
    assert_eq!(style.padding.top.resolve(0.0), 13.0);
}

#[test]
fn css_wide_keywords_resolve_for_the_defaulting_table_in_the_page_and_its_margin_boxes() {
    // `text-transform` is inherited and `box-sizing` is not, so `unset` and
    // `inherit` part ways on the second.
    let mut root = ComputedValues::initial();
    root.text_transform = TextTransform::Uppercase;
    root.box_sizing = BoxSizing::BorderBox;
    let page = page(
        "@page { text-transform: inherit; box-sizing: inherit; \
         @top-left { content: 'x'; text-transform: inherit; box-sizing: inherit } \
         @top-center { content: 'x'; text-transform: initial; box-sizing: unset } \
         @top-right { content: 'x'; text-transform: unset; box-sizing: inherit } }",
        &root,
    );
    assert_eq!(
        page.declarations().get(&PropertyKey::TextTransform),
        Some(&PropertyValue::TextTransform(TextTransform::Uppercase))
    );
    assert_eq!(
        page.declarations().get(&PropertyKey::BoxSizing),
        Some(&PropertyValue::BoxSizing(BoxSizing::BorderBox))
    );
    let style = |slot| {
        let rule = page.cascade_margin_box(slot).expect("margin box");
        let style = page.margin_box_style(&rule, None);
        (style.text_transform, style.box_sizing)
    };
    assert_eq!(
        style(PageMarginBoxSlot::TopLeft),
        (TextTransform::Uppercase, BoxSizing::BorderBox)
    );
    assert_eq!(
        style(PageMarginBoxSlot::TopCenter),
        (TextTransform::None, BoxSizing::ContentBox)
    );
    assert_eq!(
        style(PageMarginBoxSlot::TopRight),
        (TextTransform::Uppercase, BoxSizing::BorderBox)
    );
}

#[test]
fn css_wide_keywords_lift_the_computed_shadow_transform_and_position_of_the_root() {
    use crate::resolve::{
        ComputedBoxShadowItem, ComputedCssPosition, ComputedCssPositionOffset, ComputedLength,
        ComputedLengthPercentage, ComputedLengthPercentageOrCalc, ComputedTransformFunction,
    };
    let start = |v| ComputedCssPositionOffset::Start(ComputedLengthPercentage::Px(v));
    let mut root = ComputedValues::initial();
    root.box_shadow = Arc::new(vec![ComputedBoxShadowItem {
        offset_x: ComputedLength(2.0),
        offset_y: ComputedLength(3.0),
        blur_radius: ComputedLength(4.0),
        spread_radius: ComputedLength(0.0),
        color: TextShadowColor::CurrentColor,
        inset: true,
    }]);
    root.transform = Arc::new(vec![ComputedTransformFunction::TranslateX(
        ComputedLengthPercentageOrCalc::Px(9.0),
    )]);
    root.object_position = ComputedCssPosition {
        horizontal: start(5.0),
        vertical: start(6.0),
    };
    // A margin box inherits from the page, and the page takes the root's
    // computed value only because it says `inherit` itself.
    let page = page(
        "@page { box-shadow: inherit; transform: inherit; object-position: inherit; \
         @top-left { content: 'x'; box-shadow: inherit; transform: inherit; \
                     object-position: inherit } \
         @top-center { content: 'x'; box-shadow: initial; transform: unset; \
                       object-position: initial } }",
        &root,
    );
    let style = |slot| {
        let rule = page.cascade_margin_box(slot).expect("margin box");
        page.margin_box_style(&rule, None)
    };
    let inherited = style(PageMarginBoxSlot::TopLeft);
    assert_eq!(inherited.box_shadow, root.box_shadow);
    assert_eq!(inherited.transform, root.transform);
    assert_eq!(inherited.object_position, root.object_position);
    let initial = style(PageMarginBoxSlot::TopCenter);
    assert!(initial.box_shadow.is_empty());
    assert!(initial.transform.is_empty());
    assert_eq!(
        initial.object_position,
        ComputedValues::initial().object_position
    );
}

#[test]
fn white_space_keywords_resolve_on_the_page_and_its_margin_boxes() {
    use crate::property::{TextWrapMode, WhiteSpace, WhiteSpaceCollapse};
    let mut root = ComputedValues::initial();
    root.white_space = WhiteSpace::Pre;
    root.white_space_collapse = WhiteSpaceCollapse::Preserve;
    root.text_wrap = TextWrapMode::Nowrap;
    root.effective_white_space_collapse = WhiteSpaceCollapse::Preserve;
    root.effective_text_wrap_mode = TextWrapMode::Nowrap;
    // A margin box inherits from the page, which takes the root's values only
    // because it says `inherit` itself.
    let page = page(
        "@page { white-space: inherit; white-space-collapse: inherit; text-wrap-mode: inherit; \
         @top-left { content: 'x'; white-space: inherit; white-space-collapse: inherit; \
                     text-wrap-mode: inherit } \
         @top-center { content: 'x'; white-space: initial; white-space-collapse: initial; \
                       text-wrap-mode: initial } }",
        &root,
    );
    let style = |slot| {
        let rule = page.cascade_margin_box(slot).expect("margin box");
        page.margin_box_style(&rule, None)
    };
    let declared = |style: &ComputedValues| {
        (
            style.white_space,
            style.white_space_collapse,
            style.text_wrap,
        )
    };
    assert_eq!(
        declared(&style(PageMarginBoxSlot::TopLeft)),
        (
            WhiteSpace::Pre,
            WhiteSpaceCollapse::Preserve,
            TextWrapMode::Nowrap
        )
    );
    assert_eq!(
        declared(&style(PageMarginBoxSlot::TopCenter)),
        (
            WhiteSpace::Normal,
            WhiteSpaceCollapse::Collapse,
            TextWrapMode::Wrap
        )
    );
}

#[test]
fn white_space_of_the_page_settles_the_effective_halves_a_margin_box_inherits() {
    use crate::property::{TextWrapMode, WhiteSpace, WhiteSpaceCollapse};
    let page = page(
        "@page { white-space: pre; \
         @top-left { content: 'x'; white-space: inherit } \
         @top-center { content: 'x'; white-space: pre-wrap; white-space-collapse: collapse } \
         @top-right { content: 'x'; white-space-collapse: inherit } \
         @bottom-left { content: 'x'; text-wrap: wrap } \
         @bottom-center { content: 'x'; white-space: pre-wrap; text-wrap: nowrap } \
         @bottom-right { content: 'x'; text-wrap-mode: wrap } \
         @left-top { content: 'x'; --w: wrap; text-wrap: var(--w) } }",
        &ComputedValues::initial(),
    );
    let style = |slot| {
        let rule = page.cascade_margin_box(slot).expect("margin box");
        page.margin_box_style(&rule, None)
    };
    let halves = |style: &ComputedValues| {
        (
            style.effective_white_space_collapse,
            style.effective_text_wrap_mode,
        )
    };
    let inherited = style(PageMarginBoxSlot::TopLeft);
    assert_eq!(inherited.white_space, WhiteSpace::Pre);
    assert_eq!(
        halves(&inherited),
        (WhiteSpaceCollapse::Preserve, TextWrapMode::Nowrap)
    );
    // The last declaration of each half wins, whichever form it takes.
    assert_eq!(
        halves(&style(PageMarginBoxSlot::TopCenter)),
        (WhiteSpaceCollapse::Collapse, TextWrapMode::Wrap)
    );
    assert_eq!(
        halves(&style(PageMarginBoxSlot::TopRight)),
        (WhiteSpaceCollapse::Preserve, TextWrapMode::Nowrap)
    );
    // `text-wrap` sets the mode half, so it settles that half by cascade order
    // against the legacy keyword and leaves the collapse half alone.
    assert_eq!(
        halves(&style(PageMarginBoxSlot::BottomLeft)),
        (WhiteSpaceCollapse::Preserve, TextWrapMode::Wrap)
    );
    assert_eq!(
        halves(&style(PageMarginBoxSlot::BottomCenter)),
        (WhiteSpaceCollapse::Preserve, TextWrapMode::Nowrap)
    );
    assert_eq!(
        halves(&style(PageMarginBoxSlot::BottomRight)),
        (WhiteSpaceCollapse::Preserve, TextWrapMode::Wrap)
    );
    // A `text-wrap` written with `var()` stays one declaration with both
    // longhands, and sets the mode half like the longhand does.
    assert_eq!(
        halves(&style(PageMarginBoxSlot::LeftTop)),
        (WhiteSpaceCollapse::Preserve, TextWrapMode::Wrap)
    );
}

#[test]
fn an_invalid_white_space_declaration_takes_the_halves_of_the_parent() {
    use crate::property::{TextWrapMode, WhiteSpaceCollapse};
    let page = page(
        "@page { white-space: pre-line; \
         @top-left { content: 'x'; white-space: pre; text-wrap-mode: var(--missing) } \
         @top-center { content: 'x'; white-space-collapse: preserve; white-space: var(--missing) } \
         @top-right { content: 'x'; text-wrap-mode: nowrap; white-space-collapse: var(--missing) } \
         @bottom-left { content: 'x'; white-space: var(--missing); white-space-collapse: preserve } }",
        &ComputedValues::initial(),
    );
    let halves = |slot| {
        let rule = page.cascade_margin_box(slot).expect("margin box");
        let style = page.margin_box_style(&rule, None);
        (
            style.effective_white_space_collapse,
            style.effective_text_wrap_mode,
        )
    };
    // The later invalid declaration replaces what the earlier one set.
    assert_eq!(
        halves(PageMarginBoxSlot::TopLeft),
        (WhiteSpaceCollapse::Preserve, TextWrapMode::Wrap)
    );
    assert_eq!(
        halves(PageMarginBoxSlot::TopCenter),
        (WhiteSpaceCollapse::PreserveBreaks, TextWrapMode::Wrap)
    );
    assert_eq!(
        halves(PageMarginBoxSlot::TopRight),
        (WhiteSpaceCollapse::PreserveBreaks, TextWrapMode::Nowrap)
    );
    // An earlier invalid declaration leaves the later one in charge of its half.
    assert_eq!(
        halves(PageMarginBoxSlot::BottomLeft),
        (WhiteSpaceCollapse::Preserve, TextWrapMode::Wrap)
    );
}

#[test]
fn a_margin_box_keeps_the_block_size_keywords() {
    // A margin box fills its page margin for `height: auto`, so it has to see
    // the keywords that size it to its content, which an element computes to
    // `auto`.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { @top-left { content: 'x'; height: max-content } \
         @top-center { content: 'x'; height: fit-content(2em); font-size: 10px } \
         @top-right { content: 'x'; block-size: min-content } \
         @bottom-left { content: 'x' } }",
        Origin::Author,
    );
    let page = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&ComputedValues::initial()),
    );
    let height = |slot| {
        let rule = page.cascade_margin_box(slot).expect("margin box");
        page.margin_box_style(&rule, None).height
    };
    assert_eq!(
        height(PageMarginBoxSlot::TopLeft),
        ComputedLengthPercentageOrAuto::MaxContent
    );
    assert_eq!(
        height(PageMarginBoxSlot::TopCenter),
        ComputedLengthPercentageOrAuto::FitContentOf(ComputedLengthPercentageOrCalc::Px(20.0))
    );
    assert_eq!(
        height(PageMarginBoxSlot::TopRight),
        ComputedLengthPercentageOrAuto::MinContent
    );
    assert_eq!(
        height(PageMarginBoxSlot::BottomLeft),
        ComputedLengthPercentageOrAuto::Auto
    );
    // The keyword is still in `height`, so nothing is left to mark, whether
    // `height` or `block-size` declared it.
    for slot in [
        PageMarginBoxSlot::TopLeft,
        PageMarginBoxSlot::TopCenter,
        PageMarginBoxSlot::TopRight,
    ] {
        let rule = page.cascade_margin_box(slot).expect("margin box");
        assert_eq!(page.margin_box_style(&rule, None).height_keyword, None);
    }
}

#[test]
fn a_page_and_its_margin_box_inherit_the_height_keyword_of_the_root() {
    // The root's `height` computed to `auto`, and what it was declared with is
    // marked apart. Both the page context and a margin box under it hand the
    // same keyword on.
    for (mark, keyword) in [
        (
            ContentSizeKeyword::MinContent,
            ComputedLengthPercentageOrAuto::MinContent,
        ),
        (
            ContentSizeKeyword::MaxContent,
            ComputedLengthPercentageOrAuto::MaxContent,
        ),
        (
            ContentSizeKeyword::FitContent,
            ComputedLengthPercentageOrAuto::FitContent,
        ),
    ] {
        let root = ComputedValues {
            height_keyword: Some(mark),
            ..ComputedValues::initial()
        };
        for height in ["height", "block-size"] {
            let result = page(
                &format!(
                    "@page {{ {height}: inherit; \
                     @top-left {{ content: 'x'; {height}: inherit }} }}"
                ),
                &root,
            );
            let rule = result
                .cascade_margin_box(PageMarginBoxSlot::TopLeft)
                .expect("margin box");
            assert_eq!(
                result.margin_box_style(&rule, None).height,
                keyword,
                "{height} {mark:?}"
            );
        }
    }
}

#[test]
fn cascade_page_font_size_calc_and_var_follow_the_monospace_medium() {
    assert_eq!(
        page_font_size_with("font-family: monospace; font-size: calc(50% + 0.5em)"),
        13.0
    );
    assert_eq!(
        page_font_size_with("--scale: 0.5em; font-family: monospace; font-size: var(--scale)"),
        6.5
    );
}

#[test]
fn cascade_page_font_size_resolves_a_mixed_calc_against_the_root() {
    let root = root_with_font_size(20.0);
    assert_eq!(
        page_font_size_px("calc(50% + 2px)", PageInheritance::FromRoot(&root)),
        12.0
    );
}

#[test]
fn cascade_page_font_size_resolves_against_root_computed_font_size() {
    let root = root_with_font_size(20.0);
    // §6: em on font-size in the page context is relative to the root
    // element's font-size.
    assert_eq!(
        page_font_size_px("2em", PageInheritance::FromRoot(&root)),
        40.0
    );
    // CSS Values 4 §6.1.1 <https://www.w3.org/TR/css-values-4/#rem>: rem is
    // the computed font-size of the root element — the same basis here.
    assert_eq!(
        page_font_size_px("1.5rem", PageInheritance::FromRoot(&root)),
        30.0
    );
    // Derived (not stated by §6): CSS Fonts 4 §2.5 "Percentages: refer to
    // parent element's font size" + §6 "The page context inherits from the
    // root element."
    assert_eq!(
        page_font_size_px("150%", PageInheritance::FromRoot(&root)),
        30.0
    );
    // Absolute units are context-independent.
    assert_eq!(
        page_font_size_px("18px", PageInheritance::FromRoot(&root)),
        18.0
    );
    assert_eq!(
        page_font_size_px("12pt", PageInheritance::FromRoot(&root)),
        16.0
    );
}

#[test]
fn cascade_page_font_size_with_legacy_initial_values_uses_initial_16px() {
    // `PageInheritance::LegacyInitialValues` = the L3 legacy exception
    // (initial values). §6 also
    // records the matching conformance exception for em/ex on font-size:
    // "an implementation that treats em and ex on font-size as relative to
    // the initial value is also conformant".
    assert_eq!(
        page_font_size_px("2em", PageInheritance::LegacyInitialValues),
        32.0
    );
    assert_eq!(
        page_font_size_px("2rem", PageInheritance::LegacyInitialValues),
        32.0
    );
}

/// `<relative-size>` (`larger` / `smaller`) in the page
/// context resolves against the root's computed font-size, same basis as
/// `em` / `rem` above (CSS Page 3 §6). Reuses `page_font_size_px`, which
/// already panics on an unresolved winner reaching `declarations` — a
/// `FontSizeRelative` leak here is the same regression class documented
/// above.
#[test]
fn cascade_page_font_size_relative_resolves_against_root_computed_font_size() {
    let root = root_with_font_size(20.0);
    assert_eq!(
        page_font_size_px("larger", PageInheritance::FromRoot(&root)),
        24.0
    );
    assert_eq!(
        page_font_size_px("smaller", PageInheritance::FromRoot(&root)),
        20.0 / 1.2
    );
}

#[test]
fn cascade_page_font_size_relative_with_legacy_initial_values_uses_initial_16px() {
    // `PageInheritance::LegacyInitialValues` = the L3 legacy exception
    // (initial values, 16px).
    assert_eq!(
        page_font_size_px("larger", PageInheritance::LegacyInitialValues),
        19.2
    );
}

// ── declarations may carry non-finite f32 ───────────────────────────────
//
// This is not guarded here — see the `# Non-finite values pass through
// unguarded` section of
// `PageCascadeResult::declarations`'s doc for why that is intentional
// (the sink-boundary precedent described there) rather than an
// oversight. This test exists to check that the hazard is *real*, so a
// future reader cannot dismiss the doc's claim as theoretical, and so a
// regression that added a clamp here (which would violate the
// precedent) has to delete this test rather than merely adjust it.

#[test]
fn cascade_page_font_size_can_carry_nan_from_pathological_em() {
    // Same overflow-then-multiply mechanism as the element path's
    // reproducer (`crates/raikiri-dom/src/layout.rs`, "Reproducer A'"):
    // `1e40` overflows `f32` to `+Inf` at parse time (cssparser's f64 →
    // f32 conversion), and phase 2's `resolve_font_size`
    // (`parent_font_size.0 * v`) computes `0.0 * inf` = `NaN` per IEEE
    // 754 — root font-size 0 supplies the `0.0`.
    let root = root_with_font_size(0.0);
    let px = page_font_size_px("1e40em", PageInheritance::FromRoot(&root));
    // cov:ignore: the panic-message literal below is only executed if
    // the assertion fails, which it doesn't while this test passes.
    assert!(
        px.is_nan(),
        "expected NaN from `0.0 * inf` (root font-size 0 times an overflowed `1e40em`), got {px} — either the overflow/multiply mechanism changed (update this test and the `declarations` doc together) or a guard was added in raikiri-style (which would violate the sink-boundary precedent — see the doc's rationale before doing that)"
    );
}

#[test]
fn cascade_page_font_size_can_carry_infinity_from_finite_operand_multiply() {
    // Arithmetic-only counterpart to the test above: both operands are
    // already finite `f32` values (no contested f64→f32 cast involved,
    // unlike the `1e40em` reproducer — see the open question noted
    // above). `1e30` (root font-size) and `1e20` (page
    // em multiplier) are each well within f32's finite range on their
    // own; their product, `1e50`, overflows f32 (max ~3.4e38) to
    // `+Infinity` per IEEE 754. This pins that the non-finite hazard
    // documented on `PageCascadeResult::declarations` holds
    // independently of how that parse-time question is resolved.
    let root = root_with_font_size(1e30);
    let px = page_font_size_px("1e20em", PageInheritance::FromRoot(&root));
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert!(
        px.is_infinite() && px.is_sign_positive(),
        "expected +Infinity from `1e30 * 1e20` overflowing f32, got {px}"
    );
}

// ── page context inheritance: relative font-weight resolution (cont'd) ──

#[test]
fn cascade_page_font_weight_relative_with_legacy_initial_values_uses_initial_400() {
    // `PageInheritance::LegacyInitialValues` = the L3 legacy exception
    // quoted above ("sets inherited properties in the page context to
    // their initial values").
    // `font-weight` initial is 400, so bolder(400) = 700 and
    // lighter(400) = 100.
    assert_eq!(
        page_font_weight("bolder", PageInheritance::LegacyInitialValues),
        700.0
    );
    assert_eq!(
        page_font_weight("lighter", PageInheritance::LegacyInitialValues),
        100.0
    );
}

#[test]
fn cascade_page_font_weight_absolute_ignores_root_computed_weight() {
    // Absolute weights are not inherited-value dependent: the root weight
    // must not perturb them (round-trip through `resolve_against_inherited`
    // is lossless).
    let root = root_with_weight(900.0);
    assert_eq!(
        page_font_weight("250", PageInheritance::FromRoot(&root)),
        250.0
    );
    assert_eq!(
        page_font_weight("bold", PageInheritance::FromRoot(&root)),
        700.0
    );
    assert_eq!(
        page_font_weight("normal", PageInheritance::FromRoot(&root)),
        400.0
    );
}

#[test]
fn cascade_page_resolution_runs_on_the_cascade_winner_only() {
    // The winner is picked *first*, then resolved once. A losing `bolder`
    // must not contribute, and a winning `bolder` must resolve against the
    // root weight — not against the weight declared by the losing rule
    // (the page context inherits from the root element, never from another
    // `@page` declaration).
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { font-weight: 100 } @page { font-weight: bolder }",
        Origin::Author,
    );
    let root = root_with_weight(700.0);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::FontWeight),
        Some(&PropertyValue::FontWeight(FontWeightValue::Absolute(900.0))),
        "later `bolder` wins and resolves off root 700 → 900, not off the \
             losing declaration's 100 → 400"
    );
}

#[test]
fn cascade_page_text_spacing_trim_passes_through_to_the_computed_value() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { text-spacing-trim: trim-all }", Origin::Author);
    let root = ComputedValues::initial();
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::TextSpacingTrim),
        Some(&PropertyValue::TextSpacingTrim(TextSpacingTrim::TrimAll))
    );
}

#[test]
fn cascade_page_non_font_weight_winners_pass_through_resolution_unchanged() {
    // The pass-through arm of `resolve_against_inherited` must not perturb
    // properties that carry no inherited-value dependency, even when the
    // root style differs from the declared value.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { color: red }", Origin::Author);
    let root = ComputedValues {
        color: BLUE,
        ..ComputedValues::initial()
    };
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
    );
    assert_eq!(color_of(&result), Some(RED));
}

#[test]
fn cascade_page_length_em_is_absolutized_against_page_context_font_size() {
    // Was `cascade_page_length_em_passes_through_as_specified_value` until
    // phase 3 was added. CSS Paged Media 3
    // §6 <https://www.w3.org/TR/css-page-3/#page-properties>: "Values in
    // units of em and ex are interpreted relative to the font associated
    // with their context". With no `font-size` in the page context the
    // associated font is the inherited one ("The page context inherits from
    // the root element"), i.e. the initial 16px here → 32px.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { margin-top: 2em }", Origin::Author);
    let root = root_with_weight(700.0);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginTop),
        Some(&PropertyValue::MarginTop(LengthOrAuto::Length(Length::Px(
            32.0
        )))),
        "`em` must be resolved against the page context's font-size"
    );
}

#[test]
fn cascade_page_resolves_var_margin_without_raw_custom_or_deferred_values() {
    // CSS Paged Media 3 §6 gives the page context a computed value for
    // every property. The public declaration bag therefore must not leak
    // the specified-layer `Deferred` or the synthetic `Custom` key.
    let root = ComputedValues::initial();
    let result = page(
        "@page { --page-margin: 2px; margin: var(--page-margin, 1px) }",
        &root,
    );
    let expected = PropertyValue::MarginTop(LengthOrAuto::Length(Length::Px(2.0)));
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginTop),
        Some(&expected)
    );
    assert!(!result.declarations().contains_key(&PropertyKey::Custom));
    assert!(result.declarations().values().all(|value| {
        !matches!(
            value,
            PropertyValue::CustomProperty(_) | PropertyValue::Deferred(_)
        )
    }));
}

#[test]
fn cascade_page_resolves_var_outline_shorthand_into_all_longhands() {
    // The page parser expands `outline: var(--outline)` before winner
    // selection, so page-side deferred resolution must project the
    // reparsed `Outline` value for each selected longhand.
    let result = page(
        "@page { --outline: auto 2px red; outline: var(--outline) }",
        &ComputedValues::initial(),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OutlineWidth),
        Some(&PropertyValue::OutlineWidth(Length::Px(2.0)))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OutlineStyle),
        Some(&PropertyValue::OutlineStyle(OutlineStyle::Auto))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OutlineColor),
        Some(&PropertyValue::OutlineColor(OutlineColor::Resolved(RED)))
    );
    assert!(!result.declarations().contains_key(&PropertyKey::Custom));
    assert!(result.declarations().values().all(|value| {
        !matches!(
            value,
            PropertyValue::CustomProperty(_) | PropertyValue::Deferred(_)
        )
    }));
}

#[test]
fn cascade_page_resolves_custom_property_inherited_from_root() {
    // CSS Variables 1 marks custom properties as inherited, and CSS Paged
    // Media 3 §6 makes the root element the page context's inheritance
    // parent. The page pass must therefore receive the root's resolved
    // custom-property map without exposing it as a `PropertyKey` entry.
    let mut doc = TestDoc::new();
    let root_id = doc.push_element(0, "html", Some("--page-margin: 3px"));
    let tree = build_rule_tree(&doc);
    let cascaded = crate::cascade::cascade(&doc, &tree).expect("cascade Ok");
    let result = page(
        "@page { margin: var(--page-margin, 1px) }",
        &cascaded.computed[root_id],
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginTop),
        Some(&PropertyValue::MarginTop(LengthOrAuto::Length(Length::Px(
            3.0
        ))))
    );
}

// Page lengths are resolved without a viewport, so a viewport-percentage
// length that reaches a page property through `var()` makes the value
// invalid at computed-value time instead of resolving against a default.
#[test]
fn cascade_page_rejects_viewport_lengths_substituted_through_var() {
    let result = page(
        "@page { --m: 10vh; margin-top: 20px; margin-top: var(--m) }",
        &ComputedValues::initial(),
    );
    assert!(!result.declarations().contains_key(&PropertyKey::MarginTop));
}

// Only the substituted value is checked: a viewport-percentage length in an
// unused `var()` fallback does not invalidate the declaration.
#[test]
fn cascade_page_keeps_var_whose_unused_fallback_has_a_viewport_length() {
    let result = page(
        "@page { --m: 30px; margin-top: var(--m, 10vh) }",
        &ComputedValues::initial(),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginTop),
        Some(&PropertyValue::MarginTop(LengthOrAuto::Length(Length::Px(
            30.0
        ))))
    );
}

#[test]
fn cascade_page_drops_invalid_deferred_value_at_computed_time() {
    let root = ComputedValues::initial();
    let result = page("@page { width: var(--missing); color: red }", &root);
    assert!(!result.declarations().contains_key(&PropertyKey::Width));
    assert!(result.declarations().values().all(|value| {
        !matches!(
            value,
            PropertyValue::CustomProperty(_) | PropertyValue::Deferred(_)
        )
    }));
}

// ── Phase 3 in the page context ─────────────────────────────────────────
//
// Primary sources, fetched as raw HTML (`curl -sL`) so the `data-level`
// attributes are visible:
// - CSS Paged Media 3 §6 "Page Properties"
//   <https://www.w3.org/TR/css-page-3/#page-properties>
// - CSS Backgrounds 3 §3.3 "Line Thickness: the border-width properties"
//   <https://www.w3.org/TR/css-backgrounds-3/#border-width>
// - CSS Values 4 §6.1.1 `rem` <https://www.w3.org/TR/css-values-4/#rem>

// `root_with_font_size` (above) supplies a non-initial root font-size so
// the assertions below cannot pass by accident off the 16px initial.

fn padding_top_of(result: &PageCascadeResult) -> Option<Length> {
    match result.declarations().get(&PropertyKey::PaddingTop) {
        Some(PropertyValue::PaddingTop(PaddingValue::Linear(LengthPercentageOrCalc::Length(
            l,
        )))) => Some(*l),
        _ => None,
    }
}

fn page(css: &str, root: &ComputedValues) -> PageCascadeResult {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(css, Origin::Author);
    cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(root),
    )
}

#[test]
fn page_context_font_size_ch_uses_inherited_font_advance() {
    let root = root_with_font_size(20.0);
    let result = page_measuring_ch("@page { font-size: 2ch }", &root);

    assert_eq!(
        result.declarations().get(&PropertyKey::FontSize),
        Some(&PropertyValue::FontSize(Length::Px(30.0)))
    );
}

#[test]
fn page_context_uses_own_ch_advance_for_phase_3_and_page_size() {
    let root = root_with_font_size(20.0);
    let result = page_measuring_ch(
        "@page { font-size: 30px; padding: 1ch; size: 4ch 5ch }",
        &root,
    );

    assert_eq!(padding_top_of(&result), Some(Length::Px(22.5)));
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(90.0),
            height: Length::Px(112.5),
        })
    );
}

/// `@page { padding: 2em }` — the `em` basis is the page context's own
/// font-size, which here comes from the inheritance parent (§6 "The page
/// context inherits from the root element"). Root 20px → 40px.
#[test]
fn cascade_page_padding_em_uses_inherited_font_size_when_page_declares_none() {
    let root = root_with_font_size(20.0);
    let result = page("@page { padding: 2em }", &root);
    assert_eq!(padding_top_of(&result), Some(Length::Px(40.0)));
}

/// The sibling-declaration case that forces phase 3 to be its own pass:
/// `font-size` is declared in the same `@page` block, so the `em` basis is
/// the page context's *own* font-size (20px), not the root's (16px).
#[test]
fn cascade_page_padding_em_uses_own_font_size_over_inherited() {
    let root = ComputedValues::initial(); // 16px
    let result = page("@page { font-size: 20px; padding: 2em }", &root);
    assert_eq!(
        padding_top_of(&result),
        Some(Length::Px(40.0)),
        "`em` must use the page context's declared font-size, not the root's"
    );
}

/// `rem` stays relative to the **root element** even when the page context
/// declares its own `font-size` — CSS Values 4 §6.1.1: "Equal to the
/// computed value of the em unit on the root element." The page context is
/// not the root element, so this is the `finalize` case, not
/// `finalize_as_root`.
///
/// `font-size: 2em` on the page context resolves against the root (§6:
/// "When used on the font-size property in the page context, they are
/// relative to the font-size of the root element") → 32px; `padding: 1rem`
/// must still be 16px, **not** 32px.
#[test]
fn cascade_page_rem_resolves_against_root_element_not_page_context() {
    let root = ComputedValues::initial(); // 16px
    let result = page("@page { font-size: 2em; padding: 1rem }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::FontSize),
        Some(&PropertyValue::FontSize(Length::Px(32.0))),
    );
    assert_eq!(
        padding_top_of(&result),
        Some(Length::Px(16.0)),
        "`rem` is the root element's font-size, not the page context's"
    );
}

// ── `lh` / `rlh` in the page context (CSS Values 4 §6.1.1) ─────────────

/// `@page { line-height: 2; padding: 1.5lh }` — `1lh` uses the page
/// context's **own** used line-height (its own font-size × the declared
/// `<number>`), the same "own basis" story as `em`/`rem` above.
#[test]
fn cascade_page_padding_lh_uses_own_page_context_line_height() {
    let root = root_with_font_size(20.0); // page context's own font-size, undeclared here
    let result = page("@page { line-height: 2; padding: 1.5lh }", &root);
    // own used line-height = 2 * 20px = 40px; 1.5lh = 60px.
    assert_eq!(padding_top_of(&result), Some(Length::Px(60.0)));
}

/// `rlh` always refers to the **root element's** `lh`, regardless of what
/// the page context itself declares for `line-height` — CSS Values 4
/// §6.1.1 `rlh` + CSS Paged Media 3 §6 "The page context inherits from
/// the root element" (the page context is not the root element, same
/// distinction `cascade_page_rem_resolves_against_root_element_not_page_context`
/// pins for `rem`).
#[test]
fn cascade_page_padding_rlh_uses_root_line_height_not_own() {
    let root = ComputedValues {
        font_size: ComputedLength(20.0),
        line_height: ComputedLineHeight::Number(3.0), // root used = 60px
        ..ComputedValues::initial()
    };
    // Page context declares its own (different) line-height — must not
    // affect `rlh`.
    let result = page("@page { line-height: 1; padding: 1rlh }", &root);
    assert_eq!(
        padding_top_of(&result),
        Some(Length::Px(60.0)),
        "rlh must use the root element's used line-height (60px), not the \
             page context's own (20px)"
    );
}

/// The common case: no font metrics available for `normal` — falls back
/// to padding's own initial value `0`, same policy as the element path
/// (`crate::resolve::resolve_length_percentage` doc). // doc-pointer-lint:ignore: opt-out-3, #[cfg(test)] mod tests (#[test]-item doc) — rustdoc-blind, confirmed by deliberately breaking the link
#[test]
fn cascade_page_padding_lh_falls_back_to_zero_when_line_height_normal() {
    let root = root_with_font_size(20.0); // line-height stays `normal` (initial)
    let result = page("@page { padding: 1lh }", &root);
    assert_eq!(padding_top_of(&result), Some(Length::Px(0.0)));
}

/// A root whose `normal` line height was measured at 24px for its 20px font.
fn root_with_measured_normal() -> ComputedValues {
    ComputedValues {
        normal_line_height: Some(ComputedLength(24.0)),
        ..root_with_font_size(20.0)
    }
}

#[test]
fn cascade_page_lh_scales_the_roots_measured_normal_line_height() {
    let root = root_with_measured_normal();
    // `rlh` is the root's own measured `normal`.
    let result = page("@page { padding: 1rlh }", &root);
    assert_eq!(padding_top_of(&result), Some(Length::Px(24.0)));
    // The page context keeps the root's font at its own size, so `normal`
    // scales with it.
    let result = page("@page { font-size: 40px; padding: 1lh }", &root);
    assert_eq!(padding_top_of(&result), Some(Length::Px(48.0)));
}

#[test]
fn cascade_page_lh_leaves_normal_unmeasured_for_another_font() {
    let root = root_with_measured_normal();
    for css in [
        "@page { font-family: monospace; padding: 1lh }",
        "@page { font-optical-sizing: none; padding: 1lh }",
    ] {
        let result = page(css, &root);
        assert_eq!(padding_top_of(&result), Some(Length::Px(0.0)), "{css}");
    }
}

/// A page font declared with the root's resolved values is the root's font,
/// so the root's measured `normal` still applies.
#[test]
fn cascade_page_lh_keeps_the_roots_normal_for_a_font_declared_equal() {
    let root = root_with_measured_normal();
    for css in [
        "@page { font-family: inherit; padding: 1lh }",
        "@page { font-family: serif; padding: 1lh }",
        "@page { font-weight: normal; font-style: inherit; padding: 1lh }",
    ] {
        let result = page(css, &root);
        assert_eq!(padding_top_of(&result), Some(Length::Px(24.0)), "{css}");
    }
}

/// Measures `line-height: normal` as 1.5 times the font size, or 2 times
/// for a bold font.
struct PageNormal;

impl NormalLineHeight for PageNormal {
    fn normal_line_height(&self, font: &crate::ChFontKey) -> Option<ComputedLength> {
        let factor = if font.weight >= 700.0 { 2.0 } else { 1.5 };
        Some(ComputedLength(font.size.0 * factor))
    }
}

struct PageCh;

impl NormalLineHeight for PageCh {
    fn normal_line_height(&self, _font: &crate::ChFontKey) -> Option<ComputedLength> {
        None
    }

    fn ch_advance(&self, font: &crate::ChFontKey) -> Option<ComputedLength> {
        Some(ComputedLength(font.size.0 * 0.75))
    }
}

fn page_measuring_normal(css: &str, root: &ComputedValues) -> PageCascadeResult {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(css, Origin::Author);
    cascade_page_with_normal_line_height(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(root),
        &MediaContext::default(),
        Some(&PageNormal),
        None,
    )
}

fn page_measuring_ch(css: &str, root: &ComputedValues) -> PageCascadeResult {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(css, Origin::Author);
    cascade_page_with_normal_line_height(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(root),
        &MediaContext::default(),
        Some(&PageCh),
        None,
    )
}

#[test]
fn cascade_page_lh_measures_normal_for_another_font() {
    let root = root_with_measured_normal();
    let result = page_measuring_normal("@page { font-weight: bold; padding: 1lh }", &root);
    assert_eq!(padding_top_of(&result), Some(Length::Px(40.0)));
}

/// A root with a non-`normal` line height has no measured `normal`, so a page
/// context that switches back to `normal` measures the root's font itself.
#[test]
fn cascade_page_lh_measures_normal_when_the_root_uses_another_line_height() {
    let root = ComputedValues {
        line_height: ComputedLineHeight::Number(2.0),
        ..root_with_font_size(20.0)
    };
    let result = page_measuring_normal("@page { line-height: normal; padding: 1lh }", &root);
    assert_eq!(padding_top_of(&result), Some(Length::Px(30.0)));
}

/// Regression pin, `@page` path:
/// `margin-top: 1lh` under (the initial, unresolvable) `line-height: normal`
/// must compute to `Px(0.0)` — margin's true spec initial (CSS Box 3
/// §3.1) — **not** `Auto` (`resolve_margin_length_or_auto` —
/// element-path sibling is
/// `margin_lh_falls_back_to_zero_not_auto_when_line_height_normal` in
/// `crate::cascade`). // doc-pointer-lint:ignore: opt-out-3, #[cfg(test)] mod tests (#[test]-item doc) — rustdoc-blind, confirmed by deliberately breaking the link
#[test]
fn cascade_page_margin_lh_falls_back_to_zero_not_auto_when_line_height_normal() {
    let root = root_with_font_size(20.0); // line-height stays `normal` (initial)
    let result = page("@page { margin-top: 1lh }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginTop),
        Some(&PropertyValue::MarginTop(LengthOrAuto::Length(Length::Px(
            0.0
        )))),
        "margin-top: 1lh under line-height: normal must be Px(0.0), not Auto"
    );
}

/// `@page { line-height: 1lh }` is self-referential — CSS Values 4
/// §6.1.1, spec quote canonically documented on
/// `crate::resolve::resolve_line_height`. The page context's "parent" // doc-pointer-lint:ignore: opt-out-3, #[cfg(test)] mod tests (#[test]-item doc) — rustdoc-blind, confirmed by deliberately breaking the link
/// for this purpose is the root element (CSS Paged Media 3 §6), which
/// is exactly what `ctx.root_line_height` already carries.
#[test]
fn cascade_page_line_height_self_reference_uses_root_as_parent() {
    let root = ComputedValues {
        font_size: ComputedLength(20.0),
        line_height: ComputedLineHeight::Number(2.0), // root used = 40px
        ..ComputedValues::initial()
    };
    let result = page("@page { line-height: 1lh }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::LineHeight),
        Some(&PropertyValue::LineHeight(LineHeight::Length(Length::Px(
            40.0
        )))),
    );
}

/// `@page { line-height: 1rlh }` — unlike `1lh` above, `rlh` is **not**
/// treated as self-referential (`resolve_line_height`'s `Length::Rlh`
/// arm ignores the `self_reference_basis` argument entirely and reads
/// `ctx.root_line_height` directly). This test happens to land on the
/// same numeric answer as `cascade_page_line_height_self_reference_uses_root_as_parent`
/// because the page context's "parent" *is* the root — the point is
/// this is not a coincidence of implementation integration but `rlh`'s own
/// plain definition ("the lh unit on the root element").
#[test]
fn cascade_page_line_height_rlh_is_not_self_referential() {
    let root = ComputedValues {
        font_size: ComputedLength(20.0),
        line_height: ComputedLineHeight::Number(2.0), // root used = 40px
        ..ComputedValues::initial()
    };
    let result = page("@page { line-height: 1rlh }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::LineHeight),
        Some(&PropertyValue::LineHeight(LineHeight::Length(Length::Px(
            40.0
        )))),
    );
}

// ── `font-size: 1lh` / `1rlh` in the page context ───────────────────────
//
// §6 does not mention `lh`/`rlh` explicitly (only `em`/`ex`, verified against
// the primary source at implementation time) — this is the same kind of
// *derivation* the `%`/`rem` cases above already rely on: "the page context
// inherits from the root element" (§6) + CSS Values 4 §6.1.1's self-reference
// clause for font-* properties. It mirrors `page_context_line_height_basis`'s
// treatment of `line-height` itself in this same context (`self_reference_parent
// = ctx.root_line_height` there) — for the page context specifically, "parent"
// and "root" are the same node (`inherited`), so `lh` and `rlh` on `font-size`
// coincide here (same note as `cascade_page_line_height_rlh_is_not_self_referential`).

/// `@page { font-size: 1.5lh }` is self-referential (same clause as
/// `cascade_page_line_height_self_reference_uses_root_as_parent` above) —
/// its basis is the root element's used line-height, **not** any
/// `line-height` the same `@page` block declares (that would be the page
/// context's *own* line-height, which is irrelevant here — `font-size` and
/// `line-height` self-reference against the same "parent" independently).
#[test]
fn cascade_page_font_size_lh_self_reference_uses_root_as_parent() {
    let root = ComputedValues {
        font_size: ComputedLength(20.0),
        line_height: ComputedLineHeight::Number(2.0), // root used = 40px
        ..ComputedValues::initial()
    };
    // Page context declares a different own line-height — must not leak in.
    let result = page("@page { line-height: 1; font-size: 1.5lh }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::FontSize),
        Some(&PropertyValue::FontSize(Length::Px(60.0))), // 1.5 * 40
    );
}

/// `@page { font-size: 1.5rlh }` lands on the same answer as `1lh` above —
/// not a coincidence of implementation integration, but because the page
/// context's "parent" *is* the root element (CSS Paged Media 3 §6),
/// exactly like `cascade_page_line_height_rlh_is_not_self_referential`.
#[test]
fn cascade_page_font_size_rlh_matches_lh_because_parent_is_root() {
    let root = ComputedValues {
        font_size: ComputedLength(20.0),
        line_height: ComputedLineHeight::Number(2.0), // root used = 40px
        ..ComputedValues::initial()
    };
    let result = page("@page { line-height: 1; font-size: 1.5rlh }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::FontSize),
        Some(&PropertyValue::FontSize(Length::Px(60.0))), // 1.5 * 40
    );
}

/// The common case: root's `line-height: normal` (initial, no font
/// metrics) — `font-size: 1lh` falls back to `font-size`'s own spec
/// initial (`medium` = 16px), same "no real font metrics in the style
/// layer" wall as the element path
/// (`font_size_lh_falls_back_to_initial_when_parent_line_height_is_normal`
/// in `crate::cascade`). Deliberately **not** `root_with_font_size`'s // doc-pointer-lint:ignore: opt-out-3, #[cfg(test)] mod tests (#[test]-item doc) — rustdoc-blind, confirmed by deliberately breaking the link
/// 20px — the fallback is `font-size`'s spec initial, unconditionally,
/// not whatever font-size the root happens to declare.
#[test]
fn cascade_page_font_size_lh_falls_back_to_initial_when_root_line_height_normal() {
    let root = root_with_font_size(20.0); // line-height stays `normal` (initial)
    let result = page("@page { font-size: 1lh }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::FontSize),
        Some(&PropertyValue::FontSize(Length::Px(INITIAL_FONT_SIZE_PX))),
    );
}

/// `page_context_line_height_basis`'s undeclared-`line-height` branch
/// inherits `ComputedLineHeight::Number` from the root and multiplies
/// it by the **page context's own** font-size — ordinary CSS inheritance
/// semantics for the unitless multiplier (CSS Inline 3 §5.1), not a
/// page-context special case. Root font-size (16px, unused for this)
/// deliberately differs from the page context's declared font-size
/// (40px) so a bug that used the root's font-size instead would be
/// caught.
#[test]
fn cascade_page_padding_lh_uses_page_context_own_font_size_for_inherited_number() {
    let root = ComputedValues {
        line_height: ComputedLineHeight::Number(1.5), // inherited by the page context
        ..ComputedValues::initial()                   // root font-size stays 16px
    };
    let result = page("@page { font-size: 40px; padding: 1lh }", &root);
    assert_eq!(
        padding_top_of(&result),
        Some(Length::Px(60.0)), // 1.5 * 40 (page's own), not 1.5 * 16 (root's)
    );
}

/// `<percentage>` on `padding` is **not** absolutized — §6: "Percentage
/// values on the margin and padding properties are relative to the
/// dimensions of the containing block", i.e. a used-value input. The
/// computed value is the percentage itself (CSS Values 4 §5.5.1), same as
/// the element path (`resolve_length_percentage`).
#[test]
fn cascade_page_padding_percentage_stays_a_percentage() {
    let root = root_with_font_size(20.0);
    let result = page("@page { padding: 25%; margin-top: 10%; width: 50% }", &root);
    assert_eq!(padding_top_of(&result), Some(Length::Percent(25.0)));
    // `<length-percentage> | auto` takes a separate resolve path from the
    // `<length-percentage>` one above — both must pass the percentage
    // through.
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginTop),
        Some(&PropertyValue::MarginTop(LengthOrAuto::Length(
            Length::Percent(10.0)
        ))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::Length(
            Length::Percent(50.0)
        ))),
    );
}

/// `pt` is an absolute unit but not the canonical one — phase 3 normalises
/// it to `px` (CSS Values 4 §6.2: 1pt = 1/72in, 1px = 1/96in → 12pt = 16px).
#[test]
fn cascade_page_absolute_units_are_normalised_to_px() {
    let root = ComputedValues::initial();
    let result = page("@page { padding: 12pt }", &root);
    assert_eq!(padding_top_of(&result), Some(Length::Px(16.0)));
}

/// The border-`*`-width style-gating case. CSS Backgrounds 3 §3.3 propdef
/// verbatim: "Computed value: absolute length, snapped as a border width;
/// zero if the border style is `none` or `hidden`" — a **computed**-layer
/// requirement, so the declared `5px` must not reach `declarations`.
#[test]
fn cascade_page_border_width_is_gated_by_border_style_none() {
    let root = ComputedValues::initial();
    let result = page(
        "@page { border-top-width: 5px; border-top-style: none }",
        &root,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(0.0))),
    );
}

#[test]
fn page_border_width_uses_the_requested_device_scale() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { border-top-width: 49.75px; border-top-style: solid }",
        Origin::Author,
    );
    let page = cascade_page_with_media_context_and_border_width_device_scale(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &MediaContext::default(),
        Some(1.0),
    );
    assert_eq!(
        page.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(49.0))),
    );
}

#[test]
fn page_column_rule_width_snaps_authored_values_and_preserves_inherit() {
    for (width, scale, expected) in [("0.75px", 2.0, 0.5), ("49.333332px", 1.5, 73.0 / 1.5)] {
        let mut tree = RuleTree::empty();
        tree.add_stylesheet(
            &format!("@page {{ column-rule-width: {width}; column-rule-style: solid }}"),
            Origin::Author,
        );
        let page = cascade_page_with_media_context_and_border_width_device_scale(
            &tree,
            &PageContextQuery::default(),
            PageInheritance::LegacyInitialValues,
            &MediaContext::default(),
            Some(scale),
        );
        assert_eq!(
            page.declarations().get(&PropertyKey::ColumnRuleWidth),
            Some(&PropertyValue::ColumnRuleWidth(Length::Px(expected))),
            "column-rule-width: {width} at scale {scale}",
        );
    }

    let mut root = ComputedValues::initial();
    root.column_rule.width = crate::resolve::ComputedLength(74.0 / 1.5);
    root.gap_rules.widths[0] = root.column_rule.width;
    root.column_rule.style = BorderStyle::Solid;
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { column-rule-width: inherit; column-rule-style: solid }",
        Origin::Author,
    );
    let page = cascade_page_with_media_context_and_border_width_device_scale(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
        &MediaContext::default(),
        Some(1.5),
    );
    assert_eq!(
        page.declarations().get(&PropertyKey::ColumnRuleWidth),
        Some(&PropertyValue::ColumnRuleWidth(Length::Px(74.0 / 1.5))),
    );
}

#[test]
fn page_column_rule_width_is_gated_by_the_winning_style() {
    for (declarations, scale, expected) in [
        ("column-rule-width: 0.75px", Some(2.0), 0.0),
        (
            "column-rule-width: 0.75px; column-rule-style: none",
            None,
            0.0,
        ),
        (
            "column-rule-width: 0.75px; column-rule-style: hidden",
            Some(2.0),
            0.0,
        ),
        (
            "column-rule-width: 0.75px; column-rule-style: solid",
            Some(2.0),
            0.5,
        ),
        (
            "column-rule-width: 0.75px; column-rule-style: solid",
            None,
            0.75,
        ),
        (
            "column-rule: 0.75px solid red; column-rule-style: none",
            Some(2.0),
            0.0,
        ),
        (
            "column-rule-style: none; column-rule: 0.75px solid red",
            Some(2.0),
            0.5,
        ),
    ] {
        let mut tree = RuleTree::empty();
        tree.add_stylesheet(&format!("@page {{ {declarations} }}"), Origin::Author);
        let page = cascade_page_with_media_context_and_border_width_device_scale(
            &tree,
            &PageContextQuery::default(),
            PageInheritance::LegacyInitialValues,
            &MediaContext::default(),
            scale,
        );
        assert_eq!(
            page.declarations().get(&PropertyKey::ColumnRuleWidth),
            Some(&PropertyValue::ColumnRuleWidth(Length::Px(expected))),
            "@page {{ {declarations} }} at scale {scale:?}",
        );
    }

    let mut root = ComputedValues::initial();
    root.column_rule.width = crate::resolve::ComputedLength(4.0);
    root.column_rule.style = BorderStyle::Solid;
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { column-rule-width: inherit }", Origin::Author);
    let page = cascade_page_with_media_context_and_border_width_device_scale(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
        &MediaContext::default(),
        Some(2.0),
    );
    assert_eq!(
        page.declarations().get(&PropertyKey::ColumnRuleWidth),
        Some(&PropertyValue::ColumnRuleWidth(Length::Px(0.0))),
        "inherited width is gated by the page context's initial column-rule-style",
    );
}

#[test]
fn page_style_and_margin_box_do_not_resnap_a_computed_border_width() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { border-top-width: 49.75px; border-top-style: solid; \
         @top-center { content: 'x'; border-top-width: inherit; border-top-style: inherit } }",
        Origin::Author,
    );
    let page = cascade_page_with_media_context_and_border_width_device_scale(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &MediaContext::default(),
        Some(1.5),
    );

    let snapped = 74.0 / 1.5;
    assert_eq!(
        page.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(snapped))),
    );
    let rule = page
        .cascade_margin_box(PageMarginBoxSlot::TopCenter)
        .expect("top-center margin box");
    assert_eq!(
        page.margin_box_style(&rule, None).border.top.width.px(),
        snapped,
    );
}

#[test]
fn page_explicit_inherit_keeps_the_root_computed_border_width() {
    let mut root = ComputedValues::initial();
    root.border.top.width = crate::resolve::ComputedLength(74.0 / 1.5);
    root.border.top.style = BorderStyle::Solid;

    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { border-top-width: inherit; border-top-style: inherit; \
         @top-center { content: 'x'; border-top-width: inherit; border-top-style: inherit } }",
        Origin::Author,
    );
    let page = cascade_page_with_media_context_and_border_width_device_scale(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
        &MediaContext::default(),
        Some(1.5),
    );

    let inherited = 74.0 / 1.5;
    assert_eq!(
        page.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(inherited))),
    );
    let rule = page
        .cascade_margin_box(PageMarginBoxSlot::TopCenter)
        .expect("top-center margin box");
    assert_eq!(
        page.margin_box_style(&rule, None).border.top.width.px(),
        inherited,
    );
}

#[test]
fn border_color_style_and_width_keywords_resolve_on_the_page_and_its_margin_boxes() {
    let mut root = ComputedValues::initial();
    root.border.top.width = crate::resolve::ComputedLength(6.0);
    root.border.top.style = BorderStyle::Solid;
    root.border.left.width = crate::resolve::ComputedLength(2.0);
    root.border.left.style = BorderStyle::Dashed;
    let page = page(
        "@page { border-width: inherit; border-style: inherit; \
         @top-left { content: 'x'; border-style: inherit; border-width: initial } \
         @top-right { content: 'x'; border-style: solid; border-width: inherit } \
         @bottom-left { content: 'x'; border-color: initial } }",
        &root,
    );
    let declarations = page.declarations();
    assert_eq!(
        declarations.get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(6.0))),
    );
    assert_eq!(
        declarations.get(&PropertyKey::BorderLeftStyle),
        Some(&PropertyValue::BorderLeftStyle(BorderStyle::Dashed)),
    );
    let border = |slot| {
        let rule = page.cascade_margin_box(slot).expect("margin box");
        page.margin_box_style(&rule, None).border
    };
    // The style comes from the page; the initial width is `medium`.
    let top_left = border(PageMarginBoxSlot::TopLeft);
    assert_eq!(top_left.top.style, BorderStyle::Solid);
    assert_eq!(top_left.left.style, BorderStyle::Dashed);
    assert_eq!(top_left.top.width.px(), 3.0);
    // The width comes from the page.
    let top_right = border(PageMarginBoxSlot::TopRight);
    assert_eq!(top_right.top.width.px(), 6.0);
    assert_eq!(top_right.left.width.px(), 2.0);
    // A color keyword leaves the other sub-properties alone.
    assert_eq!(
        border(PageMarginBoxSlot::BottomLeft).top.style,
        BorderStyle::None
    );
}

/// `hidden` gates identically to `none` (same §3.3 clause).
#[test]
fn cascade_page_border_css_wide_inherit_takes_root() {
    // `@page` with `border-right: inherit` takes the root element's computed right side.
    // Covers `resolve_border_page_*` helpers for inherit.
    let mut root = ComputedValues::initial();
    root.border.right = crate::resolve::resolve_border(
        Border {
            width: Length::Px(7.0),
            style: BorderStyle::Solid,
            color: BorderColor::CurrentColor,
        },
        root.font_size,
        None,
        &crate::resolve::ResolveContext::initial(),
    );
    let result = page("@page { border-right: inherit }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderRightWidth),
        Some(&PropertyValue::BorderRightWidth(Length::Px(7.0)))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderRightStyle),
        Some(&PropertyValue::BorderRightStyle(BorderStyle::Solid))
    );
    // `border: initial` clears to initial (covers initial/unset arms for all sides).
    let result2 = page("@page { border: initial }", &root);
    assert_eq!(
        result2.declarations().get(&PropertyKey::BorderRightStyle),
        Some(&PropertyValue::BorderRightStyle(BorderStyle::None))
    );
    // `revert` with no lower origin falls back to initial (covers revert fallback).
    let result3 = page("@page { border-right-width: revert }", &root);
    assert_eq!(
        result3.declarations().get(&PropertyKey::BorderRightWidth),
        Some(&PropertyValue::BorderRightWidth(Length::Px(0.0)))
    );
}

#[test]
fn cascade_page_border_all_sides_css_wide() {
    // Cover `resolve_border_page_*` left/top/bottom branches: each side's inherit
    // takes its own root side; initial clears.
    let mut root = ComputedValues::initial();
    root.border.top.width = crate::resolve::ComputedLength(1.0);
    root.border.top.style = BorderStyle::Solid;
    root.border.right.width = crate::resolve::ComputedLength(2.0);
    root.border.right.style = BorderStyle::Solid;
    root.border.bottom.width = crate::resolve::ComputedLength(3.0);
    root.border.bottom.style = BorderStyle::Solid;
    root.border.left.width = crate::resolve::ComputedLength(4.0);
    root.border.left.style = BorderStyle::Solid;
    let result = page(
        "@page { border-top-width: inherit; border-right-width: inherit; \
         border-bottom-width: inherit; border-left-width: inherit; \
         border-top-style: inherit; border-right-style: inherit; \
         border-bottom-style: inherit; border-left-style: inherit; \
         border-left-color: inherit }",
        &root,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(1.0)))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderRightWidth),
        Some(&PropertyValue::BorderRightWidth(Length::Px(2.0)))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderBottomWidth),
        Some(&PropertyValue::BorderBottomWidth(Length::Px(3.0)))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderLeftWidth),
        Some(&PropertyValue::BorderLeftWidth(Length::Px(4.0)))
    );
}

#[test]
fn cascade_page_border_top_and_bottom_shorthands() {
    // `@page` counterpart of `cascade_page_border_css_wide_inherit_takes_root` for
    // the `border-top` / `border-bottom` shorthands: a CSS-wide keyword resolves
    // against the root's own side, and a value form expands to that side's
    // longhands with its width absolutized against the page font-size.
    let mut root = ComputedValues::initial();
    root.border.top.width = crate::resolve::ComputedLength(6.0);
    root.border.top.style = BorderStyle::Dotted;
    let result = page(
        "@page { font-size: 20px; border-top: inherit; border-bottom: 0.5em solid }",
        &root,
    );
    let get = |key| result.declarations().get(&key).cloned();
    assert_eq!(
        get(PropertyKey::BorderTopWidth),
        Some(PropertyValue::BorderTopWidth(Length::Px(6.0)))
    );
    assert_eq!(
        get(PropertyKey::BorderTopStyle),
        Some(PropertyValue::BorderTopStyle(BorderStyle::Dotted))
    );
    assert_eq!(
        get(PropertyKey::BorderBottomWidth),
        Some(PropertyValue::BorderBottomWidth(Length::Px(10.0)))
    );
    assert_eq!(
        get(PropertyKey::BorderBottomStyle),
        Some(PropertyValue::BorderBottomStyle(BorderStyle::Solid))
    );
    assert_eq!(
        get(PropertyKey::BorderBottomColor),
        Some(PropertyValue::BorderBottomColor(BorderColor::CurrentColor))
    );
    // `border-bottom: initial` clears the bottom side only.
    let result2 = page(
        "@page { border-bottom: initial; border-right: 1px solid }",
        &root,
    );
    assert_eq!(
        result2.declarations().get(&PropertyKey::BorderBottomStyle),
        Some(&PropertyValue::BorderBottomStyle(BorderStyle::None))
    );
    assert_eq!(
        result2.declarations().get(&PropertyKey::BorderRightStyle),
        Some(&PropertyValue::BorderRightStyle(BorderStyle::Solid))
    );
}

#[test]
fn cascade_page_border_width_is_gated_by_border_style_hidden() {
    let root = ComputedValues::initial();
    let result = page(
        "@page { border-top-width: 5px; border-top-style: hidden }",
        &root,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(0.0))),
    );
}

/// An **undeclared** `border-*-style` is its initial value `none` — §6
/// gives the page context "a computed value for every property" and
/// `border-style` is not inherited. So a lone `border-top-width` gates to
/// zero, exactly as `ComputedValues::initial().border.top.width` does on
/// the element path.
#[test]
fn cascade_page_border_width_alone_gates_to_zero_via_initial_style() {
    let root = ComputedValues::initial();
    let result = page("@page { border-top-width: 5px }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(0.0))),
    );
    assert_eq!(
        crate::computed::ComputedValues::initial().border.top.width,
        ComputedLength::ZERO,
        "element path agrees — the gate is one rule, not two",
    );
}

/// A visible style lets the width through, absolutized against the page
/// context's font-size (`0.5em` of 20px = 10px). Guards against a gate that
/// zeroes everything.
#[test]
fn cascade_page_border_width_with_visible_style_is_absolutized() {
    let root = ComputedValues::initial();
    let result = page(
        "@page { font-size: 20px; border-top-width: 0.5em; border-top-style: solid }",
        &root,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(10.0))),
    );
}

/// The style gate applies independently to each border side; all four
/// sides are checked with distinct values.
///
/// **What it does and does not catch**: the gate is binary, so of the 6
/// possible side pairings this catches the 4 that straddle it
/// (gated ↔ ungated); swapping the two gated sides (top ↔ bottom) or the
/// two ungated ones is observable only through the distinct widths, which
/// is why `6px` and `8px` differ. A mix-up *within* the gated pair stays
/// invisible here — `page_context_border_styles` guards that structurally
/// by naming the side in each match arm rather than looking it up by key.
#[test]
fn cascade_page_border_width_gate_is_per_side() {
    let root = ComputedValues::initial();
    let result = page(
        "@page { border-top-width: 5px; border-top-style: none; \
             border-right-width: 6px; border-right-style: solid; \
             border-bottom-width: 7px; border-bottom-style: none; \
             border-left-width: 8px; border-left-style: solid }",
        &root,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(0.0))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderRightWidth),
        Some(&PropertyValue::BorderRightWidth(Length::Px(6.0))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderBottomWidth),
        Some(&PropertyValue::BorderBottomWidth(Length::Px(0.0))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderLeftWidth),
        Some(&PropertyValue::BorderLeftWidth(Length::Px(8.0))),
    );
}

/// `line-height: <percentage>` is absolutized against the page context's
/// own font-size — CSS Inline 3 §5.1
/// <https://www.w3.org/TR/css-inline-3/#propdef-line-height> "Percentages:
/// computed relative to 1em". 150% of 20px = 30px.
#[test]
fn cascade_page_line_height_percentage_is_absolutized() {
    let root = ComputedValues::initial();
    let result = page("@page { font-size: 20px; line-height: 150% }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::LineHeight),
        Some(&PropertyValue::LineHeight(LineHeight::Length(Length::Px(
            30.0
        )))),
    );
}

/// `line-height: <number>` survives phase 3 as a number — the distinction
/// is load-bearing in the computed layer (§5.1: the number is inherited and
/// multiplied by each context's own font-size). `normal` likewise stays a
/// keyword (resolved at the used-value layer).
#[test]
fn cascade_page_line_height_number_and_normal_stay_keywords() {
    let root = ComputedValues::initial();
    assert_eq!(
        page("@page { line-height: 1.5 }", &root)
            .declarations()
            .get(&PropertyKey::LineHeight),
        Some(&PropertyValue::LineHeight(LineHeight::Number(1.5))),
    );
    assert_eq!(
        page("@page { line-height: normal }", &root)
            .declarations()
            .get(&PropertyKey::LineHeight),
        Some(&PropertyValue::LineHeight(LineHeight::Normal)),
    );
}

/// `margin` / `width` / `height` take `<length-percentage> | auto`; `auto`
/// is a keyword in the computed layer and must survive phase 3.
#[test]
fn cascade_page_auto_survives_phase_3() {
    let root = ComputedValues::initial();
    let result = page("@page { margin-top: auto; width: auto }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginTop),
        Some(&PropertyValue::MarginTop(LengthOrAuto::Auto)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::Auto)),
    );
}

/// Every remaining box property goes through phase 3, not just `padding` —
/// enumerated so a missing arm in `absolutize_in_page_context` cannot hide
/// behind the `padding` tests.
#[test]
fn cascade_page_all_box_properties_are_absolutized() {
    let root = ComputedValues::initial(); // 16px
    let result = page(
        "@page { padding-right: 1em; margin-bottom: 1em; width: 1em; height: 1em }",
        &root,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::PaddingRight),
        Some(&PropertyValue::PaddingRight(
            LengthPercentageOrCalc::Length(Length::Px(16.0)).into()
        )),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginBottom),
        Some(&PropertyValue::MarginBottom(LengthOrAuto::Length(
            Length::Px(16.0)
        ))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::Length(Length::Px(
            16.0
        )))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::Height),
        Some(&PropertyValue::Height(LengthOrAuto::Length(Length::Px(
            16.0
        )))),
    );
}

/// `absolutize_in_page_context`'s grid arms (`gtt`'s inner
/// `grid_track_breadth_from_computed` / `grid_inflexible_breadth_from_computed`
/// / `grid_track_size_from_computed` / `grid_track_list_from_computed`
/// round-trip helpers) round-trip every `<track-breadth>` keyword,
/// `minmax()`, `fit-content()`, `repeat()`, and top-level `none` —
/// `author_grid_template_columns_track_list_absolutizes_through_cascade`
/// (`cascade.rs`) only exercises a bare `<length>` track, which leaves
/// every other shape in this round trip unreached.
#[test]
fn cascade_page_grid_template_columns_keeps_mixed_calc_tracks() {
    // `1em` is the initial font size. A calc with no percentage left is
    // clamped to the `[0,∞]` range at computed-value time, and one with no
    // length left becomes a plain percentage.
    let root = ComputedValues::initial();
    let result = page(
        "@page { grid-template-columns: calc(50% - 1em) \
             minmax(calc(10% + 1em), 1fr) calc(1em - 100px) calc(20% + 1em - 1em); }",
        &root,
    );
    let declarations = result.declarations();
    let Some(PropertyValue::GridTemplateColumns(GridTemplateTracks::List(list))) =
        declarations.get(&PropertyKey::GridTemplateColumns)
    else {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        panic!("expected a track list");
    };
    let calc = |percent, px| LengthPercentageOrCalc::Calc(CalcLengthPercentage { percent, px });
    assert_eq!(
        list.components,
        vec![
            GridTrackListComponent::Size(GridTrackSize::Breadth(GridTrackBreadth::Calc(calc(
                50.0,
                -INITIAL_FONT_SIZE_PX
            )))),
            GridTrackListComponent::Size(GridTrackSize::MinMax(
                GridInflexibleBreadth::Calc(calc(10.0, INITIAL_FONT_SIZE_PX)),
                GridTrackBreadth::Flex(1.0),
            )),
            GridTrackListComponent::Size(GridTrackSize::Breadth(GridTrackBreadth::Length(
                Length::Px(0.0)
            ))),
            GridTrackListComponent::Size(GridTrackSize::Breadth(GridTrackBreadth::Length(
                Length::Percent(20.0)
            ))),
        ]
    );
}

#[test]
fn cascade_page_grid_template_columns_round_trips_every_track_shape_through_phase_3() {
    let root = ComputedValues::initial();
    let result = page(
        "@page { \
             grid-template-columns: 50% max-content minmax(min-content, 2fr) \
             minmax(max-content, 3fr) minmax(auto, 10px) minmax(20px, max-content) \
             minmax(20%, min-content) fit-content(40%) fit-content(25px) auto \
             repeat(2, min-content); \
             grid-template-rows: none; \
             }",
        &root,
    );
    let declarations = result.declarations();
    let Some(PropertyValue::GridTemplateColumns(GridTemplateTracks::List(list))) =
        declarations.get(&PropertyKey::GridTemplateColumns)
    else {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        panic!("expected a track list");
    };
    assert_eq!(list.components.len(), 11);
    assert_eq!(
        list.components[0],
        GridTrackListComponent::Size(GridTrackSize::Breadth(GridTrackBreadth::Length(
            Length::Percent(50.0)
        )))
    );
    assert_eq!(
        list.components[1],
        GridTrackListComponent::Size(GridTrackSize::Breadth(GridTrackBreadth::MaxContent))
    );
    assert_eq!(
        list.components[2],
        GridTrackListComponent::Size(GridTrackSize::MinMax(
            GridInflexibleBreadth::MinContent,
            GridTrackBreadth::Flex(2.0),
        ))
    );
    assert_eq!(
        list.components[3],
        GridTrackListComponent::Size(GridTrackSize::MinMax(
            GridInflexibleBreadth::MaxContent,
            GridTrackBreadth::Flex(3.0),
        ))
    );
    assert_eq!(
        list.components[4],
        GridTrackListComponent::Size(GridTrackSize::MinMax(
            GridInflexibleBreadth::Auto,
            GridTrackBreadth::Length(Length::Px(10.0)),
        ))
    );
    assert_eq!(
        list.components[5],
        GridTrackListComponent::Size(GridTrackSize::MinMax(
            GridInflexibleBreadth::Length(Length::Px(20.0)),
            GridTrackBreadth::MaxContent,
        ))
    );
    assert_eq!(
        list.components[6],
        GridTrackListComponent::Size(GridTrackSize::MinMax(
            GridInflexibleBreadth::Length(Length::Percent(20.0)),
            GridTrackBreadth::MinContent,
        ))
    );
    assert_eq!(
        list.components[7],
        GridTrackListComponent::Size(GridTrackSize::FitContent(Length::Percent(40.0)))
    );
    assert_eq!(
        list.components[8],
        GridTrackListComponent::Size(GridTrackSize::FitContent(Length::Px(25.0)))
    );
    assert_eq!(
        list.components[9],
        GridTrackListComponent::Size(GridTrackSize::Breadth(GridTrackBreadth::Auto))
    );
    assert_eq!(
        list.components[10],
        GridTrackListComponent::Repeat(GridTrackRepeat {
            count: GridRepeatCount::Count(2),
            line_names: vec![vec![], vec![]],
            tracks: vec![GridTrackSize::Breadth(GridTrackBreadth::MinContent)],
        })
    );
    assert_eq!(
        declarations.get(&PropertyKey::GridTemplateRows),
        Some(&PropertyValue::GridTemplateRows(GridTemplateTracks::None)),
    );
}

/// The `PageInheritance::LegacyInitialValues` path also runs phase 3,
/// against the initial values. Guards against the absolutization being
/// wired only into the `FromRoot` branch.
#[test]
fn cascade_page_phase_3_runs_on_the_legacy_initial_values_path() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { padding: 2em }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(padding_top_of(&result), Some(Length::Px(32.0)));
}

/// Phase 3 must not re-absolutize `font-size` — phase 2 already resolved it
/// against the *inheritance parent*, and a second pass would use the page
/// context's own (already-resolved) value as the basis. Root 20px, `2em`
/// → 40px; a double application would give 80px.
#[test]
fn cascade_page_font_size_is_not_absolutized_twice() {
    let root = root_with_font_size(20.0);
    let result = page("@page { font-size: 2em }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::FontSize),
        Some(&PropertyValue::FontSize(Length::Px(40.0))),
    );
}

/// Direct unit test of the total fallback in `page_context_font_size`: with
/// no `font-size` winner the basis is the inheritance parent's computed
/// font-size (§6 "The page context inherits from the root element").
#[test]
fn page_context_font_size_falls_back_to_inherited() {
    let root = root_with_font_size(24.0);
    assert_eq!(
        page_context_font_size(&HashMap::new(), &root),
        ComputedLength(24.0),
    );
}

/// Direct unit test of the "undeclared style = initial `none`" rule in
/// `page_context_border_styles`, on all four sides.
#[test]
fn page_context_border_styles_default_to_initial_none() {
    let styles = page_context_border_styles(&HashMap::new());
    assert_eq!(styles.top, BorderStyle::None);
    assert_eq!(styles.right, BorderStyle::None);
    assert_eq!(styles.bottom, BorderStyle::None);
    assert_eq!(styles.left, BorderStyle::None);
}

#[test]
fn page_context_outline_style_defaults_to_initial_none() {
    assert_eq!(
        page_context_outline_style(&HashMap::new()),
        OutlineStyle::None
    );
}

#[test]
fn cascade_page_outline_color_preserves_invert_and_currentcolor() {
    let root = ComputedValues::initial();
    let invert = page("@page { outline-color: invert }", &root);
    assert_eq!(
        invert.declarations().get(&PropertyKey::OutlineColor),
        Some(&PropertyValue::OutlineColor(OutlineColor::Invert))
    );

    let current = page("@page { outline-color: currentcolor }", &root);
    assert_eq!(
        current.declarations().get(&PropertyKey::OutlineColor),
        Some(&PropertyValue::OutlineColor(OutlineColor::CurrentColor))
    );
}

#[test]
fn cascade_page_outline_width_is_gated_by_outline_style_winner() {
    let root = root_with_font_size(20.0);
    let undeclared = page("@page { outline-width: 2em }", &root);
    assert_eq!(
        undeclared.declarations().get(&PropertyKey::OutlineWidth),
        Some(&PropertyValue::OutlineWidth(Length::Px(0.0)))
    );

    let none = page("@page { outline-width: 2em; outline-style: none }", &root);
    assert_eq!(
        none.declarations().get(&PropertyKey::OutlineWidth),
        Some(&PropertyValue::OutlineWidth(Length::Px(0.0)))
    );

    let solid = page("@page { outline-width: 2em; outline-style: solid }", &root);
    assert_eq!(
        solid.declarations().get(&PropertyKey::OutlineWidth),
        Some(&PropertyValue::OutlineWidth(Length::Px(40.0)))
    );
}

#[test]
fn page_context_overflow_pair_collects_both_axes() {
    // Sibling of `page_context_border_styles_default_to_initial_none`
    // above — covers `page_context_overflow_pair`'s `OverflowX`/
    // `OverflowY` match arms — `resolved`'s
    // `HashMap` iteration only ever yields one winner at a time, so
    // both axes need collecting into a single `OverflowXY` before the
    // CSS Overflow 3 §3.1 cross-axis coupling gate can run in phase 3
    // (this test only pins the collection step, not the gate itself —
    // see `property::tests::resolve_overflow_*` for that).
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { overflow-x: hidden; overflow-y: scroll; }",
        Origin::Author,
    );
    let query = PageContextQuery::default();
    let result = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    assert_eq!(
        result.declarations().get(&PropertyKey::OverflowX),
        Some(&PropertyValue::OverflowX(OverflowValue::Hidden)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OverflowY),
        Some(&PropertyValue::OverflowY(OverflowValue::Scroll)),
    );
}

/// Exercise shorthand fall-through values directly. Normal cascade entry
/// points expand these values before phase 3; the direct test also keeps
/// the phase-3 function panic-free for defensive inputs.
#[test]
fn absolutize_in_page_context_shorthand_fall_throughs() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Padding(Box::new(Sides::all(
                LengthPercentageOrCalc::Length(Length::Em(2.0)).into()
            )))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Padding(Box::new(Sides::all(
            LengthPercentageOrCalc::Length(Length::Px(40.0)).into()
        ))),
    );
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Margin(Box::new(Sides::all(
                LengthOrAuto::Length(Length::Rem(2.0))
            )))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Margin(Box::new(Sides::all(LengthOrAuto::Length(Length::Px(32.0))))),
    );
    // Each side of the `border` shorthand gates on the style it carries
    // itself, not on `border_styles` (which describes the longhands).
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Border(Sides::all(Border {
                width: Length::Em(1.0),
                style: BorderStyle::Solid,
                color: BorderColor::CurrentColor,
            }))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Border(Sides::all(Border {
            width: Length::Px(20.0),
            style: BorderStyle::Solid,
            color: BorderColor::CurrentColor,
        })),
    );
    // `box-shadow: none` reuses the shared empty Arc without allocating.
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::BoxShadow(Arc::new(Vec::new(),))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::BoxShadow(Arc::new(Vec::new())),
    );
    // `overflow` shorthand fall-through — resolves
    // against its *own* pair, ignoring the `overflow_pair` parameter
    // (which describes the longhands, sibling note to the `border` case
    // above). `y: Hidden` is "neither visible nor clip", so `x: Visible`
    // computes to `Auto` (CSS Overflow 3 §3.1); `y` itself is unaffected
    // since `x`'s specified value (`Visible`) does not trigger the gate.
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Overflow(OverflowXY {
                x: OverflowValue::Visible,
                y: OverflowValue::Hidden,
            })),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Overflow(OverflowXY {
            x: OverflowValue::Auto,
            y: OverflowValue::Hidden,
        }),
    );
    // `background` shorthand fall-through — resolves its own
    // `position`/`size` fields (distinct em/rem values per axis, same
    // field-swap-detecting shape as the `border` case above), leaving
    // the other 6 fields untouched via the struct-update `..shorthand`.
    let shorthand = BackgroundShorthand {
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
                horizontal: CssPositionOffset::Start(Length::Em(1.0)),
                vertical: CssPositionOffset::Start(Length::Rem(2.0)),
            },
            size: BackgroundSize::Explicit {
                width: LengthOrAuto::Length(Length::Em(3.0)),
                height: LengthOrAuto::Length(Length::Rem(4.0)),
            },
            clip: VisualBox::BorderBox,
            origin: VisualBox::PaddingBox,
        }]),
    };
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Background(Box::new(
                shorthand.clone()
            ))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Background(Box::new(BackgroundShorthand {
            layers: Box::new([BackgroundLayerSpec {
                position: CssPosition {
                    horizontal: CssPositionOffset::Start(Length::Px(20.0)),
                    vertical: CssPositionOffset::Start(Length::Px(32.0)),
                },
                size: BackgroundSize::Explicit {
                    width: LengthOrAuto::Length(Length::Px(60.0)),
                    height: LengthOrAuto::Length(Length::Px(64.0)),
                },
                ..shorthand.layers[0].clone()
            }]),
            ..shorthand
        })),
    );
    // `font` shorthand fall-through — resolves its own `size`/
    // `line-height` fields (distinct em/rem values, same
    // field-swap-detecting shape as the `background` case above),
    // leaving the other 4 fields untouched via the struct-update
    // `..shorthand`.
    let font = FontShorthand {
        style: FontStyle::Italic,
        variant: FontVariantCaps::SmallCaps,
        weight: FontWeightValue::Absolute(700.0),
        size: FontShorthandSize::Absolute(Length::Em(1.5)),
        line_height: LineHeight::Length(Length::Rem(2.0)),
        family: Arc::new(vec![crate::property::FontFamilyName::generic("serif")]),
    };
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Font(Box::new(font.clone()))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Font(Box::new(FontShorthand {
            size: FontShorthandSize::Absolute(Length::Px(30.0)),
            line_height: LineHeight::Length(Length::Px(32.0)),
            ..font.clone()
        })),
    );
    // `<absolute-size>` keywords, as shorthand size and as longhand, converge
    // to px with the default 16px `medium` (`small` is 8/9 of it), whatever
    // the context font size.
    let keyword_font = FontShorthand {
        size: FontShorthandSize::Keyword(crate::property::AbsoluteFontSize::Small),
        ..font.clone()
    };
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Font(Box::new(keyword_font))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Font(Box::new(FontShorthand {
            size: FontShorthandSize::Absolute(Length::Px(
                crate::property::AbsoluteFontSize::Small.px_for_medium(16.0),
            )),
            line_height: LineHeight::Length(Length::Px(32.0)),
            ..font.clone()
        })),
    );
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::FontSizeKeyword(
                crate::property::AbsoluteFontSize::XLarge
            )),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::FontSize(Length::Px(24.0)),
    );
    // A mixed calc, as shorthand size and as longhand, resolves against the
    // context font size.
    let half_plus_2px = crate::property::RelativeCalcLengthPercentage::from_unit(50.0, "%")
        .and_then(|half| {
            half.add_scaled(
                crate::property::RelativeCalcLengthPercentage::from_unit(2.0, "px")?,
                1.0,
            )
        })
        .unwrap();
    let calc_font = FontShorthand {
        size: FontShorthandSize::Calc(half_plus_2px),
        ..font.clone()
    };
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Font(Box::new(calc_font))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Font(Box::new(FontShorthand {
            size: FontShorthandSize::Absolute(Length::Px(12.0)),
            line_height: LineHeight::Length(Length::Px(32.0)),
            ..font.clone()
        })),
    );
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::FontSizeCalc(half_plus_2px)),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::FontSize(Length::Px(12.0)),
    );
    // `Relative` size converges to the same `Absolute(Px(_))` shape the
    // `FontSizeRelative` longhand arm produces (same basis).
    let relative_font = FontShorthand {
        size: FontShorthandSize::Relative(RelativeFontSize::Larger),
        ..font.clone()
    };
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Font(Box::new(relative_font))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Font(Box::new(FontShorthand {
            size: FontShorthandSize::Absolute(Length::Px(24.0)),
            line_height: LineHeight::Length(Length::Px(32.0)),
            ..font
        })),
    );
    // `text-decoration` shorthand fall-through — only `thickness` is
    // absolutized (same basis as the `TextDecorationThickness` longhand
    // arm above); line/style/color pass through untouched. `Auto`
    // thickness survives as a keyword, `Length` converges to `Px`.
    for thickness in [
        TextDecorationThickness::Auto,
        TextDecorationThickness::Length(Length::Em(1.5)),
    ] {
        let decoration = TextDecorationShorthand {
            line: TextDecorationLine::UNDERLINE,
            style: TextDecorationStyle::Wavy,
            color: TextDecorationColor::CurrentColor,
            thickness,
        };
        let expected_thickness = match thickness {
            TextDecorationThickness::Auto | TextDecorationThickness::FromFont => thickness,
            TextDecorationThickness::Length(_) => TextDecorationThickness::Length(Length::Px(30.0)),
        };
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::TextDecoration(decoration)),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::TextDecoration(TextDecorationShorthand {
                thickness: expected_thickness,
                ..decoration
            }),
        );
    }
    // `text-decoration-inset` fall-through — `Auto` survives as a
    // keyword (same shape as the `Auto` thickness case above).
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::TextDecorationInset(
                TextDecorationInset::Auto
            )),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::TextDecorationInset(TextDecorationInset::Auto),
    );
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::TextDecorationInset(
                TextDecorationInset::Lengths {
                    start: Length::Em(1.5),
                    end: Length::Rem(2.0),
                },
            )),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::TextDecorationInset(TextDecorationInset::Lengths {
            start: Length::Px(30.0),
            end: Length::Px(32.0),
        }),
    );
    // `text-underline-offset` percentages stay relative so they rescale
    // with the font size of whichever box inherits them.
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::TextUnderlineOffset(
                TextUnderlineOffset::Length(Length::Percent(25.0)),
            )),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::TextUnderlineOffset(TextUnderlineOffset::Length(Length::Percent(25.0))),
    );
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::TextUnderlineOffset(
                TextUnderlineOffset::Calc(LengthPercentageCalc {
                    percent: -50.0,
                    px: 0.0,
                    em: 2.0,
                    ch: 0.0,
                }),
            )),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::TextUnderlineOffset(TextUnderlineOffset::Calc(LengthPercentageCalc {
            percent: -50.0,
            px: 40.0,
            em: 0.0,
            ch: 0.0,
        },)),
    );
    // `flex-basis` intrinsic keywords round-trip as keywords through
    // the `fb` helper (same shape as `Content`, which the corpus pins
    // via its own sample).
    for basis in [
        FlexBasisValue::MinContent,
        FlexBasisValue::MaxContent,
        FlexBasisValue::FitContent,
    ] {
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::FlexBasis(basis)),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::FlexBasis(basis),
        );
    }
    // Bare `TextDecorationThickness` longhands — `Auto`/`FromFont`
    // survive as keywords (the `Length` shape is already pinned via the
    // corpus sample + the shorthand case above).
    for thickness in [
        TextDecorationThickness::Auto,
        TextDecorationThickness::FromFont,
    ] {
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::TextDecorationThickness(
                    thickness
                )),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::TextDecorationThickness(thickness),
        );
    }
}

/// Check absolute conversion for the two-value logical box shorthands
/// defined by CSS Logical Properties and Values Level 1 §4.2/§4.4.
#[test]
fn absolutize_in_page_context_logical_shorthand_fall_throughs() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::PaddingInline(StartEnd {
                start: LengthPercentageOrCalc::Length(Length::Em(2.0)).into(),
                end: LengthPercentageOrCalc::Length(Length::Em(3.0)).into(),
            })),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::PaddingInline(StartEnd {
            start: LengthPercentageOrCalc::Length(Length::Px(40.0)).into(),
            end: LengthPercentageOrCalc::Length(Length::Px(60.0)).into(),
        }),
    );
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::PaddingBlock(StartEnd {
                start: LengthPercentageOrCalc::Length(Length::Em(1.0)).into(),
                end: LengthPercentageOrCalc::Length(Length::Em(4.0)).into(),
            })),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::PaddingBlock(StartEnd {
            start: LengthPercentageOrCalc::Length(Length::Px(20.0)).into(),
            end: LengthPercentageOrCalc::Length(Length::Px(80.0)).into(),
        }),
    );
    // `margin-inline`/`margin-block` additionally check that `auto` survives
    // the round-trip on whichever side carries it (`margin_lpa`'s `Auto`
    // preservation, `absolutize_in_page_context`'s `margin_lpa` doc).
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::MarginInline(StartEnd {
                start: LengthOrAuto::Length(Length::Rem(2.0)),
                end: LengthOrAuto::Auto,
            })),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::MarginInline(StartEnd {
            start: LengthOrAuto::Length(Length::Px(32.0)),
            end: LengthOrAuto::Auto,
        }),
    );
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::MarginBlock(StartEnd {
                start: LengthOrAuto::Auto,
                end: LengthOrAuto::Length(Length::Rem(3.0)),
            })),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::MarginBlock(StartEnd {
            start: LengthOrAuto::Auto,
            end: LengthOrAuto::Length(Length::Px(48.0)),
        }),
    );
}

/// Check absolute conversion for the `inset` shorthand and its two-value
/// logical forms, which `absolutize_in_page_context` handles like the margin
/// ones (`auto` survives on whichever side carries it).
#[test]
fn absolutize_in_page_context_inset_shorthand_fall_throughs() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);
    let absolutize = |value| {
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(value),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        )
    };

    assert_eq!(
        absolutize(PropertyValue::Inset(Box::new(Sides {
            top: LengthOrAuto::Length(Length::Em(1.0)),
            right: LengthOrAuto::Auto,
            bottom: LengthOrAuto::Length(Length::Rem(2.0)),
            left: LengthOrAuto::Length(Length::Px(5.0)),
        }))),
        PropertyValue::Inset(Box::new(Sides {
            top: LengthOrAuto::Length(Length::Px(20.0)),
            right: LengthOrAuto::Auto,
            bottom: LengthOrAuto::Length(Length::Px(32.0)),
            left: LengthOrAuto::Length(Length::Px(5.0)),
        })),
    );
    assert_eq!(
        absolutize(PropertyValue::InsetInline(StartEnd {
            start: LengthOrAuto::Length(Length::Rem(2.0)),
            end: LengthOrAuto::Auto,
        })),
        PropertyValue::InsetInline(StartEnd {
            start: LengthOrAuto::Length(Length::Px(32.0)),
            end: LengthOrAuto::Auto,
        }),
    );
    assert_eq!(
        absolutize(PropertyValue::InsetBlock(StartEnd {
            start: LengthOrAuto::Auto,
            end: LengthOrAuto::Length(Length::Em(3.0)),
        })),
        PropertyValue::InsetBlock(StartEnd {
            start: LengthOrAuto::Auto,
            end: LengthOrAuto::Length(Length::Px(60.0)),
        }),
    );
}

/// Direct exercise of `absolutize_in_page_context`'s `flex-basis`/
/// `row-gap`/`column-gap` handling (the local `fb`/`lpn` helpers
/// above) across every one of their match arms — the `sample_for`
/// corpus (`page_corpus`) intentionally samples these three properties
/// with a `<length>` (`Px`-shaped) value only (the "worst case" per
/// that macro's own convention), which never reaches `fb`'s
/// `Auto`/`Content`/`Percent` arms nor `lpn`'s `Normal`/`Percent` arms.
/// This test pins all of them directly, sibling to
/// `absolutize_in_page_context_shorthand_fall_throughs` above.
#[test]
fn absolutize_in_page_context_covers_flex_basis_and_gap_arms() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    for (basis, expected) in [
        (FlexBasisValue::Content, FlexBasisValue::Content),
        (FlexBasisValue::Auto, FlexBasisValue::Auto),
        (
            FlexBasisValue::Length(Length::Percent(50.0)),
            FlexBasisValue::Length(Length::Percent(50.0)),
        ),
        (
            FlexBasisValue::Calc(CalcLengthPercentage {
                percent: 50.0,
                px: -10.0,
            }),
            FlexBasisValue::Calc(CalcLengthPercentage {
                percent: 50.0,
                px: -10.0,
            }),
        ),
    ] {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::FlexBasis(basis)),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::FlexBasis(expected),
            "flex-basis: {basis:?}",
        );
    }

    for gap in [
        LengthOrNormal::Normal,
        LengthOrNormal::Length(Length::Percent(25.0)),
        LengthOrNormal::Calc(LengthPercentageOrCalc::Calc(CalcLengthPercentage {
            percent: 10.0,
            px: 5.0,
        })),
    ] {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::RowGap(gap)),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::RowGap(gap),
            "row-gap: {gap:?}",
        );
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::ColumnGap(gap)),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::ColumnGap(gap),
            "column-gap: {gap:?}",
        );
    }
}

/// Direct exercise of `absolutize_in_page_context`'s `BackgroundSize`
/// arm for the `cover`/`contain` keywords — `page_corpus`'s
/// `BackgroundSize` worst-case sample is always the `Explicit` variant
/// (see `sample_for`), so this test drives the `Cover`/`Contain` arms
/// of the local `lift` helper directly (sibling of
/// `absolutize_in_page_context_covers_flex_basis_and_gap_arms` above).
#[test]
fn absolutize_in_page_context_covers_background_size_cover_and_contain_arms() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    for size in [BackgroundSize::Cover, BackgroundSize::Contain] {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::BackgroundSize(Arc::from([
                    size.clone()
                ]))),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::BackgroundSize(Arc::from([size.clone()])),
            "background-size: {size:?}",
        );
    }
}

/// Direct exercise of `background_size`'s and `css_position`'s local
/// `lift` helpers' `Percent` arm — `page_corpus`'s `BackgroundSize`
/// (`Em`/`Auto`) and `BackgroundPosition` (`Em`/`Rem`) worst-case
/// samples both resolve to `Px` (`resolve_length_percentage` collapses
/// font-relative units to `Px`, never `Percent`), so a percentage
/// payload is the only way to reach `lift`'s `Percent` arm in either
/// function; sibling of
/// `absolutize_in_page_context_covers_background_size_cover_and_contain_arms`
/// above.
#[test]
fn absolutize_in_page_context_covers_background_size_and_position_percent_axis_arms() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    let size = BackgroundSize::Explicit {
        width: LengthOrAuto::Length(Length::Percent(30.0)),
        height: LengthOrAuto::Length(Length::Percent(40.0)),
    };
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::BackgroundSize(Arc::from([
                size.clone()
            ]))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::BackgroundSize(Arc::from([size])),
    );

    let position = CssPosition {
        horizontal: CssPositionOffset::Start(Length::Percent(30.0)),
        vertical: CssPositionOffset::End(Length::Percent(40.0)),
    };
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::BackgroundPosition(Arc::from([
                position
            ]))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::BackgroundPosition(Arc::from([position])),
    );
}

/// Direct exercise of `absolutize_in_page_context`'s `VerticalAlign`
/// arm — the bare keywords stay as-is, `<length>` absolutizes against this
/// page context's own font-size (same "worst case: `Em`" shape
/// `page_corpus`'s `VerticalAlign` sample uses).
#[test]
fn absolutize_in_page_context_covers_vertical_align_length_arm() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    for (specified, expected) in [
        (VerticalAlign::Baseline, VerticalAlign::Baseline),
        (VerticalAlign::Middle, VerticalAlign::Middle),
        (VerticalAlign::TextTop, VerticalAlign::TextTop),
        (VerticalAlign::TextBottom, VerticalAlign::TextBottom),
        (VerticalAlign::Top, VerticalAlign::Top),
        (VerticalAlign::Bottom, VerticalAlign::Bottom),
        (
            VerticalAlign::Length(Length::Em(2.0)),
            VerticalAlign::Length(Length::Px(40.0)),
        ),
        (
            VerticalAlign::Calc(CalcLengthPercentage {
                percent: 50.0,
                px: 20.0,
            }),
            VerticalAlign::Length(Length::Px(20.0)),
        ),
    ] {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::VerticalAlign(specified)),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::VerticalAlign(expected),
            "vertical-align: {specified:?}",
        );
    }
}

/// Direct exercise of `absolutize_in_page_context`'s `TabSize` arm —
/// `<number>` stays as-is (CSS Text Module Level 3 §4.2: "Computed
/// value: the specified number or absolute length"), `<length>`
/// absolutizes against this page context's own font-size (same "worst
/// case: `Em`" shape `page_corpus`'s `TabSize` sample uses).
#[test]
fn absolutize_in_page_context_covers_tab_size_arm() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    for (specified, expected) in [
        (TabSize::Number(4.0), TabSize::Number(4.0)),
        (
            TabSize::Length(Length::Em(2.0)),
            TabSize::Length(Length::Px(40.0)),
        ),
    ] {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::TabSize(specified)),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::TabSize(expected),
            "tab-size: {specified:?}",
        );
    }
}

/// A length of `shape-margin` becomes pixels; a percentage is left for
/// layout to resolve against the containing block.
#[test]
fn absolutize_in_page_context_covers_shape_margin_arm() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);
    for (specified, expected) in [
        (Length::Em(2.0), Length::Px(40.0)),
        (Length::Percent(10.0), Length::Percent(10.0)),
    ] {
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::ShapeMargin(specified)),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::ShapeMargin(expected),
        );
    }
}

/// Page context preserves writing modes for standalone margin text.
#[test]
fn absolutize_in_page_context_preserves_writing_mode() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    for specified in [
        WritingMode::HorizontalTb,
        WritingMode::VerticalRl,
        WritingMode::VerticalLr,
        WritingMode::SidewaysRl,
        WritingMode::SidewaysLr,
    ] {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(PropertyValue::WritingMode(specified)),
                fs,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
                OverflowXY::both(OverflowValue::Visible),
            ),
            PropertyValue::WritingMode(specified),
            "writing-mode: {specified:?}",
        );
    }
}

/// Direct exercise of the `TextShadow` arm of
/// `absolutize_in_page_context` — both the `none` (empty-list) fast
/// path, which reuses the input `Arc` without allocating, and the
/// non-empty path, which absolutizes each item's `offset_x`/`offset_y`/
/// `blur_radius` against this context's own font-size basis (CSS Text
/// Decoration Module Level 3 §4).
#[test]
fn absolutize_in_page_context_covers_text_shadow_arm() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::TextShadow(Arc::new(Vec::new()))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::TextShadow(Arc::new(Vec::new())),
        "text-shadow: none",
    );

    let specified = TextShadowItem {
        offset_x: crate::property::TextShadowLength::Length(Length::Em(1.0)),
        offset_y: crate::property::TextShadowLength::Length(Length::Em(2.0)),
        blur_radius: crate::property::TextShadowLength::Length(Length::Em(0.5)),
        color: TextShadowColor::CurrentColor,
    };
    let expected = TextShadowItem {
        offset_x: crate::property::TextShadowLength::Length(Length::Px(20.0)),
        offset_y: crate::property::TextShadowLength::Length(Length::Px(40.0)),
        blur_radius: crate::property::TextShadowLength::Length(Length::Px(10.0)),
        color: TextShadowColor::CurrentColor,
    };
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::TextShadow(Arc::new(vec![
                specified
            ]))),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::TextShadow(Arc::new(vec![expected])),
        "text-shadow: 1em 2em 0.5em currentcolor",
    );

    let calc = crate::property::TextShadowLength::Calc { px: 10.0, em: -0.5 };
    let calc_shadow = TextShadowItem {
        offset_x: calc,
        offset_y: calc,
        blur_radius: calc,
        color: TextShadowColor::CurrentColor,
    };
    let calc_fs = ComputedLength(40.0);
    let calc_expected = TextShadowItem {
        offset_x: crate::property::TextShadowLength::Length(Length::Px(-10.0)),
        offset_y: crate::property::TextShadowLength::Length(Length::Px(-10.0)),
        blur_radius: crate::property::TextShadowLength::Length(Length::Px(0.0)),
        color: TextShadowColor::CurrentColor,
    };
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::TextShadow(Arc::new(vec![
                calc_shadow
            ]))),
            calc_fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::TextShadow(Arc::new(vec![calc_expected])),
        "text-shadow: calculated negative blur clamps to zero",
    );
}

/// CSS Color 4 §3.3 clamps computed opacity to `[0, 1]`.
#[test]
fn absolutize_in_page_context_covers_opacity_arm_clamp() {
    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);
    let outline = OutlineStyle::None;
    let overflow = OverflowXY::both(OverflowValue::Visible);

    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Opacity(2.0)),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, outline),
            overflow,
        ),
        PropertyValue::Opacity(1.0),
        "opacity: 2 clamps to 1.0",
    );
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Opacity(-0.5)),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, outline),
            overflow,
        ),
        PropertyValue::Opacity(0.0),
        "opacity: -0.5 clamps to 0.0",
    );
    // In-range value passes through unchanged.
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::Opacity(0.5)),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, outline),
            overflow,
        ),
        PropertyValue::Opacity(0.5),
        "opacity: 0.5 is already in range",
    );
}

#[test]
fn cascade_page_computes_border_radius_box_shadow_and_outline() {
    let root = root_with_font_size(20.0);
    let result = page(
        "@page { border-radius: 10% 2em 3em 4em; box-shadow: red 0.5em -1em 0.25em 0.125em, 2px 3px; outline: solid 2em red }",
        &root,
    );

    assert_eq!(
        result.declarations().get(&PropertyKey::BorderRadius),
        Some(&PropertyValue::BorderRadius(Box::new(BorderRadius {
            top_left: Length::Percent(10.0).into(),
            top_right: Length::Px(40.0).into(),
            bottom_right: Length::Px(60.0).into(),
            bottom_left: Length::Px(80.0).into(),
        })))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BoxShadow),
        Some(&PropertyValue::BoxShadow(Arc::new(vec![
            BoxShadowItem {
                offset_x: Length::Px(10.0),
                offset_y: Length::Px(-20.0),
                blur_radius: Length::Px(5.0),
                spread_radius: Length::Px(2.5),
                color: TextShadowColor::Resolved(RED),
                inset: false,
            },
            BoxShadowItem {
                offset_x: Length::Px(2.0),
                offset_y: Length::Px(3.0),
                blur_radius: Length::Px(0.0),
                spread_radius: Length::Px(0.0),
                color: TextShadowColor::CurrentColor,
                inset: false,
            },
        ])))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OutlineWidth),
        Some(&PropertyValue::OutlineWidth(Length::Px(40.0)))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OutlineStyle),
        Some(&PropertyValue::OutlineStyle(OutlineStyle::Solid))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OutlineColor),
        Some(&PropertyValue::OutlineColor(OutlineColor::Resolved(RED)))
    );
}

#[test]
fn cascade_page_preserves_both_elliptical_axes_and_percentage_longhands() {
    let result = page(
        "@page {border-radius:2em / 25%;border-top-left-radius:50% 1em}",
        &root_with_font_size(20.0),
    );
    let Some(PropertyValue::BorderRadius(radius)) =
        result.declarations().get(&PropertyKey::BorderRadius)
    else {
        panic!("missing radius")
    };
    assert_eq!(
        radius.top_left.horizontal,
        crate::property::LengthPercentageOrCalc::from(Length::Percent(50.0))
    );
    assert_eq!(
        radius.top_left.vertical,
        crate::property::LengthPercentageOrCalc::from(Length::Px(20.0))
    );
    let Some(PropertyValue::BorderRadiusTopLeft(corner)) =
        result.declarations().get(&PropertyKey::BorderRadiusTopLeft)
    else {
        panic!("missing corner")
    };
    assert_eq!(
        corner.horizontal,
        crate::property::LengthPercentageOrCalc::from(Length::Percent(50.0))
    );
    assert_eq!(
        corner.vertical,
        crate::property::LengthPercentageOrCalc::from(Length::Px(20.0))
    );
}

/// CSS Basic User Interface Module Level 3 §4: page-context outline
/// declarations use the dedicated `OutlineStyle` carrier, including the
/// outline-only `auto` keyword.
#[test]
fn cascade_page_outline_auto_survives_longhand_expansion() {
    let root = root_with_font_size(20.0);
    let result = page("@page { outline: auto 2em red }", &root);

    assert_eq!(
        result.declarations().get(&PropertyKey::OutlineWidth),
        Some(&PropertyValue::OutlineWidth(Length::Px(40.0)))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OutlineStyle),
        Some(&PropertyValue::OutlineStyle(OutlineStyle::Auto))
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OutlineColor),
        Some(&PropertyValue::OutlineColor(OutlineColor::Resolved(RED)))
    );
}

/// Direct phase-3 inputs may still contain a relative font size; normalize
/// them without panicking and preserve the computed value shape.
#[test]
fn absolutize_in_page_context_font_size_relative_safety_net() {
    use crate::property::RelativeFontSize;

    let fs = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    let styles = Sides::all(BorderStyle::None);

    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::FontSizeRelative(
                RelativeFontSize::Larger
            )),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::FontSize(Length::Px(24.0)),
    );
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(PropertyValue::FontSizeRelative(
                RelativeFontSize::Smaller
            )),
            fs,
            None,
            &ctx,
            PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::None),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::FontSize(Length::Px(20.0 / 1.2)),
    );
}

// The corpus below exercises the computed-value contract and uses an
// exhaustive match so newly added property variants require an explicit
// classification.

/// Number of corpus variants that require no page-context length
/// conversion. The exhaustive match in `absolutize_in_page_context`
/// determines the classification.
// Includes page-only inherit markers, which are resolved before this
// phase and therefore remain unchanged here. ContextualColor is also a
// computed expression; it requires no page-context length conversion.
const PHASE_3_PASS_THROUGH_VARIANTS: usize = 240;
/// Number of corpus variants transformed by page-context resolution.
/// This is derived from the corpus size and the pass-through count.
fn phase_3_transformed_variants() -> usize {
    page_corpus().len() - PHASE_3_PASS_THROUGH_VARIANTS
}

/// Number of raw corpus variants that retain specified-layer values after
/// accounting for phase-2 resolution and keyword-only phase-3 transforms.
/// The count is used to check that page declarations expose computed
/// values rather than unresolved specified values.
const KEYWORD_TRANSFORMED_WITHOUT_RAW_RESIDUE: usize = 4;

fn raw_corpus_residue_variants() -> usize {
    // The five raw page-only inherit markers add specified-layer residue
    // just like the existing three phase-2-only samples. The all-properties
    // rollback marker adds one control value consumed during winner selection.
    phase_3_transformed_variants() + 9 - KEYWORD_TRANSFORMED_WITHOUT_RAW_RESIDUE
}

/// Generate `sample_for` and `ALL_PROPERTY_KEYS` from **one token list**.
/// Writing each `key => value` pair once expands into both
/// `ALL_PROPERTY_KEYS` (the enumeration) and `sample_for` (exhaustive match).
///
/// See the section comment before `page_corpus` (the mechanical check of
/// the "`declarations` are computed values" contract) for the canonical
/// account of what this macro replaces, prevents, and does not prevent.
macro_rules! property_key_samples {
        ($($key:ident => $value:expr),+ $(,)?) => {
            /// Every `PropertyKey` with a 1:1 mapping through
            /// `PropertyValue::key()`, in the order written at the
            /// `property_key_samples!` call (the declaration order in
            /// `property.rs`). Keys shared by multiple `PropertyValue`
            /// variants (`FontSize` / `FontSizeRelative`) occur only once;
            /// `key_sharing_extras` holds the additional variants.
            const ALL_PROPERTY_KEYS: &[PropertyKey] = &[$(PropertyKey::$key),+];

            /// Return one **specified-layer worst-case** `PropertyValue`
            /// sample for the given `PropertyKey`.
            ///
            /// **No wildcard arm** (the `property_key_samples!` expansion
            /// itself has none): adding a `PropertyKey` variant causes a
            /// **compile error** here. See the section comment before
            /// `page_corpus` for the canonical account of what this forces
            /// (ordinary new properties) and what it does not force
            /// (key-sharing variants such as `FontSizeRelative`).
            fn sample_for(key: PropertyKey) -> PropertyValue {
                match key {
                    $(PropertyKey::$key => $value,)+
                }
            }
        };
    }

/// A sample of the gap decoration shorthand `key`: its longhands with their
/// initial values.
fn gap_rule_shorthand_sample(key: PropertyKey) -> PropertyValue {
    let longhands = crate::property::gap_rule_shorthand_longhands(key)
        .expect("gap decoration shorthand")
        .iter()
        .map(|&longhand| sample_for(longhand))
        .collect::<Vec<_>>();
    PropertyValue::GapRuleShorthand(crate::property::GapRuleShorthand::new(key, longhands))
}

property_key_samples! {
    All => PropertyValue::All(CssWideKeyword::RevertLayer),    Color => PropertyValue::Color(RED),
    BackgroundColor => PropertyValue::BackgroundColor(BLUE),
    FontFamily => PropertyValue::FontFamily(Arc::new(vec![crate::property::FontFamilyName::generic("serif")])),
    FontSize => PropertyValue::FontSize(Length::Em(2.0)),
    FontWeight => PropertyValue::FontWeight(FontWeightValue::Bolder),
    LineHeight => PropertyValue::LineHeight(LineHeight::Length(Length::Em(2.0))),
    Display => PropertyValue::Display(DisplayValue::Block),
    Grid => PropertyValue::Grid(GridShorthand {
        rows: GridTemplateTracks::None,
        columns: GridTemplateTracks::None,
        areas: GridTemplateAreasValue::None,
    }),
    GridArea => PropertyValue::GridArea(Arc::new(GridAreaShorthand {
        row_start: GridLineValue::Line(1),
        column_start: GridLineValue::Line(1),
        row_end: GridLineValue::Line(2),
        column_end: GridLineValue::Line(2),
    })),
    CounterReset => PropertyValue::CounterReset(Arc::new(vec![("c".into(), crate::property::CounterResetValue::Integer(0))])),
    CounterIncrement => PropertyValue::CounterIncrement(Arc::new(vec![("c".into(), 1)])),
    CounterSet => PropertyValue::CounterSet(Arc::new(vec![("c".into(), 2)])),
    Content =>
        PropertyValue::Content(Arc::new(vec![ContentComponent::Literal("x".into())].into())),
    StringSet => PropertyValue::StringSet(Arc::new(vec![(
        "s".into(),
        vec![ContentComponent::Literal("x".into())],
    )])),
    Position => PropertyValue::Position(PositionValue::Static),
    TextAlign => PropertyValue::TextAlign(TextAlign::MatchParent),
    HangingPunctuation => PropertyValue::HangingPunctuation(HangingPunctuation::First),
    TextAutospace => PropertyValue::TextAutospace(TextAutospace::Normal),
    TextIndent => PropertyValue::TextIndent(TextIndentValue {
        length: TextIndentLength::Length(Length::Em(2.0)),
        hanging: false,
        each_line: false,
    }),
    PaddingTop => PropertyValue::PaddingTop(PaddingValue::Linear(LengthPercentageOrCalc::Length(Length::Em(2.0)))),
    PaddingRight => PropertyValue::PaddingRight(PaddingValue::Linear(LengthPercentageOrCalc::Length(Length::Em(2.0)))),
    PaddingBottom => PropertyValue::PaddingBottom(PaddingValue::Linear(LengthPercentageOrCalc::Length(Length::Em(2.0)))),
    PaddingLeft => PropertyValue::PaddingLeft(PaddingValue::Linear(LengthPercentageOrCalc::Length(Length::Em(2.0)))),
    Padding => PropertyValue::Padding(Box::new(Sides::all(LengthPercentageOrCalc::Length(Length::Em(2.0)).into()))),
    // `PaddingInline`/`PaddingBlock` — same worst-case unit (`Em`) as
    // `Padding` above, placed right after it to match `PropertyKey`'s
    // own declaration order (`property.rs`'s "shorthand key comes after
    // the longhands it can compete with" placement, `PropertyKey` doc's
    // "declaration order is load-bearing" section).
    PaddingInline => PropertyValue::PaddingInline(StartEnd::both(LengthPercentageOrCalc::Length(Length::Em(2.0)).into())),
    PaddingBlock => PropertyValue::PaddingBlock(StartEnd::both(LengthPercentageOrCalc::Length(Length::Em(2.0)).into())),
    MarginTop => PropertyValue::MarginTop(LengthOrAuto::Length(Length::Rem(2.0))),
    MarginRight => PropertyValue::MarginRight(LengthOrAuto::Length(Length::Rem(2.0))),
    MarginBottom => PropertyValue::MarginBottom(LengthOrAuto::Length(Length::Rem(2.0))),
    MarginLeft => PropertyValue::MarginLeft(LengthOrAuto::Length(Length::Rem(2.0))),
    Margin => PropertyValue::Margin(Box::new(Sides::all(LengthOrAuto::Length(Length::Rem(2.0))))),
    // `MarginInline`/`MarginBlock` — same placement rationale as
    // `PaddingInline`/`PaddingBlock` above.
    MarginInline =>
        PropertyValue::MarginInline(StartEnd::both(LengthOrAuto::Length(Length::Rem(2.0)))),
    MarginBlock =>
        PropertyValue::MarginBlock(StartEnd::both(LengthOrAuto::Length(Length::Rem(2.0)))),
    BorderTopWidth => PropertyValue::BorderTopWidth(Length::Pt(12.0)),
    BorderRightWidth => PropertyValue::BorderRightWidth(Length::Pt(12.0)),
    BorderBottomWidth => PropertyValue::BorderBottomWidth(Length::Pt(12.0)),
    BorderLeftWidth => PropertyValue::BorderLeftWidth(Length::Pt(12.0)),
    BorderTopStyle => PropertyValue::BorderTopStyle(BorderStyle::Solid),
    BorderRightStyle => PropertyValue::BorderRightStyle(BorderStyle::Solid),
    BorderBottomStyle => PropertyValue::BorderBottomStyle(BorderStyle::Solid),
    BorderLeftStyle => PropertyValue::BorderLeftStyle(BorderStyle::Solid),
    BorderTopColor => PropertyValue::BorderTopColor(BorderColor::CurrentColor),
    BorderRightColor => PropertyValue::BorderRightColor(BorderColor::CurrentColor),
    BorderBottomColor => PropertyValue::BorderBottomColor(BorderColor::CurrentColor),
    BorderLeftColor => PropertyValue::BorderLeftColor(BorderColor::CurrentColor),
    Border => PropertyValue::Border(Sides::all(Border {
        width: Length::Em(1.0),
        style: BorderStyle::Solid,
        color: BorderColor::CurrentColor,
    })),
    BorderTop => PropertyValue::BorderTop(Border {
        width: Length::Em(1.0),
        style: BorderStyle::Solid,
        color: BorderColor::CurrentColor,
    }),
    BorderRight => PropertyValue::BorderRight(Border {
        width: Length::Em(1.0),
        style: BorderStyle::Solid,
        color: BorderColor::CurrentColor,
    }),
    BorderBottom => PropertyValue::BorderBottom(Border {
        width: Length::Em(1.0),
        style: BorderStyle::Solid,
        color: BorderColor::CurrentColor,
    }),
    BorderLeft => PropertyValue::BorderLeft(Border {
        width: Length::Em(1.0),
        style: BorderStyle::Solid,
        color: BorderColor::CurrentColor,
    }),
    BorderStyle => PropertyValue::BorderStyle(Sides::all(BorderStyle::Double)),
    BorderWidth => PropertyValue::BorderWidth(Sides::all(Length::Em(2.0))),
    BorderColor => PropertyValue::BorderColor(Sides::all(BorderColor::CurrentColor)),
    BorderBlock => border_axis_sample(PropertyKey::BorderBlock),
    BorderInline => border_axis_sample(PropertyKey::BorderInline),
    BorderBlockWidth => border_axis_sample(PropertyKey::BorderBlockWidth),
    BorderBlockStyle => border_axis_sample(PropertyKey::BorderBlockStyle),
    BorderBlockColor => border_axis_sample(PropertyKey::BorderBlockColor),
    BorderInlineWidth => border_axis_sample(PropertyKey::BorderInlineWidth),
    BorderInlineStyle => border_axis_sample(PropertyKey::BorderInlineStyle),
    BorderInlineColor => border_axis_sample(PropertyKey::BorderInlineColor),
    Width => PropertyValue::Width(LengthOrAuto::Length(Length::Em(3.0))),
    Height => PropertyValue::Height(LengthOrAuto::Length(Length::Em(4.0))),
    MaxWidth => PropertyValue::MaxWidth(LengthOrAuto::Length(Length::Em(5.0))),
    MaxHeight => PropertyValue::MaxHeight(LengthOrAuto::Length(Length::Em(6.0))),
    MinWidth => PropertyValue::MinWidth(LengthOrAuto::Length(Length::Em(7.0))),
    MinHeight => PropertyValue::MinHeight(LengthOrAuto::Length(Length::Em(8.0))),
    MinBlockSize => PropertyValue::MinBlockSize(LengthOrAuto::Length(Length::Em(9.0))),
    MinInlineSize => PropertyValue::MinInlineSize(LengthOrAuto::Length(Length::Em(12.0))),
    MaxInlineSize => PropertyValue::MaxInlineSize(LengthOrAuto::Length(Length::Em(13.0))),
    MaxBlockSize => PropertyValue::MaxBlockSize(LengthOrAuto::Length(Length::Em(14.0))),
    InlineSize => PropertyValue::InlineSize(LengthOrAuto::Length(Length::Em(10.0))),
    BlockSize => PropertyValue::BlockSize(LengthOrAuto::Length(Length::Em(11.0))),
    TextUnderlineOffset => {
        PropertyValue::TextUnderlineOffset(TextUnderlineOffset::Length(Length::Em(9.0)))
    },
    BoxSizing => PropertyValue::BoxSizing(BoxSizing::BorderBox),
    // No specified/computed distinction for `direction` (computed
    // value = specified value) — any value is "worst case".
    Direction => PropertyValue::Direction(Direction::Rtl),
    // `Visible` is deliberately the "worst case" here
    // — it is the one value the CSS Overflow 3 §3.1 cross-axis coupling
    // actually rewrites (`visible` -> `auto`) when the fixed test
    // `overflow_pair`/pair fixtures used by the corpus-driven tests below
    // pair it with a non-visible/clip other axis (see
    // `phase_3_variant_classification_matches_the_documented_counts`).
    OverflowX => PropertyValue::OverflowX(OverflowValue::Visible),
    // `Clip` is the other value the coupling rewrites (`clip` -> `hidden`).
    OverflowY => PropertyValue::OverflowY(OverflowValue::Clip),
    // Self-contained pair whose own two axes already trigger the coupling
    // (`x: Visible` paired with `y: Hidden`, a "neither visible nor clip"
    // value) — the `Overflow` shorthand fall-through arm reads only its
    // own payload, not the external `overflow_pair` parameter.
    Overflow => PropertyValue::Overflow(OverflowXY {
        x: OverflowValue::Visible,
        y: OverflowValue::Hidden,
    }),
    // No specified/computed distinction for `text-decoration-line`/
    // `-style`/`-color` (computed value = specified keyword(s)/color,
    // `TextDecorationLine`/`TextDecorationStyle`/`TextDecorationColor`
    // docs) — any value is "worst case" (`Direction` sibling comment
    // above uses the same reasoning).
    TextDecorationLine => PropertyValue::TextDecorationLine(TextDecorationLine::UNDERLINE),
    TextDecorationStyle => PropertyValue::TextDecorationStyle(TextDecorationStyle::Wavy),
    TextDecorationColor =>
        PropertyValue::TextDecorationColor(TextDecorationColor::CurrentColor),
    TextDecoration => PropertyValue::TextDecoration(TextDecorationShorthand {
        line: TextDecorationLine::UNDERLINE,
        style: TextDecorationStyle::Wavy,
        color: TextDecorationColor::CurrentColor,
        thickness: TextDecorationThickness::Length(Length::Em(0.5)),
    }),
    // CSS Text Decoration 4 ED §2.10.4 — keyword-only, carries no
    // length. `All` is the non-initial worst case (`auto` is the spec
    // initial, same reasoning as `BackgroundAttachment`'s `Fixed`
    // sample above).
    TextDecorationSkipInk => {
        PropertyValue::TextDecorationSkipInk(TextDecorationSkipInk::All)
    },
    // ED §2.10.3 — keyword-only, carries no length. `All` is distinct
    // from the spec initial (`start end`, not `all`).
    TextDecorationSkipSpaces => {
        PropertyValue::TextDecorationSkipSpaces(TextDecorationSkipSpaces::All)
    },
    // ED §2.4.1 — `Length::Em` worst-case payload (same convention as
    // `BackgroundSize` above) so this raw sample is caught by
    // `specified_layer_residue` before phase 3 absolutizes it.
    TextDecorationThickness => PropertyValue::TextDecorationThickness(
        TextDecorationThickness::Length(Length::Em(0.5)),
    ),
    // ED §2.9.1 — `Em`/`Rem` worst-case payloads on start/end
    // (distinct edges, same convention as `BackgroundPosition` above).
    TextDecorationInset => {
        PropertyValue::TextDecorationInset(TextDecorationInset::Lengths {
            start: Length::Em(1.0),
            end: Length::Rem(2.0),
        })
    },
    // ED §3.4 — keyword-only, carries no length. Both axes non-initial
    // (`over right` is the spec initial).
    TextEmphasisPosition => PropertyValue::TextEmphasisPosition(
        TextEmphasisPosition::Position {
            vertical: TextEmphasisVEdge::Under,
            horizontal: Some(TextEmphasisHEdge::Left),
        },
    ),
    // ED §2.7 — keyword-only, carries no length. Non-`auto` worst case.
    TextUnderlinePosition => PropertyValue::TextUnderlinePosition(TextUnderlinePosition {
        from_font: false,
        under: true,
        left: false,
        right: true,
    }),
    // Unlike `Direction`/`TextDecorationLine` above, `vertical-align`
    // *does* have a specified/computed distinction now that it carries
    // a `<length>` variant — `Em` (not `Px`) is the worst-case payload,
    // same "exercise phase-3 absolutization" reasoning as
    // `LetterSpacing`/`FlexBasis` below.
    VerticalAlign => PropertyValue::VerticalAlign(VerticalAlign::Length(Length::Em(0.3))),
    // No specified/computed distinction for `font-style` at this
    // crate's scope (computed value = specified keyword, `FontStyle`
    // doc) — any value is "worst case" (`Direction` sibling comment
    // above uses the same reasoning).
    FontStyle => PropertyValue::FontStyle(FontStyle::Italic),
    // No specified/computed distinction for `text-transform`
    // (computed value = specified keyword, `TextTransform` doc) — any
    // value is "worst case" (`Direction` sibling comment above uses
    // the same reasoning).
    TextTransform => PropertyValue::TextTransform(TextTransform::Uppercase),
    // No specified/computed distinction for `visibility` (computed
    // value = specified keyword, `Visibility` doc) — any value is
    // "worst case" (`Direction` sibling comment above uses the same
    // reasoning). `Collapse` chosen over `Hidden`/`Visible` since it is
    // the keyword whose formatting-context-specific behavior this crate
    // does not implement (`Visibility` doc's "Scope carving" section).
    Visibility => PropertyValue::Visibility(Visibility::Collapse),
    // No specified/computed distinction for `z-index` (computed value =
    // specified value, `ZIndexValue` doc) — any value is "worst case"
    // (`Direction` sibling comment above uses the same reasoning). A
    // negative integer exercises the non-`Auto` branch without being
    // mistakable for the zero the `auto` keyword computes to.
    ZIndex => PropertyValue::ZIndex(ZIndexValue::Integer(-3)),
    // No specified/computed distinction for `word-break` (computed
    // value = specified keyword, `WordBreak` doc) — any value is
    // "worst case" (`Direction` sibling comment above uses the same
    // reasoning).
    WordBreak => PropertyValue::WordBreak(WordBreak::BreakAll),
    // No specified/computed distinction for `overflow-wrap` (computed
    // value = specified keyword, `OverflowWrap` doc) — any value is
    // "worst case" (`Direction` sibling comment above uses the same
    // reasoning).
    OverflowWrap => PropertyValue::OverflowWrap(OverflowWrap::Anywhere),
    // `Em`/`Rem` (not `Px`) — same "worst case" reasoning as `Border`/
    // `Width`/`Height`/`MarginTop` above: a font-relative unit exercises
    // phase-3 absolutization (`resolve_letter_spacing`) instead of
    // trivially round-tripping an already-absolute length.
    LetterSpacing => PropertyValue::LetterSpacing(LetterSpacingValue::Length(Length::Em(0.1))),
    WordSpacing => PropertyValue::WordSpacing(WordSpacingValue::Length(Length::Rem(0.2))),
    // No specified/computed distinction for `break-before`/
    // `break-after` (computed value = specified keyword, `BreakBetween`
    // doc) — any value is "worst case" (`Direction` sibling comment
    // above uses the same reasoning). `AvoidPage`/`Page` chosen over
    // `Auto` so the sample is not the initial value.
    BreakBefore => PropertyValue::BreakBefore(BreakBetween::AvoidPage),
    BreakAfter => PropertyValue::BreakAfter(BreakBetween::Page),
    // No specified/computed distinction for `break-inside` either
    // (computed value = specified keyword, `BreakInside` doc) — same
    // reasoning.
    BreakInside => PropertyValue::BreakInside(BreakInside::AvoidPage),
    // No specified/computed distinction for `float` (computed value =
    // specified value, `FloatValue` doc) — any value is "worst case"
    // (`Direction` sibling comment above uses the same reasoning).
    Float => PropertyValue::Float(FloatValue::Left),
    // No specified/computed distinction for `clear` (computed value =
    // specified value, `ClearValue` doc) — any value is "worst case"
    // (`Direction` sibling comment above uses the same reasoning).
    Clear => PropertyValue::Clear(ClearValue::Both),
    // No specified/computed distinction for `white-space` (computed
    // value = specified keyword, `WhiteSpace` doc) — any value is
    // "worst case" (`Direction` sibling comment above uses the same
    // reasoning). `Pre` chosen over `Normal` since it is a non-initial
    // keyword, the same "not the initial value" reasoning
    // `WordBreak`/`OverflowWrap` samples above use.
    WhiteSpace => PropertyValue::WhiteSpace(WhiteSpace::Pre),
    TextWrap => PropertyValue::TextWrap(TextWrapMode::Nowrap),
    // No specified/computed distinction for `flex-direction`/`flex-wrap`
    // (computed value = specified keyword) — any value is "worst case"
    // (`Direction` sibling comment above uses the same reasoning).
    FlexDirection => PropertyValue::FlexDirection(FlexDirectionValue::RowReverse),
    FlexWrap => PropertyValue::FlexWrap(FlexWrapValue::WrapReverse),
    // No specified/computed distinction for `flex-grow`/`flex-shrink`
    // (computed value = specified number, no length payload) — any
    // value is "worst case".
    FlexGrow => PropertyValue::FlexGrow(2.5),
    FlexShrink => PropertyValue::FlexShrink(0.5),
    // `Em` (not `Px`) — same "worst case" reasoning as `Width`/`Height`
    // above: a font-relative unit exercises phase-3 absolutization
    // (`resolve_flex_basis`) instead of trivially round-tripping an
    // already-absolute length.
    FlexBasis => PropertyValue::FlexBasis(FlexBasisValue::Length(Length::Em(2.0))),
    Flex => PropertyValue::Flex(FlexShorthand {
        grow: 2.0,
        shrink: 1.0,
        basis: FlexBasisValue::Length(Length::Rem(1.5)),
    }),
    FlexFlow => PropertyValue::FlexFlow(FlexFlow {
        direction: FlexDirectionValue::Column,
        wrap: FlexWrapValue::Wrap,
    }),
    Order => PropertyValue::Order(5),
    // No specified/computed distinction for `justify-content`/
    // `align-content`/`align-items`/`align-self` — any value is "worst
    // case" (`Direction` sibling comment above uses the same reasoning).
    JustifyContent => PropertyValue::JustifyContent(ContentAlignmentValue::SpaceBetween),
    AlignContent => PropertyValue::AlignContent(ContentAlignmentValue::Center),
    AlignItems => PropertyValue::AlignItems(SelfAlignmentValue::FlexEnd),
    AlignSelf => PropertyValue::AlignSelf(AlignSelfValue::Value(SelfAlignmentValue::Center)),
    // `Em`/`Rem` (not `Px`) — same "worst case" reasoning as
    // `LetterSpacing`/`WordSpacing` above.
    RowGap => PropertyValue::RowGap(LengthOrNormal::Length(Length::Em(0.5))),
    ColumnGap => PropertyValue::ColumnGap(LengthOrNormal::Length(Length::Rem(0.75))),
    Gap => PropertyValue::Gap(GapShorthand {
        row: LengthOrNormal::Length(Length::Em(0.5)),
        column: LengthOrNormal::Length(Length::Rem(0.75)),
    }),
    PlaceContent => PropertyValue::PlaceContent(PlaceContentShorthand {
        align: ContentAlignmentValue::SpaceBetween,
        justify: ContentAlignmentValue::Center,
    }),
    // No specified/computed distinction for `hyphens` (computed value =
    // specified keyword, `Hyphens` doc) — any value is "worst case"
    // (`Direction` sibling comment above uses the same reasoning).
    // `Auto` chosen over `None`/`Manual`, same "the keyword whose
    // behavior this crate does not implement" reasoning `Visibility`'s
    // `Collapse` sample above uses (`Hyphens` doc's "Downstream
    // handoff" section — dictionary-based automatic hyphenation is not
    // implemented).
    Hyphens => PropertyValue::Hyphens(Hyphens::Auto),
    // `Em` (not `Px`) — same "worst case" reasoning as `LetterSpacing`/
    // `WordSpacing` above: a font-relative unit exercises phase-3
    // absolutization (`resolve_tab_size`) instead of trivially
    // round-tripping an already-absolute length.
    TabSize => PropertyValue::TabSize(TabSize::Length(Length::Em(0.5))),
    LineBreak => PropertyValue::LineBreak(LineBreak::Auto),
    TextJustify => PropertyValue::TextJustify(TextJustify::Auto),
    TextAlignAll => PropertyValue::TextAlignAll(TextAlignAll::Start),
    TextAlignLast => PropertyValue::TextAlignLast(TextAlignLast::Auto),
    TextCombineUpright => PropertyValue::TextCombineUpright(TextCombineUpright::None),
    TextOrientation => PropertyValue::TextOrientation(TextOrientation::Mixed),
    UnicodeBidi => PropertyValue::UnicodeBidi(UnicodeBidi::Normal),
    // No specified/computed distinction for `font-variant-caps`
    // (computed value = specified keyword, `FontVariantCaps` doc) — any
    // value is "worst case" (`Direction` sibling comment above uses the
    // same reasoning). `SmallCaps` chosen over `Normal` since it is a
    // non-initial keyword, the same "not the initial value" reasoning
    // `WordBreak`/`WhiteSpace` samples above use.
    FontVariantCaps => PropertyValue::FontVariantCaps(FontVariantCaps::SmallCaps),
    // No specified/computed distinction for `quotes` (computed value =
    // specified value, `ComputedValues::quotes` doc) — any value is
    // "worst case" (`Direction` sibling comment above uses the same
    // reasoning).
    Quotes => PropertyValue::Quotes(Arc::new(vec![("«".into(), "»".into())])),
    // `Em` (not `Px`) offsets/blur — same "worst case" reasoning as
    // `FlexBasis`/`RowGap` above: exercises phase-3 absolutization
    // (`resolve_text_shadow_item`) instead of trivially round-tripping
    // an already-absolute length. `color` is `Resolved` rather than
    // `CurrentColor` so this sample also exercises the pass-through
    // (non-length) `color` field with a non-default payload.
    TextShadow => PropertyValue::TextShadow(Arc::new(vec![TextShadowItem {
        offset_x: crate::property::TextShadowLength::Length(Length::Em(0.5)),
        offset_y: crate::property::TextShadowLength::Length(Length::Em(0.5)),
        blur_radius: crate::property::TextShadowLength::Length(Length::Em(0.25)),
        color: TextShadowColor::Resolved(GREEN),
    }])),
    // `Em`/`Rem` (not `Px`) — same "worst case" reasoning as
    // `FlexBasis`/`RowGap` above: a font-relative unit inside the track
    // list exercises phase-3 absolutization (`gtt`/`resolve_grid_template_tracks`)
    // instead of trivially round-tripping an already-absolute length.
    GridTemplateColumns => PropertyValue::GridTemplateColumns(GridTemplateTracks::List(
        Arc::new(GridTrackList {
            line_names: vec![vec![], vec![]],
            components: vec![GridTrackListComponent::Size(GridTrackSize::Breadth(
                GridTrackBreadth::Length(Length::Em(2.0)),
            ))],
        }),
    )),
    GridTemplateRows => PropertyValue::GridTemplateRows(GridTemplateTracks::List(Arc::new(
        GridTrackList {
            line_names: vec![vec![], vec![]],
            components: vec![GridTrackListComponent::Size(GridTrackSize::Breadth(
                GridTrackBreadth::Length(Length::Rem(1.5)),
            ))],
        },
    ))),
    // No specified/computed distinction for `grid-template-areas`
    // (computed value = specified string list, `GridTemplateAreasValue`
    // doc) — any value is "worst case".
    GridTemplateAreas => PropertyValue::GridTemplateAreas(GridTemplateAreasValue::Areas(
        Arc::new(GridTemplateAreas {
            row_strings: vec!["a".into()],
            areas: vec![GridTemplateAreaEntry {
                name: "a".into(),
                row_start: 1,
                row_end: 2,
                column_start: 1,
                column_end: 2,
            }],
            row_count: 1,
            column_count: 1,
        }),
    )),
    // `Em`/`Rem` (not `Px`) — same "worst case" reasoning as
    // `GridTemplateColumns`/`GridTemplateRows` above.
    GridAutoColumns => PropertyValue::GridAutoColumns(Arc::new(vec![GridTrackSize::Breadth(
        GridTrackBreadth::Length(Length::Em(1.5)),
    )])),
    GridAutoRows => PropertyValue::GridAutoRows(Arc::new(vec![GridTrackSize::Breadth(
        GridTrackBreadth::Length(Length::Rem(2.0)),
    )])),
    // No specified/computed distinction for `grid-auto-flow`/
    // `grid-row-start`/`grid-row-end`/`grid-column-start`/
    // `grid-column-end` — any value is "worst case" (`Direction`
    // sibling comment above uses the same reasoning).
    GridAutoFlow => PropertyValue::GridAutoFlow(GridAutoFlowValue::ColumnDense),
    GridRowStart => PropertyValue::GridRowStart(GridLineValue::Line(2)),
    GridRowEnd => PropertyValue::GridRowEnd(GridLineValue::Span(3)),
    GridColumnStart => PropertyValue::GridColumnStart(GridLineValue::Named("foo".into())),
    GridColumnEnd => PropertyValue::GridColumnEnd(GridLineValue::NamedLine("bar".into(), 2)),
    GridRow => PropertyValue::GridRow(GridLineShorthand {
        start: GridLineValue::Line(1),
        end: GridLineValue::Line(3),
    }),
    GridColumn => PropertyValue::GridColumn(GridLineShorthand {
        start: GridLineValue::Line(2),
        end: GridLineValue::Auto,
    }),
    JustifyItems => PropertyValue::JustifyItems(SelfAlignmentValue::Center),
    JustifySelf => PropertyValue::JustifySelf(AlignSelfValue::Value(SelfAlignmentValue::End)),
    PlaceItems => PropertyValue::PlaceItems(PlaceItemsShorthand {
        align: SelfAlignmentValue::Center,
        justify: SelfAlignmentValue::End,
    }),
    PlaceSelf => PropertyValue::PlaceSelf(PlaceSelfShorthand {
        align: AlignSelfValue::Auto,
        justify: AlignSelfValue::Value(SelfAlignmentValue::Start),
    }),
    GridTemplate => PropertyValue::GridTemplate(GridShorthand {
        rows: GridTemplateTracks::List(Arc::new(GridTrackList {
            line_names: vec![vec![], vec![]],
            components: vec![GridTrackListComponent::Size(GridTrackSize::Breadth(
                GridTrackBreadth::Length(Length::Em(3.0)),
            ))],
        })),
        columns: GridTemplateTracks::None,
        areas: GridTemplateAreasValue::None,
    }),
    // No specified/computed distinction for `orphans`/`widows`
    // (computed value = specified integer, CSS Fragmentation Module
    // Level 3 §3.3) — any positive value is "worst case" (`Direction`
    // sibling comment above uses the same reasoning).
    Orphans => PropertyValue::Orphans(5),
    Widows => PropertyValue::Widows(7),
    Custom => PropertyValue::CustomProperty(CustomProperty {
        name: "--sample".into(),
        value: "1px".into(),
    }),
    // Font-relative lengths exercise the page phase-3 conversion for the
    // supported static-side properties; percentage radii remain symbolic
    // through this page conversion.
    BorderRadius => PropertyValue::BorderRadius(Box::new(BorderRadius {
        top_left: Length::Em(0.5).into(),
        top_right: Length::Rem(0.25).into(),
        bottom_right: Length::Pt(6.0).into(),
        bottom_left: Length::Px(1.0).into(),
    })),
    BorderRadiusTopLeft => PropertyValue::BorderRadiusTopLeft(Length::Em(0.5).into()),
    BorderRadiusTopRight => PropertyValue::BorderRadiusTopRight(Length::Rem(0.25).into()),
    BorderRadiusBottomRight => PropertyValue::BorderRadiusBottomRight(Length::Pt(6.0).into()),
    BorderRadiusBottomLeft => PropertyValue::BorderRadiusBottomLeft(Length::Px(1.0).into()),
    BoxShadow => PropertyValue::BoxShadow(Arc::new(vec![BoxShadowItem {
        offset_x: Length::Em(0.5),
        offset_y: Length::Rem(0.25),
        blur_radius: Length::Pt(3.0),
        spread_radius: Length::Px(1.0),
        color: TextShadowColor::Resolved(GREEN),
        inset: false,
    }])),
    Outline => PropertyValue::Outline(Outline {
        width: Length::Em(0.25),
        style: OutlineStyle::Solid,
        color: OutlineColor::Resolved(GREEN),
    }),
    OutlineWidth => PropertyValue::OutlineWidth(Length::Em(0.25)),
    OutlineStyle => PropertyValue::OutlineStyle(OutlineStyle::Solid),
    OutlineColor => PropertyValue::OutlineColor(OutlineColor::Resolved(GREEN)),
    OutlineOffset => PropertyValue::OutlineOffset(Length::Em(0.5)),
    OverflowClipMargin => PropertyValue::OverflowClipMargin(crate::property::OverflowClipMargin {
        visual_box: Some(crate::property::VisualBox::ContentBox),
        offset: Length::Em(0.5),
    }),
    // Non-initial writing mode remains available to margin-box layout.
    WritingMode => PropertyValue::WritingMode(WritingMode::VerticalRl),
    RubyPosition => PropertyValue::RubyPosition(RubyPosition::Over),
    // CSS Backgrounds and Borders 3 §2.4/§2.5/§2.7/§2.8 — keyword-only,
    // carry no length (`x`/`y` intentionally asymmetric to catch a
    // swapped-axis regression, same reasoning as `OverflowXY`'s
    // distinct x/y samples).
    BackgroundRepeat => PropertyValue::BackgroundRepeat(Arc::from([BackgroundRepeat {
        x: BackgroundRepeatKeyword::Round,
        y: BackgroundRepeatKeyword::Space,
    }])),
    BackgroundAttachment => PropertyValue::BackgroundAttachment(Arc::from([BackgroundAttachment::Fixed])),
    BackgroundClip => PropertyValue::BackgroundClip(Arc::from([VisualBox::ContentBox])),
    BackgroundOrigin => PropertyValue::BackgroundOrigin(Arc::from([VisualBox::ContentBox])),
    // CSS Backgrounds and Borders 3 §2.9 — `Length::Em` worst-case
    // payload (same convention as `Padding`/`Width` above) so this raw
    // sample is caught by `specified_layer_residue` before phase 3
    // absolutizes it; `height: Auto` also exercises the "second axis
    // omitted defaults to auto" fill rule's `Auto` arm.
    BackgroundSize => PropertyValue::BackgroundSize(Arc::from([BackgroundSize::Explicit {
        width: LengthOrAuto::Length(Length::Em(2.0)),
        height: LengthOrAuto::Auto,
    }])),
    // CSS Backgrounds and Borders 3 §2.6 — `Em`/`Rem` worst-case
    // payload on both `Start` and `End` (distinct edges, to exercise
    // both `CssPositionOffset` variants in the same sample).
    BackgroundPosition => PropertyValue::BackgroundPosition(Arc::from([CssPosition {
        horizontal: CssPositionOffset::Start(Length::Em(1.0)),
        vertical: CssPositionOffset::End(Length::Rem(2.0)),
    }])),
    // The two axis longhands of `background-position`, with the same
    // payloads as the shorthand sample above.
    BackgroundPositionX => PropertyValue::BackgroundPositionX(Arc::from([
        CssPositionOffset::Start(Length::Em(1.0)),
    ])),
    BackgroundPositionY => PropertyValue::BackgroundPositionY(Arc::from([
        CssPositionOffset::End(Length::Rem(2.0)),
    ])),
    // `Em`/`Rem` (not `Px`): a page context has no such property, so the
    // value passes through unchanged, as the `Contain` sample does.
    ContainIntrinsicWidth => PropertyValue::ContainIntrinsicWidth(ContainIntrinsicSize {
        auto: true,
        length: Some(ContainIntrinsicLength::Length(Length::Em(2.0))),
    }),
    ContainIntrinsicHeight => PropertyValue::ContainIntrinsicHeight(ContainIntrinsicSize {
        auto: false,
        length: Some(ContainIntrinsicLength::Length(Length::Rem(3.0))),
    }),
    ContainIntrinsicSize => PropertyValue::ContainIntrinsicSize(ContainIntrinsicSizeShorthand {
        width: ContainIntrinsicSize {
            auto: true,
            length: Some(ContainIntrinsicLength::Length(Length::Em(2.0))),
        },
        height: ContainIntrinsicSize {
            auto: false,
            length: None,
        },
    }),
    // CSS Backgrounds and Borders 3 §2.3 — `Url` is the non-initial
    // worst case among the two payloads with no length component
    // (`None` is the spec initial value, same reasoning as
    // `WritingMode`'s `VerticalRl` sample above). The third payload,
    // `Gradient(..)` (CSS Images 4 §3), *does* carry length/angle
    // components, but isn't a more interesting sample for this
    // detector — `specified_layer_residue`'s `BackgroundImage` arm
    // reports `None` unconditionally regardless of payload (that arm's
    // doc explains why), so `Gradient(..)` wouldn't exercise anything
    // `Url` doesn't already.
    BackgroundImage => PropertyValue::BackgroundImage(Arc::from([BackgroundImage::Url(
        "marble.svg".into(),
    )])),
    // CSS Backgrounds and Borders 3 §2.10 — shorthand fall-through
    // (`Flex`/`Gap`/`Border` above use the same "sample a shorthand with
    // a length-bearing component" shape). Only `position`/`size` carry a
    // length; the other 6 components reuse non-initial keyword/color
    // payloads distinct from their standalone longhand samples above, to
    // catch a field-swap regression in the shorthand's own fall-through
    // arms.
    Background => PropertyValue::Background(Box::new(BackgroundShorthand {
        color_expression: None,
        color: GREEN,
        layers: Box::new([BackgroundLayerSpec {
            image: BackgroundImage::Url("tile.png".into()),
            repeat: BackgroundRepeat {
                x: BackgroundRepeatKeyword::Space,
                y: BackgroundRepeatKeyword::Round,
            },
            attachment: BackgroundAttachment::Local,
            position: CssPosition {
                horizontal: CssPositionOffset::Start(Length::Em(1.5)),
                vertical: CssPositionOffset::End(Length::Rem(0.5)),
            },
            size: BackgroundSize::Explicit {
                width: LengthOrAuto::Length(Length::Em(3.0)),
                height: LengthOrAuto::Auto,
            },
            clip: VisualBox::PaddingBox,
            origin: VisualBox::ContentBox,
        }]),
    })),
    // CSS Images Module Level 3 §5.1 — keyword-only, carries no length.
    // `Contain` is the non-initial worst case (`fill` is the spec
    // initial, same reasoning as `BackgroundAttachment`'s `Fixed`
    // sample above).
    ObjectFit => PropertyValue::ObjectFit(ObjectFit::Contain),
    ImageRendering => PropertyValue::ImageRendering(crate::property::ImageRendering::Smooth),
    // CSS Images Module Level 3 §5.2 — `Em`/`Rem` worst-case payload on
    // both `Start` and `End` (distinct edges), same convention as
    // `BackgroundPosition` above; type itself (`CssPosition`) is
    // reused verbatim.
    TransformOrigin => PropertyValue::TransformOrigin(CssPosition {
        horizontal: CssPositionOffset::Start(Length::Em(2.0)),
        vertical: CssPositionOffset::Start(Length::Rem(1.0)),
    }, Length::Em(1.0)),
    ObjectPosition => PropertyValue::ObjectPosition(CssPosition {
        horizontal: CssPositionOffset::Start(Length::Em(2.0)),
        vertical: CssPositionOffset::End(Length::Rem(1.0)),
    }),
    // CSS Color 4 §3.3 — worst case is an out-of-range value (`2.0`,
    // not just non-initial), so this sample actually exercises the
    // `Opacity` arm's `[0, 1]` clamp in
    // `phase_3_variant_classification_matches_the_documented_counts`
    // (that test counts corpus entries where `absolutize_in_page_context`
    // is a no-op; `2.0` clamps to `1.0` and is therefore correctly
    // *not* counted as pass-through — an in-range sample like `0.5`
    // would clamp to itself and wrongly inflate
    // `PHASE_3_PASS_THROUGH_VARIANTS`, same load-bearing-fixture
    // convention as that test's own `Solid`/`Hidden` choices).
    Opacity => PropertyValue::Opacity(2.0),
    // CSS Compositing and Blending Level 1 §3.4.2 — non-initial
    // (`isolate`, not `auto`) so a would-be pass-through regression
    // (accidentally routing this arm through a transform) is visible.
    Isolation => PropertyValue::Isolation(Isolation::Isolate),
    TransformBox => PropertyValue::TransformBox(crate::property::TransformBox::FillBox),
    // CSS Borders 4 §5.1 — non-initial shapes.
    CornerShape => PropertyValue::CornerShape([crate::property::CornerShape::Bevel; 4]),
    CornerTopLeftShape => PropertyValue::CornerTopLeftShape(crate::property::CornerShape::Scoop),
    CornerTopRightShape => PropertyValue::CornerTopRightShape(crate::property::CornerShape::Notch),
    CornerBottomRightShape => PropertyValue::CornerBottomRightShape(crate::property::CornerShape::Superellipse(3.0)),
    CornerBottomLeftShape => PropertyValue::CornerBottomLeftShape(crate::property::CornerShape::Square),
    TextBoxTrim => PropertyValue::TextBoxTrim(crate::property::TextBoxTrim::TrimStart),
    TextBoxEdge => PropertyValue::TextBoxEdge(crate::property::TextBoxEdge::Edges {
        over: crate::property::TextEdge::Cap,
        under: crate::property::TextEdge::Alphabetic,
    }),
    TextBox => PropertyValue::TextBox(crate::property::TextBoxShorthand {
        trim: crate::property::TextBoxTrim::TrimEnd,
        edge: crate::property::TextBoxEdge::Auto,
    }),
    // CSS Motion Path 1 §2 — non-initial values; the lengths are relative
    // so that page absolutization has work to do.
    OffsetPath => PropertyValue::OffsetPath(crate::property::OffsetPath::Ray {
        ray: crate::property::RayFunction {
            angle: crate::property::Angle(30.0),
            size: crate::property::RaySize::Sides,
            contain: true,
            position: None,
        },
        coord_box: Some(GeometryBox::PaddingBox),
    }),
    OffsetDistance => PropertyValue::OffsetDistance(LengthPercentageOrCalc::Length(Length::Em(2.0))),
    OffsetPosition => PropertyValue::OffsetPosition(crate::property::OffsetPosition::Position(CssPosition {
        horizontal: CssPositionOffset::Start(Length::Em(2.0)),
        vertical: CssPositionOffset::End(Length::Rem(1.0)),
    })),
    OffsetAnchor => PropertyValue::OffsetAnchor(crate::property::OffsetAnchor::Position(CssPosition {
        horizontal: CssPositionOffset::End(Length::Em(1.0)),
        vertical: CssPositionOffset::Start(Length::Rem(2.0)),
    })),
    OffsetRotate => PropertyValue::OffsetRotate(crate::property::OffsetRotate {
        mode: crate::property::OffsetRotateMode::Reverse,
        angle: crate::property::Angle(30.0),
    }),
    // CSS Inline 3 §7.2 — non-initial (`3 drop`, not `normal`).
    InitialLetter => PropertyValue::InitialLetter(crate::property::InitialLetter::Letter {
        size: 3.0,
        sink: crate::property::InitialLetterSink::Drop,
    }),
    // CSS Fragmentation 3 §5.4 — non-initial (`clone`, not `slice`).
    BoxDecorationBreak => PropertyValue::BoxDecorationBreak(BoxDecorationBreak::Clone),
    // CSS Compositing and Blending Level 1 §3.4.1 — non-initial
    // (`multiply`, not `normal`), same rationale as `Isolation` above.
    MixBlendMode => PropertyValue::MixBlendMode(MixBlendMode::Multiply),
    // CSS Containment 2 §2 / CSS Will Change 1 §3 — non-initial.
    Contain => PropertyValue::Contain(crate::property::Contain::CONTENT),
    ContainerType => PropertyValue::ContainerType(crate::property::ContainerType::Size),
    WillChange => PropertyValue::WillChange(crate::property::WillChange::TRANSFORM),
    // CSS Masking Level 1 §7.1 — non-initial (`Url`, not `None`).
    MaskImage => PropertyValue::MaskImage(std::sync::Arc::from([MaskImage::Url("mask.svg".into())])),
    // CSS Masking 1 §7.3-§7.8 — `Em`/`Rem` worst-case payloads, as for the
    // background layer longhands above.
    MaskPosition => PropertyValue::MaskPosition(Arc::from([CssPosition {
        horizontal: CssPositionOffset::Start(Length::Em(1.0)),
        vertical: CssPositionOffset::End(Length::Rem(2.0)),
    }])),
    MaskSize => PropertyValue::MaskSize(Arc::from([BackgroundSize::Explicit {
        width: LengthOrAuto::Length(Length::Em(2.0)),
        height: LengthOrAuto::Auto,
    }])),
    MaskRepeat => PropertyValue::MaskRepeat(Arc::from([BackgroundRepeat {
        x: BackgroundRepeatKeyword::Round,
        y: BackgroundRepeatKeyword::Space,
    }])),
    MaskOrigin => PropertyValue::MaskOrigin(Arc::from([crate::property::MaskBox::ContentBox])),
    MaskClip => PropertyValue::MaskClip(Arc::from([crate::property::MaskBox::NoClip])),
    MaskComposite => PropertyValue::MaskComposite(Arc::from([crate::property::MaskComposite::Exclude])),
    MaskMode => PropertyValue::MaskMode(Arc::from([crate::property::MaskMode::Luminance])),
    // CSS Masking 1 §7.10 — shorthand fall-through, expanded before phase 3.
    Mask => PropertyValue::Mask(Box::new(crate::property::MaskShorthand {
        layers: Box::new([crate::property::MaskLayerSpec {
            size: BackgroundSize::Explicit {
                width: LengthOrAuto::Length(Length::Em(2.0)),
                height: LengthOrAuto::Auto,
            },
            ..crate::property::MaskLayerSpec::initial()
        }]),
    })),
    // CSS Masking Level 1 §5.1 — non-initial (`GeometryBox`, not
    // `None`).
    ClipPath => PropertyValue::ClipPath(ClipPath::GeometryBox(GeometryBox::PaddingBox)),
    // CSS Borders 4 §7 — a single non-initial shape.
    BorderShape => PropertyValue::BorderShape(crate::property::BorderShape::Shapes(Box::new(crate::property::BorderShapes {
                outer: crate::property::BorderShapeItem {
                    shape: crate::property::BasicShape::Circle(crate::property::CircleShape { radius: None, position: None }),
                    reference: None,
                },
                inner: None,
            }))),
    // CSS Shapes 1 §6 — non-initial.
    ShapeOutside => PropertyValue::ShapeOutside(crate::property::ShapeOutside::Box(
        crate::property::ShapeBox::BorderBox,
    )),
    ShapeMargin => PropertyValue::ShapeMargin(Length::Em(2.0)),
    ShapeImageThreshold => PropertyValue::ShapeImageThreshold(0.5),
    // CSS Transforms Level 1 §4 — non-initial (a `translate()` with
    // an `Em`/`Percent` payload, not empty-list `none`) so this
    // sample would exercise a would-be phase-3 absolutization of the
    // `Em` half if one existed — none does yet (`TransformFunction`
    // doc's "Absolutization gap" section).
    Transform => PropertyValue::Transform(Arc::new(vec![TransformFunction::Translate(
        LengthPercentageOrCalc::Length(Length::Em(2.0)),
        LengthPercentageOrCalc::Length(Length::Percent(50.0)))])),
    // CSS Filter Effects Level 1 §5 — non-initial (a `blur()` with an
    // `Em` payload), same rationale as `Transform` above.
    Filter => PropertyValue::Filter(Arc::new(vec![FilterFunction::Blur(Length::Em(1.0))])),
    // Filter Effects 2 §3 — the shape of `filter`.
    BackdropFilter => PropertyValue::BackdropFilter(Arc::new(vec![FilterFunction::Blur(Length::Em(1.0))])),
    // CSS Transforms Level 2 §5.1 — non-initial values; `translate` holds an
    // `Em` payload like `Transform` above.
    Translate => PropertyValue::Translate(Some(TransformFunction::Translate(
        LengthPercentageOrCalc::Length(Length::Em(2.0)),
        LengthPercentageOrCalc::Length(Length::Percent(50.0))))),
    Rotate => PropertyValue::Rotate(Some(TransformFunction::Rotate(crate::property::Angle(30.0)))),
    Scale => PropertyValue::Scale(Some(TransformFunction::Scale(2.0, 3.0))),
    Top => PropertyValue::Top(LengthOrAuto::Auto),
    Right => PropertyValue::Right(LengthOrAuto::Auto),
    Bottom => PropertyValue::Bottom(LengthOrAuto::Auto),
    Left => PropertyValue::Left(LengthOrAuto::Auto),
    // `inset` and its logical forms carry a relative length, unlike the
    // `auto` samples of their longhands, so absolutization is visible.
    Inset => PropertyValue::Inset(Box::new(Sides::all(LengthOrAuto::Length(Length::Rem(2.0))))),
    InsetInline =>
        PropertyValue::InsetInline(StartEnd::both(LengthOrAuto::Length(Length::Rem(2.0)))),
    InsetBlock =>
        PropertyValue::InsetBlock(StartEnd::both(LengthOrAuto::Length(Length::Rem(2.0)))),
    // CSS Tables 3 §4 table-layout — non-initial (`fixed`, not `auto`)
    // so a would-be pass-through regression (accidentally routing this
    // arm through a transform) is visible (`Isolation` sibling comment
    // above uses the same rationale).
    TableLayout => PropertyValue::TableLayout(TableLayoutValue::Fixed),
    TextOverflow => PropertyValue::TextOverflow(crate::property::TextOverflowValue::Ellipsis),
    LineClamp => PropertyValue::LineClamp(crate::property::LineClamp::Lines { count: 2, ellipsis: true }),
    WebkitBoxOrient => PropertyValue::WebkitBoxOrient(crate::property::WebkitBoxOrient::Vertical),
    RowRuleWidth => PropertyValue::RowRuleWidth(Length::Em(2.0)),
    RowRuleStyle => PropertyValue::RowRuleStyle(BorderStyle::Dashed),
    RowRuleColor => PropertyValue::RowRuleColor(BorderColor::Resolved(RED)),
    ColumnRuleBreak => PropertyValue::ColumnRuleBreak(crate::property::RuleBreak::Intersection),
    RowRuleBreak => PropertyValue::RowRuleBreak(crate::property::RuleBreak::None),
    ColumnRuleVisibilityItems => PropertyValue::ColumnRuleVisibilityItems(crate::property::RuleVisibilityItems::Between),
    RowRuleVisibilityItems => PropertyValue::RowRuleVisibilityItems(crate::property::RuleVisibilityItems::Around),
    RuleOverlap => PropertyValue::RuleOverlap(crate::property::RuleOverlap::ColumnOverRow),
    ColumnRuleEdgeInsetStart => PropertyValue::GapRuleInset(crate::property::GapRuleInsetSlot::ColumnEdgeStart, LengthOrNormal::Length(Length::Em(0.5))),
    ColumnRuleEdgeInsetEnd => PropertyValue::GapRuleInset(crate::property::GapRuleInsetSlot::ColumnEdgeEnd, LengthOrNormal::Length(Length::Em(0.5))),
    ColumnRuleInteriorInsetStart => PropertyValue::GapRuleInset(crate::property::GapRuleInsetSlot::ColumnInteriorStart, LengthOrNormal::Length(Length::Em(0.5))),
    ColumnRuleInteriorInsetEnd => PropertyValue::GapRuleInset(crate::property::GapRuleInsetSlot::ColumnInteriorEnd, LengthOrNormal::Length(Length::Em(0.5))),
    RowRuleEdgeInsetStart => PropertyValue::GapRuleInset(crate::property::GapRuleInsetSlot::RowEdgeStart, LengthOrNormal::Length(Length::Em(0.5))),
    RowRuleEdgeInsetEnd => PropertyValue::GapRuleInset(crate::property::GapRuleInsetSlot::RowEdgeEnd, LengthOrNormal::Length(Length::Em(0.5))),
    RowRuleInteriorInsetStart => PropertyValue::GapRuleInset(crate::property::GapRuleInsetSlot::RowInteriorStart, LengthOrNormal::Length(Length::Em(0.5))),
    RowRuleInteriorInsetEnd => PropertyValue::GapRuleInset(crate::property::GapRuleInsetSlot::RowInteriorEnd, LengthOrNormal::Length(Length::Em(0.5))),
    RowRule => gap_rule_shorthand_sample(PropertyKey::RowRule),
    Rule => gap_rule_shorthand_sample(PropertyKey::Rule),
    RuleColor => gap_rule_shorthand_sample(PropertyKey::RuleColor),
    RuleStyle => gap_rule_shorthand_sample(PropertyKey::RuleStyle),
    RuleWidth => gap_rule_shorthand_sample(PropertyKey::RuleWidth),
    RuleBreak => gap_rule_shorthand_sample(PropertyKey::RuleBreak),
    RuleVisibilityItems => gap_rule_shorthand_sample(PropertyKey::RuleVisibilityItems),
    ColumnRuleEdgeInset => gap_rule_shorthand_sample(PropertyKey::ColumnRuleEdgeInset),
    ColumnRuleInteriorInset => gap_rule_shorthand_sample(PropertyKey::ColumnRuleInteriorInset),
    RowRuleEdgeInset => gap_rule_shorthand_sample(PropertyKey::RowRuleEdgeInset),
    RowRuleInteriorInset => gap_rule_shorthand_sample(PropertyKey::RowRuleInteriorInset),
    ColumnRuleInsetStart => gap_rule_shorthand_sample(PropertyKey::ColumnRuleInsetStart),
    ColumnRuleInsetEnd => gap_rule_shorthand_sample(PropertyKey::ColumnRuleInsetEnd),
    RowRuleInsetStart => gap_rule_shorthand_sample(PropertyKey::RowRuleInsetStart),
    RowRuleInsetEnd => gap_rule_shorthand_sample(PropertyKey::RowRuleInsetEnd),
    ColumnRuleInset => gap_rule_shorthand_sample(PropertyKey::ColumnRuleInset),
    RowRuleInset => gap_rule_shorthand_sample(PropertyKey::RowRuleInset),
    RuleEdgeInset => gap_rule_shorthand_sample(PropertyKey::RuleEdgeInset),
    RuleInteriorInset => gap_rule_shorthand_sample(PropertyKey::RuleInteriorInset),
    RuleInsetStart => gap_rule_shorthand_sample(PropertyKey::RuleInsetStart),
    RuleInsetEnd => gap_rule_shorthand_sample(PropertyKey::RuleInsetEnd),
    RuleInset => gap_rule_shorthand_sample(PropertyKey::RuleInset),
    // CSS Tables 3 §6 border-collapse — non-initial (`collapse`, not
    // `separate`), same rationale as `TableLayout` above.
    BorderCollapse => PropertyValue::BorderCollapse(BorderCollapseValue::Collapse),
    // CSS Tables 3 §6.1 border-spacing — `Em` (not `Px`), same "worst
    // case" reasoning as `LetterSpacing`/`TabSize` above: a font-relative
    // unit exercises phase-3 absolutization (`resolve_border_spacing`)
    // instead of trivially round-tripping an already-absolute length.
    // Two axes differ so the sample is not shortest-serializable either.
    BorderSpacing => PropertyValue::BorderSpacing(BorderSpacingValue::new(Length::Em(0.5), Length::Rem(0.75))),
    // CSS Tables 3 §7 caption-side — non-initial (`bottom`, not `top`),
    // same rationale as `TableLayout` above.
    CaptionSide => PropertyValue::CaptionSide(CaptionSideValue::Bottom),
    // CSS Tables 3 §8 empty-cells — non-initial (`hide`, not `show`),
    // same rationale as `TableLayout` above.
    EmptyCells => PropertyValue::EmptyCells(EmptyCellsValue::Hide),
    // CSS Fonts 4 §2.1 — shorthand fall-through (`Background` above
    // uses the same "sample a shorthand with a length-bearing
    // component" shape). `size`/`line-height` carry the lengths; the
    // other 4 components reuse non-initial payloads distinct from
    // their standalone longhand samples above, to catch a field-swap
    // regression in the shorthand's own fall-through arms.
    Font => PropertyValue::Font(Box::new(FontShorthand {
        style: FontStyle::Italic,
        variant: FontVariantCaps::SmallCaps,
        weight: FontWeightValue::Absolute(700.0),
        size: FontShorthandSize::Absolute(Length::Em(1.5)),
        line_height: LineHeight::Number(1.5),
        family: Arc::new(vec![crate::property::FontFamilyName::generic("serif")]),
    })),
    // CSS Paged Media 3 §8.1 — keyword-only, carries no length.
    // `Named` is the non-initial worst case (`Auto` is the spec
    // initial, same reasoning as `BackgroundAttachment`'s `Fixed`
    // sample above).
    Page => PropertyValue::Page(PageValue::Named(Atom::from("cover"))),
    ListStyleType => PropertyValue::ListStyleType(ListStyleType::Named("decimal".into())),
    ListStylePosition => PropertyValue::ListStylePosition(ListStylePosition::Inside),
    ListStyleImage => PropertyValue::ListStyleImage(BackgroundImage::Url("marker.png".into())),
    ListStyle => PropertyValue::ListStyle(Box::new(crate::property::ListStyleShorthand { kind: ListStyleType::Disc, position: ListStylePosition::Inside, image: BackgroundImage::None })),
    ColumnCount => PropertyValue::ColumnCount(ColumnCountValue::Count(3)),
    ColumnRule => PropertyValue::ColumnRule(Border {
        width: Length::Em(2.0), style: BorderStyle::Solid, color: BorderColor::Resolved(RED),
    }),
    ColumnRuleWidth => PropertyValue::ColumnRuleWidth(Length::Em(2.0)),
    ColumnRuleStyle => PropertyValue::ColumnRuleStyle(BorderStyle::Solid),
    ColumnRuleColor => PropertyValue::ColumnRuleColor(BorderColor::Resolved(RED)),
    ColumnFill => PropertyValue::ColumnFill(ColumnFillValue::BalanceAll),
    TextGroupAlign => PropertyValue::TextGroupAlign(crate::property::TextGroupAlign::Center),
    Fill => PropertyValue::Fill("blue".into()),
    Stroke => PropertyValue::Stroke("blue".into()),
    FillOpacity => PropertyValue::FillOpacity("0.5".into()),
    StrokeOpacity => PropertyValue::StrokeOpacity("0.5".into()),
    StrokeWidth => PropertyValue::StrokeWidth("2em".into()),
    FillRule => PropertyValue::FillRule("evenodd".into()),
    ClipRule => PropertyValue::ClipRule("evenodd".into()),
    StrokeLinecap => PropertyValue::StrokeLinecap("round".into()),
    StrokeLinejoin => PropertyValue::StrokeLinejoin("bevel".into()),
    StrokeMiterlimit => PropertyValue::StrokeMiterlimit("2".into()),
    StrokeDasharray => PropertyValue::StrokeDasharray("4 2".into()),
    StrokeDashoffset => PropertyValue::StrokeDashoffset("1em".into()),
    SvgX => PropertyValue::SvgX("1em".into()),
    SvgY => PropertyValue::SvgY("2px".into()),
    SvgCx => PropertyValue::SvgCx("3px".into()),
    SvgCy => PropertyValue::SvgCy("4%".into()),
    SvgR => PropertyValue::SvgR("5px".into()),
    SvgRx => PropertyValue::SvgRx("auto".into()),
    SvgRy => PropertyValue::SvgRy("6px".into()),
    SvgD => PropertyValue::SvgD("path(\"M0 0\")".into()),
    ColumnSpan => PropertyValue::ColumnSpan(crate::property::ColumnSpanValue::All),
    ColumnHeight => PropertyValue::ColumnHeight(ColumnWidthValue::Length(Length::Em(2.0))),
    ColumnWrap => PropertyValue::ColumnWrap(crate::property::ColumnWrapValue::Wrap),
    BackgroundBlendMode => PropertyValue::BackgroundBlendMode(Arc::from([MixBlendMode::Multiply])),
    AspectRatio => PropertyValue::AspectRatio(crate::property::AspectRatioValue::AUTO),
    BorderImageSource => PropertyValue::BorderImageSource(BackgroundImage::Url("frame.png".into())),
    BorderImageSlice => PropertyValue::BorderImageSlice(crate::property::BorderImageSlice::INITIAL),
    BorderImageWidth => PropertyValue::BorderImageWidth(Box::new(Sides::all(
        crate::property::BorderImageWidthSide::LengthPercentage(LengthPercentageOrCalc::Length(Length::Em(2.0))),
    ))),
    BorderImageOutset => PropertyValue::BorderImageOutset(Sides::all(
        crate::property::BorderImageOutsetSide::Length(Length::Em(2.0)),
    )),
    BorderImageRepeat => PropertyValue::BorderImageRepeat(crate::property::BorderImageRepeat::INITIAL),
    BorderImage => PropertyValue::BorderImage(Box::new(crate::property::BorderImageShorthand::initial())),
    ColumnWidth => PropertyValue::ColumnWidth(ColumnWidthValue::Length(Length::Em(2.0))),
    Columns => PropertyValue::Columns(ColumnsShorthand {
        width: ColumnWidthValue::Length(Length::Em(2.0)),
        count: ColumnCountValue::Count(3),
        height: ColumnWidthValue::Length(Length::Em(2.0)),
    }),
    WhiteSpaceCollapse => {
        PropertyValue::WhiteSpaceCollapse(WhiteSpaceCollapse::PreserveSpaces)
    },
    TextWrapStyle => PropertyValue::TextWrapStyle(TextWrapStyle::Auto),
    // CSS Text 4 `hyphenate-character` carries no relative length.
    HyphenateCharacter => PropertyValue::HyphenateCharacter(HyphenateCharacter::String("-".into())),
    HyphenateLimitChars => {
        PropertyValue::HyphenateLimitChars(HyphenateLimitChars::INITIAL)
    },
    TextSpacingTrim => PropertyValue::TextSpacingTrim(TextSpacingTrim::SpaceAll),
    TextSpacing => PropertyValue::TextSpacingShorthand(TextSpacingShorthand {
        trim: TextSpacingTrim::TrimStart,
        autospace: TextAutospace::NoAutospace,
    }),
    WordSpaceTransform => {
        PropertyValue::WordSpaceTransform(WordSpaceTransform::IdeographicSpaceAutoPhrase)
    },
    TextEmphasisStyle => PropertyValue::TextEmphasisStyle(TextEmphasisStyle::Shape {
        fill: TextEmphasisFill::Open,
        shape: TextEmphasisShape::Sesame,
    }),
    TextEmphasisColor => PropertyValue::TextEmphasisColor(TextDecorationColor::Resolved(
        CssColor {
            r: 19,
            g: 23,
            b: 29,
            a: 255,
        },
    )),
    TextEmphasis => PropertyValue::TextEmphasis(TextEmphasisShorthand {
        style: TextEmphasisStyle::Shape {
            fill: TextEmphasisFill::Filled,
            shape: TextEmphasisShape::Dot,
        },
        color: TextDecorationColor::Resolved(CssColor {
            r: 31,
            g: 37,
            b: 41,
            a: 255,
        }),
    }),
    FontKerning => PropertyValue::FontKerning(FontKerning::Auto),
    FontOpticalSizing => PropertyValue::FontOpticalSizing(FontOpticalSizing::Auto),
    FontVariantEmoji => PropertyValue::FontVariantEmoji(FontVariantEmoji::Normal),
    FontLanguageOverride => PropertyValue::FontLanguageOverride(FontLanguageOverride::Normal),
    FontVariantLigatures => {
        PropertyValue::FontVariantLigatures(FontVariantLigatures::Normal)
    },
    FontSynthesis => PropertyValue::FontSynthesis(FontSynthesisValue::initial()),
    FontVariantPosition => PropertyValue::FontVariantPosition(FontVariantPosition::Normal),
    FontPalette => PropertyValue::FontPalette(FontPaletteValue::Normal),
    FontVariantNumeric => {
        PropertyValue::FontVariantNumeric(FontVariantNumeric::initial())
    },
    FontVariantEastAsian => {
        PropertyValue::FontVariantEastAsian(FontVariantEastAsian::initial())
    },
    FontVariationSettings => {
        PropertyValue::FontVariationSettings(FontVariationSettings::Normal)
    },
    FontFeatureSettings => {
        PropertyValue::FontFeatureSettings(FontFeatureSettings::Normal)
    },
}

/// `PropertyValue` variants **not covered** by `sample_for`'s 1:1
/// `PropertyKey -> PropertyValue` mapping: variants sharing a key (for example,
/// [`PropertyValue::FontSizeRelative`] / [`PropertyValue::FontSize`] and
/// [`PropertyValue::TextWrapShorthand`] / `PropertyValue::TextWrap`),
/// or internal inheritance/deferred markers.
///
/// Append this function's results to `page_corpus` unchanged. Add a sample
/// here for each new non-1:1 variant. `property_value_variant_registry!`
/// and `page_corpus_covers_every_registered_property_value_variant` catch omissions.
fn key_sharing_extras() -> Vec<PropertyValue> {
    use crate::property::{
        CssWideKeyword, DeferredValue, RelativeFontSize, TextWrapMode, TextWrapShorthand,
    };
    vec![
        PropertyValue::ModernColor(RED),
        PropertyValue::GapRuleList(crate::property::GapRuleList::Width {
            row: false,
            list: std::sync::Arc::from(vec![crate::property::GapRuleListItem {
                repeat: crate::property::GapRuleRepeat::Auto,
                values: vec![Length::Em(2.0)],
            }]),
            computed: false,
        }),
        PropertyValue::FontSizeRelative(RelativeFontSize::Larger),
        PropertyValue::FontSizeKeyword(crate::property::AbsoluteFontSize::Small),
        PropertyValue::FontSizeCalc(
            crate::property::RelativeCalcLengthPercentage::from_unit(50.0, "%").unwrap(),
        ),
        PropertyValue::MarginTopInherit,
        PropertyValue::MarginRightInherit,
        PropertyValue::MarginBottomInherit,
        PropertyValue::MarginLeftInherit,
        PropertyValue::MarginInherit,
        PropertyValue::BorderRadiusInherit,
        PropertyValue::QuotesAuto,
        PropertyValue::BorderCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderTopCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderRightCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderBottomCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderLeftCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderTopWidthCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderRightWidthCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderBottomWidthCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderLeftWidthCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderTopStyleCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderRightStyleCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderBottomStyleCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderLeftStyleCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderTopColorCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderRightColorCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderBottomColorCssWide(CssWideKeyword::Inherit),
        PropertyValue::BorderLeftColorCssWide(CssWideKeyword::Inherit),
        PropertyValue::ContextualColor(crate::property::ContextualColor {
            source: "currentcolor".into(),
            key: PropertyKey::BackgroundColor,
        }),
        PropertyValue::ContextualShorthand(Box::new(crate::property::ContextualShorthand {
            value: PropertyValue::Outline(Outline {
                width: Length::Px(1.0),
                style: OutlineStyle::Solid,
                color: OutlineColor::Resolved(CssColor::BLACK),
            }),
            colors: Box::new([crate::property::ContextualColor {
                source: "color-mix(in srgb, currentcolor, red)".into(),
                key: PropertyKey::OutlineColor,
            }]),
        })),
        PropertyValue::Deferred(DeferredValue {
            context: crate::property::DeclarationContext::Css,
            property: "width".into(),
            value: "calc(1px + 1px)".into(),
            key: PropertyKey::Width,
        }),
        PropertyValue::TextWrapShorthand(TextWrapShorthand {
            mode: TextWrapMode::Nowrap,
            style: TextWrapStyle::Balance,
        }),
    ]
}

/// One **specified-layer worst-case** payload for every `PropertyValue`
/// variant, built from `sample_for` (via `ALL_PROPERTY_KEYS`) and
/// `key_sharing_extras`. The order is `PropertyKey` declaration order followed
/// by key-sharing variants. No test here depends on corpus order (they use
/// `HashSet`, `filter`, or iteration), so it is safe to differ from the old
/// `PropertyValue` declaration order.
///
/// "Worst case" means a value that retains specified-layer residue without
/// phase 2 / phase 3: lengths use `Em` / `Rem` / `Pt` (not `Px` / `Percent`,
/// already computed); `font-weight` uses `bolder`, `text-align` uses
/// `match-parent`, and relative `font-size` uses `larger`. See the
/// `sample_for` / `key_sharing_extras` call sites for individual reasons.
///
/// The exhaustiveness of this function **itself** (whether it covers every
/// `PropertyValue` variant) does not follow from `ALL_PROPERTY_KEYS` /
/// `sample_for`, which covers `PropertyKey`, not `PropertyValue`.
/// `property_value_variant_registry!` and
/// `page_corpus_covers_every_registered_property_value_variant` below
/// provide the separate guarantee.
fn page_corpus() -> Vec<PropertyValue> {
    let mut corpus: Vec<PropertyValue> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // The gap decoration insets and shorthands carry several keys on one
    // variant (`GapRuleInset`, `GapRuleShorthand`); the corpus keeps one
    // sample per variant.
    for value in ALL_PROPERTY_KEYS.iter().copied().map(sample_for) {
        if seen.insert(std::mem::discriminant(&value)) {
            corpus.push(value);
        }
    }
    corpus.extend(key_sharing_extras());
    corpus
}

/// Generate an exhaustive match over `PropertyValue` **itself** from one
/// token list (the companion macro to `property_key_samples!`).
///
/// `property_key_samples!` exhausts `PropertyKey`, so it forces ordinary
/// property additions with a new `PropertyKey`. A new variant reusing an
/// **existing** key (as `FontSizeRelative` reuses `PropertyKey::FontSize`)
/// does not change the `PropertyKey` variant set, so that match does not
/// fail to compile. This was the remaining gap tracked after the rework,
/// as described in the "one-way coverage" section before `page_corpus`.
///
/// This macro closes that gap: its match exhausts the `PropertyValue` variant
/// set, so **any new variant**, including one reusing a key, produces a
/// compile error. Stable Rust still has no safe way to enumerate variants
/// (`mem::variant_count` is unstable; an external derive crate conflicts
/// with the independent-implementation policy). An exhaustive match forces
/// the same update without type reflection. This extends the pattern already
/// used for `PropertyKey` without changing either type's definition.
/// `#[non_exhaustive]` only affects downstream crates; this match is in the
/// defining crate and remains exhaustive.
///
/// Generates:
/// - `PROPERTY_VALUE_VARIANT_COUNT`: number of entries in the token list,
///   i.e. the current total number of `PropertyValue` variants.
/// - `property_value_variant_name`: the exhaustive match above. The returned
///   variant-name string is immaterial; the purpose is compile-time
///   enforcement of exhaustiveness.
///
/// This macro **alone** cannot detect failure to add a new variant to
/// `key_sharing_extras()` / `sample_for`: its exhaustive match only produces
/// a compile error when the type gains a variant. The test
/// `page_corpus_covers_every_registered_property_value_variant` below catches
/// a variant missing from the corpus at runtime: the count increases through
/// the compile-error-driven update, but `page_corpus().len()` does not unless
/// its sample is also added.
macro_rules! property_value_variant_registry {
        ($($variant:ident),+ $(,)?) => {
            const PROPERTY_VALUE_VARIANT_COUNT: usize = [$(stringify!($variant)),+,
                "All", "MarginTopInherit", "MarginRightInherit",
                "MarginBottomInherit", "MarginLeftInherit", "MarginInherit",
                "BorderRadiusInherit", "QuotesAuto", "GridArea", "Grid", "TransformOrigin",
                "GapRuleInset"].len();

            fn property_value_variant_name(value: &PropertyValue) -> &'static str {
                match value {
                    PropertyValue::All(_) => "All",
                    PropertyValue::MarginTopInherit => "MarginTopInherit",
                    PropertyValue::MarginRightInherit => "MarginRightInherit",
                    PropertyValue::MarginBottomInherit => "MarginBottomInherit",
                    PropertyValue::MarginLeftInherit => "MarginLeftInherit",
                    PropertyValue::MarginInherit => "MarginInherit",
                    PropertyValue::BorderRadiusInherit => "BorderRadiusInherit",
                    PropertyValue::QuotesAuto => "QuotesAuto",
                    PropertyValue::GridArea(_) => "GridArea",
                    PropertyValue::Grid(_) => "Grid",
                    PropertyValue::TransformOrigin(..) => "TransformOrigin",
                    PropertyValue::GapRuleInset(..) => "GapRuleInset",
                    $(PropertyValue::$variant(_) => stringify!($variant),)+
                }
            }
        };
    }

// List variants in `PropertyValue` declaration order in `property.rs`.
// This is a convenience for mechanical updates, not a semantic requirement,
// just as with the `property_key_samples!` invocation.
property_value_variant_registry! {
    CustomProperty,
    Deferred,
    ContextualColor,
    ContextualShorthand,
    Color,
    ModernColor,
    BackgroundColor,
    FontFamily,
    FontSize,
    FontSizeRelative,
    FontSizeKeyword,
    FontSizeCalc,
    FontWeight,
    LineHeight,
    Display,
    ListStyleType,
    ListStylePosition,
    ListStyleImage,
    ListStyle,
    CounterReset,
    CounterIncrement,
    CounterSet,
    Content,
    StringSet,
    Position,
    TextAlign,
    HangingPunctuation,
    TextAutospace,
    TextIndent,
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    PaddingLeft,
    Padding,
    PaddingInline,
    PaddingBlock,
    MarginTop,
    MarginRight,
    MarginBottom,
    MarginLeft,
    Margin,
    MarginInline,
    MarginBlock,
    BorderTopWidth,
    BorderRightWidth,
    BorderBottomWidth,
    BorderLeftWidth,
    BorderTopStyle,
    BorderRightStyle,
    BorderBottomStyle,
    BorderLeftStyle,
    BorderTopColor,
    BorderRightColor,
    BorderBottomColor,
    BorderLeftColor,
    Border,
    BorderTop,
    BorderRight,
    BorderBottom,
    BorderLeft,
    BorderCssWide,
    BorderTopCssWide,
    BorderRightCssWide,
    BorderBottomCssWide,
    BorderLeftCssWide,
    BorderTopWidthCssWide,
    BorderRightWidthCssWide,
    BorderBottomWidthCssWide,
    BorderLeftWidthCssWide,
    BorderTopStyleCssWide,
    BorderRightStyleCssWide,
    BorderBottomStyleCssWide,
    BorderLeftStyleCssWide,
    BorderTopColorCssWide,
    BorderRightColorCssWide,
    BorderBottomColorCssWide,
    BorderLeftColorCssWide,
    BorderStyle,
    BorderWidth,
    BorderColor,
    BorderBlock,
    BorderInline,
    BorderBlockWidth,
    BorderBlockStyle,
    BorderBlockColor,
    BorderInlineWidth,
    BorderInlineStyle,
    BorderInlineColor,
    Width,
    Height,
    MaxWidth,
    MaxHeight,
    MinWidth,
    MinHeight,
    MinBlockSize,
    MinInlineSize,
    MaxInlineSize,
    MaxBlockSize,
    InlineSize,
    BlockSize,
    TextUnderlineOffset,
    BoxSizing,
    Direction,
    OverflowX,
    OverflowY,
    Overflow,
    TextDecorationLine,
    TextDecorationStyle,
    TextDecorationColor,
    TextDecoration,
    VerticalAlign,
    FontStyle,
    TextTransform,
    Visibility,
    ZIndex,
    WordBreak,
    OverflowWrap,
    LetterSpacing,
    WordSpacing,
    BreakBefore,
    BreakAfter,
    BreakInside,
    Float,
    Clear,
    WhiteSpace,
    WhiteSpaceCollapse,
    TextWrap,
    TextWrapShorthand,
    TextWrapStyle,
    FlexDirection,
    FlexWrap,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    Flex,
    FlexFlow,
    Order,
    JustifyContent,
    AlignContent,
    AlignItems,
    AlignSelf,
    RowGap,
    ColumnGap,
    Gap,
    PlaceContent,
    Hyphens,
    TabSize,
    LineBreak,
    TextJustify,
    TextAlignAll,
    TextAlignLast,
    TextCombineUpright,
    TextOrientation,
    UnicodeBidi,
    FontVariantCaps,
    Quotes,
    TextShadow,
    BorderRadius,
    BorderRadiusTopLeft,
    BorderRadiusTopRight,
    BorderRadiusBottomRight,
    BorderRadiusBottomLeft,
    BoxShadow,
    Outline,
    OutlineWidth,
    OutlineStyle,
    OutlineColor,
    OutlineOffset,
    OverflowClipMargin,
    GridTemplateColumns,
    GridTemplateRows,
    GridTemplateAreas,
    GridAutoColumns,
    GridAutoRows,
    GridAutoFlow,
    GridRowStart,
    GridRowEnd,
    GridColumnStart,
    GridColumnEnd,
    GridRow,
    GridColumn,
    JustifyItems,
    JustifySelf,
    PlaceItems,
    PlaceSelf,
    GridTemplate,
    Orphans,
    Widows,
    WritingMode,
    RubyPosition,
    BackgroundRepeat,
    BackgroundAttachment,
    BackgroundClip,
    BackgroundOrigin,
    BackgroundSize,
    BackgroundPosition,
    BackgroundPositionX,
    BackgroundPositionY,
    ContainIntrinsicWidth,
    ContainIntrinsicHeight,
    ContainIntrinsicSize,
    BackgroundImage,
    Background,
    ObjectFit,
    ImageRendering,
    ObjectPosition,
    Opacity,
    Isolation,
    TransformBox,
    CornerShape,
    CornerTopLeftShape,
    CornerTopRightShape,
    CornerBottomRightShape,
    CornerBottomLeftShape,
    TextBoxTrim,
    TextBoxEdge,
    TextBox,
    OffsetPath,
    OffsetDistance,
    OffsetPosition,
    OffsetAnchor,
    OffsetRotate,
    InitialLetter,
    MixBlendMode,
    BoxDecorationBreak,
    Contain,
    ContainerType,
    WillChange,
    MaskImage,
    MaskPosition,
    MaskSize,
    MaskRepeat,
    MaskOrigin,
    MaskClip,
    MaskComposite,
    MaskMode,
    Mask,
    ClipPath,
    BorderShape,
    ShapeOutside,
    ShapeMargin,
    ShapeImageThreshold,
    Transform,
    Filter,
    BackdropFilter,
    Translate,
    Rotate,
    Scale,
    TableLayout,
    TextOverflow,
    LineClamp,
    WebkitBoxOrient,
    RowRuleWidth,
    RowRuleStyle,
    RowRuleColor,
    ColumnRuleBreak,
    RowRuleBreak,
    ColumnRuleVisibilityItems,
    RowRuleVisibilityItems,
    RuleOverlap,
    GapRuleShorthand,
    GapRuleList,
    BorderCollapse,
    BorderSpacing,
    CaptionSide,
    EmptyCells,
    Top,
    Right,
    Bottom,
    Left,
    Inset,
    InsetInline,
    InsetBlock,
    Font,
    TextDecorationSkipInk,
    TextDecorationSkipSpaces,
    TextDecorationThickness,
    TextDecorationInset,
    TextEmphasisPosition,
    TextUnderlinePosition,
    Page,
    ColumnCount,
    ColumnRule,
    ColumnRuleWidth,
    ColumnRuleStyle,
    ColumnRuleColor,
    ColumnFill,
    TextGroupAlign,
    Fill,
    Stroke,
    FillOpacity,
    StrokeOpacity,
    StrokeWidth,
    FillRule,
    ClipRule,
    StrokeLinecap,
    StrokeLinejoin,
    StrokeMiterlimit,
    StrokeDasharray,
    StrokeDashoffset,
    SvgX,
    SvgY,
    SvgCx,
    SvgCy,
    SvgR,
    SvgRx,
    SvgRy,
    SvgD,
    ColumnSpan,
    ColumnHeight,
    ColumnWrap,
    BackgroundBlendMode,
    AspectRatio,
    BorderImageSource,
    BorderImageSlice,
    BorderImageWidth,
    BorderImageOutset,
    BorderImageRepeat,
    BorderImage,
    ColumnWidth,
    Columns,
    HyphenateCharacter,
    HyphenateLimitChars,
    TextSpacingTrim,
    TextSpacingShorthand,
    WordSpaceTransform,
    TextEmphasisStyle,
    TextEmphasisColor,
    TextEmphasis,
    FontKerning,
    FontOpticalSizing,
    FontVariantEmoji,
    FontLanguageOverride,
    FontVariantLigatures,
    FontSynthesis,
    FontVariantPosition,
    FontPalette,
    FontVariantNumeric,
    FontVariantEastAsian,
    FontVariationSettings,
    FontFeatureSettings,
}

/// Confirm that `page_corpus()` covers **every** `PropertyValue` variant
/// registered in `property_value_variant_registry!`, closing the previously
/// described one-way coverage gap.
///
/// If a new variant is not added to the registry, the exhaustive match in
/// `property_value_variant_name` fails to compile (before this test runs).
/// This test also catches the intermediate state where compilation succeeds
/// but the corpus is not updated: either the new `PropertyKey` arm is missing
/// from `sample_for` or the additional variant is missing from
/// `key_sharing_extras()`.
#[test]
fn page_corpus_covers_every_registered_property_value_variant() {
    let corpus = page_corpus();
    // Call `property_value_variant_name` with actual corpus values. The
    // match is exhaustive at compile time regardless of whether it is called.
    // Calling it here keeps it live and smoke-tests the actual payload shapes
    // for panics.
    for value in &corpus {
        property_value_variant_name(value);
    }
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        corpus.len(),
        PROPERTY_VALUE_VARIANT_COUNT,
        "page_corpus() has {} entries but property_value_variant_registry! \
             lists {} PropertyValue variants -- a variant was added to the \
             registry without a matching sample_for (new PropertyKey) or \
             key_sharing_extras() (reused PropertyKey) entry, or vice versa.",
        corpus.len(),
        PROPERTY_VALUE_VARIANT_COUNT,
    );
}

/// Whether `value` retains a representation that **only makes sense at the
/// specified layer**.
///
/// This makes the computed-value contract documented for
/// `PageCascadeResult::declarations` testable. `Some(_)` means the value
/// bypassed phase 2 / phase 3.
///
/// **No wildcard arm**: adding a `PropertyValue` variant fails to compile
/// here. See the section comment before `page_corpus` for the canonical
/// account of how this interacts (or does not) with updating that corpus
/// through `sample_for`.
///
/// # Payload types covered by the exhaustive match: five only
///
/// `Length` / `LengthOrAuto` / `LineHeight` / `FontWeightValue` /
/// `TextAlign`. For these five types, adding a payload variant to an
/// **existing** `PropertyValue` variant (gap (a), listed as outside the
/// guard's scope in the documentation for
/// `crate::cascade::resolve_against_inherited`) also fails to compile here. // doc-pointer-lint:ignore: opt-out-3, #[cfg(test)] mod tests (non-#[test] mod-level helper doc) — rustdoc-blind, confirmed by deliberately breaking the link (demoted from an already-linked span)
///
/// **Not covered**: `BorderStyle` / `BorderColor` / `DisplayValue` /
/// `PositionValue` / `BoxSizing` / `ContentComponent`, etc., are discarded
/// with `(_)`. Also, `PropertyValue::Border` uses field access (`b.width`)
/// rather than a struct pattern, so adding a length-bearing field to
/// [`Border`] does not fail to compile.
fn specified_layer_residue(value: &PropertyValue) -> Option<&'static str> {
    /// The `<length-percentage>` of a box property (`padding` / `margin` /
    /// `width` / `height` / `border-*-width`).
    ///
    /// CSS Values 4 §5.5.1
    /// <https://www.w3.org/TR/css-values-4/#combine-percentages> says that
    /// percentages remain at the computed layer by default ("the computed
    /// value of a percentage is the specified percentage"). `Pt` is
    /// residue not because it is non-absolute — CSS Values 4 §6.2
    /// <https://www.w3.org/TR/css-values-4/#absolute-lengths> counts `pt`
    /// as absolute — but because "px is their canonical unit." Raikiri's
    /// invariant normalizes the computed-layer representation to `Px`.
    fn length(l: Length) -> Option<&'static str> {
        match l {
            Length::Px(_) | Length::Percent(_) => None,
            Length::Em(_) => Some("Length::Em"),
            Length::Rem(_) => Some("Length::Rem"),
            Length::Pt(_) => Some("Length::Pt"),
            // Additional font-relative and absolute units are residue for
            // the same reason as `Em` / `Rem` / `Pt`: before absolutization,
            // these specified-only representations cannot exist in the computed layer.
            Length::Ex(_) => Some("Length::Ex"),
            Length::Rex(_) => Some("Length::Rex"),
            Length::Ch(_) => Some("Length::Ch"),
            Length::Rch(_) => Some("Length::Rch"),
            Length::Ic(_) => Some("Length::Ic"),
            Length::Ric(_) => Some("Length::Ric"),
            Length::Cm(_) => Some("Length::Cm"),
            Length::Mm(_) => Some("Length::Mm"),
            Length::Q(_) => Some("Length::Q"),
            Length::In(_) => Some("Length::In"),
            Length::Pc(_) => Some("Length::Pc"),
            // Same reasoning as the `Em`/`Rem`/`Pt`
            // arms above: pre-absolutization these units don't exist in
            // the computed layer.
            Length::Lh(_) => Some("Length::Lh"),
            Length::Rlh(_) => Some("Length::Rlh"),
            Length::Vw(_) => Some("Length::Vw"),
            Length::Vh(_) => Some("Length::Vh"),
            Length::Vi(_) => Some("Length::Vi"),
            Length::Vb(_) => Some("Length::Vb"),
            Length::Vmin(_) => Some("Length::Vmin"),
            Length::Vmax(_) => Some("Length::Vmax"),
            Length::SizedViewport(..) => Some("Length::SizedViewport"),
        }
    }
    /// For positions where `%` **does not remain** at the computed layer:
    /// `font-size` and `line-height`.
    ///
    /// CSS Values 4 §5.5.1 explicitly names `font-size` as an exception
    /// ("such as in font-size, which computes its `<percentage>` values to
    /// `<length>`"). CSS Inline 3 §5.1
    /// <https://www.w3.org/TR/css-inline-3/#line-height-property> specifies
    /// "Percentages: computed relative to 1em" for `line-height`. On the
    /// implementation side, `resolve_font_size` and `resolve_line_height`
    /// in `crate::resolve` both absolutize `%`. The detector preceding this // doc-pointer-lint:ignore: opt-out-3, fn-body-local item doc (nested inside `specified_layer_residue`, itself inside #[cfg(test)] mod tests) — rustdoc-blind, confirmed by deliberately breaking the link
    /// helper incorrectly classified it as computed-layer data.
    fn length_absolute_only(l: Length, what: &'static str) -> Option<&'static str> {
        match l {
            Length::Percent(_) => Some(what),
            other => length(other),
        }
    }
    fn length_or_auto(l: LengthOrAuto) -> Option<&'static str> {
        match l {
            LengthOrAuto::Math(value) => {
                fn residue(input: &mut cssparser::Parser<'_, '_>) -> Option<&'static str> {
                    while let Ok(token) = input.next().cloned() {
                        match token {
                            cssparser::Token::Dimension { unit, .. }
                                if !unit.eq_ignore_ascii_case("px") =>
                            {
                                return Some("Math non-px length");
                            }
                            cssparser::Token::Function(_) | cssparser::Token::ParenthesisBlock => {
                                let found = input
                                    .parse_nested_block(|nested| {
                                        let found = residue(nested);
                                        while nested
                                            .next_including_whitespace_and_comments()
                                            .is_ok()
                                        {}
                                        Ok::<_, cssparser::ParseError<'_, ()>>(found)
                                    })
                                    .ok()
                                    .flatten();
                                if found.is_some() {
                                    return found;
                                }
                            }
                            _ => {}
                        }
                    }
                    None
                }
                let text = value.to_css();
                let mut input = cssparser::ParserInput::new(&text);
                residue(&mut cssparser::Parser::new(&mut input))
            }
            LengthOrAuto::Auto
            | LengthOrAuto::MinContent
            | LengthOrAuto::MaxContent
            | LengthOrAuto::FitContent
            | LengthOrAuto::Stretch => None,
            LengthOrAuto::FitContentOf(limit) => length_percentage_or_calc(limit),
            LengthOrAuto::Calc(_) => Some("calc()"),
            LengthOrAuto::RelativeCalc(_) => Some("LengthOrAuto::RelativeCalc"),
            LengthOrAuto::Length(l) => length(l),
        }
    }
    fn padding(l: PaddingValue) -> Option<&'static str> {
        match l {
            PaddingValue::Linear(l) => length_percentage_or_calc(l),
            PaddingValue::Math(_) => Some("PaddingValue::Math"),
        }
    }
    fn length_percentage_or_calc(l: LengthPercentageOrCalc) -> Option<&'static str> {
        match l {
            LengthPercentageOrCalc::Calc(_) => Some("calc()"),
            LengthPercentageOrCalc::RelativeCalc(_) => Some("LengthPercentageOrCalc::RelativeCalc"),
            LengthPercentageOrCalc::Length(l) => length(l),
        }
    }
    fn text_underline_offset(value: TextUnderlineOffset) -> Option<&'static str> {
        match value {
            TextUnderlineOffset::Auto => None,
            TextUnderlineOffset::Length(length_value) => length(length_value),
            TextUnderlineOffset::Calc(calc) if calc.em != 0.0 => {
                Some("TextUnderlineOffset::Calc(em)")
            }
            TextUnderlineOffset::Calc(_) => None,
        }
    }
    /// `flex-basis: content | <'width'>`: `auto` / `content` never leave
    /// residue (they remain keywords at the computed layer; see
    /// `ComputedFlexBasis`), while `<length-percentage>` delegates to [`length`].
    fn flex_basis(fb: FlexBasisValue) -> Option<&'static str> {
        match fb {
            FlexBasisValue::Auto
            | FlexBasisValue::Content
            | FlexBasisValue::MinContent
            | FlexBasisValue::MaxContent
            | FlexBasisValue::FitContent
            | FlexBasisValue::Stretch => None,
            FlexBasisValue::Calc(_) => Some("calc()"),
            FlexBasisValue::RelativeCalc(_) => Some("FlexBasisValue::RelativeCalc"),
            FlexBasisValue::Length(l) => length(l),
        }
    }
    /// Bare `vertical-align` keywords never leave residue (they remain
    /// keywords at the computed layer). `<length>` / `<percentage>` delegate
    /// to [`length`], as in `flex_basis`: phase 3 has already absolutized a
    /// `<percentage>` to `Px`, so the residue check treats it as `Px`.
    fn vertical_align(va: VerticalAlign) -> Option<&'static str> {
        match va {
            VerticalAlign::Baseline
            | VerticalAlign::Sub
            | VerticalAlign::Super
            | VerticalAlign::Middle
            | VerticalAlign::TextTop
            | VerticalAlign::TextBottom
            | VerticalAlign::Top
            | VerticalAlign::Bottom => None,
            VerticalAlign::Length(l) => length(l),
            VerticalAlign::Calc(_) => Some("CalcLengthPercentage"),
        }
    }
    /// `LengthOrNormal` values used by word-spacing and gap properties.
    fn length_or_normal(l: LengthOrNormal) -> Option<&'static str> {
        match l {
            LengthOrNormal::Normal => None,
            LengthOrNormal::Length(l) => length(l),
            LengthOrNormal::Calc(c) => length_percentage_or_calc(c),
        }
    }
    fn letter_spacing(l: LetterSpacingValue) -> Option<&'static str> {
        match l {
            LetterSpacingValue::Normal => None,
            LetterSpacingValue::Length(l) => length(l),
            LetterSpacingValue::Calc(_) => Some("LetterSpacingValue::Calc"),
        }
    }
    /// `tab-size: <number [0,∞]> | <length [0,∞]>`. `<number>` is
    /// already computed-equivalent (CSS Text Module Level 3 §4.2:
    /// "Computed value: the specified number or absolute length" —
    /// unlike `letter-spacing`/`word-spacing`'s `normal`, there is no
    /// keyword-to-length collapse here to begin with), `<length>`
    /// delegates to [`length`].
    fn tab_size(ts: TabSize) -> Option<&'static str> {
        match ts {
            TabSize::Number(_) => None,
            TabSize::Length(l) => length(l),
            TabSize::Calc(_) => Some("TabSize::Calc"),
        }
    }
    fn line_height(lh: LineHeight) -> Option<&'static str> {
        match lh {
            // CSS Inline 3 §5.1: `normal` / `<number>` remain computed values.
            LineHeight::Normal | LineHeight::Number(_) => None,
            LineHeight::Length(l) => length_absolute_only(l, "line-height: <percentage>"),
            LineHeight::Calc(_) => Some("LineHeight::Calc"),
        }
    }
    fn font_weight(fw: FontWeightValue) -> Option<&'static str> {
        match fw {
            FontWeightValue::Absolute(_) => None,
            FontWeightValue::Bolder => Some("font-weight: bolder"),
            FontWeightValue::Lighter => Some("font-weight: lighter"),
        }
    }
    fn text_align(ta: TextAlign) -> Option<&'static str> {
        match ta {
            TextAlign::Start
            | TextAlign::End
            | TextAlign::Left
            | TextAlign::Right
            | TextAlign::Center
            | TextAlign::Justify
            | TextAlign::JustifyAll => None,
            // Since this change, phase 2 of `resolve_against_inherited`
            // always resolves this, so reaching this arm is itself a **bug**
            // (not the former "only documented exception"; see the docs for
            // `PageCascadeResult::declarations`). Keep `Some` deliberately as
            // a tripwire for new entry points that bypass phase 2 (gap (b)).
            // The raw corpus in `specified_layer_residue_detector_is_not_vacuous`
            // tests precisely these unresolved raw values; changing this to
            // `None` would invalidate that negative control.
            TextAlign::MatchParent => Some("text-align: match-parent"),
            TextAlign::Inherit => Some("text-align: inherit"),
            TextAlign::InternalCenter => Some("text-align: -internal-center"),
        }
    }
    fn sides<T>(s: Sides<T>, f: impl Fn(T) -> Option<&'static str>) -> Option<&'static str> {
        [s.top, s.right, s.bottom, s.left].into_iter().find_map(f)
    }
    /// Two-value ([`StartEnd<T>`]) sibling of [`sides`]: for the
    /// `margin-inline` / `margin-block` / `padding-inline` / `padding-block`
    /// shorthands, either start/end component makes the whole value residue.
    fn start_end<T>(p: StartEnd<T>, f: impl Fn(T) -> Option<&'static str>) -> Option<&'static str> {
        f(p.start).or_else(|| f(p.end))
    }
    /// One offset of a `<position>`: `Start` and `End` both wrap a plain
    /// `Length` (the edge itself carries no length).
    fn position_offset_residue(offset: CssPositionOffset) -> Option<&'static str> {
        match offset {
            CssPositionOffset::Start(l) | CssPositionOffset::End(l) => length(l),
            CssPositionOffset::Calc(_) => None,
            CssPositionOffset::Compared(_) => None,
            CssPositionOffset::RelativeCalc(_) => Some("CssPositionOffset::RelativeCalc"),
        }
    }
    /// `<track-breadth>` — `min-content`/`max-content`/`auto`/`<flex>`
    /// Keywords never leave residue (equivalent to `<number>`; no
    /// absolutization needed); `<length-percentage>` delegates to [`length`].
    fn grid_track_breadth(b: &GridTrackBreadth) -> Option<&'static str> {
        match b {
            GridTrackBreadth::Length(l) => length(*l),
            GridTrackBreadth::Calc(c) => length_percentage_or_calc(*c),
            GridTrackBreadth::Flex(_)
            | GridTrackBreadth::MinContent
            | GridTrackBreadth::MaxContent
            | GridTrackBreadth::Auto => None,
        }
    }
    /// `<inflexible-breadth>` has the same shape as
    /// [`grid_track_breadth`], except that it has no `<flex>` variant.
    fn grid_inflexible_breadth(b: &GridInflexibleBreadth) -> Option<&'static str> {
        match b {
            GridInflexibleBreadth::Length(l) => length(*l),
            GridInflexibleBreadth::Calc(c) => length_percentage_or_calc(*c),
            GridInflexibleBreadth::MinContent
            | GridInflexibleBreadth::MaxContent
            | GridInflexibleBreadth::Auto => None,
        }
    }
    /// `<track-size>`: either side of `minmax()` makes the whole value
    /// residue.
    fn grid_track_size(s: &GridTrackSize) -> Option<&'static str> {
        match s {
            GridTrackSize::Breadth(b) => grid_track_breadth(b),
            GridTrackSize::MinMax(min, max) => {
                grid_inflexible_breadth(min).or_else(|| grid_track_breadth(max))
            }
            GridTrackSize::FitContent(l) => length(*l),
        }
    }
    /// `grid-template-columns` / `grid-template-rows`: `none` has no
    /// residue. Scan each track-list component (bare tracks and contents of
    /// `repeat()`); any residue makes the whole list residue.
    fn grid_template_tracks(t: &GridTemplateTracks) -> Option<&'static str> {
        match t {
            GridTemplateTracks::None => None,
            GridTemplateTracks::List(list) => list.components.iter().find_map(|c| match c {
                GridTrackListComponent::Size(s) => grid_track_size(s),
                GridTrackListComponent::Repeat(r) => r.tracks.iter().find_map(grid_track_size),
            }),
        }
    }

    match value {
            PropertyValue::All(_) => Some("all layer rollback"),
            PropertyValue::FontWeight(fw) => font_weight(*fw),
            PropertyValue::TextAlign(ta) => text_align(*ta),
            PropertyValue::HangingPunctuation(_) => None,
            PropertyValue::TextAutospace(_) => None,
            PropertyValue::WordSpaceTransform(_) => None,
            PropertyValue::TextEmphasisStyle(_)
            | PropertyValue::TextEmphasisColor(_)
            | PropertyValue::TextEmphasis(_) => None,
            PropertyValue::TextBoxTrim(_)
            | PropertyValue::TextBoxEdge(_)
            | PropertyValue::TextBox(_) => None,
            PropertyValue::TextSpacingTrim(_) | PropertyValue::TextSpacingShorthand(_) => None,
            PropertyValue::LineBreak(_) => None,
            PropertyValue::TextJustify(_) => None,
            PropertyValue::TextAlignAll(_) => None,
            PropertyValue::TextAlignLast(_)
            | PropertyValue::TextCombineUpright(_)
            | PropertyValue::TextOrientation(_)
            | PropertyValue::UnicodeBidi(_)
            // `page` carries no length either (`auto` / named page).
            | PropertyValue::Page(_)
            // `hyphenate-limit-chars` is an inherited integer/`auto` triple.
            | PropertyValue::HyphenateLimitChars(_)
            // `column-count` carries no specified-layer length. Width-bearing
            // forms are resolved by `absolutize_in_page_context`, so raw
            // relative units remain visible to this detector only before
            // that phase.
            | PropertyValue::ColumnCount(_)
            | PropertyValue::ColumnFill(_)
            | PropertyValue::ColumnWrap(_)
            | PropertyValue::TextGroupAlign(_)
            // SVG presentation values are text; the page context keeps them as written.
            | PropertyValue::Fill(_)
            | PropertyValue::Stroke(_)
            | PropertyValue::FillOpacity(_)
            | PropertyValue::StrokeOpacity(_)
            | PropertyValue::StrokeWidth(_)
            | PropertyValue::FillRule(_)
            | PropertyValue::ClipRule(_)
            | PropertyValue::StrokeLinecap(_)
            | PropertyValue::StrokeLinejoin(_)
            | PropertyValue::StrokeMiterlimit(_)
            | PropertyValue::StrokeDasharray(_)
            | PropertyValue::StrokeDashoffset(_)
            | PropertyValue::SvgX(_)
            | PropertyValue::SvgY(_)
            | PropertyValue::SvgCx(_)
            | PropertyValue::SvgCy(_)
            | PropertyValue::SvgR(_)
            | PropertyValue::SvgRx(_)
            | PropertyValue::SvgRy(_)
            | PropertyValue::SvgD(_)
            | PropertyValue::ColumnSpan(_)
            | PropertyValue::AspectRatio(_)
            | PropertyValue::ColumnRuleStyle(_)
            | PropertyValue::ColumnRuleColor(_)
            // Border image slices and repeats carry no length; a source
            // gradient keeps only percentages after absolutization.
            | PropertyValue::BorderImageSource(_)
            | PropertyValue::BorderImageSlice(_)
            | PropertyValue::BorderImageRepeat(_)
            | PropertyValue::BorderImage(_) => None,
            PropertyValue::BorderImageWidth(sides) => [sides.top, sides.right, sides.bottom, sides.left]
                .into_iter()
                .find_map(|side| match side {
                    crate::property::BorderImageWidthSide::LengthPercentage(width) => {
                        length_percentage_or_calc(width)
                    }
                    _ => None,
                }),
            PropertyValue::BorderImageOutset(sides) => [sides.top, sides.right, sides.bottom, sides.left]
                .into_iter()
                .find_map(|side| match side {
                    crate::property::BorderImageOutsetSide::Length(outset) => length(outset),
                    _ => None,
                }),
            PropertyValue::ColumnRule(rule) => length(rule.width),
            PropertyValue::ColumnRuleWidth(width) | PropertyValue::RowRuleWidth(width) => {
                length(*width)
            }
            PropertyValue::GapRuleInset(_, inset) => length_or_normal(*inset),
            PropertyValue::GapRuleList(crate::property::GapRuleList::Width { list, .. }) => list
                .iter()
                .flat_map(|item| item.values.iter())
                .find_map(|width| length(*width)),
            PropertyValue::GapRuleList(_) => None,
            // cov:ignore: auto width has no length residue to report.
            PropertyValue::ColumnWidth(ColumnWidthValue::Auto) => None,
            PropertyValue::ColumnWidth(ColumnWidthValue::Length(l)) => {
                length(*l)
            }
            PropertyValue::ColumnHeight(ColumnWidthValue::Auto) => None,
            PropertyValue::ColumnHeight(ColumnWidthValue::Length(l)) => length(*l),
            // cov:ignore: shorthand auto width has no length residue to report.
            PropertyValue::Columns(shorthand) => match (shorthand.width, shorthand.height) {
                (ColumnWidthValue::Length(l), _) | (_, ColumnWidthValue::Length(l)) => length(l),
                (ColumnWidthValue::Auto, ColumnWidthValue::Auto) => None,
            },
            PropertyValue::LineHeight(lh) => line_height(*lh),
            // Only `font-size` also treats `%` as residue (the explicit §5.5.1 exception).
            PropertyValue::FontSize(l) => length_absolute_only(*l, "font-size: <percentage>"),
            // `larger` / `smaller`, like `font_weight`'s `Bolder` /
            // `Lighter`, always leave unresolved residue. The `page_corpus`
            // also uses this as its worst-case payload.
            PropertyValue::FontSizeRelative(_) => Some("font-size: larger/smaller"),
            PropertyValue::FontSizeKeyword(_) => Some("font-size: <absolute-size>"),
            PropertyValue::FontSizeCalc(_) => Some("font-size: calc()"),
            // `font` shorthand fall-through: `size` delegates as in the
            // `FontSize` / `FontSizeRelative` longhand arms
            // (`length_absolute_only` / always residue); `line-height`
            // delegates as in `LineHeight` (`line_height`), and `weight`
            // as in `FontWeight` (`font_weight`). Style, variant, and family
            // carry no lengths and leave no residue, as for their longhands.
            PropertyValue::Font(shorthand) => {
                let size_residue = match shorthand.size {
                    FontShorthandSize::Absolute(l) => {
                        length_absolute_only(l, "font-size: <percentage>")
                    }
                    FontShorthandSize::Relative(_) => Some("font-size: larger/smaller"),
                    FontShorthandSize::Keyword(_) => Some("font-size: <absolute-size>"),
                    FontShorthandSize::Calc(_) => Some("font-size: calc()"),
                };
                size_residue
                    .or_else(|| line_height(shorthand.line_height))
                    .or_else(|| font_weight(shorthand.weight))
            }
            // `text-decoration-thickness` stores `auto`/`from-font` (never
            // residue, same as `LineHeight::Normal`) or `<length-percentage>`
            // — `Percent` stays symbolic here (TR propdef says
            // "Percentages: N/A", so unlike `font-size` there is no
            // compute-away rule to mirror with `length_absolute_only`).
            PropertyValue::TextDecorationThickness(t) => match t {
                TextDecorationThickness::Auto | TextDecorationThickness::FromFont => None,
                TextDecorationThickness::Length(l) => length(*l),
            },
            // `text-decoration-inset` stores `auto` (never residue) or 1-2
            // `<length>` (`%` never parses, `TextDecorationInset` doc).
            PropertyValue::TextDecorationInset(inset) => match inset {
                TextDecorationInset::Auto => None,
                TextDecorationInset::Lengths { start, end } => {
                    length(*start).or_else(|| length(*end))
                }
            },
            // `text-decoration` shorthand fall-through — only `thickness`
            // delegates (same `length` split as the longhand arm above);
            // line/style/color carry no length.
            PropertyValue::TextDecoration(shorthand) => match shorthand.thickness {
                TextDecorationThickness::Auto | TextDecorationThickness::FromFont => None,
                TextDecorationThickness::Length(l) => length(l),
            },
            PropertyValue::TextIndent(v) => match v.length {
                TextIndentLength::Length(value) => length(value),
                TextIndentLength::Calc(_) => Some("TextIndentLength::Calc"),
            },
            PropertyValue::PaddingTop(l)
            | PropertyValue::PaddingRight(l)
            | PropertyValue::PaddingBottom(l)
            | PropertyValue::PaddingLeft(l) => padding(l.clone()),
            PropertyValue::BorderTopWidth(l)
            | PropertyValue::BorderRightWidth(l)
            | PropertyValue::BorderBottomWidth(l)
            | PropertyValue::BorderLeftWidth(l)
            | PropertyValue::OutlineOffset(l) => length(*l),
            PropertyValue::OverflowClipMargin(margin) => length(margin.offset),
            PropertyValue::MarginTopInherit
            | PropertyValue::MarginRightInherit
            | PropertyValue::MarginBottomInherit
            | PropertyValue::MarginLeftInherit
            | PropertyValue::MarginInherit => Some("margin: inherit"),
            PropertyValue::MarginTop(l)
            | PropertyValue::MarginRight(l)
            | PropertyValue::MarginBottom(l)
            | PropertyValue::MarginLeft(l)
            | PropertyValue::Width(l)
            | PropertyValue::Height(l)
            | PropertyValue::MaxWidth(l)
            | PropertyValue::MaxHeight(l)
            | PropertyValue::MinWidth(l)
            | PropertyValue::MinHeight(l)
            | PropertyValue::MinBlockSize(l)
            | PropertyValue::MinInlineSize(l)
            | PropertyValue::MaxInlineSize(l)
            | PropertyValue::MaxBlockSize(l)
            | PropertyValue::InlineSize(l)
            | PropertyValue::BlockSize(l) => length_or_auto((*l).clone()),
            PropertyValue::TextUnderlineOffset(value) => text_underline_offset(*value),
            PropertyValue::Padding(s) => sides((**s).clone(), padding),
            PropertyValue::Margin(s) => sides((**s).clone(), length_or_auto),
            PropertyValue::PaddingInline(p) | PropertyValue::PaddingBlock(p) => {
                start_end(p.clone(), padding)
            }
            PropertyValue::MarginInline(p)
            | PropertyValue::MarginBlock(p)
            | PropertyValue::InsetInline(p)
            | PropertyValue::InsetBlock(p) => start_end(p.clone(), length_or_auto),
            PropertyValue::Inset(s) => sides((**s).clone(), length_or_auto),
            PropertyValue::Border(s) => sides(*s, |b: Border| length(b.width)),
            PropertyValue::BorderTop(b) => length(b.width),
            PropertyValue::BorderBlock(a)
            | PropertyValue::BorderInline(a)
            | PropertyValue::BorderBlockWidth(a)
            | PropertyValue::BorderBlockStyle(a)
            | PropertyValue::BorderBlockColor(a)
            | PropertyValue::BorderInlineWidth(a)
            | PropertyValue::BorderInlineStyle(a)
            | PropertyValue::BorderInlineColor(a) => {
                start_end(**a, |b: Border| length(b.width))
            }
            PropertyValue::BorderRight(b) => length(b.width),
            PropertyValue::BorderBottom(b) => length(b.width),
            PropertyValue::BorderLeft(b) => length(b.width),
            PropertyValue::BorderCssWide(_)
            | PropertyValue::BorderTopCssWide(_)
            | PropertyValue::BorderRightCssWide(_)
            | PropertyValue::BorderBottomCssWide(_)
            | PropertyValue::BorderLeftCssWide(_)
            | PropertyValue::BorderTopWidthCssWide(_)
            | PropertyValue::BorderRightWidthCssWide(_)
            | PropertyValue::BorderBottomWidthCssWide(_)
            | PropertyValue::BorderLeftWidthCssWide(_)
            | PropertyValue::BorderTopStyleCssWide(_)
            | PropertyValue::BorderRightStyleCssWide(_)
            | PropertyValue::BorderBottomStyleCssWide(_)
            | PropertyValue::BorderLeftStyleCssWide(_)
            | PropertyValue::BorderTopColorCssWide(_)
            | PropertyValue::BorderRightColorCssWide(_)
            | PropertyValue::BorderBottomColorCssWide(_)
            | PropertyValue::BorderLeftColorCssWide(_) => None,
            // Shorthand fall-throughs — styles/colors carry no length.
            PropertyValue::BorderStyle(_)
            | PropertyValue::BorderColor(_) => None,
            PropertyValue::BorderWidth(s) => sides(*s, length),
            PropertyValue::LetterSpacing(l) => letter_spacing(*l),
            PropertyValue::WordSpacing(l) => letter_spacing(*l),
            PropertyValue::TabSize(ts) => tab_size(*ts),
            PropertyValue::VerticalAlign(va) => vertical_align(*va),
            PropertyValue::FlexBasis(fb) => flex_basis(*fb),
            // Shorthand fall-through — `grow`/`shrink` carry no length,
            // `basis` gets the same `flex_basis` treatment as the
            // `FlexBasis` longhand above.
            PropertyValue::Flex(f) => flex_basis(f.basis),
            PropertyValue::RowGap(l) | PropertyValue::ColumnGap(l) => length_or_normal(*l),
            // Shorthand fall-through — either component being residue makes
            // the whole shorthand residue.
            PropertyValue::Gap(g) => length_or_normal(g.row).or_else(|| length_or_normal(g.column)),
            // A page context has no `contain-intrinsic-*`; the value passes
            // through as declared.
            PropertyValue::ContainIntrinsicWidth(_)
            | PropertyValue::ContainIntrinsicHeight(_)
            | PropertyValue::ContainIntrinsicSize(_) => None,
            PropertyValue::GridArea(_) | PropertyValue::Grid(_) => None,
            PropertyValue::GridTemplateColumns(v) | PropertyValue::GridTemplateRows(v) => {
                grid_template_tracks(v)
            }
            PropertyValue::GridTemplate(t) => {
                grid_template_tracks(&t.rows).or_else(|| grid_template_tracks(&t.columns))
            }
            PropertyValue::GridAutoColumns(v) | PropertyValue::GridAutoRows(v) => {
                v.iter().find_map(grid_track_size)
            }
            // Layer-independent payloads: keywords, colors, identifier lists, counters.
            PropertyValue::Color(_)
            | PropertyValue::ModernColor(_)
            | PropertyValue::BackgroundColor(_)
            | PropertyValue::FontFamily(_)
            | PropertyValue::Display(_)
            | PropertyValue::ListStyleType(_)
        | PropertyValue::ListStyle(_)
        | PropertyValue::ListStyleImage(_)
            | PropertyValue::ListStylePosition(_)
            | PropertyValue::CounterReset(_)
            | PropertyValue::CounterIncrement(_)
            | PropertyValue::CounterSet(_)
            | PropertyValue::Content(_)
            | PropertyValue::StringSet(_)
            | PropertyValue::Position(_)
        | PropertyValue::Top(_)
        | PropertyValue::Right(_)
        | PropertyValue::Bottom(_)
        | PropertyValue::Left(_)
            | PropertyValue::Direction(_)
            | PropertyValue::BorderTopStyle(_)
            | PropertyValue::BorderRightStyle(_)
            | PropertyValue::BorderBottomStyle(_)
            | PropertyValue::BorderLeftStyle(_)
            | PropertyValue::BorderTopColor(_)
            | PropertyValue::BorderRightColor(_)
            | PropertyValue::BorderBottomColor(_)
            | PropertyValue::BorderLeftColor(_)
            | PropertyValue::OutlineStyle(_)
            | PropertyValue::OutlineColor(_)
            | PropertyValue::BoxSizing(_)
            // `OverflowValue` carries no length — its
            // cross-axis coupling (`resolve_overflow`) is real phase-3 work
            // (see `absolutize_in_page_context`'s `OverflowX`/`OverflowY`
            // arms), but has nothing to do with this detector, which is
            // specifically about *length* residue. See
            // `KEYWORD_TRANSFORMED_WITHOUT_RAW_RESIDUE` below for where that
            // distinction is accounted for.
            | PropertyValue::OverflowX(_)
            | PropertyValue::OverflowY(_)
            | PropertyValue::Overflow(_)
            // `TextDecorationLine`/`TextDecorationStyle`/`TextDecorationColor`
            // carry no length either. The `text-decoration` shorthand itself
            // does NOT join this bucket: its `-thickness` component carries
            // `<length-percentage>`, so it gets its own residue arm below
            // (same "length-bearing fields only" shape as its
            // `absolutize_in_page_context` fall-through).
            | PropertyValue::TextDecorationLine(_)
            | PropertyValue::TextDecorationStyle(_)
            | PropertyValue::TextDecorationColor(_)
            // `text-decoration-skip-ink`/`-skip-spaces`/
            // `text-emphasis-position`/`text-underline-position` carry no
            // length either (see each type's doc).
            | PropertyValue::TextDecorationSkipInk(_)
            | PropertyValue::TextDecorationSkipSpaces(_)
            | PropertyValue::TextEmphasisPosition(_)
            | PropertyValue::TextUnderlinePosition(_)
            // `FontStyle` carries no length either, at this crate's scope
            // (`normal`/`italic`/`oblique` implemented, `oblique`'s
            // `<angle>` argument is not).
            | PropertyValue::FontStyle(_)
            | PropertyValue::FontKerning(_)
            | PropertyValue::FontOpticalSizing(_)
            | PropertyValue::FontVariantEmoji(_)
            | PropertyValue::FontLanguageOverride(_)
            | PropertyValue::FontVariantLigatures(_)
            | PropertyValue::FontSynthesis(_)
            | PropertyValue::FontVariantPosition(_)
            | PropertyValue::FontPalette(_)
            | PropertyValue::FontVariantNumeric(_)
            | PropertyValue::FontVariantEastAsian(_)
            | PropertyValue::FontVariationSettings(_)
            | PropertyValue::FontFeatureSettings(_)
            // `FontVariantCaps` carries no length either.
            | PropertyValue::FontVariantCaps(_)
            // `TextTransform` carries no length either.
            | PropertyValue::TextTransform(_)
            // `Visibility` carries no length either.
            | PropertyValue::Visibility(_)
            // `ZIndexValue` carries an `<integer>`, not a length.
            | PropertyValue::ZIndex(_)
            // `WordBreak` (CSS Text 3 §5.1) carries no length either.
            | PropertyValue::WordBreak(_)
            // `OverflowWrap` (CSS Text 3 §5.4, legacy alias `word-wrap`)
            // carries no length either.
            | PropertyValue::OverflowWrap(_)
            // `BreakBetween` (CSS Fragmentation Module Level 3 §3.1,
            // legacy shorthand `page-break-before`/`page-break-after`
            // included) carries no length either.
            | PropertyValue::BreakBefore(_)
            | PropertyValue::BreakAfter(_)
            // `BreakInside` (CSS Fragmentation Module Level 3 §3.2, legacy
            // shorthand `page-break-inside` included) carries no length
            // either.
            | PropertyValue::BreakInside(_)
            // `FloatValue`/`ClearValue` (CSS2 §9.5.1/§9.5.2) carry no
            // length either.
            | PropertyValue::Float(_)
            | PropertyValue::Clear(_)
            // `WhiteSpace` (CSS Text 3 §3) carries no length either.
            | PropertyValue::WhiteSpace(_)
            | PropertyValue::WhiteSpaceCollapse(_)
            // `TextWrapMode` (CSS Text 4 §5 subset) carries no length either.
            | PropertyValue::TextWrap(_)
            | PropertyValue::TextWrapShorthand(_)
            | PropertyValue::TextWrapStyle(_)
            // `Hyphens` (CSS Text 3 §5.3) carries no length either.
            | PropertyValue::Hyphens(_)
            // `hyphenate-character` carries only a keyword or decoded string.
            | PropertyValue::HyphenateCharacter(_)
            // `FlexDirectionValue`/`FlexWrapValue` carry no length either.
            | PropertyValue::FlexDirection(_)
            | PropertyValue::FlexWrap(_)
            // `flex-grow`/`flex-shrink` carry a bare `<number>`, not a
            // length.
            | PropertyValue::FlexGrow(_)
            | PropertyValue::FlexShrink(_)
            // `flex-flow` shorthand — neither component carries a length
            // (see `place-content` below for the same shape).
            | PropertyValue::FlexFlow(_)
            // `order` carries a bare `<integer>`, not a length.
            | PropertyValue::Order(_)
            // `ContentAlignmentValue`/`SelfAlignmentValue`/`AlignSelfValue`
            // carry no length either.
            | PropertyValue::JustifyContent(_)
            | PropertyValue::AlignContent(_)
            | PropertyValue::AlignItems(_)
            | PropertyValue::AlignSelf(_)
            // `place-content` shorthand — neither component carries a
            // length (see `TextDecoration` above for the same shape).
            | PropertyValue::PlaceContent(_)
            // `quotes` (CSS Content 3 §2.4.1) carries no length either.
            | PropertyValue::Quotes(_)
            | PropertyValue::QuotesAuto
            // `GridTemplateAreasValue` carries no `<length-percentage>`
            // either — computed value is the specified string list itself
            // (`GridTemplateAreasValue` doc).
            | PropertyValue::GridTemplateAreas(_)
            // `GridAutoFlowValue`/`GridLineValue` carry no length either.
            | PropertyValue::GridAutoFlow(_)
            | PropertyValue::GridRowStart(_)
            | PropertyValue::GridRowEnd(_)
            | PropertyValue::GridColumnStart(_)
            | PropertyValue::GridColumnEnd(_)
            // `grid-row`/`grid-column` shorthand — neither longhand they
            // expand to carries a length either.
            | PropertyValue::GridRow(_)
            | PropertyValue::GridColumn(_)
            // `SelfAlignmentValue`/`AlignSelfValue` carry no length either.
            | PropertyValue::JustifyItems(_)
            | PropertyValue::JustifySelf(_)
            // `place-items`/`place-self` shorthand — same shape as
            // `place-content` above.
            | PropertyValue::PlaceItems(_)
            | PropertyValue::PlaceSelf(_)
            // `orphans`/`widows` carry an `<integer>`, not a length, same as
            // `ZIndexValue` above.
            | PropertyValue::Orphans(_)
            | PropertyValue::Widows(_)
            // Writing mode is a keyword with no length residue.
            | PropertyValue::WritingMode(_)
            | PropertyValue::RubyPosition(_)
            // `background-repeat`/`background-attachment`/`background-clip`/
            // `background-origin` carry no length either — keyword-only
            // payloads (`BackgroundSize`/`BackgroundPosition` below do carry
            // `<length-percentage>` and get their own arms).
            | PropertyValue::BackgroundRepeat(_)
            | PropertyValue::BackgroundAttachment(_)
            | PropertyValue::BackgroundClip(_)
            | PropertyValue::BackgroundOrigin(_)
            | PropertyValue::BackgroundBlendMode(_)

            // `object-fit` (CSS Images Module Level 3 §5.1) carries no
            // length either — keyword-only payload, same shape as
            // `BackgroundRepeat` above. `object-position` (§5.2) does carry
            // `<length-percentage>` (reuses `CssPosition`) and gets its own
            // arm below, next to `BackgroundPosition`.
            | PropertyValue::ObjectFit(_)
            | PropertyValue::ImageRendering(_)
            // `opacity` (CSS Color 4 §3.3) carries a bare `f32`, not a
            // `Length` — this detector only checks for *length* residue, so
            // it reports `None` unconditionally regardless of the value's
            // range. The `[0,1]` clamp is real phase-3 work
            // (`absolutize_in_page_context`'s `Opacity` arm), same as
            // `OverflowX`/`OverflowY` above — see
            // `KEYWORD_TRANSFORMED_WITHOUT_RAW_RESIDUE`'s doc for how that
            // is accounted for.
            | PropertyValue::Opacity(_)
            // `isolation` / `mix-blend-mode` (CSS Compositing and Blending
            // Level 1 §3.4.2/§3.4.1) carry bare keyword payloads (no
            // `Length` at all, unlike `Opacity`'s `f32`) — always `None`.
            | PropertyValue::Isolation(_)
            | PropertyValue::TransformBox(_)
            // `corner-*-shape` holds a keyword or a number, no length.
            | PropertyValue::CornerShape(_)
            | PropertyValue::CornerTopLeftShape(_)
            | PropertyValue::CornerTopRightShape(_)
            | PropertyValue::CornerBottomRightShape(_)
            | PropertyValue::CornerBottomLeftShape(_)
            // `offset-rotate` holds only an angle; the lengths of an
            // `offset-path` shape are resolved where the path is laid out.
            | PropertyValue::OffsetRotate(_)
            // `initial-letter` holds only numbers.
            | PropertyValue::InitialLetter(_)
            | PropertyValue::OffsetPath(_)
            | PropertyValue::OffsetPosition(crate::property::OffsetPosition::Normal)
            | PropertyValue::OffsetPosition(crate::property::OffsetPosition::Auto)
            | PropertyValue::OffsetAnchor(crate::property::OffsetAnchor::Auto)
            | PropertyValue::MixBlendMode(_)
            | PropertyValue::BoxDecorationBreak(_)
            | PropertyValue::Contain(_)
            | PropertyValue::ContainerType(_)
            | PropertyValue::WillChange(_)

            // `clip-path` (§5.1) — no embedded length at all (no
            // `<basic-shape>` support, `ClipPath` doc's scope note), so
            // `None` here needs no `BackgroundImage`-style caveat.
            | PropertyValue::ClipPath(_)
            // `border-shape` keeps its lengths for the painter, as
            // `clip-path` does.
            | PropertyValue::BorderShape(_) => None,
            // `shape-outside` lengths are resolved by layout against the
            // float's boxes, and `shape-image-threshold` is a number.
            PropertyValue::ShapeOutside(_) | PropertyValue::ShapeImageThreshold(_) => None,
            PropertyValue::ShapeMargin(l) => length(*l),
            PropertyValue::Transform(items) => items.iter().find_map(|f| match *f {
                TransformFunction::Translate(tx, ty) => {
                    length_percentage_or_calc(tx).or_else(|| length_percentage_or_calc(ty))
                }
                TransformFunction::TranslateX(v) | TransformFunction::TranslateY(v) => {
                    length_percentage_or_calc(v)
                }
                TransformFunction::Matrix(_)
                | TransformFunction::Scale(_, _)
                | TransformFunction::ScaleX(_)
                | TransformFunction::ScaleY(_)
                | TransformFunction::Rotate(_)
                | TransformFunction::Skew(_, _)
                | TransformFunction::SkewX(_)
                | TransformFunction::SkewY(_) => None,
            }),
            PropertyValue::Translate(Some(TransformFunction::Translate(tx, ty))) => {
                length_percentage_or_calc(*tx).or_else(|| length_percentage_or_calc(*ty))
            }
            PropertyValue::Translate(_) | PropertyValue::Rotate(_) | PropertyValue::Scale(_) => None,
            PropertyValue::OffsetDistance(distance) => length_percentage_or_calc(*distance),
            PropertyValue::OffsetPosition(crate::property::OffsetPosition::Position(pos))
            | PropertyValue::OffsetAnchor(crate::property::OffsetAnchor::Position(pos)) => {
                position_offset_residue(pos.horizontal)
                    .or_else(|| position_offset_residue(pos.vertical))
            }
            | PropertyValue::Filter(_)
            | PropertyValue::BackdropFilter(_) => None,
            // `table-layout` (CSS Tables 3 §4) / `border-collapse` (CSS
            // Tables 3 §6) / `caption-side` (§7) / `empty-cells` (§8) carry
            // bare keyword payloads (no `Length` at all, unlike `Opacity`'s
            // `f32`) — always `None` (`Isolation`/`MixBlendMode` sibling arms
            // above use the same reasoning).
            | PropertyValue::TableLayout(_)
            | PropertyValue::TextOverflow(_)
            | PropertyValue::LineClamp(_)
            | PropertyValue::WebkitBoxOrient(_)
            | PropertyValue::RowRuleStyle(_)
            | PropertyValue::RowRuleColor(_)
            | PropertyValue::ColumnRuleBreak(_)
            | PropertyValue::RowRuleBreak(_)
            | PropertyValue::ColumnRuleVisibilityItems(_)
            | PropertyValue::RowRuleVisibilityItems(_)
            | PropertyValue::RuleOverlap(_)
            | PropertyValue::GapRuleShorthand(_)
            | PropertyValue::BorderCollapse(_)
            | PropertyValue::CaptionSide(_)
            | PropertyValue::EmptyCells(_) => None,
            // `border-spacing` (CSS Tables 3 §6.1) carries two `<length>`
            // payloads — report the first specified-layer residue found
            // (`Gap`'s row-then-column arm above uses the same shape, with
            // plain `length` since `BorderSpacingValue` holds bare `Length`,
            // not `LengthOrNormal`).
            PropertyValue::BorderSpacing(v) => length(v.horizontal).or_else(|| length(v.vertical)),
            // Custom properties and deferred values are pre-computed cascade
            // representations, not page-context computed length payloads.
            | PropertyValue::CustomProperty(_)
            | PropertyValue::Deferred(_) => None,
            // CSS Color 5 retains expressions containing currentcolor as computed values.
            PropertyValue::ContextualColor(_) => None,
            PropertyValue::ContextualShorthand(_) => None,
            // `text-shadow` — each item's 3 lengths (`offset-x`/`offset-y`/
            // `blur-radius`) can carry specified-layer residue (same `length`
            // check `Padding`/`Margin` use above); `<color>` carries no
            // length (`TextShadowColor` doc).
            PropertyValue::TextShadow(shadows) => {
                let shadow_length = |value| match value {
                    crate::property::TextShadowLength::Length(length_value) => length(length_value),
                    crate::property::TextShadowLength::Calc { .. } => {
                        Some("TextShadowLength::Calc")
                    }
                };
                shadows.iter().find_map(|s| {
                    shadow_length(s.offset_x)
                        .or_else(|| shadow_length(s.offset_y))
                        .or_else(|| shadow_length(s.blur_radius))
                })
            }
            // `border-radius` stores four independent `<length>` corners;
            // every non-px unit is specified-layer residue until phase 3.
            PropertyValue::BorderRadiusInherit => None,
            PropertyValue::BorderRadius(radius) => [
                radius.top_left,
                radius.top_right,
                radius.bottom_right,
                radius.bottom_left,
            ]
            .into_iter()
            .find_map(|corner| length_percentage_or_calc(corner.horizontal).or_else(|| length_percentage_or_calc(corner.vertical))),
            PropertyValue::BorderRadiusTopLeft(radius)
            | PropertyValue::BorderRadiusTopRight(radius)
            | PropertyValue::BorderRadiusBottomRight(radius)
            | PropertyValue::BorderRadiusBottomLeft(radius) => length_percentage_or_calc(radius.horizontal).or_else(|| length_percentage_or_calc(radius.vertical)),
            // `box-shadow` stores four length components per item. Colors do
            // not participate in the layer check.
            PropertyValue::BoxShadow(shadows) => shadows.iter().find_map(|s| {
                length(s.offset_x)
                    .or_else(|| length(s.offset_y))
                    .or_else(|| length(s.blur_radius))
                    .or_else(|| length(s.spread_radius))
            }),
            // `outline` has one length-bearing component; style/color are
            // already computed-equivalent.
            PropertyValue::Outline(outline) => length(outline.width),
            PropertyValue::OutlineWidth(width) => length(*width),
            // `background-size` stores a `<length-percentage [0,∞]> | auto`
            // per axis — same shape as `Width`/`Height` above
            // (`length_or_auto` delegate); `cover`/`contain` carry no
            // length.
            PropertyValue::BackgroundSize(sizes) | PropertyValue::MaskSize(sizes) => sizes.iter().find_map(|size| match size {
                BackgroundSize::Cover | BackgroundSize::Contain => None,
                BackgroundSize::Explicit { width, height } => {
                    length_or_auto((*width).clone()).or_else(|| length_or_auto((*height).clone()))
                }
            }),
            // `background-position` stores a `<length-percentage>` per
            // edge/offset (`CssPositionOffset::Start`/`End` both wrap a
            // plain `Length` — the edge itself carries no length).
            PropertyValue::BackgroundPosition(pos) | PropertyValue::MaskPosition(pos) => pos.iter().find_map(|pos| {
                position_offset_residue(pos.horizontal)
                    .or_else(|| position_offset_residue(pos.vertical))
            }),
            // The axis longhands of `background-position` hold one offset
            // per layer.
            PropertyValue::BackgroundPositionX(offsets)
            | PropertyValue::BackgroundPositionY(offsets) => offsets
                .iter()
                .find_map(|offset| position_offset_residue(*offset)),
            // `background` shorthand fall-through — `position`/`size`/`image`
            // all carry `<length-percentage>` (same shape as `Flex`/`Gap`
            // above, but now including the gradient payload's font-relative
            // lengths — `Percent` stays symbolic, same split as
            // `BackgroundImage` below).
            // The `mask` shorthand holds what its longhands hold.
            PropertyValue::Mask(shorthand) => crate::property::MaskShorthand::LONGHANDS
                .into_iter()
                .filter_map(|key| shorthand.longhand(key))
                .find_map(|longhand| specified_layer_residue(&longhand)),
            PropertyValue::MaskRepeat(_)
            | PropertyValue::MaskOrigin(_)
            | PropertyValue::MaskClip(_)
            | PropertyValue::MaskComposite(_)
            | PropertyValue::MaskMode(_) => None,
            PropertyValue::Background(shorthand) => shorthand.layers.iter().find_map(|layer| {
                let image_residue = {
                    fn gradient_residue(
                        g: &crate::property::Gradient,
                        length: fn(crate::property::Length) -> Option<&'static str>,
                    ) -> Option<&'static str> {
                        let value_residue = |v: crate::property::LengthPercentageOrCalc| match v {
                            crate::property::LengthPercentageOrCalc::Length(l) => length(l),
                            crate::property::LengthPercentageOrCalc::Calc(_) => None,
                            crate::property::LengthPercentageOrCalc::RelativeCalc(_) => {
                                Some("LengthPercentageOrCalc::RelativeCalc")
                            }
                        };
                        let stop_residue = |s: &crate::property::GradientColorStop| {
                            s.position
                                .and_then(value_residue)
                                .or_else(|| s.hint.and_then(value_residue))
                        };
                        let offset_residue = |o: crate::property::CssPositionOffset| match o {
                            crate::property::CssPositionOffset::Start(l)
                            | crate::property::CssPositionOffset::End(l) => length(l),
                          crate::property::CssPositionOffset::Calc(_) => None,
                          crate::property::CssPositionOffset::Compared(_) => None,
                          crate::property::CssPositionOffset::RelativeCalc(_) => Some("CssPositionOffset::RelativeCalc"),
                        };
                        match g {
                            crate::property::Gradient::Linear(lg) => {
                                lg.stops.iter().find_map(&stop_residue)
                            }
                            crate::property::Gradient::Radial(rg) => {
                                let size_residue = match rg.size {
                                    crate::property::RadialSize::Extent(_) => None,
                                    crate::property::RadialSize::Circle(l) => value_residue(l),
                                    crate::property::RadialSize::Ellipse(a, b) => {
                                        value_residue(a).or_else(|| value_residue(b))
                                    }
                                };
                                size_residue
                                    .or_else(|| offset_residue(rg.position.horizontal))
                                    .or_else(|| offset_residue(rg.position.vertical))
                                    .or_else(|| rg.stops.iter().find_map(stop_residue))
                            }
                            crate::property::Gradient::Conic(cg) => offset_residue(cg.position.horizontal)
                                .or_else(|| offset_residue(cg.position.vertical)),
                        }
                    }
                    match &layer.image {
                        crate::property::BackgroundImage::None
                        | crate::property::BackgroundImage::Url(_)
                        | crate::property::BackgroundImage::DensityUrl { .. } => None,
                        crate::property::BackgroundImage::Gradient(g) => gradient_residue(g, length),
                    }
                };
                let size_residue = match &layer.size {
                    BackgroundSize::Cover | BackgroundSize::Contain => None,
                    BackgroundSize::Explicit { width, height } => {
                        length_or_auto(width.clone()).or_else(|| length_or_auto(height.clone()))
                    }
                };
                image_residue
                    .or(size_residue)
                    .or_else(|| {
                        fn offset_residue(o: CssPositionOffset) -> Option<&'static str> {
                            match o {
                                CssPositionOffset::Start(l) | CssPositionOffset::End(l) => length(l),
                                CssPositionOffset::Calc(_) => None,
                                CssPositionOffset::Compared(_) => None,
                                CssPositionOffset::RelativeCalc(_) => Some("CssPositionOffset::RelativeCalc"),
                            }
                        }
                        offset_residue(layer.position.horizontal)
                            .or_else(|| offset_residue(layer.position.vertical))
                    })
            }),
            // `background-image` / `mask-image` — `None`/`Url(String)` carry
            // no length; `Gradient(..)`'s `<length-percentage>` payloads are
            // checked via `length` (font-relative) while `Percent` stays
            // symbolic (same split as `absolutize_in_page_context`'s new
            // gradient arms). This is the detector counterpart to those
            // arms — previously the whole variant was excluded as a false
            // positive.
            PropertyValue::BackgroundImage(img) => {
                fn gradient_residue(
                    g: &crate::property::Gradient,
                    length: fn(crate::property::Length) -> Option<&'static str>,
                ) -> Option<&'static str> {
                    let value_residue = |v: crate::property::LengthPercentageOrCalc| match v {
                        crate::property::LengthPercentageOrCalc::Length(l) => length(l),
                        crate::property::LengthPercentageOrCalc::Calc(_) => None,
                        crate::property::LengthPercentageOrCalc::RelativeCalc(_) => {
                            Some("LengthPercentageOrCalc::RelativeCalc")
                        }
                    };
                    let stop_residue = |s: &crate::property::GradientColorStop| {
                        s.position
                            .and_then(value_residue)
                            .or_else(|| s.hint.and_then(value_residue))
                    };
                    let offset_residue = |o: crate::property::CssPositionOffset| match o {
                        crate::property::CssPositionOffset::Start(l)
                        | crate::property::CssPositionOffset::End(l) => length(l),
                      crate::property::CssPositionOffset::Calc(_) => None,
                      crate::property::CssPositionOffset::Compared(_) => None,
                      crate::property::CssPositionOffset::RelativeCalc(_) => Some("CssPositionOffset::RelativeCalc"),
                    };
                    match g {
                        crate::property::Gradient::Linear(lg) => lg.stops.iter().find_map(&stop_residue),
                        crate::property::Gradient::Radial(rg) => {
                            let size_residue = match rg.size {
                                crate::property::RadialSize::Extent(_) => None,
                                crate::property::RadialSize::Circle(l) => value_residue(l),
                                crate::property::RadialSize::Ellipse(a, b) => value_residue(a).or_else(|| value_residue(b)),
                            };
                            size_residue
                                .or_else(|| offset_residue(rg.position.horizontal))
                                .or_else(|| offset_residue(rg.position.vertical))
                                .or_else(|| rg.stops.iter().find_map(stop_residue))
                        }
                        crate::property::Gradient::Conic(cg) => offset_residue(cg.position.horizontal)
                            .or_else(|| offset_residue(cg.position.vertical)),
                    }
                }
                img.iter().find_map(|img| match img {
                    crate::property::BackgroundImage::None
                    | crate::property::BackgroundImage::Url(_)
                    | crate::property::BackgroundImage::DensityUrl { .. } => None,
                    crate::property::BackgroundImage::Gradient(g) => gradient_residue(g, length),
                })
            }
            PropertyValue::MaskImage(img) => {
                fn gradient_residue(
                    g: &crate::property::Gradient,
                    length: fn(crate::property::Length) -> Option<&'static str>,
                ) -> Option<&'static str> {
                    let value_residue = |v: crate::property::LengthPercentageOrCalc| match v {
                        crate::property::LengthPercentageOrCalc::Length(l) => length(l),
                        crate::property::LengthPercentageOrCalc::Calc(_) => None,
                        crate::property::LengthPercentageOrCalc::RelativeCalc(_) => {
                            Some("LengthPercentageOrCalc::RelativeCalc")
                        }
                    };
                    let stop_residue = |s: &crate::property::GradientColorStop| {
                        s.position
                            .and_then(value_residue)
                            .or_else(|| s.hint.and_then(value_residue))
                    };
                    let offset_residue = |o: crate::property::CssPositionOffset| match o {
                        crate::property::CssPositionOffset::Start(l)
                        | crate::property::CssPositionOffset::End(l) => length(l),
                      crate::property::CssPositionOffset::Calc(_) => None,
                      crate::property::CssPositionOffset::Compared(_) => None,
                      crate::property::CssPositionOffset::RelativeCalc(_) => Some("CssPositionOffset::RelativeCalc"),
                    };
                    match g {
                        crate::property::Gradient::Linear(lg) => lg.stops.iter().find_map(&stop_residue),
                        crate::property::Gradient::Radial(rg) => {
                            let size_residue = match rg.size {
                                crate::property::RadialSize::Extent(_) => None,
                                crate::property::RadialSize::Circle(l) => value_residue(l),
                                crate::property::RadialSize::Ellipse(a, b) => value_residue(a).or_else(|| value_residue(b)),
                            };
                            size_residue
                                .or_else(|| offset_residue(rg.position.horizontal))
                                .or_else(|| offset_residue(rg.position.vertical))
                                .or_else(|| rg.stops.iter().find_map(stop_residue))
                        }
                        crate::property::Gradient::Conic(cg) => offset_residue(cg.position.horizontal)
                            .or_else(|| offset_residue(cg.position.vertical)),
                    }
                }
                img.iter().find_map(|img| match img {
                    crate::property::BackgroundImage::None
                    | crate::property::BackgroundImage::Url(_)
                    | crate::property::BackgroundImage::DensityUrl { .. } => None,
                    crate::property::BackgroundImage::Gradient(g) => gradient_residue(g, length),
                })
            }
            // `object-position` stores a `<length-percentage>` per
            // edge/offset — same shape as `background-position` above (both
            // reuse `CssPosition`).
            PropertyValue::TransformOrigin(pos, z) => {
                let offset = |o| match o {
                    CssPositionOffset::Start(l) | CssPositionOffset::End(l) => length(l),
                    CssPositionOffset::Calc(_) => None,
                    CssPositionOffset::Compared(_) => None,
                    CssPositionOffset::RelativeCalc(_) => Some("CssPositionOffset::RelativeCalc"),
                };
                offset(pos.horizontal).or_else(|| offset(pos.vertical)).or_else(|| length(*z))
            }
            PropertyValue::ObjectPosition(pos) => {
                fn offset_residue(o: CssPositionOffset) -> Option<&'static str> {
                    match o {
                        CssPositionOffset::Start(l) | CssPositionOffset::End(l) => length(l),
                        CssPositionOffset::Calc(_) => None,
                        CssPositionOffset::Compared(_) => None,
                        CssPositionOffset::RelativeCalc(_) => Some("CssPositionOffset::RelativeCalc"),
                    }
                }
                offset_residue(pos.horizontal).or_else(|| offset_residue(pos.vertical))
            }
        }
}

/// Verify that the detector catches both positions where `%` cannot remain
/// at the computed-value layer.
///
/// `page_corpus` can hold only one payload per `PropertyKey` because
/// `sample_for` maps one key to one value. Exercise these two payloads
/// directly through the detector instead. The corpus keeps its `Em` payloads,
/// so the count of raw residues is unaffected.
#[test]
fn percentage_is_specified_layer_residue_on_font_size_and_line_height() {
    assert_eq!(
        specified_layer_residue(&PropertyValue::FontSize(Length::Percent(150.0))),
        Some("font-size: <percentage>"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::LineHeight(LineHeight::Length(
            Length::Percent(150.0)
        ))),
        Some("line-height: <percentage>"),
    );
    // Contrast: `%` remains a computed value for box properties (CSS Values 4 §5.5.1 default).
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Percent(50.0)).into()
        )),
        None,
    );
}

/// `specified_layer_residue`'s grid helpers (`grid_track_breadth`/
/// `grid_inflexible_breadth`/`grid_track_size`/`grid_template_tracks`)
/// are only exercised end-to-end by
/// `page_declarations_carry_no_specified_layer_residue`, whose corpus
/// fixture (`sample_for`) uses a bare `<length>` track only — this
/// drives the detector directly with the branches that fixture never
/// reaches: bare keyword breadths, `minmax()` on both sides,
/// `fit-content()`, and top-level `none`.
#[test]
fn grid_track_residue_detector_covers_minmax_fit_content_and_top_level_none() {
    assert_eq!(
        specified_layer_residue(&PropertyValue::GridTemplateColumns(
            GridTemplateTracks::None
        )),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::GridAutoColumns(std::sync::Arc::new(vec![
            GridTrackSize::Breadth(GridTrackBreadth::MinContent),
        ]))),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::GridAutoRows(std::sync::Arc::new(vec![
            GridTrackSize::MinMax(GridInflexibleBreadth::Auto, GridTrackBreadth::MaxContent),
        ]))),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::GridAutoColumns(std::sync::Arc::new(vec![
            GridTrackSize::MinMax(
                GridInflexibleBreadth::Length(Length::Percent(10.0)),
                GridTrackBreadth::Length(Length::Px(5.0)),
            ),
        ]))),
        None,
    );
    // `minmax()`'s min side still flags residue when it does carry a
    // pre-absolutization unit — proves the detector doesn't just
    // hardcode `None` for `MinMax`.
    assert_eq!(
        specified_layer_residue(&PropertyValue::GridAutoRows(std::sync::Arc::new(vec![
            GridTrackSize::MinMax(
                GridInflexibleBreadth::Length(Length::Em(1.0)),
                GridTrackBreadth::Flex(2.0),
            ),
        ]))),
        Some("Length::Em"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::GridAutoRows(std::sync::Arc::new(vec![
            GridTrackSize::FitContent(Length::Percent(20.0)),
        ]))),
        None,
    );
    // `grid_template_tracks`'s `GridTemplateTracks::List` arm must scan
    // a top-level `repeat()`'s nested tracks too, not just bare `Size`
    // components — `GridAutoColumns`/`GridAutoRows` above never route
    // through `grid_template_tracks` at all (they carry a bare
    // `Vec<GridTrackSize>`, not a `GridTemplateTracks`).
    assert_eq!(
        specified_layer_residue(&PropertyValue::GridTemplateColumns(
            GridTemplateTracks::List(std::sync::Arc::new(GridTrackList {
                line_names: vec![vec![], vec![]],
                components: vec![GridTrackListComponent::Repeat(GridTrackRepeat {
                    count: GridRepeatCount::Count(2),
                    line_names: vec![vec![], vec![]],
                    tracks: vec![GridTrackSize::Breadth(GridTrackBreadth::Length(
                        Length::Em(1.0)
                    ))],
                })],
            }))
        )),
        Some("Length::Em"),
    );
}

/// `letter-spacing: normal` and `word-spacing: normal` are not residues
/// (CSS Text 3 §7.2/§7.1: "Computes to zero."). The worst-case
/// `LetterSpacing`/`WordSpacing` samples in `page_corpus` are always `Length`
/// variants (see `sample_for`), so the `Normal` arms of `letter_spacing` and
/// `length_or_normal` are not exercised through the corpus. Test them directly.
#[test]
fn letter_spacing_and_word_spacing_normal_is_not_specified_layer_residue() {
    assert_eq!(
        specified_layer_residue(&PropertyValue::LetterSpacing(LetterSpacingValue::Normal)),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::WordSpacing(WordSpacingValue::Normal)),
        None,
    );
    // Contrast: `Em` is a residue before absolutization.
    assert_eq!(
        specified_layer_residue(&PropertyValue::LetterSpacing(LetterSpacingValue::Length(
            Length::Em(1.0)
        ))),
        Some("Length::Em"),
    );
}

/// `flex-basis: content` and `auto` are not residues (see
/// `ComputedFlexBasis`'s doc: they remain keywords at the computed-value
/// layer). This test is a sibling of
/// `letter_spacing_and_word_spacing_normal_is_not_specified_layer_residue`:
/// `page_corpus`'s worst-case `FlexBasis` sample is always a `Length` variant
/// (see `sample_for`), so its keyword arm is not exercised through the
/// corpus. `row-gap`/`column-gap: normal` follow the same pattern as
/// letter-spacing/word-spacing's `normal` (CSS Box Alignment 3 §8.1:
/// `normal` remains a keyword and is not a residue).
#[test]
fn flex_basis_content_and_gap_normal_are_not_specified_layer_residue() {
    assert_eq!(
        specified_layer_residue(&PropertyValue::FlexBasis(FlexBasisValue::Content)),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::FlexBasis(FlexBasisValue::Auto)),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::RowGap(LengthOrNormal::Normal)),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::ColumnGap(LengthOrNormal::Normal)),
        None,
    );
    // Contrast: `Em` is a residue before absolutization.
    assert_eq!(
        specified_layer_residue(&PropertyValue::FlexBasis(FlexBasisValue::Length(
            Length::Em(1.0)
        ))),
        Some("Length::Em"),
    );
}

/// `background-size: cover` and `contain` are not residues (CSS
/// Backgrounds 3 §2.9: both are bare keywords without a
/// `<length-percentage>`). The worst-case `BackgroundSize` sample in
/// `page_corpus` is always an `Explicit` variant (see `sample_for`), so the
/// `Cover | Contain => None` arm of `specified_layer_residue` is not exercised
/// through the corpus.
#[test]
fn background_size_cover_and_contain_are_not_specified_layer_residue() {
    assert_eq!(
        specified_layer_residue(&PropertyValue::BackgroundSize(Arc::from([
            BackgroundSize::Cover
        ]))),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::BackgroundSize(Arc::from([
            BackgroundSize::Contain
        ]))),
        None,
    );
}

/// Sibling of `background_size_cover_and_contain_are_not_specified_layer_residue`
/// above, for the `background` shorthand's own `size` field —
/// `page_corpus`'s `Background` sample always uses the `Explicit`
/// variant (`sample_for`), so this `BackgroundSize::Cover`/`Contain`
/// arm of the shorthand's fall-through isn't exercised via the corpus.
/// Here directly.
#[test]
fn background_shorthand_size_cover_and_contain_are_not_specified_layer_residue() {
    fn shorthand_with_size(size: BackgroundSize) -> BackgroundShorthand {
        BackgroundShorthand {
            color_expression: None,
            color: RED,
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
                size,
                clip: VisualBox::BorderBox,
                origin: VisualBox::PaddingBox,
            }]),
        }
    }
    assert_eq!(
        specified_layer_residue(&PropertyValue::Background(Box::new(shorthand_with_size(
            BackgroundSize::Cover
        )))),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::Background(Box::new(shorthand_with_size(
            BackgroundSize::Contain
        )))),
        None,
    );
}

/// Sibling of `background_shorthand_size_cover_and_contain_are_not_specified_layer_residue`
/// above, for the `font` shorthand's own `size` field —
/// `page_corpus`'s `Font` sample always uses the `Absolute` variant
/// (`sample_for`), so this `Relative` arm of the shorthand's
/// fall-through isn't exercised via the corpus. Here directly: same
/// residue string as the `FontSizeRelative` longhand arm.
#[test]
fn font_shorthand_relative_size_is_specified_layer_residue() {
    let shorthand = FontShorthand {
        style: FontStyle::Normal,
        variant: FontVariantCaps::Normal,
        weight: FontWeightValue::Absolute(400.0),
        size: FontShorthandSize::Relative(RelativeFontSize::Larger),
        line_height: LineHeight::Normal,
        family: Arc::new(vec![crate::property::FontFamilyName::generic("serif")]),
    };
    assert_eq!(
        specified_layer_residue(&PropertyValue::Font(Box::new(shorthand))),
        Some("font-size: larger/smaller"),
    );
}

/// Sibling of `font_shorthand_relative_size_is_specified_layer_residue`
/// for the `text-decoration` family — keyword payloads (`Auto` /
/// `FromFont` thickness, `Auto` inset, `Auto`-thickness shorthand) are
/// never residue; only `<length>` is.
#[test]
fn text_decoration_keyword_payloads_are_not_specified_layer_residue() {
    assert_eq!(
        specified_layer_residue(&PropertyValue::TextDecorationThickness(
            TextDecorationThickness::Auto
        )),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::TextDecorationInset(
            TextDecorationInset::Auto
        )),
        None,
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::TextDecoration(TextDecorationShorthand {
            line: TextDecorationLine::UNDERLINE,
            style: TextDecorationStyle::Wavy,
            color: TextDecorationColor::CurrentColor,
            thickness: TextDecorationThickness::Auto,
        })),
        None,
    );
}

/// `tab-size: <number>` is not a residue (CSS Text Module Level 3 §4.2:
/// "Computed value: the specified number or absolute length"; a `<number>`
/// remains a number at the computed-value layer, without a keyword-to-length
/// collapse like `normal`). This is a sibling of
/// `flex_basis_content_and_gap_normal_are_not_specified_layer_residue` for the
/// same reason: `page_corpus`'s worst-case `TabSize` sample is always a
/// `Length` variant (see `sample_for`), so its `Number` arm is not exercised
/// through the corpus. Test it directly here.
#[test]
fn tab_size_number_is_not_specified_layer_residue() {
    assert_eq!(
        specified_layer_residue(&PropertyValue::TabSize(TabSize::Number(4.0))),
        None,
    );
    // Contrast: `Em` is a residue before absolutization.
    assert_eq!(
        specified_layer_residue(&PropertyValue::TabSize(TabSize::Length(Length::Em(1.0)))),
        Some("Length::Em"),
    );
}

/// Bare `vertical-align` keywords are not residues; they remain keywords
/// at the computed-value layer. Like
/// `flex_basis_content_and_gap_normal_are_not_specified_layer_residue`,
/// `page_corpus`'s worst-case `VerticalAlign` sample is a `Length` variant
/// (see `sample_for`), so the keyword arms of `vertical_align` are not
/// exercised through the corpus.
#[test]
fn vertical_align_keywords_are_not_specified_layer_residue() {
    for va in [
        VerticalAlign::Baseline,
        VerticalAlign::Sub,
        VerticalAlign::Super,
        VerticalAlign::Middle,
        VerticalAlign::TextTop,
        VerticalAlign::TextBottom,
        VerticalAlign::Top,
        VerticalAlign::Bottom,
    ] {
        assert_eq!(
            specified_layer_residue(&PropertyValue::VerticalAlign(va)),
            None
        );
    }
    // Contrast: `Em` is a residue before absolutization.
    assert_eq!(
        specified_layer_residue(&PropertyValue::VerticalAlign(VerticalAlign::Length(
            Length::Em(1.0)
        ))),
        Some("Length::Em"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::VerticalAlign(VerticalAlign::Calc(
            CalcLengthPercentage {
                percent: 50.0,
                px: 10.0,
            },
        ))),
        Some("CalcLengthPercentage"),
    );
}

/// Detect the additional font-relative and absolute units as
/// specified-layer residues before absolutization, like `Em`, `Rem`, and
/// `Pt`. The exhaustive match in the inner `length()` helper makes adding a
/// new variant a compile error, but compilation does not guarantee each arm
/// is reached, so exercise them individually.
#[test]
fn additional_length_units_are_specified_layer_residue() {
    // straight-line asserts (no loop + lazy custom message) so every
    // comparison is unconditionally exercised under patch coverage —
    // a `assert_eq!(.., "{l:?}")` message argument is only evaluated on
    // failure, which would leave that formatting code permanently
    // uncovered by an all-passing loop.
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Ex(1.0)).into()
        )),
        Some("Length::Ex"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Rex(1.0)).into()
        )),
        Some("Length::Rex"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Ch(1.0)).into()
        )),
        Some("Length::Ch"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Rch(1.0)).into()
        )),
        Some("Length::Rch"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Ic(1.0)).into()
        )),
        Some("Length::Ic"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Ric(1.0)).into()
        )),
        Some("Length::Ric"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Cm(1.0)).into()
        )),
        Some("Length::Cm"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Mm(1.0)).into()
        )),
        Some("Length::Mm"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Q(1.0)).into()
        )),
        Some("Length::Q"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::In(1.0)).into()
        )),
        Some("Length::In"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Pc(1.0)).into()
        )),
        Some("Length::Pc"),
    );
    // `lh` / `rlh` units.
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Lh(1.0)).into()
        )),
        Some("Length::Lh"),
    );
    assert_eq!(
        specified_layer_residue(&PropertyValue::PaddingTop(
            LengthPercentageOrCalc::Length(Length::Rlh(1.0)).into()
        )),
        Some("Length::Rlh"),
    );
}

/// Verify that `page_corpus` has no duplicate variants and that every arm
/// of `sample_for` returns a `PropertyValue` matching its own key.
///
/// This test once compared `corpus.len()` against a manually maintained
/// `PROPERTY_VALUE_VARIANTS` count. The two values were only checked against
/// each other; adding `PropertyValue::Orphan` proved that the check could miss
/// a new variant left out of the corpus if both counts stayed equal. A later
/// rework removed `PROPERTY_VALUE_VARIANTS` and made `page_corpus` depend on
/// `sample_for`. The old check then became a **tautology**: the definition
/// already implies `corpus.len() == ALL_PROPERTY_KEYS.len() +
/// key_sharing_extras().len()`. It was removed.
///
/// The section comment before `page_corpus` explains why this test does not
/// guarantee corpus completeness. It checks only two **internal invariants**:
///
/// - No duplicate discriminants. `std::mem::discriminant` compares variants
///   without imposing trait bounds on their payloads. `PropertyValue::key()`
///   no longer works here: `FontSizeRelative` and `FontSize` deliberately
///   share `PropertyKey::FontSize`, so the key mapping is not injective.
/// - `sample_for(key).key() == key`: an arm must return a value for its own
///   key. This catches copy/paste mistakes. The `property_key_samples!` macro
///   does not enforce this invariant: it expands the lhs/rhs token sequences
///   without checking whether the rhs constructs a variant matching the lhs
///   `PropertyKey`.
#[test]
fn page_corpus_has_no_duplicate_or_mismatched_samples() {
    let corpus = page_corpus();
    let discriminants: std::collections::HashSet<std::mem::Discriminant<PropertyValue>> =
        corpus.iter().map(std::mem::discriminant).collect();
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        discriminants.len(),
        corpus.len(),
        "page_corpus に同じ variant が 2 度現れている (discriminant が重複)",
    );
    for key in ALL_PROPERTY_KEYS.iter().copied() {
        // cov:ignore: panic-message literal only executed on assertion
        // failure, which doesn't happen while this test passes.
        assert_eq!(
            sample_for(key).key(),
            key,
            "sample_for({key:?}) が別の PropertyKey の value を返している",
        );
    }
}

/// `font-size` and its relative form intentionally share one property key.
#[test]
fn page_corpus_font_size_and_font_size_relative_share_one_key() {
    let corpus = page_corpus();
    let font_size_key_count = corpus
        .iter()
        .filter(|v| v.key() == PropertyKey::FontSize)
        .count();
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        font_size_key_count, 4,
        "FontSize, FontSizeRelative, FontSizeKeyword and FontSizeCalc should share \
         PropertyKey::FontSize",
    );
}

/// Confirm that every corpus value is classified consistently by page
/// context resolution. Raw values are wrapped in the test-only inherited
/// context used by this phase.
#[test]
fn phase_3_variant_classification_matches_the_documented_counts() {
    let font_size = ComputedLength(20.0);
    let ctx = ResolveContext::new(ComputedLength(16.0));
    // Keep border-*-width at `Solid`; otherwise the style gate collapses it
    // to `0px`, making gate effects indistinguishable from absolutization.
    let styles = Sides::all(BorderStyle::Solid);
    // Both axes `hidden` — "neither visible nor
    // clip", so it always triggers the CSS Overflow 3 §3.1 coupling for
    // whichever axis the corpus sample under test is (mirrors `Solid`
    // above: chosen so "changed" is due to the coupling, not a
    // coincidence of the fixture).
    let overflow_pair = OverflowXY::both(OverflowValue::Hidden);

    let unchanged = page_corpus()
        .into_iter()
        .filter(|value| {
            absolutize_in_page_context(
                ResolvedAgainstInherited::for_test(value.clone()),
                font_size,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::Solid),
                overflow_pair,
            ) == *value
        })
        .count();
    assert_eq!(
        unchanged, PHASE_3_PASS_THROUGH_VARIANTS,
        "phase 3 の pass-through arm が覆う variant 数が doc とずれた",
    );
}

/// **Central assertion of this section**: after phase 2 → phase 3, no
/// specified-layer residue remains in values reaching `declarations`.
///
/// This is the contract that `PageCascadeResult::declarations` documents for
/// consumers: "These are computed values, with no documented exception".
/// Before this change, `text-align: match-parent` was the sole exception
/// (former test name:
/// `page_declarations_carry_exactly_one_specified_layer_residue`). This
/// change resolved it, so the expected value became an empty `vec![]`. A
/// reintroduced exception will fail here and require a doc update.
#[test]
fn page_declarations_carry_no_specified_layer_residue() {
    let root = root_with_font_size(16.0);
    let font_size = ComputedLength(20.0);
    let ctx = ResolveContext::new(root.font_size);
    let styles = Sides::all(BorderStyle::Solid);
    let overflow_pair = OverflowXY::both(OverflowValue::Hidden);

    let residues: Vec<(PropertyKey, &'static str)> = page_corpus()
        .into_iter()
        // The all-properties marker is consumed by layer winner selection;
        // it has no isolated value to resolve without the candidate list.
        .filter(|v| !matches!(v, PropertyValue::All(_)))
        .map(|v| resolve_against_inherited(v, &root, &ctx))
        .map(|v| {
            absolutize_in_page_context(
                v,
                font_size,
                None,
                &ctx,
                PageStyleGates::new(styles, BorderStyle::Solid, OutlineStyle::Solid),
                overflow_pair,
            )
        })
        .filter_map(|v| specified_layer_residue(&v).map(|r| (v.key(), r)))
        .collect();

    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(residues, vec![]);
}

/// A mixed-unit `calc()` needs the containing block, so page-context
/// resolution leaves it for used-value layout.
#[test]
fn page_width_calc_stays_a_residue_until_used_value_layout() {
    let root = root_with_font_size(16.0);
    let ctx = ResolveContext::new(root.font_size);
    let value = PropertyValue::Width(LengthOrAuto::Calc(crate::property::CalcLengthPercentage {
        percent: 5.0,
        px: 10.0,
    }));
    let resolved = absolutize_in_page_context(
        resolve_against_inherited(value, &root, &ctx),
        ComputedLength(20.0),
        None,
        &ctx,
        PageStyleGates::new(
            Sides::all(BorderStyle::Solid),
            BorderStyle::Solid,
            OutlineStyle::Solid,
        ),
        OverflowXY::both(OverflowValue::Hidden),
    );
    assert_eq!(specified_layer_residue(&resolved), Some("calc()"));
}

/// Check the same rule against **`cascade_page`'s actual output**.
///
/// The preceding test composes phase 2 ∘ phase 3 directly; it would not
/// fail if `cascade_page` stopped invoking phase 3. The contract belongs to
/// `PageCascadeResult::declarations`, the return value of `cascade_page`, so
/// check that entry point separately. A later change made the composition
/// order (`resolve_against_inherited` → `absolutize_in_page_context`) mandatory
/// through the `ResolvedAgainstInherited` type. But types cannot enumerate
/// new entry points that bypass both functions (that change narrowed the
/// gap without closing it), so pin at least the integration of the existing
/// `cascade_page` path.
#[test]
fn cascade_page_output_carries_no_specified_layer_residue() {
    let root = root_with_font_size(16.0);
    let result = page(
        "@page { font-size: 2em; font-weight: bolder; line-height: 1.5em; \
             padding: 2em; margin: 3rem; border: 12pt solid red; \
             width: 4em; height: 5em; text-align: match-parent; direction: rtl }",
        &root,
    );
    // Vacuity guard: the stylesheet must not be silently dropped.
    //
    // Require an exact count. With `>= N`, a parsing regression could drop
    // all 12 longhands expanded from the `border` shorthand yet leave enough
    // others to pass the threshold. Dropped values also contribute zero
    // residues, so the residue check would miss them.
    //
    // 32 = seven from font-size / font-weight / line-height / text-align /
    // width / height / direction + four padding + four margin + 17 expanded
    // from the `border` shorthand (four sides × width / style / color, plus
    // the five border-image longhands it resets). If
    // `@page` shorthand expansion changes, this check fails first, indicating
    // that the corpus stylesheet was not parsed/expanded as expected.
    //
    // Put this diagnostic in the comment, not in a custom message:
    // `assert_eq!` evaluates its custom message only on failure. That cold
    // path is reported as uncovered while the test passes.
    assert_eq!(result.declarations().len(), 32);

    // Sort `declarations` for comparison: HashMap iteration order is random.
    let mut residues: Vec<String> = result
        .declarations()
        .values()
        .filter_map(|v| specified_layer_residue(v).map(|r| format!("{:?}: {r}", v.key())))
        .collect();
    residues.sort();
    // Before this change, one `TextAlign: text-align: match-parent` residue
    // remained here (contradicting the "no residue" test name). Now the
    // result is empty as the name promises.
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        residues,
        Vec::<String>::new(),
        "cascade_page の出力に specified 層残滓が居る",
    );
}

/// Negative control: verify that
/// `page_declarations_carry_no_specified_layer_residue` and
/// `cascade_page_output_carries_no_specified_layer_residue` are not vacuous.
/// The detector must fire on **raw** values that have not passed through
/// phase 2 / phase 3, including `text-align: match-parent`. The raw corpus
/// still needs resolution after this change, so this control remains valid.
#[test]
fn specified_layer_residue_detector_is_not_vacuous() {
    let raw = page_corpus()
        .iter()
        .filter(|v| specified_layer_residue(v).is_some())
        .count();
    assert_eq!(
        raw,
        raw_corpus_residue_variants(),
        "corpus の worst-case payload が specified 層残滓として検出されない \
             — 検出器か corpus のどちらかが骨抜きになっている",
    );
}

/// Phase 3 must leave every computed-equivalent value untouched — the
/// pass-through arm covers `PHASE_3_PASS_THROUGH_VARIANTS` of
/// `page_corpus`'s entries (the rest are transformed) and a wrong
/// classification there would corrupt a value rather than merely leave it
/// unresolved. That count is only a stand-in for "of the `PropertyValue`
/// variants" while `page_corpus` stays complete — completeness is no
/// longer independently checked (see the section comment above
/// `page_corpus`). The counts
/// themselves are pinned by
/// `phase_3_variant_classification_matches_the_documented_counts`; this
/// test drives the same rule end-to-end through `cascade_page`.
#[test]
fn cascade_page_computed_equivalent_values_pass_phase_3_unchanged() {
    let root = root_with_weight(700.0);
    let result = page(
        "@page { color: red; font-weight: bolder; display: block; \
             box-sizing: border-box; border-top-color: red; text-align: center; \
             direction: rtl; font-style: italic; text-transform: uppercase; \
             word-break: break-all; overflow-wrap: anywhere; white-space: pre }",
        &root,
    );
    assert_eq!(color_of(&result), Some(RED));
    assert_eq!(
        result.declarations().get(&PropertyKey::FontWeight),
        Some(&PropertyValue::FontWeight(FontWeightValue::Absolute(900.0))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BoxSizing),
        Some(&PropertyValue::BoxSizing(
            crate::property::BoxSizing::BorderBox
        )),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::TextAlign),
        Some(&PropertyValue::TextAlign(TextAlign::Center)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::Direction),
        Some(&PropertyValue::Direction(Direction::Rtl)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::FontStyle),
        Some(&PropertyValue::FontStyle(FontStyle::Italic)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::TextTransform),
        Some(&PropertyValue::TextTransform(TextTransform::Uppercase)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::WordBreak),
        Some(&PropertyValue::WordBreak(WordBreak::BreakAll)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::OverflowWrap),
        Some(&PropertyValue::OverflowWrap(OverflowWrap::Anywhere)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::WhiteSpace),
        Some(&PropertyValue::WhiteSpace(WhiteSpace::Pre)),
    );
}

/// `@page { text-align: match-parent }` now resolves against the root
/// element's computed `text-align` + `direction` —
/// this used to be the crate's one documented specified-layer exception
/// (`cascade_page_text_align_match_parent_passes_through_as_specified_value`,
/// asserting `TextAlign::MatchParent` survived unresolved). CSS Text 3
/// §6.1 `#valdef-text-align-match-parent` verbatim: "an inherited value
/// of start or end is interpreted against the parent's direction value".
#[test]
fn cascade_page_text_align_match_parent_resolves_against_root_direction() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { text-align: match-parent }", Origin::Author);

    // Default root (`ComputedValues::initial()`): text-align = start,
    // direction = ltr → left.
    let ltr_root = root_with_weight(700.0);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&ltr_root),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::TextAlign),
        Some(&PropertyValue::TextAlign(TextAlign::Left)),
    );

    // Root with `direction: rtl` (text-align still start) → right.
    let rtl_root = ComputedValues {
        direction: Direction::Rtl,
        ..ComputedValues::initial()
    };
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&rtl_root),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::TextAlign),
        Some(&PropertyValue::TextAlign(TextAlign::Right)),
    );
}

/// The trap the doc warns about: unlike the element path's root element
/// (CSS Text 3 §6.1's "computes to start"), the page context's
/// `PageInheritance::LegacyInitialValues` L3 legacy exception is **not**
/// a "no parent" case — it substitutes `ComputedValues::initial()` as an
/// ordinary inheritance parent (text-align = start, direction = ltr) and
/// goes through the same parent-direction table, landing on `left` rather
/// than being short-circuited to `start`.
#[test]
fn cascade_page_text_align_match_parent_legacy_initial_values_not_start_shortcut() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { text-align: match-parent }", Origin::Author);
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert_eq!(
        result.declarations().get(&PropertyKey::TextAlign),
        Some(&PropertyValue::TextAlign(TextAlign::Left)),
        "the L3 legacy-exception initial-values parent must still go through the parent-direction table, not the root-element \"computes to start\" shortcut"
    );
}

/// Page-path analogue of `cascade::tests::
/// text_align_match_parent_uses_parent_direction_not_own_direction_winner`
/// (that test's doc calls itself "the end-to-end check for the whole
/// `direction` + `text-align: match-parent` design" — this is the same
/// check for the *second, independent* resolution site,
/// `resolve_against_inherited`'s `TextAlign` arm, which the element-path
/// test cannot exercise).
///
/// `@page` here declares its own (conflicting) `direction: rtl` on the
/// page context itself. Per CSS Text 3 §6.1
/// `#valdef-text-align-match-parent` ("interpreted against **the
/// parent's** direction value"), resolution must use the *root element's*
/// `ltr`, not the page context's own `rtl`. Without this test, a
/// regression that made `resolve_against_inherited` read the page
/// context's own `direction` winner instead of `inherited.direction`
/// would flip `Left` → `Right` here while every other test in this
/// module — including the residue-count pins — stayed green (none of
/// them cross own-direction with match-parent on the page path).
#[test]
fn cascade_page_text_align_match_parent_ignores_page_context_own_direction() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { direction: rtl; text-align: match-parent }",
        Origin::Author,
    );
    // Root: text-align = start, direction = ltr (defaults).
    let root = ComputedValues::initial();
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::TextAlign),
        Some(&PropertyValue::TextAlign(TextAlign::Left)),
    );
    // The page context's own `direction: rtl` winner is unaffected — it
    // is a separate property, unrelated to the match-parent resolution.
    assert_eq!(
        result.declarations().get(&PropertyKey::Direction),
        Some(&PropertyValue::Direction(Direction::Rtl)),
    );
}

#[test]
fn cascade_page_text_align_match_parent_copies_non_start_end_root_value() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { text-align: match-parent }", Origin::Author);
    let root = ComputedValues {
        text_align: TextAlign::Center,
        ..ComputedValues::initial()
    };
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::TextAlign),
        Some(&PropertyValue::TextAlign(TextAlign::Center)),
    );
}

#[test]
fn cascade_page_query_default_matches_only_default_rule() {
    // Default `PageContextQuery::default()` = unnamed + all pseudos false.
    // Named / pseudo rules must not match; only `@page { … }` applies.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: green } \
             @page :first { color: red } \
             @page cover { color: blue }",
        Origin::Author,
    );
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(GREEN));
}

#[test]
fn cascade_page_result_default_is_empty() {
    // `PageCascadeResult::default()` is the empty result (no rules
    // matched) — used by consumers that need a placeholder.
    let r = PageCascadeResult::default();
    assert!(r.declarations().is_empty());
}

#[test]
fn cascade_page_result_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<PageCascadeResult>();
}

// Post-parse shorthand injection into `@page` exercises the same CSS
// shorthand expansion and cascade ordering rules as parsed declarations.
// CSS Cascading Level 4 §3 and §6.1 require expansion into longhands and
// ordering by origin, importance, specificity, and appearance.

/// Build a page cascade after replacing one parsed declaration value.
fn page_with_post_parse_injection(
    css: &str,
    idx: usize,
    injected: PropertyValue,
) -> PageCascadeResult {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(css, Origin::Author);
    tree.page_rules[0].declarations[idx].value = injected;
    cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    )
}

/// Return distinct values for the four margin sides.
fn distinct_page_margin_sides() -> Sides<LengthOrAuto> {
    Sides {
        top: LengthOrAuto::Length(Length::Px(1.0)),
        right: LengthOrAuto::Length(Length::Px(2.0)),
        bottom: LengthOrAuto::Length(Length::Px(3.0)),
        left: LengthOrAuto::Length(Length::Px(4.0)),
    }
}

/// Return the pixel value for a margin longhand.
fn margin_px(result: &PageCascadeResult, key: PropertyKey) -> Option<f32> {
    match result.declarations().get(&key) {
        Some(
            PropertyValue::MarginTop(LengthOrAuto::Length(Length::Px(v)))
            | PropertyValue::MarginRight(LengthOrAuto::Length(Length::Px(v)))
            | PropertyValue::MarginBottom(LengthOrAuto::Length(Length::Px(v)))
            | PropertyValue::MarginLeft(LengthOrAuto::Length(Length::Px(v))),
        ) => Some(*v),
        _ => None,
    }
}

/// Return the pixel value for a padding longhand.
fn padding_px(result: &PageCascadeResult, key: PropertyKey) -> Option<f32> {
    match result.declarations().get(&key) {
        Some(
            PropertyValue::PaddingTop(PaddingValue::Linear(LengthPercentageOrCalc::Length(
                Length::Px(v),
            )))
            | PropertyValue::PaddingRight(PaddingValue::Linear(LengthPercentageOrCalc::Length(
                Length::Px(v),
            )))
            | PropertyValue::PaddingBottom(PaddingValue::Linear(LengthPercentageOrCalc::Length(
                Length::Px(v),
            )))
            | PropertyValue::PaddingLeft(PaddingValue::Linear(LengthPercentageOrCalc::Length(
                Length::Px(v),
            ))),
        ) => Some(*v),
        _ => None,
    }
}

#[test]
fn post_parse_page_margin_shorthand_before_longhand_lets_longhand_win() {
    let result = page_with_post_parse_injection(
        "@page { margin-left: 99px; margin-top: 10px }",
        0,
        PropertyValue::Margin(Box::new(distinct_page_margin_sides())),
    );
    assert_eq!(
        margin_px(&result, PropertyKey::MarginTop),
        Some(10.0),
        "後方 longhand が order of appearance で勝つこと (§6.1)"
    );
    assert_eq!(margin_px(&result, PropertyKey::MarginRight), Some(2.0));
    assert_eq!(margin_px(&result, PropertyKey::MarginBottom), Some(3.0));
    assert_eq!(margin_px(&result, PropertyKey::MarginLeft), Some(4.0));
    assert!(
        !result.declarations().contains_key(&PropertyKey::Margin),
        "shorthand key が独立 slot に park してはならない (silent drop の直接 pin)"
    );
}

#[test]
fn post_parse_page_margin_shorthand_after_longhand_lets_shorthand_win() {
    let result = page_with_post_parse_injection(
        "@page { margin-top: 10px; margin-left: 99px }",
        1,
        PropertyValue::Margin(Box::new(distinct_page_margin_sides())),
    );
    assert_eq!(margin_px(&result, PropertyKey::MarginTop), Some(1.0));
    assert_eq!(margin_px(&result, PropertyKey::MarginRight), Some(2.0));
    assert_eq!(margin_px(&result, PropertyKey::MarginBottom), Some(3.0));
    assert_eq!(margin_px(&result, PropertyKey::MarginLeft), Some(4.0));
    assert!(!result.declarations().contains_key(&PropertyKey::Margin));
}

#[test]
fn post_parse_page_padding_shorthand_before_longhand_lets_longhand_win() {
    let result = page_with_post_parse_injection(
        "@page { padding-left: 99px; padding-top: 10px }",
        0,
        PropertyValue::Padding(Box::new(Sides {
            top: LengthPercentageOrCalc::Length(Length::Px(1.0)).into(),
            right: LengthPercentageOrCalc::Length(Length::Px(2.0)).into(),
            bottom: LengthPercentageOrCalc::Length(Length::Px(3.0)).into(),
            left: LengthPercentageOrCalc::Length(Length::Px(4.0)).into(),
        })),
    );
    assert_eq!(padding_px(&result, PropertyKey::PaddingTop), Some(10.0));
    assert_eq!(padding_px(&result, PropertyKey::PaddingRight), Some(2.0));
    assert_eq!(padding_px(&result, PropertyKey::PaddingBottom), Some(3.0));
    assert_eq!(padding_px(&result, PropertyKey::PaddingLeft), Some(4.0));
    assert!(!result.declarations().contains_key(&PropertyKey::Padding));
}

#[test]
fn post_parse_page_border_shorthand_before_longhand_lets_longhand_win() {
    let result = page_with_post_parse_injection(
        "@page { border-left-width: 99px; border-top-width: 10px }",
        0,
        PropertyValue::Border(Sides {
            top: Border {
                width: Length::Px(1.0),
                style: BorderStyle::Solid,
                color: BorderColor::Resolved(RED),
            },
            right: Border {
                width: Length::Px(2.0),
                style: BorderStyle::Dashed,
                color: BorderColor::Resolved(BLUE),
            },
            bottom: Border {
                width: Length::Px(3.0),
                style: BorderStyle::Dotted,
                color: BorderColor::CurrentColor,
            },
            left: Border {
                width: Length::Px(4.0),
                style: BorderStyle::Double,
                color: BorderColor::Resolved(RED),
            },
        }),
    );
    // Only top.width is overridden by the later longhand.
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderTopWidth),
        Some(&PropertyValue::BorderTopWidth(Length::Px(10.0))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderRightWidth),
        Some(&PropertyValue::BorderRightWidth(Length::Px(2.0))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderBottomWidth),
        Some(&PropertyValue::BorderBottomWidth(Length::Px(3.0))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderLeftWidth),
        Some(&PropertyValue::BorderLeftWidth(Length::Px(4.0))),
    );
    // Each side retains style and color from the shorthand.
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderTopStyle),
        Some(&PropertyValue::BorderTopStyle(BorderStyle::Solid)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderRightStyle),
        Some(&PropertyValue::BorderRightStyle(BorderStyle::Dashed)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderBottomStyle),
        Some(&PropertyValue::BorderBottomStyle(BorderStyle::Dotted)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderLeftStyle),
        Some(&PropertyValue::BorderLeftStyle(BorderStyle::Double)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderTopColor),
        Some(&PropertyValue::BorderTopColor(BorderColor::Resolved(RED))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderRightColor),
        Some(&PropertyValue::BorderRightColor(BorderColor::Resolved(
            BLUE
        ))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderBottomColor),
        Some(&PropertyValue::BorderBottomColor(BorderColor::CurrentColor)),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderLeftColor),
        Some(&PropertyValue::BorderLeftColor(BorderColor::Resolved(RED))),
    );
    assert!(!result.declarations().contains_key(&PropertyKey::Border));
}

#[test]
fn post_parse_page_shorthand_injection_propagates_important() {
    let result = page_with_post_parse_injection(
        "@page { margin-left: 99px !important; margin-top: 10px }",
        0,
        PropertyValue::Margin(Box::new(distinct_page_margin_sides())),
    );
    assert_eq!(
        margin_px(&result, PropertyKey::MarginTop),
        Some(1.0),
        "important shorthand 由来の MarginTop が normal longhand に勝つこと"
    );
    assert_eq!(margin_px(&result, PropertyKey::MarginRight), Some(2.0));
    assert_eq!(margin_px(&result, PropertyKey::MarginBottom), Some(3.0));
    assert_eq!(margin_px(&result, PropertyKey::MarginLeft), Some(4.0));
    assert!(!result.declarations().contains_key(&PropertyKey::Margin));
}

#[test]
fn post_parse_page_important_longhand_survives_later_normal_shorthand() {
    let result = page_with_post_parse_injection(
        "@page { margin-top: 10px !important; margin-left: 99px }",
        1,
        PropertyValue::Margin(Box::new(distinct_page_margin_sides())),
    );
    assert_eq!(
        margin_px(&result, PropertyKey::MarginTop),
        Some(10.0),
        "important longhand が後方の normal shorthand 由来 longhand に勝つこと \
             (§6.1 Origin and Importance)"
    );
    assert_eq!(margin_px(&result, PropertyKey::MarginRight), Some(2.0));
    assert_eq!(margin_px(&result, PropertyKey::MarginBottom), Some(3.0));
    assert_eq!(margin_px(&result, PropertyKey::MarginLeft), Some(4.0));
    assert!(!result.declarations().contains_key(&PropertyKey::Margin));
}

#[test]
fn cascade_page_deterministic_across_10_runs() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { color: red } \
             @page :first { color: blue } \
             @page cover:first { color: green }",
        Origin::Author,
    );
    let query = PageContextQuery {
        page_name: Some(Atom::from("cover")),
        is_first: true,
        ..Default::default()
    };
    let baseline = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
    for _ in 0..9 {
        let run = cascade_page(&tree, &query, PageInheritance::LegacyInitialValues);
        assert_eq!(
            run.declarations().get(&PropertyKey::Color),
            baseline.declarations().get(&PropertyKey::Color),
        );
    }
}

#[test]
fn absolutize_in_page_context_resolves_single_axis_translate() {
    let transform = PropertyValue::Transform(Arc::new(vec![
        TransformFunction::TranslateX(LengthPercentageOrCalc::Length(Length::Em(2.0))),
        TransformFunction::TranslateY(LengthPercentageOrCalc::Length(Length::Percent(50.0))),
    ]));
    assert_eq!(
        absolutize_in_page_context(
            ResolvedAgainstInherited::for_test(transform),
            ComputedLength(10.0),
            None,
            &ResolveContext::new(ComputedLength(16.0)),
            PageStyleGates::new(
                Sides::all(BorderStyle::None),
                BorderStyle::Solid,
                OutlineStyle::None,
            ),
            OverflowXY::both(OverflowValue::Visible),
        ),
        PropertyValue::Transform(Arc::new(vec![
            TransformFunction::TranslateX(LengthPercentageOrCalc::Length(Length::Px(20.0))),
            TransformFunction::TranslateY(LengthPercentageOrCalc::Length(Length::Percent(50.0))),
        ])),
    );
}

#[test]
fn hyphenate_limit_chars_passes_through_page_value_resolution() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page { hyphenate-limit-chars: auto 2 auto; }",
        Origin::Author,
    );
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::HyphenateLimitChars),
        Some(&PropertyValue::HyphenateLimitChars(HyphenateLimitChars {
            total: HyphenateLimitCharsValue::Auto,
            before: HyphenateLimitCharsValue::Integer(2),
            after: HyphenateLimitCharsValue::Auto,
        }))
    );
}

#[test]
fn paper_dimension_guarded_page_size_is_ignored() {
    // CSS Paged Media 3 ignores size descriptors guarded by paper dimensions.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@media print and (min-width:261px){@page{size:300px 200px}}",
        Origin::Author,
    );
    let matching = MediaContext::with_viewport(crate::media::MediaType::Print, 261, 160);
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &matching,
    );
    assert_eq!(result.size(), None);
    let non_matching = MediaContext::with_viewport(crate::media::MediaType::Print, 260, 160);
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &non_matching,
    );
    assert_eq!(result.size(), None);
}

#[test]
fn media_guarded_page_background_applies_only_when_media_matches() {
    // Ordinary page declarations retain the normal media gate.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@media print and (min-width:261px){@page{background-color:red}}",
        Origin::Author,
    );
    let matching = MediaContext::with_viewport(crate::media::MediaType::Print, 261, 160);
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &matching,
    );
    assert!(
        result
            .declarations()
            .contains_key(&PropertyKey::BackgroundColor)
    );
    let non_matching = MediaContext::with_viewport(crate::media::MediaType::Print, 260, 160);
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &non_matching,
    );
    assert!(
        !result
            .declarations()
            .contains_key(&PropertyKey::BackgroundColor)
    );
}

#[test]
fn media_guarded_page_screen_condition_does_not_apply_in_print() {
    // Screen-only page rules stay inactive in a print context.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@media screen{@page{size:300px 200px}}", Origin::Author);
    let print = MediaContext::print();
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &print,
    );
    assert_eq!(result.size(), None);
}

#[test]
fn media_guarded_page_nested_media_conditions_intersect() {
    // Nested media queries intersect, same as style rules.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@media print{@media (min-width:261px){@page{size:300px 200px}}}",
        Origin::Author,
    );
    let matching = MediaContext::with_viewport(crate::media::MediaType::Print, 261, 160);
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &matching,
    );
    assert_eq!(result.size(), None);
    let non_matching = MediaContext::with_viewport(crate::media::MediaType::Print, 260, 160);
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &non_matching,
    );
    assert_eq!(result.size(), None);
}

#[test]
fn media_guarded_page_invalid_prelude_is_dropped() {
    // Invalid page preludes inside media are silently dropped.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@media print{@page : left{size:300px 200px}@page{size:100px 50px}}",
        Origin::Author,
    );
    let context = MediaContext::print();
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &context,
    );
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(100.0),
            height: Length::Px(50.0),
        })
    );
}

#[test]
fn media_guarded_page_source_order_respects_document_order() {
    // Media-guarded pages share source order with top-level pages.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page{size:100px 50px}@media print{@page{size:200px 100px}}",
        Origin::Author,
    );
    let context = MediaContext::print();
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &context,
    );
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(200.0),
            height: Length::Px(100.0),
        })
    );
    // An empty contradictory media drops its page, leaving the top-level winner.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@page{size:100px 50px}@media (min-width:500px) and (max-width:100px){@page{size:200px 100px}}",
        Origin::Author,
    );
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &context,
    );
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(100.0),
            height: Length::Px(50.0),
        })
    );
}

#[test]
fn media_guarded_page_statement_without_block_is_dropped() {
    // A statement page without a block carries no declarations.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@media print{@page;@page{size:100px 50px}}", Origin::Author);
    let context = MediaContext::print();
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &context,
    );
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(100.0),
            height: Length::Px(50.0),
        })
    );
}

#[test]
fn media_guarded_page_unsupported_media_drops_page() {
    // Unsupported media conditions drop the whole block including pages.
    let mut tree = RuleTree::empty();
    tree.add_stylesheet(
        "@media screen and (color){@page{size:300px 200px}}@page{size:100px 50px}",
        Origin::Author,
    );
    let context = MediaContext::print();
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &context,
    );
    assert_eq!(
        result.size(),
        Some(PageSize::Lengths {
            width: Length::Px(100.0),
            height: Length::Px(50.0),
        })
    );
}

/// Page boxes are horizontal, so `inline-size` / `block-size` land on the
/// `width` / `height` slots and compete with them in declaration order.
#[test]
fn cascade_page_logical_sizes_fold_into_physical_sizes() {
    let root = ComputedValues::initial();
    let result = page(
        "@page { width: 10px; inline-size: 400px; block-size: 300px; height: 20px }",
        &root,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::Length(Length::Px(
            400.0
        )))),
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::Height),
        Some(&PropertyValue::Height(LengthOrAuto::Length(Length::Px(
            20.0
        )))),
    );
    assert!(!result.declarations().contains_key(&PropertyKey::InlineSize));
}

/// A `var()` logical size is folded onto the physical slot as well.
#[test]
fn cascade_page_var_logical_size_folds_into_width() {
    let root = ComputedValues::initial();
    let result = page("@page { --w: 400px; inline-size: var(--w) }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::Length(Length::Px(
            400.0
        )))),
    );
}

/// `min-content` survives page-context absolutization.
#[test]
fn cascade_page_min_content_width_is_kept() {
    let root = ComputedValues::initial();
    let result = page("@page { width: min-content }", &root);
    assert_eq!(
        result.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::MinContent)),
    );
}

/// `max-content` and `fit-content` survive page-context absolutization.
#[test]
fn cascade_page_max_and_fit_content_widths_are_kept() {
    let root = ComputedValues::initial();
    let max = page("@page { width: max-content }", &root);
    assert_eq!(
        max.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::MaxContent)),
    );
    let fit = page("@page { width: fit-content }", &root);
    assert_eq!(
        fit.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::FitContent)),
    );
}

/// `stretch` survives page-context absolutization.
#[test]
fn cascade_page_stretch_width_is_kept() {
    let root = ComputedValues::initial();
    let stretch = page("@page { width: stretch }", &root);
    assert_eq!(
        stretch.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::Stretch)),
    );
}

#[test]
fn cascade_page_fit_content_function_width_absolutizes_its_limit() {
    let root = root_with_font_size(20.0);
    let fit = page("@page { width: fit-content(2em) }", &root);
    assert_eq!(
        fit.declarations().get(&PropertyKey::Width),
        Some(&PropertyValue::Width(LengthOrAuto::FitContentOf(
            LengthPercentageOrCalc::Length(Length::Px(40.0))
        ))),
    );
}

#[test]
fn page_mixed_calc_radius_size_and_position_keep_their_percentage() {
    let calc = |percent, px| CalcLengthPercentage { percent, px };
    let result = page(
        "@page { border-radius: calc(50% - 1em) 10px; border-top-left-radius: calc(25% + 1em) 5px; \
         background-size: calc(50% - 1em) auto; background-position: right calc(10% + 1em) top }",
        &root_with_font_size(20.0),
    );
    let declarations = result.declarations();
    let Some(PropertyValue::BorderRadius(radius)) = declarations.get(&PropertyKey::BorderRadius)
    else {
        panic!("effective radius")
    };
    assert_eq!(
        radius.top_left,
        crate::property::CornerRadius::new(
            LengthPercentageOrCalc::Calc(calc(25.0, 20.0)),
            LengthPercentageOrCalc::Length(Length::Px(5.0)),
        )
    );
    assert_eq!(
        radius.bottom_right,
        crate::property::CornerRadius::circular(LengthPercentageOrCalc::Calc(calc(50.0, -20.0)))
    );
    assert_eq!(
        radius.top_right,
        crate::property::CornerRadius::circular(LengthPercentageOrCalc::Length(Length::Px(10.0)))
    );
    let Some(PropertyValue::BackgroundSize(sizes)) = declarations.get(&PropertyKey::BackgroundSize)
    else {
        panic!("background-size")
    };
    assert_eq!(
        sizes[0],
        BackgroundSize::Explicit {
            width: LengthOrAuto::Calc(calc(50.0, -20.0)),
            height: LengthOrAuto::Auto,
        }
    );
    let Some(PropertyValue::BackgroundPositionX(offsets)) =
        declarations.get(&PropertyKey::BackgroundPositionX)
    else {
        panic!("background-position-x")
    };
    assert_eq!(offsets[0], CssPositionOffset::Calc(calc(90.0, -20.0)));
}

#[test]
fn page_elliptical_radius_settles_shorthand_and_longhand_precedence() {
    for (declarations, expected) in [
        (
            "border-radius:30px / 15px;border-top-left-radius:5px 10px",
            [5.0, 10.0],
        ),
        (
            "border-top-left-radius:5px 10px;border-radius:30px / 15px",
            [30.0, 15.0],
        ),
        (
            "border-top-left-radius:5px 10px!important;border-radius:30px / 15px",
            [5.0, 10.0],
        ),
        (
            "border-radius:30px / 15px!important;border-top-left-radius:5px 10px",
            [30.0, 15.0],
        ),
        (
            "--r:30px / 15px;border-radius:var(--r);border-top-left-radius:5px 10px",
            [5.0, 10.0],
        ),
        (
            "border-radius:30px / 15px;border-top-left-radius:var(--missing)",
            [0.0, 0.0],
        ),
        (
            "border-top-left-radius:5px 10px;border-radius:var(--missing)",
            [0.0, 0.0],
        ),
    ] {
        let result = page(
            &format!("@page {{{declarations}}}"),
            &root_with_font_size(20.0),
        );
        let Some(PropertyValue::BorderRadius(radius)) =
            result.declarations().get(&PropertyKey::BorderRadius)
        else {
            panic!("missing effective radius")
        };
        assert_eq!(
            radius.top_left,
            crate::property::CornerRadius::new(Length::Px(expected[0]), Length::Px(expected[1]))
                .map(crate::property::LengthPercentageOrCalc::from),
            "{declarations}"
        );
        if let Some(PropertyValue::BorderRadiusTopLeft(corner)) =
            result.declarations().get(&PropertyKey::BorderRadiusTopLeft)
        {
            assert_eq!(
                *corner, radius.top_left,
                "longhand map agrees with effective shorthand"
            );
        }
    }
}

#[test]
fn page_elliptical_radius_longhands_work_independently_on_all_corners() {
    let result = page(
        "@page {border-top-left-radius:1em 2%;border-top-right-radius:3% 4em;border-bottom-right-radius:5em 6%;border-bottom-left-radius:7% 8em}",
        &root_with_font_size(20.0),
    );
    let Some(PropertyValue::BorderRadius(radius)) =
        result.declarations().get(&PropertyKey::BorderRadius)
    else {
        panic!("effective radius")
    };
    let corners = [
        radius.top_left,
        radius.top_right,
        radius.bottom_right,
        radius.bottom_left,
    ];
    let expected = [
        (Length::Px(20.0), Length::Percent(2.0)),
        (Length::Percent(3.0), Length::Px(80.0)),
        (Length::Px(100.0), Length::Percent(6.0)),
        (Length::Percent(7.0), Length::Px(160.0)),
    ];
    for (corner, (horizontal, vertical)) in corners.into_iter().zip(expected) {
        assert_eq!(
            corner,
            crate::property::CornerRadius::new(horizontal, vertical)
                .map(crate::property::LengthPercentageOrCalc::from)
        );
    }
}

#[test]
fn page_elliptical_radius_rollback_restores_cross_property_precedence() {
    let result = page(
        "@layer base {@page {border-radius:30px / 15px;border-top-left-radius:5px 10px}} @layer override {@page {border-top-left-radius:var(--missing,revert-layer)}}",
        &root_with_font_size(20.0),
    );
    let Some(PropertyValue::BorderRadius(radius)) =
        result.declarations().get(&PropertyKey::BorderRadius)
    else {
        panic!("effective radius")
    };
    assert_eq!(
        radius.top_left,
        crate::property::CornerRadius::new(Length::Px(5.0), Length::Px(10.0))
            .map(crate::property::LengthPercentageOrCalc::from)
    );
    assert_eq!(
        radius.top_right,
        crate::property::CornerRadius::new(Length::Px(30.0), Length::Px(15.0))
            .map(crate::property::LengthPercentageOrCalc::from)
    );
}

#[test]
fn paper_dimension_guard_ignores_only_size_and_preserves_fallback() {
    for media in [
        "only print and (width >= 261px)",
        "(200px < width <= 300px)",
        "print and (HEIGHT:160px)",
        "print and ((width))",
        "print and not (height < 100px)",
        "not screen and (width < 261px)",
        "(width >= 261px) or (unknown-feature)",
        "print, (orientation: landscape)",
        "print, (device-width: 261px)",
        "print, (device-height: 160px)",
        "print, (aspect-ratio: 261/160)",
        "print, (device-aspect-ratio: 261/160)",
        r"print and (\77 idth:261px)",
    ] {
        let mut tree = RuleTree::empty();
        tree.add_stylesheet(
            &format!("@page {{ size:100px 80px }} @media {media} {{ @page {{ size:300px 200px !important; margin:10px; background-color:red; @top-left {{ content:'kept' }} }} }}"),
            Origin::Author,
        );
        let result = cascade_page_with_media_context(
            &tree,
            &PageContextQuery::default(),
            PageInheritance::LegacyInitialValues,
            &MediaContext::with_viewport(crate::media::MediaType::Print, 261, 160),
        );
        assert_eq!(
            result.size(),
            Some(PageSize::Lengths {
                width: Length::Px(100.0),
                height: Length::Px(80.0)
            }),
            "{media}"
        );
        assert!(
            result.declarations().contains_key(&PropertyKey::MarginTop),
            "{media}"
        );
        assert!(
            result
                .declarations()
                .contains_key(&PropertyKey::BackgroundColor),
            "{media}"
        );
        assert_eq!(result.margin_boxes().len(), 1, "{media}");
    }
}

#[test]
fn media_type_only_guards_keep_page_size() {
    for media in [
        "print",
        "only print",
        "not screen",
        "all",
        "print, (hover: hover)",
        "print, (unknown-feature: width)",
        "print, (unknown-feature: (width:200px))",
        "print, (unknown-feature: 0 < width)",
        "print, unknown(width)",
        "print, only (width:200px)",
        "print, print and (width:200px) unexpected",
    ] {
        let mut tree = RuleTree::empty();
        tree.add_stylesheet(
            &format!("@media {media} {{ @page {{ size:300px 200px }} }}"),
            Origin::Author,
        );
        let result = cascade_page(
            &tree,
            &PageContextQuery::default(),
            PageInheritance::LegacyInitialValues,
        );
        assert_eq!(
            result.size(),
            Some(PageSize::Lengths {
                width: Length::Px(300.0),
                height: Length::Px(200.0)
            }),
            "{media}"
        );
    }
}

#[test]
fn stylesheet_and_nested_media_preserve_paper_dimension_guard() {
    for (source, media) in [
        (
            "@media print { @page { size:300px 200px; margin:10px } }",
            "(min-width:261px)",
        ),
        (
            "@media (min-width:261px) { @page { size:300px 200px; margin:10px } }",
            "print",
        ),
        (
            "@media print { @media (min-width:261px) { @page { size:300px 200px; margin:10px } } }",
            "all",
        ),
    ] {
        let mut tree = RuleTree::empty();
        tree.add_stylesheet_with_media(source, Origin::Author, Some(media));
        let result = cascade_page_with_media_context(
            &tree,
            &PageContextQuery::default(),
            PageInheritance::LegacyInitialValues,
            &MediaContext::with_viewport(crate::media::MediaType::Print, 261, 160),
        );
        assert_eq!(result.size(), None, "{source} / {media}");
        assert!(result.declarations().contains_key(&PropertyKey::MarginTop));
    }
}

#[test]
fn imported_media_chains_ignore_only_page_size() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet_with_media_conditions(
        "@page { size:300px 200px; margin:10px }",
        Origin::Author,
        &["print", "(min-width:261px)"],
    );
    let result = cascade_page_with_media_context(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
        &MediaContext::with_viewport(crate::media::MediaType::Print, 261, 160),
    );
    assert_eq!(result.size(), None);
    assert!(result.declarations().contains_key(&PropertyKey::MarginTop));
}

#[test]
fn page_deferred_radius_shorthand_rolls_back_each_corner() {
    let result = page(
        "@layer base {@page {border-top-left-radius:20px 30px}} @layer override {@page {border-radius:var(--missing,revert-layer)}}",
        &root_with_font_size(20.0),
    );
    let Some(PropertyValue::BorderRadius(radius)) =
        result.declarations().get(&PropertyKey::BorderRadius)
    else {
        panic!("effective radius")
    };
    assert_eq!(
        radius.top_left,
        crate::property::CornerRadius::new(Length::Px(20.0), Length::Px(30.0))
            .map(crate::property::LengthPercentageOrCalc::from)
    );
}

#[test]
fn page_corner_rollback_restores_static_radius_shorthands() {
    for declarations in [
        "@layer base {@page {border-radius:20px / 30px}} @layer override {@page {border-top-left-radius:revert-layer}}",
        "@layer base {@page {border-top-left-radius:20px 30px}} @layer middle {@page {border-radius:10px / 15px}} @layer override {@page {border-radius:var(--missing,revert-layer)}}",
    ] {
        let result = page(declarations, &root_with_font_size(20.0));
        let Some(PropertyValue::BorderRadius(radius)) =
            result.declarations().get(&PropertyKey::BorderRadius)
        else {
            panic!("effective radius")
        };
        let expected = if declarations.contains("middle") {
            (10.0, 15.0)
        } else {
            (20.0, 30.0)
        };
        assert_eq!(
            radius.top_left,
            crate::property::CornerRadius::new(Length::Px(expected.0), Length::Px(expected.1))
                .map(crate::property::LengthPercentageOrCalc::from)
        );
    }
}

#[test]
fn page_border_radius_from_a_variable_yields_to_a_later_corner() {
    let root = ComputedValues::initial();
    let result = page(
        "@page { --r: calc(10% + 4px); border-radius: var(--r); border-top-left-radius: 3px }",
        &root,
    );
    let corner = |key| match result.declarations().get(&key) {
        Some(
            PropertyValue::BorderRadiusTopLeft(corner)
            | PropertyValue::BorderRadiusBottomRight(corner),
        ) => corner.horizontal,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(
        corner(PropertyKey::BorderRadiusTopLeft),
        LengthPercentageOrCalc::from(Length::Px(3.0))
    );
    assert_eq!(
        corner(PropertyKey::BorderRadiusBottomRight),
        LengthPercentageOrCalc::Calc(crate::property::CalcLengthPercentage {
            percent: 10.0,
            px: 4.0,
        })
    );
}

fn px_margin(value: f32) -> crate::property::LengthOrAuto {
    crate::property::LengthOrAuto::Length(Length::Px(value))
}

/// A `var()` page `direction` is substituted before the flow-relative
/// margins are mapped, so they follow the computed `rtl`.
#[test]
fn page_var_direction_maps_logical_margins() {
    let result = page(
        "@page { --d: rtl; direction: var(--d); margin: 0; margin-inline-start: 1px }",
        &ComputedValues::initial(),
    );
    let declarations = result.declarations();
    assert_eq!(
        declarations.get(&PropertyKey::MarginRight),
        Some(&PropertyValue::MarginRight(px_margin(1.0)))
    );
    assert_eq!(
        declarations.get(&PropertyKey::MarginLeft),
        Some(&PropertyValue::MarginLeft(px_margin(0.0)))
    );
}

/// A `writing-mode` that `all: revert-layer` rolls back does not decide the
/// mapping of the page's flow-relative margins.
#[test]
fn page_rolled_back_writing_mode_does_not_map_logical_margins() {
    let result = page(
        "@layer top { @page { writing-mode: vertical-rl; all: revert-layer } } \
         @page { margin: 0; margin-inline-start: 1px }",
        &ComputedValues::initial(),
    );
    let declarations = result.declarations();
    assert!(!declarations.contains_key(&PropertyKey::WritingMode));
    assert_eq!(
        declarations.get(&PropertyKey::MarginLeft),
        Some(&PropertyValue::MarginLeft(px_margin(1.0)))
    );
    assert_eq!(
        declarations.get(&PropertyKey::MarginTop),
        Some(&PropertyValue::MarginTop(px_margin(0.0)))
    );
}

fn root_with_color(color: CssColor) -> ComputedValues {
    ComputedValues {
        color,
        ..ComputedValues::initial()
    }
}

fn margin_box_color(css: &str, root: &ComputedValues) -> Option<PropertyValue> {
    page(css, root)
        .cascade_margin_box(PageMarginBoxSlot::TopLeft)
        .unwrap()
        .declarations
        .iter()
        .find(|declaration| declaration.key == PropertyKey::Color)
        .map(|declaration| declaration.value.clone())
}

/// `all` gives the page context what each property gets from the keyword
/// alone: `initial` the initial value, `inherit` the root's, and `unset` the
/// root's for the inherited `color` and the initial value for the margin.
#[test]
fn page_context_all_keywords_reset_the_page_properties() {
    let root = root_with_color(BLUE);
    let initial = ComputedValues::initial().color;
    for (keyword, color) in [("initial", initial), ("inherit", BLUE), ("unset", BLUE)] {
        let result = page(
            &format!("@page {{ margin: 10px; color: red; all: {keyword} }}"),
            &root,
        );
        assert_eq!(color_of(&result), Some(color), "{keyword}");
        assert_eq!(
            result.declarations().get(&PropertyKey::MarginTop),
            Some(&PropertyValue::MarginTop(px_margin(0.0))),
            "{keyword}"
        );
    }
}

#[test]
fn page_context_all_leaves_a_later_declaration_in_force() {
    let result = page(
        "@page { color: red; all: initial; margin: 10px }",
        &root_with_color(BLUE),
    );
    assert_eq!(color_of(&result), Some(ComputedValues::initial().color));
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginTop),
        Some(&PropertyValue::MarginTop(px_margin(10.0)))
    );
}

#[test]
fn page_context_all_competes_by_importance_layer_and_specificity() {
    let root = root_with_color(BLUE);
    let initial = ComputedValues::initial().color;
    for (css, expected) in [
        ("@page { color: red !important; all: initial }", RED),
        ("@page { color: red; all: initial !important }", initial),
        (
            "@layer a { @page { color: red } } @layer b { @page { all: initial } }",
            initial,
        ),
        (
            "@layer a { @page { all: initial } } @layer b { @page { color: red } }",
            RED,
        ),
        (
            "@page { color: red } @page :first { all: initial }",
            RED, // the default query is not the first page
        ),
        ("@page { all: initial } @page { color: red }", RED),
        ("@page { color: red } @page { all: initial }", initial),
    ] {
        assert_eq!(color_of(&page(css, &root)), Some(expected), "{css}");
    }
}

#[test]
fn page_context_all_revert_returns_to_the_user_agent_page_style() {
    let mut tree = RuleTree::empty();
    tree.add_stylesheet("@page { color: green; margin: 4px }", Origin::UserAgent);
    tree.add_stylesheet(
        "@page { color: red; margin: 10px; all: revert }",
        Origin::Author,
    );
    let result = cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::LegacyInitialValues,
    );
    assert_eq!(color_of(&result), Some(GREEN));
    assert_eq!(
        result.declarations().get(&PropertyKey::MarginTop),
        Some(&PropertyValue::MarginTop(px_margin(4.0)))
    );
}

#[test]
fn page_context_all_does_not_reset_direction_and_a_reset_writing_mode_maps_margins() {
    let result = page(
        "@page { direction: rtl; writing-mode: vertical-rl; all: initial; \
         margin: 0; margin-inline-start: 1px }",
        &ComputedValues::initial(),
    );
    let declarations = result.declarations();
    // `direction` stays `rtl`, `writing-mode` is back to horizontal: the
    // inline-start side is the right one.
    assert_eq!(
        declarations.get(&PropertyKey::MarginRight),
        Some(&PropertyValue::MarginRight(px_margin(1.0)))
    );
}

/// The margin boxes take `all` the same way: it resets the box's own earlier
/// declarations, and the declarations after it stay in force.
#[test]
fn margin_box_all_keywords_reset_the_margin_box_properties() {
    let root = root_with_color(BLUE);
    let initial = ComputedValues::initial().color;
    for (keyword, color) in [("initial", initial), ("inherit", BLUE), ("unset", BLUE)] {
        let css = format!(
            "@page {{ @top-left {{ content: 'x'; margin-left: 3px; color: red; \
             all: {keyword} }} }}"
        );
        assert_eq!(
            margin_box_color(&css, &root),
            Some(PropertyValue::Color(color)),
            "{keyword}"
        );
        let margin = page(&css, &root)
            .cascade_margin_box(PageMarginBoxSlot::TopLeft)
            .unwrap();
        assert!(
            !margin
                .declarations
                .iter()
                .any(|declaration| declaration.value == PropertyValue::MarginLeft(px_margin(3.0))),
            "{keyword}"
        );
        let after =
            format!("@page {{ @top-left {{ all: {keyword}; content: 'x'; margin-left: 3px }} }}");
        let margin = page(&after, &root)
            .cascade_margin_box(PageMarginBoxSlot::TopLeft)
            .unwrap();
        for value in [
            PropertyValue::MarginLeft(px_margin(3.0)),
            PropertyValue::Content(Arc::new(vec![ContentComponent::Literal("x".into())].into())),
        ] {
            assert!(
                margin
                    .declarations
                    .iter()
                    .any(|declaration| declaration.value == value),
                "{keyword}: {value:?}"
            );
        }
    }
}

#[test]
fn margin_box_all_competes_by_importance_and_rolls_back() {
    let root = root_with_color(BLUE);
    let initial = ComputedValues::initial().color;
    for (css, expected) in [
        (
            "@page { @top-left { color: red !important; all: initial } }",
            RED,
        ),
        (
            "@page { @top-left { color: red; all: initial !important } }",
            initial,
        ),
        (
            "@layer a { @page { @top-left { all: initial } } } \
             @layer b { @page { @top-left { color: red } } }",
            RED,
        ),
        (
            "@layer a { @page { @top-left { color: red } } } \
             @layer b { @page { @top-left { all: initial } } }",
            initial,
        ),
        (
            "@layer a { @page { @top-left { all: initial } } } \
             @layer b { @page { @top-left { color: revert-layer } } }",
            initial,
        ),
    ] {
        assert_eq!(
            margin_box_color(css, &root),
            Some(PropertyValue::Color(expected)),
            "{css}"
        );
    }
}

/// Margin boxes map flow-relative margins through their own `direction`,
/// or else the page context's, and the result competes with the physical
/// longhand for that side.
#[test]
fn margin_box_logical_margins_follow_the_margin_context_direction() {
    let margins = |css: &str| {
        let margin = page(css, &ComputedValues::initial())
            .cascade_margin_box(PageMarginBoxSlot::TopLeft)
            .unwrap();
        margin
            .declarations
            .into_iter()
            .filter(|declaration| {
                matches!(
                    declaration.value.key(),
                    PropertyKey::MarginLeft | PropertyKey::MarginRight
                )
            })
            .map(|declaration| declaration.value)
            .collect::<Vec<_>>()
    };
    for css in [
        "@page { @top-left { content: 'X'; --d: rtl; direction: var(--d); \
         margin-right: 2px; margin-inline-start: 1px } }",
        "@page { direction: rtl; @top-left { content: 'X'; \
         margin-right: 2px; margin-inline-start: 1px } }",
        // An invalid own `direction` leaves the page context's in place.
        "@page { direction: rtl; @top-left { content: 'X'; direction: var(--missing); \
         margin-right: 2px; margin-inline-start: 1px } }",
    ] {
        assert_eq!(
            margins(css),
            [PropertyValue::MarginRight(px_margin(1.0))],
            "{css}"
        );
    }
    assert_eq!(
        margins("@page { @top-left { content: 'X'; margin-inline-start: 1px } }"),
        [PropertyValue::MarginLeft(px_margin(1.0))]
    );
}

/// A `var()` flow-relative shorthand in a margin box is split by its own
/// name before its longhands move to their physical sides.
#[test]
fn margin_box_var_logical_shorthand_is_split_before_mapping() {
    let margin = page(
        "@page { @top-left { content: 'X'; direction: rtl; --m: 1px 2px; margin-inline: var(--m) } }",
        &ComputedValues::initial(),
    )
    .cascade_margin_box(PageMarginBoxSlot::TopLeft)
    .unwrap();
    let mut margins: Vec<_> = margin
        .declarations
        .into_iter()
        .map(|declaration| declaration.value)
        .filter(|value| {
            matches!(
                value.key(),
                PropertyKey::MarginLeft | PropertyKey::MarginRight
            )
        })
        .collect();
    margins.sort_by_key(|value| value.key() == PropertyKey::MarginRight);
    assert_eq!(
        margins,
        [
            PropertyValue::MarginLeft(px_margin(2.0)),
            PropertyValue::MarginRight(px_margin(1.0)),
        ]
    );
}

/// `text-orientation: upright` makes the page context's used direction `ltr`
/// in a vertical writing mode, so its inline-start side is the top even
/// under `direction: rtl`. Sideways modes ignore it.
#[test]
fn page_upright_text_orientation_maps_inline_sides_as_ltr() {
    let margins = |css: &str| {
        let result = page(css, &ComputedValues::initial());
        let declarations = result.declarations();
        (
            declarations.get(&PropertyKey::MarginTop).cloned(),
            declarations.get(&PropertyKey::MarginBottom).cloned(),
        )
    };
    let top = (
        Some(PropertyValue::MarginTop(px_margin(1.0))),
        Some(PropertyValue::MarginBottom(px_margin(0.0))),
    );
    let bottom = (
        Some(PropertyValue::MarginTop(px_margin(0.0))),
        Some(PropertyValue::MarginBottom(px_margin(1.0))),
    );
    assert_eq!(
        margins(
            "@page { writing-mode: vertical-rl; text-orientation: upright; direction: rtl; \
             margin: 0; margin-inline-start: 1px }"
        ),
        top
    );
    assert_eq!(
        margins(
            "@page { writing-mode: vertical-rl; direction: rtl; margin: 0; margin-inline-start: 1px }"
        ),
        bottom
    );
    assert_eq!(
        margins(
            "@page { writing-mode: sideways-rl; text-orientation: upright; direction: rtl; \
             margin: 0; margin-inline-start: 1px }"
        ),
        bottom
    );
}

/// A horizontal margin box inherits the page context's computed `direction`,
/// not the `ltr` that upright text forces on the page's own vertical flow.
#[test]
fn margin_box_inherits_the_page_computed_direction_under_upright_text() {
    let margin = page(
        "@page { writing-mode: vertical-rl; text-orientation: upright; direction: rtl; \
         @top-left { content: 'X'; writing-mode: horizontal-tb; margin-inline-start: 1px } }",
        &ComputedValues::initial(),
    )
    .cascade_margin_box(PageMarginBoxSlot::TopLeft)
    .unwrap();
    assert!(
        margin
            .declarations
            .iter()
            .any(|declaration| declaration.value == PropertyValue::MarginRight(px_margin(1.0)))
    );
}

/// The physical margins a margin box in the top-left slot declares after
/// the flow-relative ones moved to their sides, as `[top, right, bottom,
/// left]` with `None` for a side left undeclared.
fn margin_box_margins(css: &str) -> [Option<f32>; 4] {
    let margin = page(css, &ComputedValues::initial())
        .cascade_margin_box(PageMarginBoxSlot::TopLeft)
        .unwrap();
    let side = |key: PropertyKey| {
        margin
            .declarations
            .iter()
            .find_map(|declaration| match &declaration.value {
                PropertyValue::MarginTop(crate::property::LengthOrAuto::Length(Length::Px(px)))
                | PropertyValue::MarginRight(crate::property::LengthOrAuto::Length(Length::Px(
                    px,
                )))
                | PropertyValue::MarginBottom(crate::property::LengthOrAuto::Length(Length::Px(
                    px,
                )))
                | PropertyValue::MarginLeft(crate::property::LengthOrAuto::Length(Length::Px(
                    px,
                ))) if declaration.value.key() == key => Some(*px),
                _ => None,
            })
    };
    [
        side(PropertyKey::MarginTop),
        side(PropertyKey::MarginRight),
        side(PropertyKey::MarginBottom),
        side(PropertyKey::MarginLeft),
    ]
}

/// A margin box maps flow-relative margins through its own writing mode: its
/// block start is the right side in `vertical-rl` and its inline start the
/// top (CSS Logical Properties 1 §4).
#[test]
fn margin_box_logical_margins_follow_the_margin_boxs_own_writing_mode() {
    assert_eq!(
        margin_box_margins(
            "@page { @top-left { content: 'X'; writing-mode: vertical-rl; \
             margin-block-start: 1px; margin-block-end: 2px; \
             margin-inline-start: 3px; margin-inline-end: 4px } }"
        ),
        [Some(3.0), Some(1.0), Some(4.0), Some(2.0)]
    );
    assert_eq!(
        margin_box_margins(
            "@page { @top-left { content: 'X'; writing-mode: vertical-lr; \
             margin-block-start: 1px; margin-inline-start: 3px } }"
        ),
        [Some(3.0), None, None, Some(1.0)]
    );
    // Horizontal text keeps the mapping margin boxes always had.
    assert_eq!(
        margin_box_margins(
            "@page { @top-left { content: 'X'; \
             margin-block-start: 1px; margin-inline-start: 3px } }"
        ),
        [Some(1.0), None, None, Some(3.0)]
    );
}

/// A margin box inherits its writing mode from the page context, and
/// declares its own over it.
#[test]
fn margin_box_logical_margins_follow_the_page_contexts_writing_mode() {
    let inherited = "@page { writing-mode: vertical-rl; @top-left { content: 'X'; \
                     margin-block-start: 1px; margin-inline-start: 3px } }";
    assert_eq!(
        margin_box_margins(inherited),
        [Some(3.0), Some(1.0), None, None]
    );
    let own = "@page { writing-mode: vertical-rl; @top-left { content: 'X'; \
               writing-mode: horizontal-tb; \
               margin-block-start: 1px; margin-inline-start: 3px } }";
    assert_eq!(margin_box_margins(own), [Some(1.0), None, None, Some(3.0)]);
    // A `writing-mode` that does not resolve leaves the page context's.
    let invalid = "@page { writing-mode: vertical-rl; @top-left { content: 'X'; \
                   writing-mode: var(--missing); margin-block-start: 1px } }";
    assert_eq!(margin_box_margins(invalid), [None, Some(1.0), None, None]);
}

/// `text-orientation: upright` makes the used direction of a vertical margin
/// box `ltr`, so its inline start stays the top under `direction: rtl`.
#[test]
fn margin_box_upright_text_maps_inline_sides_as_ltr() {
    assert_eq!(
        margin_box_margins(
            "@page { @top-left { content: 'X'; writing-mode: vertical-rl; \
             text-orientation: upright; direction: rtl; margin-inline-start: 1px } }"
        ),
        [Some(1.0), None, None, None]
    );
    assert_eq!(
        margin_box_margins(
            "@page { @top-left { content: 'X'; writing-mode: vertical-rl; \
             direction: rtl; margin-inline-start: 1px } }"
        ),
        [None, None, Some(1.0), None]
    );
}

/// The logical sizes of a margin box land on `width` and `height` under its
/// own writing mode, and compete with the physical ones for that side.
#[test]
fn margin_box_logical_sizes_follow_the_margin_boxs_own_writing_mode() {
    let size = |css: &str| {
        let result = page(css, &ComputedValues::initial());
        let rule = result
            .cascade_margin_box(PageMarginBoxSlot::TopLeft)
            .unwrap();
        let style = result.margin_box_style(&rule, None);
        (style.width, style.height)
    };
    let (width, height) = size(
        "@page { @top-left { content: 'X'; writing-mode: vertical-rl; \
         block-size: 10px; inline-size: 20px } }",
    );
    assert_eq!(width, ComputedLengthPercentageOrAuto::Px(10.0));
    assert_eq!(height, ComputedLengthPercentageOrAuto::Px(20.0));
    // The later of the logical and the physical size wins.
    let (width, height) = size(
        "@page { writing-mode: vertical-rl; @top-left { content: 'X'; \
         height: 5px; inline-size: 20px } }",
    );
    assert_eq!(width, ComputedLengthPercentageOrAuto::Auto);
    assert_eq!(height, ComputedLengthPercentageOrAuto::Px(20.0));
    let (width, height) = size(
        "@page { writing-mode: vertical-rl; @top-left { content: 'X'; \
         writing-mode: horizontal-tb; block-size: 10px; inline-size: 20px } }",
    );
    assert_eq!(width, ComputedLengthPercentageOrAuto::Px(20.0));
    assert_eq!(height, ComputedLengthPercentageOrAuto::Px(10.0));
}

/// A margin box lets a logical size and the physical size on its axis compete
/// in the order of the declarations, whichever comes first.
#[test]
fn margin_box_logical_sizes_compete_with_physical_ones_in_declaration_order() {
    let style = |css: &str| {
        let result = page(css, &ComputedValues::initial());
        let rule = result
            .cascade_margin_box(PageMarginBoxSlot::TopLeft)
            .unwrap();
        result.margin_box_style(&rule, None)
    };
    let sizes = |style: &ComputedValues| (style.width.clone(), style.height.clone());
    // In `vertical-rl` the inline size is the height.
    let vertical = "@page { @top-left { content: 'X'; writing-mode: vertical-rl; ";
    assert_eq!(
        sizes(&style(&format!(
            "{vertical}inline-size: 20px; height: 5px }} }}"
        ))),
        (
            ComputedLengthPercentageOrAuto::Auto,
            ComputedLengthPercentageOrAuto::Px(5.0)
        )
    );
    assert_eq!(
        sizes(&style(&format!(
            "{vertical}height: 5px; inline-size: 20px }} }}"
        ))),
        (
            ComputedLengthPercentageOrAuto::Auto,
            ComputedLengthPercentageOrAuto::Px(20.0)
        )
    );
}

/// `min-block-size` and the minimum size on its axis compete the same way.
#[test]
fn margin_box_min_block_size_competes_with_the_physical_minimum_in_declaration_order() {
    let min = |css: &str| {
        let result = page(css, &ComputedValues::initial());
        let rule = result
            .cascade_margin_box(PageMarginBoxSlot::TopLeft)
            .unwrap();
        let style = result.margin_box_style(&rule, None);
        (style.min_width, style.min_height, style.min_block_size)
    };
    use ComputedLengthPercentageOrAuto::{Auto, Px};
    assert_eq!(
        min("@page { @top-left { content: 'X'; min-block-size: 5px; min-height: 10px } }"),
        (Auto, Px(10.0), None)
    );
    assert_eq!(
        min("@page { @top-left { content: 'X'; min-height: 10px; min-block-size: 5px } }"),
        (Auto, Px(5.0), Some(Px(5.0)))
    );
    let vertical = "@page { @top-left { content: 'X'; writing-mode: vertical-rl; ";
    assert_eq!(
        min(&format!(
            "{vertical}min-block-size: 5px; min-width: 10px }} }}"
        )),
        (Px(10.0), Auto, None)
    );
    assert_eq!(
        min(&format!(
            "{vertical}min-width: 10px; min-block-size: 5px }} }}"
        )),
        (Px(5.0), Auto, Some(Px(5.0)))
    );
    // A keyword that arrives through the box's own `writing-mode` order too.
    assert_eq!(
        min("@page { @top-left { content: 'X'; min-block-size: inherit; min-height: 10px } }"),
        (Auto, Px(10.0), None)
    );
}

/// A declaration that failed to substitute a `var()` still takes its place in
/// the order, and computes to `auto`, whichever of the two sizes it is.
#[test]
fn margin_box_size_invalid_at_computed_value_time_keeps_its_place_in_the_order() {
    let style = |css: &str| {
        let result = page(css, &ComputedValues::initial());
        let rule = result
            .cascade_margin_box(PageMarginBoxSlot::TopLeft)
            .unwrap();
        result.margin_box_style(&rule, None)
    };
    use ComputedLengthPercentageOrAuto::{Auto, Px};
    let min = |css: &str| {
        let style = style(css);
        (style.min_height, style.min_block_size)
    };
    assert_eq!(
        min(
            "@page { @top-left { content: 'X'; min-height: 10px; min-block-size: var(--missing) } }"
        ),
        (Auto, None)
    );
    assert_eq!(
        min(
            "@page { @top-left { content: 'X'; min-block-size: 5px; min-height: var(--missing) } }"
        ),
        (Auto, None)
    );
    // The other size on the axis is still untouched by a declaration that
    // lost for another property.
    assert_eq!(
        min("@page { @top-left { content: 'X'; min-height: 10px; min-width: var(--missing) } }"),
        (Px(10.0), None)
    );
    // In `vertical-rl` the inline size is the height.
    let vertical = "@page { @top-left { content: 'X'; writing-mode: vertical-rl; ";
    assert_eq!(
        style(&format!(
            "{vertical}height: 5px; inline-size: var(--missing) }} }}"
        ))
        .height,
        Auto
    );
    assert_eq!(
        style(&format!(
            "{vertical}inline-size: 20px; height: var(--missing) }} }}"
        ))
        .height,
        Auto
    );
}

/// The page context orders its own sizes the same way, though only its
/// margin boxes see the result.
#[test]
fn page_context_size_invalid_at_computed_value_time_keeps_its_place_in_the_order() {
    let result = page(
        "@page { min-height: 10px; min-block-size: var(--missing); @top-left { content: 'X' } }",
        &ComputedValues::initial(),
    );
    let page_style = result.page_style.as_deref().unwrap();
    assert_eq!(
        page_style.computed.min_height,
        ComputedLengthPercentageOrAuto::Auto
    );
    assert_eq!(page_style.computed.min_block_size, None);
}

#[test]
fn cascade_page_border_image_computes_its_longhands() {
    let root = ComputedValues::initial();
    let result = page(
        "@page { border-image: url(frame.png) 30 / 2em 10% 3 auto / 1em 2 round }",
        &root,
    );
    let image = result.border_image().expect("a border image");
    assert_eq!(image.source, BackgroundImage::Url("frame.png".into()));
    assert_eq!(
        image.width.top,
        BorderImageWidthSide::LengthPercentage(crate::resolve::ComputedLengthPercentageOrCalc::Px(
            32.0
        ))
    );
    assert_eq!(
        image.width.right,
        BorderImageWidthSide::LengthPercentage(
            crate::resolve::ComputedLengthPercentageOrCalc::Percent(10.0)
        )
    );
    assert_eq!(image.width.bottom, BorderImageWidthSide::Number(3.0));
    assert_eq!(image.width.left, BorderImageWidthSide::Auto);
    assert_eq!(image.outset.top, BorderImageOutsetSide::Length(16.0));
    assert_eq!(image.outset.right, BorderImageOutsetSide::Number(2.0));
    let expected = page(
        "@page { border-image-slice: 30; border-image-repeat: round }",
        &root,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderImageSlice),
        expected.declarations().get(&PropertyKey::BorderImageSlice)
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::BorderImageRepeat),
        expected.declarations().get(&PropertyKey::BorderImageRepeat)
    );
}

#[test]
fn cascade_page_without_a_border_image_source_has_no_border_image() {
    let root = ComputedValues::initial();
    assert!(
        page("@page { margin: 1px }", &root)
            .border_image()
            .is_none()
    );
    assert!(
        page("@page { border-image: none 2 }", &root)
            .border_image()
            .is_none()
    );
}

#[test]
fn page_image_visitor_reaches_the_border_image() {
    let root = ComputedValues::initial();
    let mut result = page(
        "@page { background-image: url(a.png); border-image-source: url(b.png) }",
        &root,
    );
    let mut seen = Vec::new();
    result.for_each_background_image_mut(|image| {
        if let BackgroundImage::Url(url) = image {
            seen.push(url.to_string());
            *url = format!("https://base.test/{url}").into();
        }
    });
    assert_eq!(seen, ["a.png", "b.png"]);
    assert_eq!(
        result.border_image().map(|image| image.source),
        Some(BackgroundImage::Url("https://base.test/b.png".into()))
    );
}

/// A `writing-mode` or `direction` rolled back to an earlier layer decides
/// the mapping of the flow-relative margins the same way it decides the
/// computed style of the margin box.
#[test]
fn margin_box_logical_margins_agree_with_a_rolled_back_flow() {
    let css = "@layer a { @page { @top-left { content: 'X'; writing-mode: vertical-rl; \
               direction: rtl } } } \
               @layer b { @page { @top-left { writing-mode: revert-layer; \
               direction: revert-layer; margin-inline-start: 1px } } }";
    let result = page(css, &ComputedValues::initial());
    let rule = result
        .cascade_margin_box(PageMarginBoxSlot::TopLeft)
        .unwrap();
    let style = result.margin_box_style(&rule, None);
    assert_eq!(style.cssom_writing_mode, WritingMode::VerticalRl);
    assert_eq!(style.direction, Direction::Rtl);
    // The inline start of `vertical-rl` under `rtl` is the bottom.
    assert_eq!(margin_box_margins(css), [None, None, Some(1.0), None]);
}

/// `all: revert-layer` rolls a margin box's `writing-mode` back to the
/// layer below, and `direction`, which `all` does not reset, stays as the
/// rolled-back layer declared it, so the flow-relative margins follow the
/// computed style (CSS Cascade 5 §6.4.1, CSS Logical Properties 1 §4).
#[test]
fn margin_box_logical_margins_agree_with_a_flow_rolled_back_by_all() {
    let css = "@layer a { @page { @top-left { content: 'X'; writing-mode: vertical-rl } } } \
               @layer b { @page { @top-left { writing-mode: horizontal-tb; \
               direction: rtl; all: revert-layer; margin-inline-start: 1px } } }";
    let result = page(css, &ComputedValues::initial());
    let rule = result
        .cascade_margin_box(PageMarginBoxSlot::TopLeft)
        .unwrap();
    let style = result.margin_box_style(&rule, None);
    assert_eq!(style.cssom_writing_mode, WritingMode::VerticalRl);
    assert_eq!(style.direction, Direction::Rtl);
    // The inline start of `vertical-rl` under `rtl` is the bottom.
    assert_eq!(margin_box_margins(css), [None, None, Some(1.0), None]);
}

/// A flow property declared after `all: revert-layer` in the same layer
/// survives the rollback and decides the mapping.
#[test]
fn margin_box_logical_margins_follow_a_flow_declared_after_all_revert_layer() {
    let css = "@layer a { @page { @top-left { content: 'X'; writing-mode: vertical-rl } } } \
               @layer b { @page { @top-left { all: revert-layer; \
               writing-mode: horizontal-tb; margin-block-start: 1px } } }";
    assert_eq!(margin_box_margins(css), [Some(1.0), None, None, None]);
}

/// The `text-align` and `text-align-last` of the `@top-center` margin box
/// (whose user agent default is `center`) declared as `declarations`, under a
/// page context styled `@page { <page> }` over a root that is `justify`.
fn top_center_text_align(page_css: &str, declarations: &str) -> (TextAlign, TextAlignLast) {
    let root = ComputedValues {
        text_align: TextAlign::Justify,
        text_align_last: TextAlignLast::End,
        ..ComputedValues::initial()
    };
    let result = page(
        &format!("@page {{ {page_css} @top-center {{ content: 'x'; {declarations} }} }}"),
        &root,
    );
    let rule = result
        .cascade_margin_box(PageMarginBoxSlot::TopCenter)
        .expect("top-center margin box");
    let style = result.margin_box_style(&rule, None);
    (style.text_align, style.text_align_last)
}

#[test]
fn margin_box_text_align_takes_the_css_wide_keywords() {
    // `initial` beats the slot's `center`, and the other keywords that reach
    // the page context's value do so rather than the slot's.
    for (declarations, expected) in [
        (
            "text-align: initial; text-align-last: initial",
            (TextAlign::Start, TextAlignLast::Auto),
        ),
        (
            "text-align: inherit; text-align-last: inherit",
            (TextAlign::Right, TextAlignLast::End),
        ),
        (
            "text-align: unset; text-align-last: unset",
            (TextAlign::Right, TextAlignLast::End),
        ),
        // `revert` rolls back to the user agent's default for the slot.
        (
            "text-align: revert; text-align-last: revert",
            (TextAlign::Center, TextAlignLast::End),
        ),
        (
            "text-align: revert-layer",
            (TextAlign::Center, TextAlignLast::End),
        ),
        // The slot's defaults leave `text-align-last` alone, so rolling it
        // back gives the inherited value.
        (
            "text-align-last: revert",
            (TextAlign::Center, TextAlignLast::End),
        ),
        // The later declaration of the same box wins.
        (
            "text-align: initial; text-align: right",
            (TextAlign::Right, TextAlignLast::End),
        ),
        (
            "text-align: right; text-align: initial",
            (TextAlign::Start, TextAlignLast::End),
        ),
    ] {
        assert_eq!(
            top_center_text_align("text-align: right;", declarations),
            expected,
            "{declarations}"
        );
    }
    // Untouched, the box keeps its slot default.
    assert_eq!(
        top_center_text_align("text-align: right;", ""),
        (TextAlign::Center, TextAlignLast::End)
    );
}

#[test]
fn page_context_text_align_takes_the_css_wide_keywords() {
    let root = ComputedValues {
        text_align: TextAlign::Justify,
        text_align_last: TextAlignLast::End,
        ..ComputedValues::initial()
    };
    for (declarations, expected) in [
        (
            "text-align: initial; text-align-last: initial",
            (TextAlign::Start, TextAlignLast::Auto),
        ),
        (
            "text-align: inherit; text-align-last: inherit",
            (TextAlign::Justify, TextAlignLast::End),
        ),
        (
            "text-align: unset; text-align-last: unset",
            (TextAlign::Justify, TextAlignLast::End),
        ),
    ] {
        let result = page(&format!("@page {{ {declarations} }}"), &root);
        assert_eq!(
            (
                result.declarations().get(&PropertyKey::TextAlign),
                result.declarations().get(&PropertyKey::TextAlignLast),
            ),
            (
                Some(&PropertyValue::TextAlign(expected.0)),
                Some(&PropertyValue::TextAlignLast(expected.1)),
            ),
            "{declarations}"
        );
    }
    // Nothing underneath the author declaration, so `revert` and
    // `revert-layer` leave no declaration and the context inherits the root's
    // values.
    for keyword in ["revert", "revert-layer"] {
        let result = page(
            &format!("@page {{ text-align: {keyword}; text-align-last: {keyword} }}"),
            &root,
        );
        assert_eq!(
            (
                result.declarations().get(&PropertyKey::TextAlign),
                result.declarations().get(&PropertyKey::TextAlignLast),
            ),
            (None, None),
            "{keyword}"
        );
    }
}

/// The physical margins and the computed `(writing-mode, text-orientation,
/// direction)` of the top-left margin box of `css`, over a page context that
/// `css` styles and a root with the initial values.
fn margin_box_flow(css: &str) -> ([Option<f32>; 4], (WritingMode, TextOrientation, Direction)) {
    let result = page(css, &ComputedValues::initial());
    let rule = result
        .cascade_margin_box(PageMarginBoxSlot::TopLeft)
        .unwrap();
    let style = result.margin_box_style(&rule, None);
    (
        margin_box_margins(css),
        (
            style.cssom_writing_mode,
            style.text_orientation,
            style.direction,
        ),
    )
}

#[test]
fn margin_box_flow_takes_the_css_wide_keywords() {
    const PAGE: &str = "writing-mode: vertical-rl; text-orientation: upright; direction: rtl;";
    const FLOW: &str = "margin-block-start: 1px; margin-inline-start: 3px";
    let inherited = (
        [Some(3.0), Some(1.0), None, None],
        (
            WritingMode::VerticalRl,
            TextOrientation::Upright,
            Direction::Rtl,
        ),
    );
    // `[top, right, bottom, left]`. Upright vertical text is `ltr` whatever
    // its direction is, so the inline start is the top, and the block start of
    // `vertical-rl` is the right.
    for (declarations, expected) in [
        (
            "writing-mode: initial; text-orientation: initial; direction: initial",
            (
                [Some(1.0), None, None, Some(3.0)],
                (
                    WritingMode::HorizontalTb,
                    TextOrientation::Mixed,
                    Direction::Ltr,
                ),
            ),
        ),
        (
            "writing-mode: inherit; text-orientation: inherit; direction: inherit",
            inherited,
        ),
        (
            "writing-mode: unset; text-orientation: unset; direction: unset",
            inherited,
        ),
        // Nothing underneath, so the properties, which are inherited, take
        // the page context's values.
        (
            "writing-mode: revert; text-orientation: revert; direction: revert",
            inherited,
        ),
        (
            "writing-mode: revert-layer; text-orientation: revert-layer; \
             direction: revert-layer",
            inherited,
        ),
        // Each property resets on its own.
        (
            "text-orientation: initial",
            (
                [None, Some(1.0), Some(3.0), None],
                (
                    WritingMode::VerticalRl,
                    TextOrientation::Mixed,
                    Direction::Rtl,
                ),
            ),
        ),
        (
            "direction: initial",
            (
                [Some(3.0), Some(1.0), None, None],
                (
                    WritingMode::VerticalRl,
                    TextOrientation::Upright,
                    Direction::Ltr,
                ),
            ),
        ),
        (
            "writing-mode: initial",
            (
                [Some(1.0), Some(3.0), None, None],
                (
                    WritingMode::HorizontalTb,
                    TextOrientation::Upright,
                    Direction::Rtl,
                ),
            ),
        ),
        // The later declaration of the same box wins.
        (
            "writing-mode: initial; writing-mode: vertical-lr",
            (
                [Some(3.0), None, None, Some(1.0)],
                (
                    WritingMode::VerticalLr,
                    TextOrientation::Upright,
                    Direction::Rtl,
                ),
            ),
        ),
        (
            "writing-mode: vertical-lr; writing-mode: initial",
            (
                [Some(1.0), Some(3.0), None, None],
                (
                    WritingMode::HorizontalTb,
                    TextOrientation::Upright,
                    Direction::Rtl,
                ),
            ),
        ),
        // A substituted keyword applies, and an invalid substitution leaves
        // the page context's value.
        (
            "--kw: initial; writing-mode: var(--kw)",
            (
                [Some(1.0), Some(3.0), None, None],
                (
                    WritingMode::HorizontalTb,
                    TextOrientation::Upright,
                    Direction::Rtl,
                ),
            ),
        ),
        ("writing-mode: var(--missing)", inherited),
    ] {
        let css =
            format!("@page {{ {PAGE} @top-left {{ content: 'X'; {declarations}; {FLOW} }} }}");
        assert_eq!(margin_box_flow(&css), expected, "{declarations}");
    }
}

#[test]
fn page_context_flow_takes_the_css_wide_keywords() {
    let root = ComputedValues {
        cssom_writing_mode: WritingMode::VerticalRl,
        text_orientation: TextOrientation::Upright,
        direction: Direction::Rtl,
        ..ComputedValues::initial()
    };
    let flow = |css: &str| {
        let result = page(css, &root);
        let declarations = result.declarations();
        (
            declarations.get(&PropertyKey::WritingMode).cloned(),
            declarations.get(&PropertyKey::TextOrientation).cloned(),
            declarations.get(&PropertyKey::Direction).cloned(),
        )
    };
    let resolved = |writing_mode, text_orientation, direction| {
        (
            Some(PropertyValue::WritingMode(writing_mode)),
            Some(PropertyValue::TextOrientation(text_orientation)),
            Some(PropertyValue::Direction(direction)),
        )
    };
    assert_eq!(
        flow("@page { writing-mode: initial; text-orientation: initial; direction: initial }"),
        resolved(
            WritingMode::HorizontalTb,
            TextOrientation::Mixed,
            Direction::Ltr
        )
    );
    for keyword in ["inherit", "unset"] {
        assert_eq!(
            flow(&format!(
                "@page {{ writing-mode: {keyword}; text-orientation: {keyword}; \
                 direction: {keyword} }}"
            )),
            resolved(
                WritingMode::VerticalRl,
                TextOrientation::Upright,
                Direction::Rtl
            ),
            "{keyword}"
        );
    }
    // Nothing underneath the author declaration: no declaration is left, and
    // the page context keeps what it inherits from the root.
    for keyword in ["revert", "revert-layer"] {
        assert_eq!(
            flow(&format!(
                "@page {{ writing-mode: {keyword}; text-orientation: {keyword}; \
                 direction: {keyword} }}"
            )),
            (None, None, None),
            "{keyword}"
        );
    }
}

/// The flow-relative margins of the page context itself follow a keyword it
/// declares for its own writing mode.
#[test]
fn page_context_logical_margins_follow_the_css_wide_keywords() {
    let root = ComputedValues {
        cssom_writing_mode: WritingMode::VerticalRl,
        ..ComputedValues::initial()
    };
    let sides = |css: &str| {
        let result = page(css, &root);
        let declarations = result.declarations();
        [
            PropertyKey::MarginTop,
            PropertyKey::MarginRight,
            PropertyKey::MarginBottom,
            PropertyKey::MarginLeft,
        ]
        .map(|key| declarations.contains_key(&key))
    };
    // The block start of the root's `vertical-rl` is the right.
    assert_eq!(
        sides("@page { margin-block-start: 5px }"),
        [false, true, false, false]
    );
    // `initial` is `horizontal-tb`, whose block start is the top.
    assert_eq!(
        sides("@page { writing-mode: initial; margin-block-start: 5px }"),
        [true, false, false, false]
    );
    assert_eq!(
        sides("@page { writing-mode: inherit; margin-block-start: 5px }"),
        [false, true, false, false]
    );
}

/// `all: revert-layer` leaves `direction` alone, but its own `revert-layer`
/// rolls it back to the layer below, in the page context and in a margin box.
#[test]
fn direction_rolls_back_by_its_own_keyword_only_in_the_page_cascade() {
    let root = ComputedValues {
        direction: Direction::Rtl,
        ..ComputedValues::initial()
    };
    let result = page(
        "@layer a { @page { direction: ltr; all: revert-layer } } \
         @layer b { @page { direction: revert-layer } }",
        &root,
    );
    assert_eq!(
        result.declarations().get(&PropertyKey::Direction),
        Some(&PropertyValue::Direction(Direction::Ltr))
    );
    // The inline start of `vertical-rl` under `rtl` is the bottom.
    assert_eq!(
        margin_box_flow(
            "@layer a { @page { @top-left { content: 'X'; direction: rtl; all: revert-layer } } } \
             @layer b { @page { @top-left { direction: revert-layer; \
             writing-mode: vertical-rl; margin-inline-start: 1px } } }"
        ),
        (
            [None, None, Some(1.0), None],
            (
                WritingMode::VerticalRl,
                TextOrientation::Mixed,
                Direction::Rtl
            )
        )
    );
}

/// The sizes of the top-left margin box of `css`, over a page context that
/// `css` styles, as `(width, height, min-width, min-height)`.
fn margin_box_sizes(css: &str) -> [ComputedLengthPercentageOrAuto; 4] {
    let result = page(css, &ComputedValues::initial());
    let rule = result
        .cascade_margin_box(PageMarginBoxSlot::TopLeft)
        .unwrap();
    let style = result.margin_box_style(&rule, None);
    [style.width, style.height, style.min_width, style.min_height]
}

/// A page context whose own sizes are away from `auto`; a margin box inherits
/// them.
const SIZED_PAGE: &str = "width: 100px; height: 40px; min-width: 30px; min-height: 20px;";

#[test]
fn margin_box_logical_sizes_take_the_css_wide_keywords() {
    use ComputedLengthPercentageOrAuto::{Auto, Px};
    let sizes = |margin_box: &str| {
        margin_box_sizes(&format!(
            "@page {{ {SIZED_PAGE} @top-left {{ content: 'X'; {margin_box} }} }}"
        ))
    };
    let keywords = "inline-size: inherit; block-size: inherit; min-block-size: inherit";
    // `horizontal-tb`: the inline size is the width, the block size the height,
    // and the minimum block size the minimum height.
    assert_eq!(sizes(keywords), [Px(100.0), Px(40.0), Auto, Px(20.0)]);
    // `vertical-rl`: the axes swap, whatever the order of the declarations.
    assert_eq!(
        sizes(&format!("writing-mode: vertical-rl; {keywords}")),
        [Px(100.0), Px(40.0), Px(30.0), Auto]
    );
    assert_eq!(
        sizes(&format!("{keywords}; writing-mode: vertical-rl")),
        [Px(100.0), Px(40.0), Px(30.0), Auto]
    );
    for keyword in ["initial", "unset"] {
        assert_eq!(
            sizes(&format!(
                "width: 5px; height: 6px; min-height: 7px; inline-size: {keyword}; \
                 block-size: {keyword}; min-block-size: {keyword}"
            )),
            [const { Auto }; 4],
            "{keyword}"
        );
    }
    // The later of the keyword and the physical size wins.
    assert_eq!(sizes("inline-size: inherit; width: 5px")[0], Px(5.0));
    assert_eq!(sizes("width: 5px; inline-size: inherit")[0], Px(100.0));
}

/// A margin box taken from the cascade of the margin boxes alone has its
/// flow-relative sizes still unmapped, so the box maps them itself.
#[test]
fn an_unmapped_margin_box_resolves_the_logical_size_keywords() {
    use ComputedLengthPercentageOrAuto::{Auto, Px};
    let result = page(
        &format!(
            "@page {{ {SIZED_PAGE} @top-left {{ content: 'X'; writing-mode: vertical-rl; \
             inline-size: inherit; block-size: inherit; min-block-size: inherit }} }}"
        ),
        &ComputedValues::initial(),
    );
    let rule = PageMarginBoxCascadeResult::cascade_matching(
        result.margin_boxes(),
        PageMarginBoxSlot::TopLeft,
    )
    .unwrap();
    let style = result.margin_box_style(&rule, None);
    assert_eq!(
        [style.width, style.height, style.min_width, style.min_height],
        [Px(100.0), Px(40.0), Px(30.0), Auto]
    );
}

#[test]
fn page_context_logical_sizes_take_the_css_wide_keywords() {
    use ComputedLengthPercentageOrAuto::Px;
    // The page context inherits from the root element.
    let root = ComputedValues {
        width: Px(100.0),
        height: Px(40.0),
        min_width: Px(30.0),
        min_height: Px(20.0),
        ..ComputedValues::initial()
    };
    let length = |px| LengthOrAuto::Length(Length::Px(px));
    let declared = |css: &str, key: PropertyKey| {
        page(&format!("@page {{ {css} }}"), &root)
            .declarations()
            .get(&key)
            .cloned()
    };
    // A horizontal page's inline size is its width, its block size its height
    // and its minimum block size its minimum height.
    let keywords = "inline-size: inherit; block-size: inherit; min-block-size: inherit";
    assert_eq!(
        declared(keywords, PropertyKey::Width),
        Some(PropertyValue::Width(length(100.0)))
    );
    assert_eq!(
        declared(keywords, PropertyKey::Height),
        Some(PropertyValue::Height(length(40.0)))
    );
    assert_eq!(
        declared(keywords, PropertyKey::MinBlockSize),
        Some(PropertyValue::MinBlockSize(length(20.0)))
    );
    // A vertical page swaps them.
    let vertical = format!("writing-mode: vertical-rl; {keywords}");
    assert_eq!(
        declared(&vertical, PropertyKey::Width),
        Some(PropertyValue::Width(length(100.0)))
    );
    assert_eq!(
        declared(
            "writing-mode: vertical-rl; inline-size: inherit",
            PropertyKey::Height
        ),
        Some(PropertyValue::Height(length(40.0)))
    );
    assert_eq!(
        declared(&vertical, PropertyKey::MinBlockSize),
        Some(PropertyValue::MinBlockSize(length(30.0)))
    );
    for keyword in ["initial", "unset"] {
        assert_eq!(
            declared(
                &format!("width: 5px; inline-size: {keyword}"),
                PropertyKey::Width
            ),
            Some(PropertyValue::Width(LengthOrAuto::Auto)),
            "{keyword}"
        );
        assert_eq!(
            declared(
                &format!("min-block-size: 5px; min-block-size: {keyword}"),
                PropertyKey::MinBlockSize
            ),
            Some(PropertyValue::MinBlockSize(LengthOrAuto::Auto)),
            "{keyword}"
        );
    }
}

/// A page context over a root with a minimum height of 20px and a minimum
/// width of 30px, as `min-block-size` declarations leave it.
fn declared_min_block_size(css: &str, ua: Option<&str>) -> Option<PropertyValue> {
    let root = ComputedValues {
        min_width: ComputedLengthPercentageOrAuto::Px(30.0),
        min_height: ComputedLengthPercentageOrAuto::Px(20.0),
        ..ComputedValues::initial()
    };
    let mut tree = RuleTree::empty();
    if let Some(ua) = ua {
        tree.add_stylesheet(ua, Origin::UserAgent);
    }
    tree.add_stylesheet(css, Origin::Author);
    cascade_page(
        &tree,
        &PageContextQuery::default(),
        PageInheritance::FromRoot(&root),
    )
    .declarations()
    .get(&PropertyKey::MinBlockSize)
    .cloned()
}

/// `revert` and `revert-layer` roll a `min-block-size` back like any other
/// property, and a keyword that arrives through `var()` still resolves.
#[test]
fn page_context_min_block_size_rolls_back_and_substitutes() {
    let size = |px| {
        Some(PropertyValue::MinBlockSize(LengthOrAuto::Length(
            Length::Px(px),
        )))
    };
    assert_eq!(
        declared_min_block_size(
            "@page { min-block-size: 5px; min-block-size: revert }",
            Some("@page { min-block-size: 8px }")
        ),
        size(8.0)
    );
    assert_eq!(
        declared_min_block_size(
            "@layer a { @page { min-block-size: 8px } } \
             @layer b { @page { min-block-size: 5px; min-block-size: revert-layer } }",
            None
        ),
        size(8.0)
    );
    // Nothing underneath: no declaration is left.
    for keyword in ["revert", "revert-layer"] {
        assert_eq!(
            declared_min_block_size(&format!("@page {{ min-block-size: {keyword} }}"), None),
            None,
            "{keyword}"
        );
    }
    assert_eq!(
        declared_min_block_size("@page { --k: inherit; min-block-size: var(--k) }", None),
        size(20.0)
    );
    assert_eq!(
        declared_min_block_size(
            "@page { --k: initial; min-block-size: 5px; min-block-size: var(--k) }",
            None
        ),
        Some(PropertyValue::MinBlockSize(LengthOrAuto::Auto))
    );
    assert_eq!(
        declared_min_block_size(
            "@page { writing-mode: vertical-rl; --k: inherit; min-block-size: var(--k) }",
            None
        ),
        size(30.0)
    );
}

#[test]
fn margin_box_min_block_size_rolls_back_and_substitutes() {
    use ComputedLengthPercentageOrAuto::{Auto, Px};
    let min_height = |css: &str| margin_box_sizes(css)[3].clone();
    assert_eq!(
        min_height(
            "@layer a { @page { @top-left { content: 'X'; min-block-size: 8px } } } \
             @layer b { @page { @top-left { min-block-size: 5px; \
             min-block-size: revert-layer } } }"
        ),
        Px(8.0)
    );
    assert_eq!(
        min_height(&format!(
            "@page {{ {SIZED_PAGE} --k: inherit; @top-left {{ content: 'X'; \
             min-block-size: var(--k) }} }}"
        )),
        Px(20.0)
    );
    assert_eq!(
        min_height(&format!(
            "@page {{ {SIZED_PAGE} --k: initial; @top-left {{ content: 'X'; \
             min-block-size: var(--k) }} }}"
        )),
        Auto
    );
}

/// The limits of the top-left margin box of `css`, over a page context that
/// `css` styles, as `(min-width, min-height, max-width, max-height)`.
fn margin_box_limits(css: &str) -> [ComputedLengthPercentageOrAuto; 4] {
    let result = page(css, &ComputedValues::initial());
    let rule = result
        .cascade_margin_box(PageMarginBoxSlot::TopLeft)
        .unwrap();
    let style = result.margin_box_style(&rule, None);
    [
        style.min_width,
        style.min_height,
        style.max_width,
        style.max_height,
    ]
}

/// A page context whose limits are away from `auto` and `none`; a margin box
/// inherits them.
const LIMITED_PAGE: &str =
    "min-width: 30px; min-height: 20px; max-width: 300px; max-height: 200px;";

#[test]
fn margin_box_logical_limits_take_the_css_wide_keywords() {
    use ComputedLengthPercentageOrAuto::{Auto, Px};
    let limits = |margin_box: &str| {
        margin_box_limits(&format!(
            "@page {{ {LIMITED_PAGE} @top-left {{ content: 'X'; {margin_box} }} }}"
        ))
    };
    let keywords = "min-inline-size: inherit; max-inline-size: inherit; max-block-size: inherit";
    // `horizontal-tb`: the inline size is the width and the block size the
    // height.
    assert_eq!(limits(keywords), [Px(30.0), Auto, Px(300.0), Px(200.0)]);
    // `vertical-rl`: the axes swap, whatever the order of the declarations.
    assert_eq!(
        limits(&format!("writing-mode: vertical-rl; {keywords}")),
        [Auto, Px(20.0), Px(300.0), Px(200.0)]
    );
    assert_eq!(
        limits(&format!("{keywords}; writing-mode: vertical-rl")),
        [Auto, Px(20.0), Px(300.0), Px(200.0)]
    );
    for keyword in ["initial", "unset"] {
        assert_eq!(
            limits(&format!(
                "min-width: 7px; max-width: 8px; max-height: 9px; \
                 min-inline-size: {keyword}; max-inline-size: {keyword}; \
                 max-block-size: {keyword}"
            )),
            [const { Auto }; 4],
            "{keyword}"
        );
    }
}

#[test]
fn margin_box_logical_limits_compete_with_the_physical_limit_on_their_axis() {
    use ComputedLengthPercentageOrAuto::{Auto, Px};
    let limits = |margin_box: &str| {
        margin_box_limits(&format!(
            "@page {{ @top-left {{ content: 'X'; {margin_box} }} }}"
        ))
    };
    assert_eq!(
        limits("min-inline-size: 5px; min-width: 10px"),
        [Px(10.0), Auto, Auto, Auto]
    );
    assert_eq!(
        limits("min-width: 10px; min-inline-size: 5px"),
        [Px(5.0), Auto, Auto, Auto]
    );
    assert_eq!(
        limits("max-width: 10px; max-inline-size: 5px"),
        [Auto, Auto, Px(5.0), Auto]
    );
    assert_eq!(
        limits("max-height: 10px; max-block-size: 5px"),
        [Auto, Auto, Auto, Px(5.0)]
    );
    assert_eq!(
        limits("max-block-size: 5px; max-height: 10px"),
        [Auto, Auto, Auto, Px(10.0)]
    );
    assert_eq!(
        limits("writing-mode: vertical-rl; min-height: 10px; min-inline-size: 5px"),
        [Auto, Px(5.0), Auto, Auto]
    );
    assert_eq!(
        limits("writing-mode: vertical-rl; max-width: 10px; max-block-size: 5px"),
        [Auto, Auto, Px(5.0), Auto]
    );
    // Importance decides before the order does.
    assert_eq!(
        limits("max-inline-size: 5px !important; max-width: 10px"),
        [Auto, Auto, Px(5.0), Auto]
    );
    // A value that is invalid at computed-value time takes its place in the
    // order and computes to the initial value.
    assert_eq!(
        limits("max-width: 10px; max-inline-size: var(--missing)"),
        [const { Auto }; 4]
    );
    assert_eq!(
        limits("max-inline-size: 5px; max-width: var(--missing)"),
        [const { Auto }; 4]
    );
}

/// The `key` declaration of the `@page` context of `css` over a root whose
/// limits are `LIMITED_PAGE`.
fn declared_limit(css: &str, key: PropertyKey) -> Option<PropertyValue> {
    let root = ComputedValues {
        min_width: ComputedLengthPercentageOrAuto::Px(30.0),
        min_height: ComputedLengthPercentageOrAuto::Px(20.0),
        max_width: ComputedLengthPercentageOrAuto::Px(300.0),
        max_height: ComputedLengthPercentageOrAuto::Px(200.0),
        ..ComputedValues::initial()
    };
    page(&format!("@page {{ {css} }}"), &root)
        .declarations()
        .get(&key)
        .cloned()
}

#[test]
fn page_context_logical_limits_take_the_css_wide_keywords() {
    let length = |px| LengthOrAuto::Length(Length::Px(px));
    let keywords = "min-inline-size: inherit; max-inline-size: inherit; max-block-size: inherit";
    assert_eq!(
        declared_limit(keywords, PropertyKey::MinInlineSize),
        Some(PropertyValue::MinInlineSize(length(30.0)))
    );
    assert_eq!(
        declared_limit(keywords, PropertyKey::MaxInlineSize),
        Some(PropertyValue::MaxInlineSize(length(300.0)))
    );
    assert_eq!(
        declared_limit(keywords, PropertyKey::MaxBlockSize),
        Some(PropertyValue::MaxBlockSize(length(200.0)))
    );
    let vertical = format!("writing-mode: vertical-rl; {keywords}");
    assert_eq!(
        declared_limit(&vertical, PropertyKey::MinInlineSize),
        Some(PropertyValue::MinInlineSize(length(20.0)))
    );
    assert_eq!(
        declared_limit(&vertical, PropertyKey::MaxInlineSize),
        Some(PropertyValue::MaxInlineSize(length(200.0)))
    );
    assert_eq!(
        declared_limit(&vertical, PropertyKey::MaxBlockSize),
        Some(PropertyValue::MaxBlockSize(length(300.0)))
    );
    for keyword in ["initial", "unset"] {
        assert_eq!(
            declared_limit(
                &format!("max-inline-size: 5px; max-inline-size: {keyword}"),
                PropertyKey::MaxInlineSize
            ),
            Some(PropertyValue::MaxInlineSize(LengthOrAuto::Auto)),
            "{keyword}"
        );
    }
}

#[test]
fn comparison_residue_detector_sees_relative_leaves_but_accepts_absolutized_trees() {
    let mut input = cssparser::ParserInput::new("min(3em, calc(1em + 5%))");
    let specified =
        crate::property::LengthMath::parse(&mut cssparser::Parser::new(&mut input)).unwrap();
    let raw = PropertyValue::Width(LengthOrAuto::Math(specified.clone()));
    assert_eq!(specified_layer_residue(&raw), Some("Math non-px length"));
    let computed = crate::resolve_size_length_percentage_or_auto(
        LengthOrAuto::Math(specified),
        ComputedLength(10.0),
        None,
        &ResolveContext::new(ComputedLength(16.0)),
    );
    let ComputedLengthPercentageOrAuto::Math(computed) = computed else {
        panic!("percentage must survive")
    };
    let lifted = PropertyValue::Width(LengthOrAuto::Math(
        crate::property::LengthMath::from_computed(&computed),
    ));
    assert_eq!(specified_layer_residue(&lifted), None);
}

#[test]
fn white_space_rollback_clears_defaulting_keywords_in_page_and_margin_boxes() {
    for before in ["initial", "inherit", "unset"] {
        for rollback in ["revert", "revert-layer"] {
            let mut tree = RuleTree::empty();
            tree.add_stylesheet(
                "@page { white-space: pre; @top-left { content: 'x'; white-space: pre } }",
                Origin::UserAgent,
            );
            tree.add_stylesheet(
                &format!(
                    "@page {{ white-space: {before}; white-space: {rollback}; \
                 @top-left {{ content: 'x'; white-space: {before}; white-space: {rollback} }} }}"
                ),
                Origin::Author,
            );
            let root = ComputedValues::initial();
            let page = cascade_page(
                &tree,
                &PageContextQuery::default(),
                PageInheritance::FromRoot(&root),
            );
            let page_style = &page.page_style.as_ref().unwrap().computed;
            let margin = page.cascade_margin_box(PageMarginBoxSlot::TopLeft).unwrap();
            let margin_style = page.margin_box_style(&margin, None);
            for style in [page_style, &margin_style] {
                assert_eq!(
                    (
                        style.effective_white_space_collapse,
                        style.effective_text_wrap_mode
                    ),
                    (WhiteSpaceCollapse::Preserve, TextWrapMode::Nowrap),
                    "{before} then {rollback}"
                );
            }
        }
    }
}

#[test]
fn white_space_layer_rollback_restores_page_and_margin_halves() {
    for important in ["", " !important"] {
        let css = format!(
            "@layer base, top; \
             @layer base {{ @page {{ white-space: pre-line; \
               @top-left {{ content: 'x'; white-space: var(--ws, pre) }} }} }} \
             @layer top {{ @page {{ white-space: initial{important}; white-space: revert-layer{important}; \
               @top-left {{ white-space: initial{important}; white-space: revert-layer{important}; text-wrap-mode: wrap{important} }} }} }}"
        );
        let result = page(&css, &ComputedValues::initial());
        let page_style = &result.page_style.as_ref().unwrap().computed;
        assert_eq!(
            (
                page_style.effective_white_space_collapse,
                page_style.effective_text_wrap_mode
            ),
            (WhiteSpaceCollapse::PreserveBreaks, TextWrapMode::Wrap)
        );
        let rule = result
            .cascade_margin_box(PageMarginBoxSlot::TopLeft)
            .unwrap();
        let margin = result.margin_box_style(&rule, None);
        assert_eq!(
            (
                margin.effective_white_space_collapse,
                margin.effective_text_wrap_mode
            ),
            (WhiteSpaceCollapse::Preserve, TextWrapMode::Wrap)
        );
    }
}

#[test]
fn white_space_longhands_roll_back_independently_in_page_and_margin() {
    for value in ["pre", "var(--ws, pre)"] {
        for (longhand, expected) in [
            (
                "text-wrap-mode",
                (WhiteSpaceCollapse::Preserve, TextWrapMode::Wrap),
            ),
            (
                "white-space-collapse",
                (WhiteSpaceCollapse::Collapse, TextWrapMode::Nowrap),
            ),
        ] {
            let mut tree = RuleTree::empty();
            tree.add_stylesheet(
                "@page { white-space: normal; @top-left { content: 'x'; white-space: normal } }",
                Origin::UserAgent,
            );
            tree.add_stylesheet(&format!("@page {{ white-space: {value}; {longhand}: revert; @top-left {{ white-space: {value}; {longhand}: revert }} }}"), Origin::Author);
            let root = ComputedValues::initial();
            let result = cascade_page(
                &tree,
                &PageContextQuery::default(),
                PageInheritance::FromRoot(&root),
            );
            let page_style = &result.page_style.as_ref().unwrap().computed;
            let rule = result
                .cascade_margin_box(PageMarginBoxSlot::TopLeft)
                .unwrap();
            let margin = result.margin_box_style(&rule, None);
            for style in [page_style, &margin] {
                assert_eq!(
                    (
                        style.effective_white_space_collapse,
                        style.effective_text_wrap_mode
                    ),
                    expected
                );
            }
        }
    }
}

#[test]
fn reconstructed_margin_white_space_declarations_expand_before_cascade() {
    for value in ["pre", "var(--ws, pre)"] {
        let result = page(
            &format!("@page {{ @top-left {{ content: 'x'; white-space: {value} }} }}"),
            &ComputedValues::initial(),
        );
        let mut raw = result.margin_boxes().to_vec();
        for rule in &mut raw {
            rule.declarations.retain(|d| {
                !matches!(
                    d.key,
                    PropertyKey::WhiteSpaceCollapse | PropertyKey::TextWrap
                )
            });
        }
        let merged =
            PageMarginBoxCascadeResult::cascade_matching(&raw, PageMarginBoxSlot::TopLeft).unwrap();
        let style = result.margin_box_style(&merged, None);
        assert_eq!(
            (
                style.effective_white_space_collapse,
                style.effective_text_wrap_mode
            ),
            (WhiteSpaceCollapse::Preserve, TextWrapMode::Nowrap)
        );
    }
}

#[test]
fn white_space_var_fallbacks_and_invalid_halves_in_page_and_margin() {
    let root = ComputedValues {
        white_space_collapse: WhiteSpaceCollapse::Discard,
        effective_white_space_collapse: WhiteSpaceCollapse::Discard,
        text_wrap: TextWrapMode::Wrap,
        effective_text_wrap_mode: TextWrapMode::Wrap,
        ..ComputedValues::initial()
    };
    for (css, expected) in [
        (
            "white-space: var(--missing, inherit)",
            (WhiteSpaceCollapse::Discard, TextWrapMode::Wrap),
        ),
        (
            "white-space: var(--missing, unset)",
            (WhiteSpaceCollapse::Discard, TextWrapMode::Wrap),
        ),
        (
            "white-space: var(--missing, initial)",
            (WhiteSpaceCollapse::Collapse, TextWrapMode::Wrap),
        ),
        (
            "white-space: initial; white-space: var(--missing, revert)",
            (WhiteSpaceCollapse::Preserve, TextWrapMode::Nowrap),
        ),
        (
            "white-space: initial; white-space: var(--missing, revert-layer)",
            (WhiteSpaceCollapse::Preserve, TextWrapMode::Nowrap),
        ),
        (
            "white-space: var(--missing); text-wrap-mode: revert",
            (WhiteSpaceCollapse::Discard, TextWrapMode::Nowrap),
        ),
        (
            "white-space: var(--missing); text-wrap-mode: nowrap",
            (WhiteSpaceCollapse::Discard, TextWrapMode::Nowrap),
        ),
        (
            "text-wrap-mode: nowrap; white-space: var(--missing)",
            (WhiteSpaceCollapse::Discard, TextWrapMode::Wrap),
        ),
    ] {
        let mut tree = RuleTree::empty();
        tree.add_stylesheet(
            "@page { white-space: pre; @top-left { content: 'x'; white-space: pre } }",
            Origin::UserAgent,
        );
        tree.add_stylesheet(
            &format!("@page {{ {css}; @top-left {{ {css} }} }}"),
            Origin::Author,
        );
        let result = cascade_page(
            &tree,
            &PageContextQuery::default(),
            PageInheritance::FromRoot(&root),
        );
        let page_style = &result.page_style.as_ref().unwrap().computed;
        let rule = result
            .cascade_margin_box(PageMarginBoxSlot::TopLeft)
            .unwrap();
        let margin = result.margin_box_style(&rule, None);
        for style in [page_style, &margin] {
            assert_eq!(
                (
                    style.effective_white_space_collapse,
                    style.effective_text_wrap_mode
                ),
                expected,
                "{css}"
            );
        }
    }
}

/// A worst-case flow-relative border axis shorthand sample for `key`: an
/// `em` width on both edges.
fn border_axis_sample(key: PropertyKey) -> PropertyValue {
    let border = Border {
        width: Length::Em(1.0),
        style: BorderStyle::Solid,
        color: BorderColor::CurrentColor,
    };
    PropertyValue::border_axis(key, StartEnd::both(border)).expect("a border axis key")
}
