use super::*;
use crate::computed::{ContentSizeKeyword, INITIAL_FONT_SIZE_PX};
use crate::property::HyphenateLimitCharsValue;
use crate::property::TextShadowColor;
use crate::property::{
    FontFeatureSetting, FontFeatureSettings, FontSynthesisStyle, FontVariantEastAsianVariant,
    FontVariantEastAsianWidth, FontVariationSetting, FontVariationSettings, GeometryBox,
};
use crate::resolve::ComputedLengthPercentageOrCalc;
use crate::resolve::{
    ComputedBorder, ComputedBorderRadius, ComputedBoxShadowItem, ComputedContainIntrinsicSize,
    ComputedFlexBasis, ComputedGridTemplateTracks, ComputedGridTrackBreadth, ComputedGridTrackList,
    ComputedGridTrackListComponent, ComputedGridTrackSize, ComputedLengthPercentage,
    ComputedLengthPercentageOrAuto, ComputedLengthPercentageOrNormal, ComputedLetterSpacing,
    ComputedLineHeight, ComputedOutline, ComputedTabSize, ComputedTextDecorationInset,
    ComputedTextIndent, ComputedTextShadow, ComputedTextUnderlineOffset,
};

/// Shared context with `root_font_size` = 16px.
const CTX: ResolveContext = ResolveContext {
    root_font_size: ComputedLength(INITIAL_FONT_SIZE_PX),
    root_line_height: None,
    ch_advance: None,
    viewport_width: 480.0,
    viewport_height: 288.0,
    vertical_root: false,
    border_width_device_scale: None,
    current_color_modern: false,
};

/// Fixture passed as `parent: &ComputedValues` to `finalize`, with only its font size changed
/// (replacing the old `PARENT_FS: ComputedLength`). `text_align` and `direction` are irrelevant
/// to these phase 2/3 length tests, so they retain their initial values (`Start` / `Ltr`).
fn parent_with_font_size(px: f32) -> ComputedValues {
    ComputedValues {
        font_size: ComputedLength(px),
        ..ComputedValues::initial()
    }
}

/// The specified initial values finalize to the computed initial values.
#[test]
fn initial_specified_finalizes_to_initial_computed() {
    assert_eq!(
        SpecifiedValues::initial().finalize(&ComputedValues::initial(), &ResolveContext::initial()),
        ComputedValues::initial(),
    );
}

/// The specified initial border has `medium` (3px) / `none` / `currentcolor`; style gating
/// reduces its width to 0px in the computed layer (CSS Backgrounds 3 §3.3: "Computed value: …
/// zero if the border style is `none` or `hidden`").
#[test]
fn initial_border_width_is_gated_to_zero_at_computed_layer() {
    assert_eq!(SpecifiedValues::initial().border.top.width, Length::Px(3.0));
    assert_eq!(
        ComputedValues::initial().border.top.width,
        ComputedLength::ZERO
    );
}

/// CSS Color 4 §3.3: phase 3 ([`SpecifiedValues::finalize`]) clamps out-of-range specified
/// `opacity` to `[0, 1]`. Like the border style gating tested above, this preserves the specified
/// value and transforms it at the computed layer. The `opacity_*` tests in `mod@crate::cascade`
/// also check this end-to-end through the real cascade.
#[test]
fn opacity_out_of_range_specified_clamps_at_finalize() {
    let over = SpecifiedValues {
        opacity: 2.0,
        ..SpecifiedValues::initial()
    };
    assert_eq!(
        over.finalize(&ComputedValues::initial(), &ResolveContext::initial())
            .opacity,
        1.0
    );
    let under = SpecifiedValues {
        opacity: -0.5,
        ..SpecifiedValues::initial()
    };
    assert_eq!(
        under
            .finalize(&ComputedValues::initial(), &ResolveContext::initial())
            .opacity,
        0.0
    );
}

/// CSS Compositing and Blending Level 1 §3.4.1/§3.4.2: both are always keywords and pass through
/// `finalize` unchanged; neither needs range clamping like `opacity`.
#[test]
fn isolation_and_mix_blend_mode_pass_through_finalize_unchanged() {
    let specified = SpecifiedValues {
        isolation: Isolation::Isolate,
        mix_blend_mode: MixBlendMode::Multiply,
        ..SpecifiedValues::initial()
    };
    let computed = specified.finalize(&ComputedValues::initial(), &ResolveContext::initial());
    assert_eq!(computed.isolation, Isolation::Isolate);
    assert_eq!(computed.mix_blend_mode, MixBlendMode::Multiply);
}

/// CSS Masking Level 1 §7.1/§5.1: both always specified-layer data
/// (`MaskImage`/`ClipPath` doc's scope notes) — `finalize` moves the
/// value through unchanged, same shape as
/// `isolation_and_mix_blend_mode_pass_through_finalize_unchanged`
/// above.
#[test]
fn mask_image_and_clip_path_pass_through_finalize_unchanged() {
    let specified = SpecifiedValues {
        mask_image: Some(std::sync::Arc::from([MaskImage::Url("mask.svg".into())])),
        clip_path: ClipPath::GeometryBox(GeometryBox::PaddingBox),
        ..SpecifiedValues::initial()
    };
    let computed = specified.finalize(&ComputedValues::initial(), &ResolveContext::initial());
    assert_eq!(
        computed.mask_layers[0].image,
        MaskImage::Url("mask.svg".into())
    );
    assert_eq!(
        computed.clip_path,
        ClipPath::GeometryBox(GeometryBox::PaddingBox)
    );
}

/// CSS Transforms Level 1 §4 / CSS Filter Effects Level 1 §5: both
/// always specified-layer data (`TransformFunction`/`FilterFunction`
/// doc's scope notes) — `finalize` moves the value through unchanged,
/// same shape as
/// `mask_image_and_clip_path_pass_through_finalize_unchanged` above.
#[test]
fn transform_and_filter_pass_through_finalize_unchanged() {
    let transform = Arc::new(vec![TransformFunction::TranslateX(
        LengthPercentageOrCalc::Length(Length::Em(2.0)),
    )]);
    let filter = Arc::new(vec![FilterFunction::Blur(Length::Px(3.0))]);
    let specified = SpecifiedValues {
        transform: transform.clone(),
        filter: filter.clone(),
        backdrop_filter: filter.clone(),
        ..SpecifiedValues::initial()
    };
    let computed = specified.finalize(&ComputedValues::initial(), &ResolveContext::initial());
    // Only the length part of `transform` is absolutized: 2em becomes 32px against this node's
    // 16px font size. `filter` passes through "as specified".
    assert_eq!(
        computed.transform,
        Arc::new(vec![crate::resolve::ComputedTransformFunction::TranslateX(
            crate::resolve::ComputedLengthPercentageOrCalc::Px(32.0)
        )])
    );
    assert_eq!(computed.filter, filter);
    assert_eq!(computed.backdrop_filter, filter);
}

/// CSS Transforms Level 2 §6: translate, rotate and scale apply, in that order, before the
/// `transform` list, so the used list starts with them; `own_transform` is `transform` alone.
#[test]
fn individual_transforms_lead_the_used_transform_list() {
    use crate::resolve::ComputedTransformFunction as F;
    let specified = SpecifiedValues {
        transform: Arc::new(vec![TransformFunction::SkewX(crate::property::Angle(10.0))]),
        scale: Some(TransformFunction::Scale(2.0, 3.0)),
        translate: Some(TransformFunction::Translate(
            LengthPercentageOrCalc::Length(Length::Em(1.0)),
            LengthPercentageOrCalc::Length(Length::Percent(50.0)),
        )),
        ..SpecifiedValues::initial()
    };
    let computed = specified.finalize(&ComputedValues::initial(), &ResolveContext::initial());
    let translate = F::Translate(
        ComputedLengthPercentageOrCalc::Px(16.0),
        ComputedLengthPercentageOrCalc::Percent(50.0),
    );
    assert_eq!(computed.translate, Some(translate));
    assert_eq!(computed.rotate, None);
    assert_eq!(
        computed.transform.as_slice(),
        &[
            translate,
            F::Scale(2.0, 3.0),
            F::SkewX(crate::property::Angle(10.0))
        ]
    );
    assert_eq!(
        computed.own_transform(),
        &[F::SkewX(crate::property::Angle(10.0))]
    );

    let only_rotate = SpecifiedValues {
        rotate: Some(TransformFunction::Rotate(crate::property::Angle(90.0))),
        ..SpecifiedValues::initial()
    }
    .finalize(&ComputedValues::initial(), &ResolveContext::initial());
    assert_eq!(
        only_rotate.transform.as_slice(),
        &[F::Rotate(crate::property::Angle(90.0))]
    );
    assert!(only_rotate.own_transform().is_empty());
}

// -----------------------------------------------------------------
// inherit_from — inherited versus non-inherited properties
// -----------------------------------------------------------------

fn parent_fixture() -> ComputedValues {
    ComputedValues {
        color: CssColor {
            r: 200,
            g: 100,
            b: 50,
            a: 255,
        },
        color_modern: true,
        background_color_expression: None,
        background_color: CssColor {
            r: 10,
            g: 20,
            b: 30,
            a: 255,
        },
        font_family: Arc::new(vec![crate::property::FontFamilyName::generic("sans-serif")]),
        font_size: ComputedLength(24.0),
        font_size_keyword: None,
        font_size_keyword_basis: ComputedLength(24.0),
        font_weight: 700.0,
        line_height: ComputedLineHeight::Number(1.5),
        normal_line_height: None,
        display: DisplayValue::Block,
        list_style_type: ListStyleType::Named(SmolStr::new("upper-roman")),
        list_style_position: ListStylePosition::Inside,
        list_style_image: BackgroundImage::Url("marker.png".into()),
        counter_reset: Arc::new(vec![(
            SmolStr::new("chapter"),
            CounterResetValue::Integer(3),
        )]),
        counter_increment: Arc::new(vec![(SmolStr::new("section"), 2)]),
        counter_set: Arc::new(vec![(SmolStr::new("page"), 5)]),
        content: empty_content_list(),
        string_set: empty_string_set_entries(),
        running_templates: vec![RunningTemplate::new("hdr")],
        text_align: TextAlign::Center,
        hanging_punctuation: HangingPunctuation::First,
        text_autospace: TextAutospace::NoAutospace,
        word_space_transform: WordSpaceTransform::SpaceAutoPhrase,
        text_spacing_trim: TextSpacingTrim::TrimBoth,
        text_justify: TextJustify::InterWord,
        text_align_last: TextAlignLast::Justify,
        direction: Direction::Rtl,
        // `VerticalRl` — non-initial. This helper feeds
        // `SpecifiedValues::inherit_from`, which copies the preserved CSSOM
        // keyword from `cssom_writing_mode`; renderer normalization happens
        // later in `SpecifiedValues::absolutize_with`.
        writing_mode: WritingMode::VerticalRl,
        cssom_writing_mode: WritingMode::VerticalRl,
        multicol_flow: true,
        height_keyword: Some(ContentSizeKeyword::FitContent),
        horizontal_children: true,
        horizontal_block_children: false,
        ruby_writing_mode: WritingMode::VerticalLr,
        ruby_position: RubyPosition::Under,
        text_indent: ComputedTextIndent::Px(9.0),
        text_indent_hanging: true,
        text_indent_each_line: false,
        padding: Sides::all(ComputedLengthPercentageOrCalc::Px(7.0).into()),
        margin: Sides::all(ComputedLengthPercentageOrAuto::Px(12.0)),
        border: Sides::all(ComputedBorder {
            width: ComputedLength(5.0),
            style: BorderStyle::Solid,
            color: BorderColor::Resolved(CssColor::BLACK),
        }),
        border_radius: ComputedBorderRadius {
            top_left: crate::resolve::ComputedLengthPercentageOrCalc::Px(1.0).into(),
            top_right: crate::resolve::ComputedLengthPercentageOrCalc::Px(2.0).into(),
            bottom_right: crate::resolve::ComputedLengthPercentageOrCalc::Px(3.0).into(),
            bottom_left: crate::resolve::ComputedLengthPercentageOrCalc::Px(4.0).into(),
            shape: [crate::property::CornerShape::Round; 4],
        },
        box_shadow: Arc::new(vec![ComputedBoxShadowItem {
            offset_x: ComputedLength(1.0),
            offset_y: ComputedLength(2.0),
            blur_radius: ComputedLength(3.0),
            spread_radius: ComputedLength(4.0),
            color: TextShadowColor::Resolved(CssColor::BLACK),
            inset: false,
        }]),
        outline: ComputedOutline {
            width: ComputedLength(4.0),
            style: OutlineStyle::Solid,
            color: OutlineColor::Resolved(CssColor::BLACK),
        },
        outline_offset: ComputedLength(5.0),
        overflow_clip_margin: crate::resolve::ComputedOverflowClipMargin {
            visual_box: Some(VisualBox::ContentBox),
            offset: ComputedLength(3.0),
        },
        width: ComputedLengthPercentageOrAuto::Px(200.0),
        height: ComputedLengthPercentageOrAuto::Px(200.0),
        max_width: ComputedLengthPercentageOrAuto::Auto,
        max_height: ComputedLengthPercentageOrAuto::Auto,
        min_width: ComputedLengthPercentageOrAuto::Auto,
        min_height: ComputedLengthPercentageOrAuto::Auto,
        min_block_size: None,
        vertical_logical_size: None,
        top: ComputedLengthPercentageOrAuto::Px(10.0),
        right: ComputedLengthPercentageOrAuto::Px(20.0),
        bottom: ComputedLengthPercentageOrAuto::Px(30.0),
        left: ComputedLengthPercentageOrAuto::Px(40.0),
        position: PositionValue::Relative,
        box_sizing: BoxSizing::BorderBox,
        overflow: OverflowXY {
            x: OverflowValue::Hidden,
            y: OverflowValue::Scroll,
        },
        text_decoration_line: TextDecorationLine::UNDERLINE,
        text_decoration_style: TextDecorationStyle::Wavy,
        text_decoration_color: TextDecorationColor::Resolved(CssColor::BLACK),
        text_decoration_thickness: crate::resolve::ComputedTextDecorationThickness::Length(
            ComputedLength(6.0),
        ),
        text_decoration_skip_ink: TextDecorationSkipInk::All,
        text_decoration_skip_spaces: TextDecorationSkipSpaces::End,
        text_decoration_inset: ComputedTextDecorationInset::Lengths {
            start: ComputedLength(3.0),
            end: ComputedLength(4.0),
        },
        text_underline_offset: ComputedTextUnderlineOffset::Length(ComputedLength(5.0)),
        text_underline_position: TextUnderlinePosition {
            from_font: true,
            under: false,
            left: false,
            right: true,
        },
        text_emphasis_position: TextEmphasisPosition::Position {
            vertical: TextEmphasisVEdge::Under,
            horizontal: Some(TextEmphasisHEdge::Left),
        },
        text_emphasis_style: TextEmphasisStyle::String(SmolStr::new("*")),
        text_emphasis_color: TextDecorationColor::Resolved(CssColor {
            r: 12,
            g: 34,
            b: 56,
            a: 255,
        }),
        vertical_align: VerticalAlign::Sub,
        font_style: FontStyle::Italic,
        font_kerning: FontKerning::Normal,
        font_optical_sizing: FontOpticalSizing::None,
        font_variant_emoji: FontVariantEmoji::Text,
        font_language_override: FontLanguageOverride::String(SmolStr::new("ENG")),
        font_variant_ligatures: FontVariantLigatures::NoHistoricalLigatures,
        font_synthesis: FontSynthesisValue {
            weight: false,
            style: FontSynthesisStyle::ObliqueOnly,
            small_caps: true,
            position: false,
        },
        font_variant_position: FontVariantPosition::Super,
        font_palette: FontPaletteValue::Palette(SmolStr::new("--parent")),
        font_variant_numeric: FontVariantNumeric {
            oldstyle_nums: true,
            tabular_nums: true,
            stacked_fractions: true,
            ordinal: true,
            slashed_zero: true,
            ..FontVariantNumeric::initial()
        },
        font_variant_east_asian: FontVariantEastAsian {
            variant: Some(FontVariantEastAsianVariant::Jis78),
            width: Some(FontVariantEastAsianWidth::ProportionalWidth),
            ruby: true,
        },
        font_variation_settings: FontVariationSettings::Settings(
            vec![FontVariationSetting {
                tag: SmolStr::new("wght"),
                value: 640.0,
            }]
            .into(),
        ),
        font_feature_settings: FontFeatureSettings::Features(
            vec![FontFeatureSetting {
                tag: *b"kern",
                value: 0,
            }]
            .into(),
        ),
        font_variant_caps: FontVariantCaps::SmallCaps,
        text_transform: TextTransform::Uppercase,
        text_combine_upright: TextCombineUpright::All,
        text_orientation: TextOrientation::Sideways,
        unicode_bidi: UnicodeBidi::IsolateOverride,
        visibility: Visibility::Hidden,
        image_rendering: ImageRendering::Pixelated,
        z_index: ZIndexValue::Integer(3),
        word_break: WordBreak::KeepAll,
        line_break: LineBreak::Auto,
        overflow_wrap: OverflowWrap::Anywhere,
        letter_spacing: ComputedLength(2.0),
        letter_spacing_computed: ComputedLetterSpacing::Px(2.0),
        word_spacing: ComputedLength(4.0),
        word_spacing_computed: ComputedLetterSpacing::Px(4.0),
        tab_size: ComputedTabSize::Length(ComputedLength(11.0)),
        break_before: BreakBetween::Page,
        break_after: BreakBetween::AvoidPage,
        break_inside: BreakInside::AvoidPage,
        float: FloatValue::Left,
        clear: ClearValue::Both,
        white_space: WhiteSpace::Pre,
        white_space_collapse: WhiteSpaceCollapse::PreserveBreaks,
        text_wrap: TextWrapMode::Nowrap,
        text_wrap_style: TextWrapStyle::Stable,
        effective_white_space_collapse: WhiteSpaceCollapse::PreserveBreaks,
        effective_text_wrap_mode: TextWrapMode::Nowrap,
        hyphens: Hyphens::None,
        hyphenate_character: HyphenateCharacter::String("—".into()),
        hyphenate_limit_chars: HyphenateLimitChars {
            total: HyphenateLimitCharsValue::Integer(7),
            before: HyphenateLimitCharsValue::Integer(2),
            after: HyphenateLimitCharsValue::Integer(1),
        },
        flex_direction: FlexDirectionValue::Column,
        flex_wrap: FlexWrapValue::Wrap,
        flex_grow: 2.0,
        flex_shrink: 3.0,
        flex_basis: ComputedFlexBasis::Px(50.0),
        order: 5,
        justify_content: ContentAlignmentValue::SpaceBetween,
        align_content: ContentAlignmentValue::Center,
        align_items: SelfAlignmentValue::FlexEnd,
        align_self: AlignSelfValue::Value(SelfAlignmentValue::Center),
        row_gap: ComputedLengthPercentageOrNormal::Px(6.0),
        column_gap: ComputedLengthPercentageOrNormal::Percent(10.0),
        contain_intrinsic_width: ComputedContainIntrinsicSize {
            auto: true,
            length: Some(ComputedLength(7.0)),
        },
        contain_intrinsic_height: ComputedContainIntrinsicSize {
            auto: false,
            length: Some(ComputedLength(9.0)),
        },
        quotes: Arc::new(vec![(SmolStr::new("«"), SmolStr::new("»"))]),
        quotes_auto: false,
        text_shadow: Arc::new(vec![ComputedTextShadow {
            offset_x: ComputedLength(1.0),
            offset_y: ComputedLength(2.0),
            blur_radius: ComputedLength(3.0),
            color: TextShadowColor::Resolved(CssColor::BLACK),
        }]),
        grid_template_columns: ComputedGridTemplateTracks::List(Arc::new(ComputedGridTrackList {
            line_names: vec![vec![], vec![]],
            components: vec![ComputedGridTrackListComponent::Size(
                ComputedGridTrackSize::Breadth(ComputedGridTrackBreadth::Px(100.0)),
            )],
        })),
        grid_template_rows: ComputedGridTemplateTracks::List(Arc::new(ComputedGridTrackList {
            line_names: vec![vec![], vec![]],
            components: vec![ComputedGridTrackListComponent::Size(
                ComputedGridTrackSize::Breadth(ComputedGridTrackBreadth::Percent(50.0)),
            )],
        })),
        grid_template_areas: GridTemplateAreasValue::Areas(Arc::new(
            crate::property::GridTemplateAreas {
                row_strings: vec!["a".into()],
                areas: vec![crate::property::GridTemplateAreaEntry {
                    name: "a".into(),
                    row_start: 1,
                    row_end: 2,
                    column_start: 1,
                    column_end: 2,
                }],
                row_count: 1,
                column_count: 1,
            },
        )),
        grid_auto_columns: Arc::new(vec![ComputedGridTrackSize::Breadth(
            ComputedGridTrackBreadth::MinContent,
        )]),
        grid_auto_rows: Arc::new(vec![ComputedGridTrackSize::Breadth(
            ComputedGridTrackBreadth::MaxContent,
        )]),
        grid_auto_flow: GridAutoFlowValue::ColumnDense,
        grid_row_start: GridLineValue::Line(2),
        grid_row_end: GridLineValue::Span(3),
        grid_column_start: GridLineValue::Named("foo".into()),
        grid_column_end: GridLineValue::NamedLine("bar".into(), 2),
        justify_items: SelfAlignmentValue::Center,
        justify_self: AlignSelfValue::Value(SelfAlignmentValue::End),
        orphans: 5,
        widows: 7,
        // CSS Backgrounds and Borders 3 §2.4/§2.5/§2.6/§2.7/§2.8/§2.9: these are all
        // non-inherited, so the fixture sets them to non-initial values.
        background_layers: Arc::from([crate::computed::ComputedBackgroundLayer {
            image: BackgroundImage::Url("fixture.png".into()),
            repeat: BackgroundRepeat {
                x: crate::property::BackgroundRepeatKeyword::Round,
                y: crate::property::BackgroundRepeatKeyword::Space,
            },
            attachment: BackgroundAttachment::Fixed,
            clip: VisualBox::ContentBox,
            origin: VisualBox::ContentBox,
            blend_mode: crate::property::MixBlendMode::Multiply,
            size: crate::resolve::ComputedBackgroundSize::Cover,
            position: crate::resolve::ComputedCssPosition {
                horizontal: crate::resolve::ComputedCssPositionOffset::End(
                    ComputedLengthPercentage::Px(5.0),
                ),
                vertical: crate::resolve::ComputedCssPositionOffset::Start(
                    ComputedLengthPercentage::Percent(25.0),
                ),
            },
        }]),
        // A list that does not have one item per layer; non-inherited too.
        background_lists: Some(Arc::new(crate::computed::ComputedBackgroundLists {
            repeat: Some(Arc::from(
                [BackgroundRepeat {
                    x: crate::property::BackgroundRepeatKeyword::Round,
                    y: crate::property::BackgroundRepeatKeyword::Space,
                }; 2],
            )),
            ..Default::default()
        })),
        // CSS Backgrounds 3 §6: non-inherited; use a non-initial value.
        border_image: {
            let mut image = crate::computed::ComputedBorderImage::initial();
            image.source = BackgroundImage::Url("frame.png".into());
            image
        },
        // CSS Images Module Level 3 §5.1/§5.2: both are non-inherited; set values other than the
        // initial `fill` / `50% 50%`.
        object_fit: ObjectFit::Cover,
        object_position: crate::resolve::ComputedCssPosition {
            horizontal: crate::resolve::ComputedCssPositionOffset::Start(
                ComputedLengthPercentage::Px(3.0),
            ),
            vertical: crate::resolve::ComputedCssPositionOffset::End(
                ComputedLengthPercentage::Percent(10.0),
            ),
        },
        // CSS Color 4 §3.3: non-inherited; set a value other than the initial `1`.
        opacity: 0.25,
        // CSS Compositing and Blending Level 1 §3.4.2: non-inherited; set a value other than the
        // initial `auto`.
        isolation: Isolation::Isolate,
        // CSS Fragmentation 3 §5.4: non-inherited; set a value other than the
        // initial `slice`.
        box_decoration_break: crate::property::BoxDecorationBreak::Clone,
        // CSS Compositing and Blending Level 1 §3.4.1: non-inherited; set a value other than the
        // initial `normal`.
        mix_blend_mode: MixBlendMode::Multiply,
        // CSS Containment 2 §2 / CSS Will Change 1 §3: non-inherited.
        contain: crate::property::Contain::CONTENT,
        container_type: crate::property::ContainerType::Size,
        will_change: crate::property::WillChange::TRANSFORM,
        // CSS Masking Level 1 §7.1/§5.1: both are non-inherited; set values other than the
        // initial `none`.
        mask_layers: std::sync::Arc::from([crate::computed::ComputedMaskLayer {
            image: MaskImage::Url("mask.svg".into()),
            ..crate::computed::ComputedMaskLayer::initial()
        }]),
        mask_lists: None,
        clip_path: ClipPath::GeometryBox(GeometryBox::PaddingBox),
        border_shape: crate::property::BorderShape::Shapes(Box::new(
            crate::property::BorderShapes {
                outer: crate::property::BorderShapeItem {
                    shape: crate::property::BasicShape::Circle(crate::property::CircleShape {
                        radius: None,
                        position: None,
                    }),
                    reference: None,
                },
                inner: None,
            },
        )),
        // CSS Shapes 1 §6: all three are non-inherited.
        shape_outside: crate::property::ShapeOutside::Box(crate::property::ShapeBox::BorderBox),
        shape_margin: crate::Length::Px(4.0),
        shape_image_threshold: 0.5,
        transform_origin: ComputedValues::initial().transform_origin,
        transform_origin_z: crate::resolve::ComputedLength(0.0),
        transform_box: crate::property::TransformBox::ViewBox,
        text_box_trim: crate::property::TextBoxTrim::None,
        text_box_edge: crate::property::TextBoxEdge::Auto,
        // CSS Motion Path 1 §2: every offset property is non-inherited;
        // values other than the initial ones.
        offset_path: crate::property::OffsetPath::CoordBox(GeometryBox::ContentBox),
        offset_distance: crate::resolve::ComputedLengthPercentageOrCalc::Percent(25.0),
        offset_position: crate::resolve::ComputedOffsetPosition::Auto,
        offset_anchor: crate::resolve::ComputedOffsetAnchor::Position(
            ComputedValues::initial().transform_origin,
        ),
        offset_rotate: crate::property::OffsetRotate {
            mode: crate::property::OffsetRotateMode::Reverse,
            angle: crate::property::Angle(10.0),
        },
        initial_letter: crate::property::InitialLetter::Letter {
            size: 3.0,
            sink: crate::property::InitialLetterSink::Lines(2),
        },
        // CSS Transforms Level 1 §4/CSS Filter Effects Level 1 §5: both are non-inherited; set
        // values other than the initial `none` (an empty list).
        // The used list leads with the individual transforms below.
        transform: Arc::new(vec![
            crate::resolve::ComputedTransformFunction::Translate(
                crate::resolve::ComputedLengthPercentageOrCalc::Px(1.0),
                crate::resolve::ComputedLengthPercentageOrCalc::Px(2.0),
            ),
            crate::resolve::ComputedTransformFunction::Rotate(crate::property::Angle(30.0)),
            crate::resolve::ComputedTransformFunction::Scale(2.0, 3.0),
            crate::resolve::ComputedTransformFunction::OffsetPath,
            crate::resolve::ComputedTransformFunction::TranslateX(
                crate::resolve::ComputedLengthPercentageOrCalc::Px(48.0),
            ),
        ]),
        // CSS Transforms Level 2 §5.1: non-inherited; set values other than `none`.
        translate: Some(crate::resolve::ComputedTransformFunction::Translate(
            crate::resolve::ComputedLengthPercentageOrCalc::Px(1.0),
            crate::resolve::ComputedLengthPercentageOrCalc::Px(2.0),
        )),
        rotate: Some(crate::resolve::ComputedTransformFunction::Rotate(
            crate::property::Angle(30.0),
        )),
        scale: Some(crate::resolve::ComputedTransformFunction::Scale(2.0, 3.0)),
        filter: Arc::new(vec![FilterFunction::Blur(Length::Px(3.0))]),
        backdrop_filter: Arc::new(vec![FilterFunction::Invert(1.0)]),
        // CSS Tables 3 §4: table-layout is non-inherited; set a value other than the initial `auto`.
        table_layout: TableLayoutValue::Fixed,
        text_overflow: crate::property::TextOverflowValue::Ellipsis,
        line_clamp: crate::property::LineClamp::Lines {
            count: 2,
            ellipsis: true,
        },
        webkit_box_orient: crate::property::WebkitBoxOrient::Vertical,
        gap_rules: crate::computed::ComputedGapRules::INITIAL,
        // CSS Tables 3 §6: border-collapse is inherited; set a value other than the initial `separate`.
        border_collapse: BorderCollapseValue::Collapse,
        // CSS Tables 3 §6.1: border-spacing is inherited; set values other than the initial `0px`
        // on both axes.
        border_spacing: crate::resolve::ComputedBorderSpacing {
            horizontal: crate::resolve::ComputedLength(10.0),
            vertical: crate::resolve::ComputedLength(20.0),
        },
        // CSS Tables 3 §7: caption-side is inherited; set a value other than the initial `top`.
        caption_side: CaptionSideValue::Bottom,
        // CSS Tables 3 §8: empty-cells is inherited; set a value other than the initial `show`.
        empty_cells: EmptyCellsValue::Hide,
        column_rule: crate::resolve::ComputedBorder {
            width: crate::resolve::ComputedLength(7.0),
            style: BorderStyle::Solid,
            color: BorderColor::Resolved(CssColor {
                r: 30,
                g: 40,
                b: 50,
                a: 255,
            }),
        },
        column_count: ColumnCountValue::Count(3),
        column_fill: crate::property::ColumnFillValue::Auto,
        text_group_align: crate::property::TextGroupAlign::Center,
        column_span: crate::property::ColumnSpanValue::All,
        aspect_ratio: crate::property::AspectRatioValue {
            auto: false,
            ratio: Some((16.0, 9.0)),
        },
        column_width: crate::resolve::ComputedColumnWidth::Px(24.0),
        column_height: crate::resolve::ComputedColumnWidth::Px(36.0),
        column_wrap: crate::property::ColumnWrapValue::Wrap,
        custom_properties: crate::computed::empty_custom_properties(),
        local_custom_properties: crate::computed::empty_custom_properties(),
    }
}

#[test]
fn inherit_from_keeps_text_underline_offset_percentage_relative() {
    let mut parent = parent_fixture();
    parent.text_underline_offset = ComputedTextUnderlineOffset::Percent(50.0);
    let child = SpecifiedValues::inherit_from(&parent);
    // CSS Text Decoration 4 §2.8: a percentage inherits as a relative
    // value so it rescales against the child's own font size.
    assert_eq!(
        child.text_underline_offset,
        crate::property::TextUnderlineOffset::Length(Length::Percent(50.0))
    );
}

#[test]
fn inherited_text_underline_offset_calc_keeps_resolved_length_and_relative_percent() {
    let mut parent = parent_fixture();
    parent.font_size = ComputedLength(16.0);
    parent.text_underline_offset =
        ComputedTextUnderlineOffset::Calc(crate::property::CalcLengthPercentage {
            percent: -50.0,
            px: 32.0,
        });
    let mut child = SpecifiedValues::inherit_from(&parent);
    child.font_size = Length::Px(40.0);

    let computed = child.finalize(&parent, &CTX);
    assert_eq!(
        computed.text_underline_offset,
        ComputedTextUnderlineOffset::Calc(crate::property::CalcLengthPercentage {
            percent: -50.0,
            px: 32.0,
        }),
    );
}

#[test]
fn inherit_from_copies_inherited_fields() {
    let parent = parent_fixture();
    let child = SpecifiedValues::inherit_from(&parent);
    assert_eq!(child.color, parent.color);
    assert_eq!(child.font_family, parent.font_family);
    // `inherit_from` calls `parent.font_family.clone()` to increment the Arc reference count. A
    // regression to deep cloning would make ptr_eq false (an `Arc::ptr_eq` behavioral proxy, as
    // in the tests under `mod@crate::cascade`).
    assert!(Arc::ptr_eq(&child.font_family, &parent.font_family));
    assert_eq!(child.font_weight, 700.0);
    // CSS Lists 3 §3: both list-style longhands are inherited.
    assert_eq!(child.list_style_type, parent.list_style_type);
    assert_eq!(child.list_style_position, parent.list_style_position);
    // CSS Text 3 §6.1: text-align is inherited.
    assert_eq!(child.text_align, TextAlign::Center);
    // CSS Text 3 §8.2.1: hanging-punctuation is inherited.
    assert_eq!(child.hanging_punctuation, HangingPunctuation::First);
    // CSS Text 4: text-autospace is inherited.
    assert_eq!(child.text_autospace, TextAutospace::NoAutospace);
    // CSS Text 4: word-space-transform is inherited.
    assert_eq!(
        child.word_space_transform,
        WordSpaceTransform::SpaceAutoPhrase
    );
    // CSS Text Decoration 4: text-decoration-skip-ink is inherited.
    assert_eq!(child.text_decoration_skip_ink, TextDecorationSkipInk::All);
    // CSS Text Decoration 4: text-decoration-skip-spaces is inherited.
    assert_eq!(
        child.text_decoration_skip_spaces,
        TextDecorationSkipSpaces::End
    );
    // CSS Text Decoration 4 §2.7: text-underline-position is inherited.
    assert_eq!(
        child.text_underline_position,
        parent.text_underline_position
    );
    // CSS Text Decoration 4 §3.4: text-emphasis-position is inherited.
    assert_eq!(child.text_emphasis_position, parent.text_emphasis_position);
    // CSS Text 4: text-spacing-trim is inherited.
    assert_eq!(child.text_spacing_trim, TextSpacingTrim::TrimBoth);
    // CSS Writing Modes 4 §2.1: direction is inherited.
    assert_eq!(child.direction, Direction::Rtl);
    // CSS Writing Modes 4 §3.2: writing-mode is inherited. This staging layer
    // (`SpecifiedValues::inherit_from`) copies it verbatim without calling
    // `resolve_writing_mode`. Unlike the analogous assertion in
    // `computed::tests::non_initial_parent`, exact equality is appropriate here (see the
    // `parent_fixture` docs).
    assert_eq!(child.writing_mode, WritingMode::VerticalRl);
    // CSS Fonts 4 §2.4: font-style is inherited.
    assert_eq!(child.font_style, FontStyle::Italic);
    // CSS Fonts 3 `font-kerning` is inherited.
    assert_eq!(child.font_kerning, FontKerning::Normal);
    // CSS Fonts 4 §8.1: `font-optical-sizing` is inherited.
    assert_eq!(child.font_optical_sizing, FontOpticalSizing::None);
    // CSS Fonts 4 §9.3: font-variant-emoji is inherited.
    assert_eq!(child.font_variant_emoji, FontVariantEmoji::Text);
    // CSS Fonts 4 §6.13: font-language-override is inherited.
    assert_eq!(
        child.font_language_override,
        FontLanguageOverride::String(SmolStr::new("ENG"))
    );
    assert_eq!(
        child.font_variant_ligatures,
        FontVariantLigatures::NoHistoricalLigatures
    );
    assert_eq!(
        child.font_synthesis,
        FontSynthesisValue {
            weight: false,
            style: FontSynthesisStyle::ObliqueOnly,
            small_caps: true,
            position: false,
        }
    );
    // CSS Fonts 3 §6.5: font-variant-position is inherited as specified.
    assert_eq!(
        child.font_variation_settings,
        parent.font_variation_settings
    );
    assert_eq!(child.font_feature_settings, parent.font_feature_settings);
    assert_eq!(child.font_variant_position, FontVariantPosition::Super);
    // CSS Fonts 4 §9.1: font-palette is inherited as specified.
    assert_eq!(
        child.font_palette,
        FontPaletteValue::Palette(SmolStr::new("--parent"))
    );
    // CSS Fonts Module Level 3 §6.6: font-variant-caps is inherited.
    assert_eq!(child.font_variant_caps, FontVariantCaps::SmallCaps);
    // CSS Text Module Level 3 §2.1: text-transform is inherited.
    assert_eq!(child.text_transform, TextTransform::Uppercase);
    assert_eq!(child.text_combine_upright, TextCombineUpright::All);
    assert_eq!(child.unicode_bidi, UnicodeBidi::Normal);
    // CSS Writing Modes 3 §5.1: text-orientation is inherited.
    assert_eq!(child.text_orientation, TextOrientation::Sideways);
    // CSS Display 3 §4: visibility is inherited.
    assert_eq!(child.visibility, Visibility::Hidden);
    assert_eq!(child.image_rendering, ImageRendering::Pixelated);
    // CSS Text 3 §8.1: text-indent is inherited. Lift it from computed to specified
    // (`lift_text_indent`).
    assert_eq!(child.text_indent, TextIndentLength::Length(Length::Px(9.0)),);
    // CSS Text Decoration 4 §2.8: the fixed computed offset lifts back
    // to a specified `px` length without being re-based on the child.
    assert_eq!(
        child.text_underline_offset,
        TextUnderlineOffset::Length(Length::Px(5.0))
    );
    // CSS Text 3 §8.1: hanging/each-line flags inherit like the length.
    assert!(child.text_indent_hanging);
    assert!(!child.text_indent_each_line);
    // CSS Text 3 §5.1: word-break is inherited.
    assert_eq!(child.word_break, WordBreak::KeepAll);
    // CSS Text 3 §5.4: overflow-wrap is inherited.
    assert_eq!(child.overflow_wrap, OverflowWrap::Anywhere);
    // CSS Text 3 §3: white-space is inherited.
    assert_eq!(child.white_space, WhiteSpace::Pre);
    // CSS Text 4: white-space-collapse is inherited.
    assert_eq!(
        child.white_space_collapse,
        WhiteSpaceCollapse::PreserveBreaks
    );
    assert_eq!(
        child.effective_white_space_collapse,
        WhiteSpaceCollapse::PreserveBreaks
    );
    assert_eq!(child.effective_text_wrap_mode, TextWrapMode::Nowrap);
    // CSS Text 3 §5.3: hyphens is inherited.
    assert_eq!(child.hyphens, Hyphens::None);
    // CSS Text 4: hyphenate-character is inherited as the decoded string.
    assert_eq!(child.hyphenate_character, parent.hyphenate_character);
    // CSS Text 4: hyphenate-limit-chars inherits its computed triple.
    assert_eq!(child.hyphenate_limit_chars, parent.hyphenate_limit_chars);
    // Lift from computed to specified (as px).
    assert_eq!(child.font_size, Length::Px(24.0));
    assert_eq!(child.line_height, LineHeight::Number(1.5));
    // CSS Text 3 §7.2 / §7.1: both letter-spacing and word-spacing are inherited. Lift from
    // computed to specified (as px, as with `lift_font_size`).
    assert_eq!(
        child.letter_spacing,
        LetterSpacingValue::Length(Length::Px(2.0))
    );
    assert_eq!(
        child.word_spacing,
        WordSpacingValue::Length(Length::Px(4.0))
    );
    // CSS Text Module Level 3 §4.2: tab-size is inherited. Lift computed `<length>` to specified
    // `Px` via `lift_tab_size`, as with `lift_font_size`.
    assert_eq!(child.tab_size, TabSize::Length(Length::Px(11.0)));
    // CSS Content 3 §2.4.1: quotes is inherited. `inherit_from` calls `parent.quotes.clone()` to
    // increment the Arc reference count. A regression to deep cloning would make ptr_eq false
    // (the same proxy as the `font_family` assertion).
    assert_eq!(child.quotes, parent.quotes);
    assert!(Arc::ptr_eq(&child.quotes, &parent.quotes));
    // CSS Text Decoration Module Level 3 §4: text-shadow is inherited. The parent's computed
    // list is kept as it is, shared, and finalizing passes it through.
    match &child.text_shadow {
        crate::specified::SpecifiedTextShadow::Inherited(inherited) => {
            assert!(Arc::ptr_eq(inherited, &parent.text_shadow));
        }
        other => panic!("expected the inherited list, got {other:?}"),
    }
    let finalized = child.clone().finalize(&parent, &CTX);
    assert!(Arc::ptr_eq(&finalized.text_shadow, &parent.text_shadow));
    // CSS Fragmentation Module Level 3 §3.3: both orphans and widows are inherited.
    assert_eq!(child.orphans, 5);
    assert_eq!(child.widows, 7);
    // CSS Tables 3 §6.1: border-spacing is inherited. Lift both computed lengths to specified
    // `Px` via `lift_border_spacing`, as with `lift_tab_size`.
    assert_eq!(
        child.border_spacing,
        lift_border_spacing(parent.border_spacing)
    );
    // CSS Tables 3 §7: caption-side is inherited (copied directly).
    assert_eq!(child.caption_side, CaptionSideValue::Bottom);
    // CSS Tables 3 §8: empty-cells is inherited (copied directly).
    assert_eq!(child.empty_cells, EmptyCellsValue::Hide);
}

#[test]
fn inherit_from_preserves_word_spacing_percent_and_mixed_calc() {
    let cases = [
        (
            ComputedLetterSpacing::Percent(110.0),
            WordSpacingValue::Length(Length::Percent(110.0)),
        ),
        (
            ComputedLetterSpacing::Calc(crate::property::CalcLengthPercentage {
                percent: -15.0,
                px: 10.0,
            }),
            WordSpacingValue::Calc(crate::property::LengthPercentageCalc {
                percent: -15.0,
                px: 10.0,
                em: 0.0,
                ch: 0.0,
            }),
        ),
    ];
    for (computed_value, specified_value) in cases {
        let parent = ComputedValues {
            word_spacing_computed: computed_value,
            ..ComputedValues::initial()
        };
        let child = SpecifiedValues::inherit_from(&parent);
        assert_eq!(child.word_spacing, specified_value);
        let finalized = child.finalize(&parent, &CTX);
        assert_eq!(finalized.word_spacing_computed, computed_value);
        assert_eq!(finalized.word_spacing, ComputedLength::ZERO);
    }
}

#[test]
fn inherit_from_preserves_letter_spacing_percent_and_mixed_calc() {
    // The used length resolves the percentage against the child's own
    // font size, the 16px initial one here.
    let cases = [
        (
            ComputedLetterSpacing::Percent(110.0),
            LetterSpacingValue::Length(Length::Percent(110.0)),
            17.6,
        ),
        (
            ComputedLetterSpacing::Calc(crate::property::CalcLengthPercentage {
                percent: -15.0,
                px: 10.0,
            }),
            LetterSpacingValue::Calc(crate::property::LengthPercentageCalc {
                percent: -15.0,
                px: 10.0,
                em: 0.0,
                ch: 0.0,
            }),
            7.6,
        ),
    ];
    for (computed_value, specified_value, used) in cases {
        let parent = ComputedValues {
            letter_spacing_computed: computed_value,
            ..ComputedValues::initial()
        };
        let child = SpecifiedValues::inherit_from(&parent);
        assert_eq!(child.letter_spacing, specified_value);
        let finalized = child.finalize(&parent, &CTX);
        assert_eq!(finalized.letter_spacing_computed, computed_value);
        assert!(
            (finalized.letter_spacing.px() - used).abs() < 1e-4,
            "{computed_value:?} gives {:?}",
            finalized.letter_spacing
        );
    }
}

#[test]
fn inherit_from_leaves_non_inherited_fields_at_initial() {
    let parent = parent_fixture();
    let child = SpecifiedValues::inherit_from(&parent);
    let initial = SpecifiedValues::initial();
    assert_eq!(child.background_color, CssColor::TRANSPARENT);
    assert_eq!(child.display, DisplayValue::Inline);
    assert!(child.counter_reset.is_empty());
    assert!(child.counter_increment.is_empty());
    assert!(child.counter_set.is_empty());
    assert!(child.content.is_empty());
    assert!(child.string_set.is_empty());
    assert!(child.running_templates.is_empty());
    assert_eq!(child.padding, initial.padding);
    assert_eq!(child.margin, initial.margin);
    assert_eq!(child.border, initial.border);
    assert_eq!(child.width, LengthOrAuto::Auto);
    assert_eq!(child.height, LengthOrAuto::Auto);
    // CSS Multi-column Layout 1: all three longhands are non-inherited.
    assert_eq!(child.column_count, initial.column_count);
    assert_eq!(child.column_fill, initial.column_fill);
    assert_eq!(child.column_span, initial.column_span);
    // CSS Box Sizing 4: aspect-ratio is non-inherited.
    assert_eq!(child.aspect_ratio, initial.aspect_ratio);
    assert_eq!(child.column_width, initial.column_width);
    assert_eq!(child.column_height, initial.column_height);
    assert_eq!(child.column_wrap, initial.column_wrap);
    // CSS Text 4: text-group-align is non-inherited.
    assert_eq!(child.text_group_align, initial.text_group_align);
    assert_eq!(child.box_sizing, BoxSizing::ContentBox);
    // CSS Overflow 3 §3.1: overflow-x and overflow-y are non-inherited.
    assert_eq!(child.overflow, initial.overflow);
    // CSS Text Decoration Module Level 3 §2.1/§2.2/§2.3: text-decoration-line, -style and -color
    // are non-inherited.
    assert_eq!(child.text_decoration_line, initial.text_decoration_line);
    assert_eq!(child.text_decoration_style, initial.text_decoration_style);
    assert_eq!(child.text_decoration_color, initial.text_decoration_color);
    assert_eq!(child.text_decoration_inset, initial.text_decoration_inset);
    // CSS 2.1 §10.8.1: vertical-align is non-inherited.
    assert_eq!(child.vertical_align, initial.vertical_align);
    // CSS2 §9.9.1: z-index is non-inherited.
    assert_eq!(child.z_index, initial.z_index);
    // CSS Fragmentation Module Level 3 §3.1 / §3.2: break-before, break-after and break-inside
    // are non-inherited.
    assert_eq!(child.break_before, initial.break_before);
    assert_eq!(child.break_after, initial.break_after);
    assert_eq!(child.break_inside, initial.break_inside);
    // CSS2 §9.5.1 / §9.5.2: both float and clear are non-inherited.
    assert_eq!(child.float, initial.float);
    assert_eq!(child.clear, initial.clear);
    // CSS Flexible Box Layout Module Level 1 §5.1/§5.2/§7.2.1/§7.2.2/§7.2.3: flex-* properties
    // are non-inherited.
    assert_eq!(child.flex_direction, initial.flex_direction);
    assert_eq!(child.flex_wrap, initial.flex_wrap);
    assert_eq!(child.flex_grow, initial.flex_grow);
    assert_eq!(child.flex_shrink, initial.flex_shrink);
    assert_eq!(child.flex_basis, initial.flex_basis);
    // CSS Box Alignment Module Level 3 §5.1 (justify-content / align-content) / §7.2
    // (align-items) / §6.2 (align-self): all are non-inherited.
    assert_eq!(child.justify_content, initial.justify_content);
    assert_eq!(child.align_content, initial.align_content);
    assert_eq!(child.align_items, initial.align_items);
    assert_eq!(child.align_self, initial.align_self);
    // CSS Box Alignment Module Level 3 §8.1: row-gap and column-gap are non-inherited.
    assert_eq!(child.row_gap, initial.row_gap);
    assert_eq!(child.column_gap, initial.column_gap);
    // CSS Box Sizing 4 §5: contain-intrinsic-width and -height are non-inherited.
    assert_eq!(
        child.contain_intrinsic_width,
        initial.contain_intrinsic_width
    );
    assert_eq!(
        child.contain_intrinsic_height,
        initial.contain_intrinsic_height
    );
    // CSS Grid Layout Module Level 1 §7.2/§7.3/§7.6/§7.7/§8.3: all grid-* properties are non-inherited.
    assert_eq!(child.grid_template_columns, initial.grid_template_columns);
    assert_eq!(child.grid_template_rows, initial.grid_template_rows);
    assert_eq!(child.grid_template_areas, initial.grid_template_areas);
    assert_eq!(child.grid_auto_columns, initial.grid_auto_columns);
    assert_eq!(child.grid_auto_rows, initial.grid_auto_rows);
    assert_eq!(child.grid_auto_flow, initial.grid_auto_flow);
    assert_eq!(child.grid_row_start, initial.grid_row_start);
    assert_eq!(child.grid_row_end, initial.grid_row_end);
    assert_eq!(child.grid_column_start, initial.grid_column_start);
    assert_eq!(child.grid_column_end, initial.grid_column_end);
    // CSS Box Alignment Module Level 3 §7.1/§6.1: both justify-items and justify-self are non-inherited.
    assert_eq!(child.justify_items, initial.justify_items);
    assert_eq!(child.justify_self, initial.justify_self);
    // CSS Backgrounds and Borders 3 §2.3/§2.4/§2.5/§2.6/§2.7/§2.8/§2.9: all are non-inherited.
    assert_eq!(child.background_repeat, initial.background_repeat);
    assert_eq!(child.background_attachment, initial.background_attachment);
    assert_eq!(child.background_clip, initial.background_clip);
    assert_eq!(child.background_origin, initial.background_origin);
    assert_eq!(child.background_size, initial.background_size);
    assert_eq!(child.background_position_x, initial.background_position_x);
    assert_eq!(child.background_position_y, initial.background_position_y);
    assert_eq!(child.background_image, initial.background_image);
    assert_eq!(child.border_image_source, initial.border_image_source);
    // CSS Images Module Level 3 §5.1/§5.2: both are non-inherited.
    assert_eq!(child.object_fit, initial.object_fit);
    assert_eq!(child.object_position, initial.object_position);
    // CSS Color 4 §3.3: opacity is non-inherited.
    assert_eq!(child.opacity, initial.opacity);
    // CSS Compositing and Blending Level 1 §3.4.1/§3.4.2: both are non-inherited.
    assert_eq!(child.isolation, initial.isolation);
    assert_eq!(child.mix_blend_mode, initial.mix_blend_mode);
    // CSS Containment 2 §2 / CSS Will Change 1 §3: non-inherited.
    assert_eq!(child.contain, initial.contain);
    assert_eq!(child.container_type, initial.container_type);
    assert_eq!(child.will_change, initial.will_change);
    // CSS Masking Level 1 §7.1/§5.1: both are non-inherited.
    assert_eq!(child.mask_image, initial.mask_image);
    assert_eq!(child.clip_path, initial.clip_path);
    // CSS Transforms Level 1 §4/CSS Filter Effects Level 1 §5: both are non-inherited.
    assert_eq!(child.transform, initial.transform);
    assert_eq!(child.filter, initial.filter);
    // CSS Transforms Level 2 §5.1: the individual transforms are non-inherited.
    assert_eq!(
        (child.translate, child.rotate, child.scale),
        (None, None, None)
    );
}

/// When the parent declares `line-height: 150%`, its computed value is
/// `Length(ComputedLength(px))`. The child inherits **that length unchanged** (CSS Inline 3 §5.1:
/// percentages are absolutized on the declaring element).
#[test]
fn inherit_from_lifts_computed_line_height_length_without_re_resolving() {
    let parent = ComputedValues {
        line_height: ComputedLineHeight::Length(ComputedLength(30.0)),
        ..ComputedValues::initial()
    };
    let child = SpecifiedValues::inherit_from(&parent);
    assert_eq!(child.line_height, LineHeight::Length(Length::Px(30.0)));
    // Even if the child's font size is 10px, the inherited line height does not become 15px.
    let computed = child.finalize(&parent_with_font_size(10.0), &CTX);
    assert_eq!(
        computed.line_height,
        ComputedLineHeight::Length(ComputedLength(30.0))
    );
}

// -----------------------------------------------------------------
// finalize — phase 2 / phase 3 reference values
// -----------------------------------------------------------------

/// CSS Tables 3 §6.1: phase 3 absolutizes each `border-spacing` axis against this node's font
/// size, like the `Length` arm of `tab_size`. Pin the two-length form (`"10px 20px"`) and the
/// shortest serialization (`"0"` → `"0px"`) in WPT border-spacing-computed.html.
#[test]
fn finalize_resolves_border_spacing_against_own_font_size() {
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Px(40.0);
    sv.border_spacing = BorderSpacingValue::new(Length::Em(0.5), Length::Px(10.0));
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.border_spacing.horizontal, ComputedLength(20.0));
    assert_eq!(cv.border_spacing.vertical, ComputedLength(10.0));
    assert_eq!(cv.border_spacing.serialized(), "20px 10px");
    // The initial value (`0`) uses the shortest serialization.
    let initial_cv = SpecifiedValues::initial().finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(initial_cv.border_spacing.serialized(), "0px");
}

/// CSS Tables 3 §7 / §8: `caption-side` and `empty-cells` are keywords and pass through
/// `finalize` unchanged, like `border_collapse`.
#[test]
fn finalize_passes_caption_side_and_empty_cells_through_unchanged() {
    let mut sv = SpecifiedValues::initial();
    sv.caption_side = CaptionSideValue::Bottom;
    sv.empty_cells = EmptyCellsValue::Hide;
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.caption_side, CaptionSideValue::Bottom);
    assert_eq!(cv.empty_cells, EmptyCellsValue::Hide);
}

/// In phase 2, `em` uses the **parent's** font size. In phase 3, it uses **this node's font
/// size**, already determined in phase 2 (CSS Values 4 §6.1.1). Confusing the two would give 32px
/// of padding.
#[test]
fn finalize_uses_parent_font_size_for_font_size_and_own_for_the_rest() {
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Em(2.0); // Parent 16px → 32px
    sv.padding = Sides::all(LengthPercentageOrCalc::Length(Length::Em(1.0)).into()); // Own 32px → 32px
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.font_size, ComputedLength(32.0));
    assert_eq!(
        cv.padding.top,
        ComputedLengthPercentageOrCalc::Px(32.0).into()
    );
}

/// The added `ex` unit has the same parent/own distinction as `em` (unknown-metric fallback
/// `0.5em`; see the `Length::Ex` docs). Choose the same expected values (32px / 32px) as
/// `finalize_uses_parent_font_size_for_font_size_and_own_for_the_rest`, with different
/// multipliers to exercise the `0.5` factor. Incorrectly using the **parent** (16px) for padding
/// would yield `16 * 0.5 * 2 = 16px`, not 32px, exposing the reference-size mix-up.
#[test]
fn finalize_resolves_ex_against_parent_for_font_size_and_own_for_padding() {
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Ex(4.0); // Parent 16px reference → 0.5 * 4 * 16 = 32px
    sv.padding = Sides::all(LengthPercentageOrCalc::Length(Length::Ex(2.0)).into()); // Own 32px reference (set in phase 2) → 0.5 * 2 * 32 = 32px
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.font_size, ComputedLength(32.0));
    assert_eq!(
        cv.padding.top,
        ComputedLengthPercentageOrCalc::Px(32.0).into()
    );
}

/// `vertical-align: <length>` absolutizes against the declaring node's
/// own (phase-2-resolved) `font-size` — same basis `letter-spacing`/
/// `word-spacing` use (`resolve_vertical_align` doc).
#[test]
fn finalize_resolves_vertical_align_length_against_own_font_size() {
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Px(20.0);
    sv.vertical_align = VerticalAlign::Length(Length::Em(1.5)); // 1.5 * 20 = 30px
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.font_size, ComputedLength(20.0));
    assert_eq!(cv.vertical_align, VerticalAlign::Length(Length::Px(30.0)));
}

/// The 6 bare keywords (`baseline`/`sub`/`super`/`middle`/`text-top`/
/// `text-bottom`) pass through `finalize` unchanged — no relative
/// resolution needed (`VerticalAlign` doc's "Scope carving" section).
#[test]
fn finalize_passes_vertical_align_keywords_through_unchanged() {
    let mut sv = SpecifiedValues::initial();
    sv.vertical_align = VerticalAlign::Middle;
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.vertical_align, VerticalAlign::Middle);
}

#[test]
fn finalize_resolves_vertical_align_percentage_against_own_line_height() {
    // `line-height: 20px` → used 20px → 50% = 10px
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Px(16.0);
    sv.line_height = LineHeight::Length(Length::Px(20.0));
    sv.vertical_align = VerticalAlign::Length(Length::Percent(50.0));
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.vertical_align, VerticalAlign::Length(Length::Px(10.0)));
}

#[test]
fn finalize_vertical_align_percentage_falls_back_to_zero_when_line_height_normal() {
    // `line-height: normal` → `used_line_height_length` is None →
    // spec-deviation fallback to 0px (baseline-equivalent), pinned as
    // documented deviation (`VerticalAlign` doc + `resolve_vertical_align` doc).
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Px(16.0);
    sv.line_height = LineHeight::Normal;
    sv.vertical_align = VerticalAlign::Length(Length::Percent(50.0));
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.vertical_align, VerticalAlign::Length(Length::Px(0.0)));
}

/// `padding: 1lh` needs the **already-resolved own** line-height as its
/// basis — this is exactly the phase-3 reordering
/// this design describes: `absolutize_with` must capture `line_height`
/// into a local *before* resolving `padding`/`margin`/`border`/`width`/
/// `height`, or this would be unable to read it at all.
#[test]
fn finalize_resolves_lh_against_own_line_height_for_padding() {
    let mut sv = SpecifiedValues::initial();
    sv.line_height = LineHeight::Number(2.0); // Own font size (inherited 16px) → used 32px
    sv.padding = Sides::all(LengthPercentageOrCalc::Length(Length::Lh(1.5)).into()); // 1.5 * 32 = 48px
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.line_height, ComputedLineHeight::Number(2.0));
    assert_eq!(
        cv.padding.top,
        ComputedLengthPercentageOrCalc::Px(48.0).into()
    );
}

/// When the own line-height is unresolvable (`normal`, the initial value
/// — the common case, not an edge case), `1lh` falls back to padding's
/// own specified initial value `0`, not a fabricated length (independent implementation: see the `crate::resolve::resolve_length_percentage` docs for why). // doc-pointer-lint:ignore: opt-out-3, #[cfg(test)] mod tests (#[test] item docs) — rustdoc does not inspect this position, confirmed by deliberately breaking a link
#[test]
fn finalize_resolves_lh_falls_back_to_zero_when_line_height_normal() {
    let mut sv = SpecifiedValues::initial(); // line_height stays `normal`
    sv.padding = Sides::all(LengthPercentageOrCalc::Length(Length::Lh(1.5)).into());
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.line_height, ComputedLineHeight::Normal);
    assert_eq!(
        cv.padding.top,
        ComputedLengthPercentageOrCalc::Px(0.0).into()
    );
}

/// `<percentage>` is handled differently by property: `font-size` becomes a length, while
/// `padding`, `margin`, `width`, and `height` retain percentages in the computed layer (CSS
/// Values 4 §5.5.1 and the respective CSS Box 3 property definitions).
#[test]
fn finalize_keeps_box_percentages_and_resolves_font_size_percentage() {
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Percent(150.0);
    sv.padding = Sides::all(LengthPercentageOrCalc::Length(Length::Percent(25.0)).into());
    sv.margin = Sides::all(LengthOrAuto::Length(Length::Percent(10.0)));
    sv.width = LengthOrAuto::Length(Length::Percent(50.0));
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(cv.font_size, ComputedLength(24.0));
    assert_eq!(
        cv.padding.left,
        ComputedLengthPercentageOrCalc::Percent(25.0).into()
    );
    assert_eq!(
        cv.margin.bottom,
        ComputedLengthPercentageOrAuto::Percent(10.0)
    );
    assert_eq!(cv.width, ComputedLengthPercentageOrAuto::Percent(50.0));
}

/// Both phase 2 and phase 3 resolve `rem` against `ctx.root_font_size` (CSS Values 4 §6.1.1
/// <https://www.w3.org/TR/css-values-4/#rem>).
#[test]
fn finalize_resolves_rem_against_context_root_font_size() {
    let ctx = ResolveContext::new(ComputedLength(20.0));
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Rem(2.0);
    sv.margin = Sides::all(LengthOrAuto::Length(Length::Rem(0.5)));
    let cv = sv.finalize(&parent_with_font_size(64.0), &ctx);
    assert_eq!(cv.font_size, ComputedLength(40.0));
    assert_eq!(cv.margin.top, ComputedLengthPercentageOrAuto::Px(10.0));
}

// -----------------------------------------------------------------
// finalize — text-align: match-parent (CSS Text 3 §6.1)
// -----------------------------------------------------------------

#[test]
fn finalize_resolves_match_parent_against_parent_text_align_and_direction() {
    let mut sv = SpecifiedValues::initial();
    sv.text_align = TextAlign::MatchParent;
    let parent = ComputedValues {
        text_align: TextAlign::Start,
        direction: Direction::Rtl,
        ..ComputedValues::initial()
    };
    let cv = sv.finalize(&parent, &CTX);
    // Start + Rtl → Right (CSS Text 3 §6.1 verbatim table).
    assert_eq!(cv.text_align, TextAlign::Right);
}

/// CSS Text 3 §6.1 says that `match-parent` is interpreted against the
/// parent's direction, not the element's own direction.
#[test]
fn finalize_match_parent_uses_parent_direction_not_own_direction_winner() {
    let mut sv = SpecifiedValues::initial();
    sv.text_align = TextAlign::MatchParent;
    // Own winner for `direction` already applied to the staging value —
    // simulates `direction: rtl` being cascaded on *this* node.
    sv.direction = Direction::Rtl;

    // Parent disagrees: Ltr.
    let parent = ComputedValues {
        text_align: TextAlign::Start,
        direction: Direction::Ltr,
        ..ComputedValues::initial()
    };
    let cv = sv.finalize(&parent, &CTX);
    // Must resolve against the *parent's* Ltr (→ Left), not the node's
    // own Rtl (which would give Right).
    assert_eq!(cv.text_align, TextAlign::Left);
    // The node's own `direction` winner is unaffected — it is a wholly
    // separate property and still flows through to the child's computed
    // value normally.
    assert_eq!(cv.direction, Direction::Rtl);
}

#[test]
fn finalize_copies_non_start_end_parent_text_align_verbatim() {
    let mut sv = SpecifiedValues::initial();
    sv.text_align = TextAlign::MatchParent;
    let parent = ComputedValues {
        text_align: TextAlign::Center,
        ..ComputedValues::initial()
    };
    let cv = sv.finalize(&parent, &CTX);
    assert_eq!(cv.text_align, TextAlign::Center);
}

#[test]
fn finalize_leaves_non_match_parent_text_align_untouched() {
    let mut sv = SpecifiedValues::initial();
    sv.text_align = TextAlign::Center;
    let parent = ComputedValues {
        text_align: TextAlign::Start,
        direction: Direction::Rtl,
        ..ComputedValues::initial()
    };
    let cv = sv.finalize(&parent, &CTX);
    assert_eq!(cv.text_align, TextAlign::Center);
}

/// CSS Text 3 §6.1 verbatim: "Computes to start when specified on the
/// root element." — the parent-direction table does **not** apply here,
/// even if the node itself declares a `direction`.
#[test]
fn finalize_as_root_resolves_match_parent_to_start() {
    let mut sv = SpecifiedValues::initial();
    sv.text_align = TextAlign::MatchParent;
    sv.direction = Direction::Rtl;
    assert_eq!(sv.finalize_as_root().text_align, TextAlign::Start);
}

#[test]
fn finalize_as_root_leaves_non_match_parent_text_align_untouched() {
    let mut sv = SpecifiedValues::initial();
    sv.text_align = TextAlign::Right;
    assert_eq!(sv.finalize_as_root().text_align, TextAlign::Right);
}

/// `direction` itself is a plain inherited pass-through — no
/// `match-parent`-style resolution, symmetric with `TextAlign::Center`
/// et al.
#[test]
fn finalize_passes_direction_through_unchanged() {
    let mut sv = SpecifiedValues::initial();
    sv.direction = Direction::Rtl;
    let cv = sv.clone().finalize(&ComputedValues::initial(), &CTX);
    assert_eq!(cv.direction, Direction::Rtl);
    assert_eq!(sv.finalize_as_root().direction, Direction::Rtl);
}

/// The renderer-facing `ComputedValues::writing_mode` fallback collapses
/// every non-`horizontal-tb` keyword to `HorizontalTb`. The separate CSSOM
/// computed value preserves the specified keyword through both finalize paths.
#[test]
fn finalize_preserves_cssom_writing_mode_and_collapses_renderer_fallback() {
    for specified in [
        WritingMode::HorizontalTb,
        WritingMode::VerticalRl,
        WritingMode::VerticalLr,
        WritingMode::SidewaysRl,
        WritingMode::SidewaysLr,
    ] {
        let mut sv = SpecifiedValues::initial();
        sv.writing_mode = specified;
        let cv = sv.clone().finalize(&ComputedValues::initial(), &CTX);
        assert_eq!(cv.writing_mode, WritingMode::HorizontalTb);
        assert_eq!(cv.cssom_writing_mode, specified);
        let root = sv.finalize_as_root();
        assert_eq!(root.writing_mode, WritingMode::HorizontalTb);
        assert_eq!(root.cssom_writing_mode, specified);
    }
}

/// Inheritance preserves the parent's CSSOM computed keyword while the
/// renderer-facing `writing_mode` field retains its horizontal fallback.
#[test]
fn inherit_from_then_finalize_preserves_cssom_writing_mode() {
    let parent = ComputedValues {
        writing_mode: WritingMode::VerticalRl,
        cssom_writing_mode: WritingMode::VerticalRl,
        ..ComputedValues::initial()
    };
    let child = ComputedValues::inherit_from(&parent);
    assert_eq!(child.writing_mode, WritingMode::HorizontalTb);
    assert_eq!(child.cssom_writing_mode, WritingMode::VerticalRl);
}

/// An inline box whose writing mode differs from its parent's computes to
/// `inline-block`; the keywords are compared as written, so `vertical-lr`
/// inside `vertical-rl` counts.
#[test]
fn finalize_makes_an_inline_in_another_writing_mode_an_inline_block() {
    let modes = [
        WritingMode::HorizontalTb,
        WritingMode::VerticalRl,
        WritingMode::VerticalLr,
        WritingMode::SidewaysRl,
        WritingMode::SidewaysLr,
    ];
    for parent_mode in modes {
        let parent = ComputedValues {
            cssom_writing_mode: parent_mode,
            ..ComputedValues::initial()
        };
        for child_mode in modes {
            let mut sv = SpecifiedValues::initial();
            sv.display = DisplayValue::Inline;
            sv.writing_mode = child_mode;
            let expected = if child_mode == parent_mode {
                DisplayValue::Inline
            } else {
                DisplayValue::InlineBlock
            };
            assert_eq!(
                sv.finalize(&parent, &CTX).display,
                expected,
                "{child_mode:?} in {parent_mode:?}"
            );
        }
    }
}

/// Only `display: inline` changes with the writing mode: a box that is not
/// inline keeps its display, and a float is blockified as before.
#[test]
fn finalize_leaves_other_displays_alone_in_another_writing_mode() {
    let parent = ComputedValues::initial();
    for display in [
        DisplayValue::Block,
        DisplayValue::InlineBlock,
        DisplayValue::InlineFlex,
        DisplayValue::Flex,
        DisplayValue::None,
        DisplayValue::Contents,
    ] {
        let mut sv = SpecifiedValues::initial();
        sv.display = display;
        sv.writing_mode = WritingMode::VerticalRl;
        assert_eq!(sv.finalize(&parent, &CTX).display, display);
    }
    let mut floated = SpecifiedValues::initial();
    floated.display = DisplayValue::Inline;
    floated.writing_mode = WritingMode::VerticalRl;
    floated.float = FloatValue::Left;
    assert_eq!(floated.finalize(&parent, &CTX).display, DisplayValue::Block);
}

/// On the root element, `rem` uses different references in phase 2 and phase 3 (see the spec
/// quotation in the `SpecifiedValues::finalize_as_root` docs).
///
/// - `font-size: 2rem` → **32px** (initial 16px, because the parent-metrics clause applies to the self-referential unit on a font-* property).
/// - `padding: 2rem` → **40px** (its own 20px font size; the clause does not apply to box properties, so `rem` has its usual meaning: the root element's computed font size).
#[test]
fn finalize_as_root_uses_initial_for_font_size_and_own_for_box_properties() {
    let mut fs_case = SpecifiedValues::initial();
    fs_case.font_size = Length::Rem(2.0);
    assert_eq!(fs_case.finalize_as_root().font_size, ComputedLength(32.0));

    let mut box_case = SpecifiedValues::initial();
    box_case.font_size = Length::Px(20.0);
    box_case.padding = Sides::all(LengthPercentageOrCalc::Length(Length::Rem(2.0)).into());
    let cv = box_case.finalize_as_root();
    assert_eq!(cv.font_size, ComputedLength(20.0));
    assert_eq!(
        cv.padding.top,
        ComputedLengthPercentageOrCalc::Px(40.0).into()
    );
}

/// The root element also resolves `font-size: Nem` against the initial 16px, because it has no parent.
#[test]
fn finalize_as_root_resolves_em_font_size_against_initial() {
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Em(1.5);
    assert_eq!(sv.finalize_as_root().font_size, ComputedLength(24.0));
}

/// On the root element, `1rlh` on a **box property** uses the element's resolved line height.
/// This is the `rlh` counterpart of `rem_on_root_element_box_property_uses_own_font_size`: the
/// self-reference rule applies to `line-height` itself, not to `padding`. `finalize_as_root`
/// determines the root line height in phase 2.5 before constructing
/// `ResolveContext::with_root_line_height`. This test checks that the context reaches the box
/// property.
#[test]
fn finalize_as_root_resolves_rlh_using_own_line_height_basis() {
    let mut sv = SpecifiedValues::initial();
    sv.font_size = Length::Px(20.0);
    sv.line_height = LineHeight::Number(2.0); // own font-size 20px → used 40px
    sv.padding = Sides::all(LengthPercentageOrCalc::Length(Length::Rlh(1.5)).into()); // 1.5 * 40 = 60px
    let cv = sv.finalize_as_root();
    assert_eq!(cv.line_height, ComputedLineHeight::Number(2.0));
    assert_eq!(
        cv.padding.top,
        ComputedLengthPercentageOrCalc::Px(60.0).into()
    );
}

/// With no parent, `1lh` / `1rlh` on the root element's own `line-height` are self-referential
/// and always fall back to the "initial values" (`normal`), so they cannot be resolved (CSS
/// Values 4 §6.1.1, "if the element has no parent"; see the `finalize_as_root` docs). Along with
/// the preceding test, this distinguishes two cases: `rlh` on a box property uses the element's
/// own line height, while `lh` / `rlh` on `line-height` itself use `normal`.
#[test]
fn finalize_as_root_line_height_self_reference_is_always_normal() {
    let mut sv = SpecifiedValues::initial();
    sv.line_height = LineHeight::Length(Length::Lh(1.0));
    assert_eq!(
        sv.finalize_as_root().line_height,
        ComputedLineHeight::Normal
    );

    let mut sv_rlh = SpecifiedValues::initial();
    sv_rlh.line_height = LineHeight::Length(Length::Rlh(1.0));
    assert_eq!(
        sv_rlh.finalize_as_root().line_height,
        ComputedLineHeight::Normal
    );
}

/// All four sides are absolutized independently (`Sides::map` must not swap sides).
#[test]
fn finalize_absolutizes_each_side_independently() {
    let mut sv = SpecifiedValues::initial();
    sv.padding = Sides {
        top: LengthPercentageOrCalc::Length(Length::Px(1.0)).into(),
        right: LengthPercentageOrCalc::Length(Length::Em(1.0)).into(),
        bottom: LengthPercentageOrCalc::Length(Length::Pt(3.0)).into(),
        left: LengthPercentageOrCalc::Length(Length::Percent(5.0)).into(),
    };
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(
        cv.padding.top,
        ComputedLengthPercentageOrCalc::Px(1.0).into()
    );
    assert_eq!(
        cv.padding.right,
        ComputedLengthPercentageOrCalc::Px(16.0).into()
    );
    assert_eq!(
        cv.padding.bottom,
        ComputedLengthPercentageOrCalc::Px(4.0).into()
    );
    assert_eq!(
        cv.padding.left,
        ComputedLengthPercentageOrCalc::Percent(5.0).into()
    );
}

/// The list-shaped phase 3 of `text-shadow` generalizes the `Sides<Length>` precedent in
/// `finalize_absolutizes_each_side_independently` above to a variable-length list. Each item
/// independently absolutizes three lengths (`offset_x`, `offset_y`, `blur_radius`) against this
/// node's font size via `resolve_text_shadow_item`; `<color>` passes through (see the
/// [`TextShadowColor`] docs).
#[test]
fn finalize_absolutizes_each_text_shadow_item_independently() {
    let mut sv = SpecifiedValues::initial();
    sv.text_shadow = crate::specified::SpecifiedTextShadow::Specified(Arc::new(vec![
        TextShadowItem {
            offset_x: crate::property::TextShadowLength::Length(Length::Em(1.0)),
            offset_y: crate::property::TextShadowLength::Length(Length::Rem(2.0)),
            blur_radius: crate::property::TextShadowLength::Length(Length::Pt(3.0)),
            color: TextShadowColor::CurrentColor,
        },
        TextShadowItem {
            offset_x: crate::property::TextShadowLength::Length(Length::Px(4.0)),
            offset_y: crate::property::TextShadowLength::Length(Length::Px(5.0)),
            blur_radius: crate::property::TextShadowLength::Length(Length::Px(0.0)),
            color: TextShadowColor::Resolved(CssColor::BLACK),
        },
    ]));
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert_eq!(
        *cv.text_shadow,
        vec![
            ComputedTextShadow {
                // 1em * own font-size (16px, `SpecifiedValues::initial`).
                offset_x: ComputedLength(16.0),
                // 2rem * root font-size (16px, `CTX`).
                offset_y: ComputedLength(32.0),
                // 3pt = 3 * 4/3 px = 4px.
                blur_radius: ComputedLength(4.0),
                color: TextShadowColor::CurrentColor,
            },
            ComputedTextShadow {
                offset_x: ComputedLength(4.0),
                offset_y: ComputedLength(5.0),
                blur_radius: ComputedLength::ZERO,
                color: TextShadowColor::Resolved(CssColor::BLACK),
            },
        ]
    );
}

/// The empty list (`none`) reuses the shared computed-empty-Arc slot without allocation; see the
/// `text_shadow` arm of [`Self::absolutize_with`].
#[test]
fn finalize_empty_text_shadow_list_reuses_shared_computed_empty_arc() {
    let sv = SpecifiedValues::initial();
    assert!(matches!(
        &sv.text_shadow,
        crate::specified::SpecifiedTextShadow::Specified(shadows) if shadows.is_empty()
    ));
    let cv = sv.finalize(&parent_with_font_size(16.0), &CTX);
    assert!(cv.text_shadow.is_empty());
    assert!(Arc::ptr_eq(
        &cv.text_shadow,
        &ComputedValues::initial().text_shadow
    ));
}

/// A caller that overwrites a parent's computed `font_size` with an explicit
/// length (here through `parent_with_font_size`, which keeps the initial
/// `medium` keyword information) makes children treat that size as an
/// explicit length: switching to the `monospace` generic keeps the parent's
/// 20px instead of recomputing the 13px `medium`.
#[test]
fn overwritten_parent_font_size_drops_stale_keyword_information() {
    let parent = parent_with_font_size(20.0);
    assert_eq!(
        parent.font_size_keyword,
        Some(crate::computed::FontSizeKeywordInfo::MEDIUM)
    );
    let mut child = SpecifiedValues::inherit_from(&parent);
    child.font_family = Arc::new(vec![crate::property::FontFamilyName::generic("monospace")]);
    let computed = child.finalize(&parent, &CTX);
    assert_eq!(computed.font_size, ComputedLength(20.0));
    assert_eq!(computed.font_size_keyword, None);

    // An untouched parent still lets the child pick up the monospace medium.
    let parent = ComputedValues::initial();
    let mut child = SpecifiedValues::inherit_from(&parent);
    child.font_family = Arc::new(vec![crate::property::FontFamilyName::generic("monospace")]);
    assert_eq!(
        child.finalize(&parent, &CTX).font_size,
        ComputedLength(crate::computed::MONOSPACE_MEDIUM_FONT_SIZE_PX)
    );
}
