use super::*;

/// Every keyword a table serializes must parse back to the same variant,
/// case-insensitively, and no two variants may share a keyword.
macro_rules! assert_keyword_round_trip {
    ($($ty:ident),+ $(,)?) => {$(
        let mut seen = std::collections::HashSet::new();
        for &value in $ty::ALL {
            let css = value.as_css_str();
            assert!(seen.insert(css), "{} repeats {css:?}", stringify!($ty));
            assert_eq!($ty::from_css_ident(css), Some(value), "{css}");
            assert_eq!($ty::from_css_ident(&css.to_ascii_uppercase()), Some(value), "{css}");
        }
        assert_eq!($ty::from_css_ident("not-a-keyword"), None);
    )+};
}

#[test]
fn keyword_tables_round_trip_through_their_parsers() {
    assert_keyword_round_trip!(
        BackgroundAttachment,
        BackgroundRepeatKeyword,
        BorderCollapseValue,
        BorderImageRepeatKeyword,
        BorderStyle,
        BoxSizing,
        BreakBetween,
        BreakInside,
        CaptionSideValue,
        BoxDecorationBreak,
        ClearValue,
        ColumnFillValue,
        ColumnSpanValue,
        ColumnWrapValue,
        MaskBox,
        MaskComposite,
        MaskMode,
        ContentPart,
        ContentPosition,
        ContentTextKeyword,
        Direction,
        DisplayValue,
        EmptyCellsValue,
        FlexDirectionValue,
        FlexWrapValue,
        FillRule,
        FloatValue,
        FontKerning,
        FontOpticalSizing,
        FontStyle,
        FontVariantCaps,
        FontVariantEmoji,
        FontVariantLigatures,
        FontVariantPosition,
        GeometryBox,
        HorizontalSide,
        Hyphens,
        ImageRendering,
        Isolation,
        LineBreak,
        ListStylePosition,
        MixBlendMode,
        ObjectFit,
        OutlineStyle,
        OverflowValue,
        OverflowWrap,
        QuoteKeyword,
        RadialExtent,
        RadialShape,
        RubyPosition,
        RuleBreak,
        RuleOverlap,
        RuleVisibilityItems,
        TableLayoutValue,
        TextAlign,
        TextAlignAll,
        TextAlignLast,
        TextCombineUpright,
        TextOverflowValue,
        TextDecorationSkipInk,
        TextDecorationStyle,
        TextGroupAlign,
        TextJustify,
        TextOrientation,
        TextSpacingTrim,
        TextWrapMode,
        TextWrapStyle,
        TransformBox,
        UnicodeBidi,
        StringFetchMode,
        VerticalSide,
        Visibility,
        WhiteSpace,
        WhiteSpaceCollapse,
        WordBreak,
        WritingMode,
    );
}

#[test]
fn multi_token_keyword_tables_round_trip_through_the_property_parser() {
    for &value in HangingPunctuation::ALL {
        assert_eq!(
            parse_entire(value.as_css_str(), "hanging-punctuation"),
            Some(PropertyValue::HangingPunctuation(value)),
            "{}",
            value.as_css_str()
        );
    }
    for &value in TextTransform::ALL {
        assert_eq!(
            parse_entire(value.as_css_str(), "text-transform"),
            Some(PropertyValue::TextTransform(value)),
            "{}",
            value.as_css_str()
        );
    }
    for &value in VisualBox::ALL {
        assert_eq!(
            parse_entire(value.as_css_str(), "background-clip"),
            Some(PropertyValue::BackgroundClip(Arc::from([value]))),
            "{}",
            value.as_css_str()
        );
    }
    for &value in WordSpaceTransform::ALL {
        assert_eq!(
            parse_entire(value.as_css_str(), "word-space-transform"),
            Some(PropertyValue::WordSpaceTransform(value)),
            "{}",
            value.as_css_str()
        );
    }
}

#[test]
fn sideways_modes_have_a_vertical_inline_axis() {
    for (mode, expected) in [
        (WritingMode::HorizontalTb, false),
        (WritingMode::VerticalRl, true),
        (WritingMode::VerticalLr, true),
        (WritingMode::SidewaysRl, true),
        (WritingMode::SidewaysLr, true),
    ] {
        assert_eq!(mode.is_vertical(), expected);
    }
}
