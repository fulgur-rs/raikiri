//! CSS-wide keywords on the properties whose specified value is a plain copy
//! of the computed one.
//!
//! `inherit` takes the parent's computed value, `initial` the initial value,
//! and `unset` one of the two by whether the property is inherited (CSS
//! Cascading 4 section 7.3). `revert` and `revert-layer` reach the cascade as
//! markers like the keywords above and are rolled back before this runs; one
//! that finds nothing to roll back behaves as `unset`.
//!
//! A property joins by adding one row to the table below: its key, whether it
//! is inherited, and the specified value its computed field converts back to.
//! A row also lets the parser keep the keyword for that property instead of
//! dropping the declaration. A row whose computed value reads back wrongly for
//! the initial style, because it depends on another property, adds an
//! `initial =>` value of its own.

use std::sync::{Arc, LazyLock};

use crate::computed::{
    ComputedBackgroundLayer, ComputedBackgroundLists, ComputedMaskLayer, ComputedMaskLists,
    ComputedValues,
};
use crate::property::{
    BORDER_WIDTH_MEDIUM_PX, ColumnWidthValue, CssWideKeyword, FloatValue, GapRuleInsetSlot, Length,
    PositionValue, PropertyKey, PropertyValue, TextIndentValue, TextSpacingShorthand,
    TextWrapShorthand, WhiteSpace,
};
use crate::resolve::{
    ComputedColumnWidth, lift_background_size, lift_border_spacing, lift_box_shadow,
    lift_contain_intrinsic_size, lift_css_position, lift_css_position_offset, lift_flex_basis,
    lift_grid_auto_track_list, lift_grid_template_tracks, lift_individual_transform,
    lift_length_percentage_or_calc, lift_length_percentage_or_normal, lift_letter_spacing,
    lift_line_height, lift_offset_anchor, lift_offset_position, lift_tab_size,
    lift_text_decoration_inset, lift_text_decoration_thickness, lift_text_indent,
    lift_text_underline_offset, lift_transform, lift_word_spacing,
};

static INITIAL: LazyLock<ComputedValues> = LazyLock::new(ComputedValues::initial);

/// A copy of `value`, written so a computed field converts to its specified
/// value the same way whether or not the type is `Copy`.
fn dup<T: Clone>(value: &T) -> T {
    value.clone()
}

/// The specified value of the gap decoration inset `slot` of `source`.
fn gap_rule_inset(source: &ComputedValues, slot: GapRuleInsetSlot) -> PropertyValue {
    PropertyValue::GapRuleInset(
        slot,
        lift_length_percentage_or_normal(source.gap_rules.inset(slot)),
    )
}

/// The computed `float` of `source`: CSS 2.1 section 9.7 computes it to `none`
/// on an absolutely positioned box, which the stored field keeps as authored.
fn computed_float(source: &ComputedValues) -> FloatValue {
    match source.position {
        PositionValue::Absolute | PositionValue::Fixed => FloatValue::None,
        _ => source.float,
    }
}

/// The computed `position` of `source`. A running element keeps `static` in
/// the stored field and its `running()` name on its running template (CSS
/// GCPM 3 section 1.2.1), so the specified value that takes the name back is
/// the `running()` one.
fn computed_position(source: &ComputedValues) -> PositionValue {
    match source.running_templates.first() {
        Some(template) => PositionValue::Running(template.name.clone()),
        None => source.position.clone(),
    }
}

/// The `white-space` keyword that stands for the effective
/// `white-space-collapse` and `text-wrap-mode` of `source`, or the keyword as
/// authored when none does: the longhands combine in ways the keywords cannot
/// name. This preserves the compatibility keyword; the expanded longhands
/// inherit their effective values independently, including through `var()`.
fn computed_white_space(source: &ComputedValues) -> WhiteSpace {
    let halves = (
        source.effective_white_space_collapse,
        source.effective_text_wrap_mode,
    );
    [
        WhiteSpace::Normal,
        WhiteSpace::Pre,
        WhiteSpace::Nowrap,
        WhiteSpace::PreWrap,
        WhiteSpace::PreLine,
        WhiteSpace::BreakSpaces,
    ]
    .into_iter()
    .find(|keyword| keyword.collapse_and_wrap() == Some(halves))
    .unwrap_or(source.white_space)
}

/// The specified `column-width` a computed one converts back to.
fn lift_column_width(computed: ComputedColumnWidth) -> ColumnWidthValue {
    match computed {
        ComputedColumnWidth::Auto => ColumnWidthValue::Auto,
        ComputedColumnWidth::Px(px) => ColumnWidthValue::Length(Length::Px(px)),
    }
}

/// The computed per-layer list of one background longhand, in the form a
/// CSS-wide keyword hands to the declaring node. A computed value is the list
/// as it was given, whatever its length: the layers show only the part that
/// applies to the node's images, so a list of another length is read from the
/// lists the computed style keeps whole, and one with an item per layer from
/// the layers. A node with more or fewer images than the source then repeats
/// or cuts the list when its own layers are made (CSS Backgrounds and Borders
/// 3 section 2.1).
fn layer_items<T: Clone>(
    source: &ComputedValues,
    whole: impl Fn(&ComputedBackgroundLists) -> Option<&Arc<[T]>>,
    from_layer: impl Fn(&ComputedBackgroundLayer) -> T,
) -> Vec<T> {
    match source.background_lists.as_deref().and_then(whole) {
        Some(list) => list.to_vec(),
        None => source.background_layers().iter().map(from_layer).collect(),
    }
}

/// The computed list of one mask layer longhand, as [`layer_items`] gives a
/// background one.
fn mask_items<T: Clone>(
    source: &ComputedValues,
    whole: impl Fn(&ComputedMaskLists) -> Option<&Arc<[T]>>,
    from_layer: impl Fn(&ComputedMaskLayer) -> T,
) -> Vec<T> {
    match source.mask_lists.as_deref().and_then(whole) {
        Some(list) => list.to_vec(),
        None => source.mask_layers().iter().map(from_layer).collect(),
    }
}

macro_rules! keyword_defaults {
    (
        $source:ident;
        $($key:ident, $inherited:literal => $value:expr $(, initial => $initial:expr)?;)*
    ) => {
        /// Whether a CSS-wide keyword on `key` is resolved by this table.
        pub(crate) const fn covers(key: PropertyKey) -> bool {
            matches!(key, $(PropertyKey::$key)|*)
        }

        /// Whether `key` is an inherited property, which decides `unset`.
        const fn is_inherited(key: PropertyKey) -> bool {
            match key {
                $(PropertyKey::$key => $inherited,)*
                _ => false,
            }
        }

        /// The specified value that `initial` gives `key` when it is not the
        /// one the initial style reads back as; `None` for any other key.
        fn initial_value(key: PropertyKey) -> Option<PropertyValue> {
            match key {
                $($(PropertyKey::$key => Some($initial),)?)*
                _ => None,
            }
        }

        /// The specified value that `$source`'s computed value of `key`
        /// converts back to; `None` for a key outside the table.
        fn specified_from(key: PropertyKey, $source: &ComputedValues) -> Option<PropertyValue> {
            Some(match key {
                $(PropertyKey::$key => $value,)*
                _ => return None,
            })
        }

        /// Every key of the table.
        #[cfg(test)]
        pub(crate) const KEYS: &[PropertyKey] = &[$(PropertyKey::$key),*];
    };
}

keyword_defaults! {
    source;
    Position, false => PropertyValue::Position(computed_position(source));
    HangingPunctuation, true => PropertyValue::HangingPunctuation(dup(&source.hanging_punctuation));
    BoxSizing, false => PropertyValue::BoxSizing(dup(&source.box_sizing));
    TextDecorationLine, false => PropertyValue::TextDecorationLine(dup(&source.text_decoration_line));
    TextDecorationStyle, false => PropertyValue::TextDecorationStyle(dup(&source.text_decoration_style));
    TextTransform, true => PropertyValue::TextTransform(dup(&source.text_transform));
    ZIndex, false => PropertyValue::ZIndex(dup(&source.z_index));
    WordBreak, true => PropertyValue::WordBreak(dup(&source.word_break));
    OverflowWrap, true => PropertyValue::OverflowWrap(dup(&source.overflow_wrap));
    BreakBefore, false => PropertyValue::BreakBefore(dup(&source.break_before));
    BreakAfter, false => PropertyValue::BreakAfter(dup(&source.break_after));
    BreakInside, false => PropertyValue::BreakInside(dup(&source.break_inside));
    Float, false => PropertyValue::Float(computed_float(source));
    Clear, false => PropertyValue::Clear(dup(&source.clear));
    // The effective halves, not the fields that hold the longhand as authored:
    // expanded `white-space` longhands settle them, and a keyword takes the
    // computed `white-space-collapse` and `text-wrap-mode` of the
    // source (CSS Text 4 section 3). `text-wrap-mode` shares its key with
    // `text-wrap`, whose keyword expands into it and the style first.
    WhiteSpace, true => PropertyValue::WhiteSpace(computed_white_space(source));
    WhiteSpaceCollapse, true => PropertyValue::WhiteSpaceCollapse(dup(&source.effective_white_space_collapse));
    TextWrap, true => PropertyValue::TextWrap(dup(&source.effective_text_wrap_mode));
    TextWrapStyle, true => PropertyValue::TextWrapStyle(dup(&source.text_wrap_style));
    FlexDirection, false => PropertyValue::FlexDirection(dup(&source.flex_direction));
    FlexWrap, false => PropertyValue::FlexWrap(dup(&source.flex_wrap));
    FlexGrow, false => PropertyValue::FlexGrow(dup(&source.flex_grow));
    FlexShrink, false => PropertyValue::FlexShrink(dup(&source.flex_shrink));
    Order, false => PropertyValue::Order(dup(&source.order));
    CounterReset, false => PropertyValue::CounterReset(dup(&source.counter_reset));
    CounterIncrement, false => PropertyValue::CounterIncrement(dup(&source.counter_increment));
    CounterSet, false => PropertyValue::CounterSet(dup(&source.counter_set));
    Quotes, true => if source.quotes_auto {
        PropertyValue::QuotesAuto
    } else {
        PropertyValue::Quotes(dup(&source.quotes))
    };
    JustifyContent, false => PropertyValue::JustifyContent(dup(&source.justify_content));
    AlignContent, false => PropertyValue::AlignContent(dup(&source.align_content));
    AlignItems, false => PropertyValue::AlignItems(dup(&source.align_items));
    AlignSelf, false => PropertyValue::AlignSelf(dup(&source.align_self));
    Hyphens, true => PropertyValue::Hyphens(dup(&source.hyphens));
    LineBreak, true => PropertyValue::LineBreak(dup(&source.line_break));
    TextJustify, true => PropertyValue::TextJustify(dup(&source.text_justify));
    TextCombineUpright, true => PropertyValue::TextCombineUpright(dup(&source.text_combine_upright));
    UnicodeBidi, false => PropertyValue::UnicodeBidi(dup(&source.unicode_bidi));
    FontVariantCaps, true => PropertyValue::FontVariantCaps(dup(&source.font_variant_caps));
    GridTemplateColumns, false => PropertyValue::GridTemplateColumns(lift_grid_template_tracks(&source.grid_template_columns));
    GridTemplateRows, false => PropertyValue::GridTemplateRows(lift_grid_template_tracks(&source.grid_template_rows));
    GridTemplateAreas, false => PropertyValue::GridTemplateAreas(dup(&source.grid_template_areas));
    GridAutoColumns, false => PropertyValue::GridAutoColumns(lift_grid_auto_track_list(&source.grid_auto_columns));
    GridAutoRows, false => PropertyValue::GridAutoRows(lift_grid_auto_track_list(&source.grid_auto_rows));
    GridAutoFlow, false => PropertyValue::GridAutoFlow(dup(&source.grid_auto_flow));
    GridRowStart, false => PropertyValue::GridRowStart(dup(&source.grid_row_start));
    GridRowEnd, false => PropertyValue::GridRowEnd(dup(&source.grid_row_end));
    GridColumnStart, false => PropertyValue::GridColumnStart(dup(&source.grid_column_start));
    GridColumnEnd, false => PropertyValue::GridColumnEnd(dup(&source.grid_column_end));
    JustifyItems, false => PropertyValue::JustifyItems(dup(&source.justify_items));
    JustifySelf, false => PropertyValue::JustifySelf(dup(&source.justify_self));
    Orphans, true => PropertyValue::Orphans(dup(&source.orphans));
    Widows, true => PropertyValue::Widows(dup(&source.widows));
    RubyPosition, true => PropertyValue::RubyPosition(dup(&source.ruby_position));
    ObjectFit, false => PropertyValue::ObjectFit(dup(&source.object_fit));
    ImageRendering, true => PropertyValue::ImageRendering(dup(&source.image_rendering));
    Isolation, false => PropertyValue::Isolation(dup(&source.isolation));
    TransformBox, false => PropertyValue::TransformBox(dup(&source.transform_box));
    ShapeOutside, false => PropertyValue::ShapeOutside(dup(&source.shape_outside));
    ShapeMargin, false => PropertyValue::ShapeMargin(dup(&source.shape_margin));
    ShapeImageThreshold, false => PropertyValue::ShapeImageThreshold(dup(&source.shape_image_threshold));
    CornerTopLeftShape, false => PropertyValue::CornerTopLeftShape(source.border_radius.shape[0]);
    CornerTopRightShape, false => PropertyValue::CornerTopRightShape(source.border_radius.shape[1]);
    CornerBottomRightShape, false => PropertyValue::CornerBottomRightShape(source.border_radius.shape[2]);
    CornerBottomLeftShape, false => PropertyValue::CornerBottomLeftShape(source.border_radius.shape[3]);
    TextBoxTrim, false => PropertyValue::TextBoxTrim(dup(&source.text_box_trim));
    TextBoxEdge, true => PropertyValue::TextBoxEdge(dup(&source.text_box_edge));
    OffsetPath, false => PropertyValue::OffsetPath(dup(&source.offset_path));
    OffsetDistance, false => {
        PropertyValue::OffsetDistance(lift_length_percentage_or_calc(source.offset_distance))
    };
    OffsetPosition, false => PropertyValue::OffsetPosition(lift_offset_position(source.offset_position));
    OffsetAnchor, false => PropertyValue::OffsetAnchor(lift_offset_anchor(source.offset_anchor));
    OffsetRotate, false => PropertyValue::OffsetRotate(dup(&source.offset_rotate));
    Contain, false => PropertyValue::Contain(dup(&source.contain));
    ContainerType, false => PropertyValue::ContainerType(dup(&source.container_type));
    WillChange, false => PropertyValue::WillChange(dup(&source.will_change));
    MixBlendMode, false => PropertyValue::MixBlendMode(dup(&source.mix_blend_mode));
    MaskImage, false => PropertyValue::MaskImage(
        source.mask_images().cloned().collect()
    );
    MaskPosition, false => PropertyValue::MaskPosition(
        mask_items(source, |lists| lists.position.as_ref(), |layer| layer.position)
            .into_iter()
            .map(lift_css_position)
            .collect()
    );
    MaskSize, false => PropertyValue::MaskSize(
        mask_items(source, |lists| lists.size.as_ref(), |layer| layer.size.clone())
            .into_iter()
            .map(lift_background_size)
            .collect()
    );
    MaskRepeat, false => PropertyValue::MaskRepeat(
        mask_items(source, |lists| lists.repeat.as_ref(), |layer| layer.repeat).into()
    );
    MaskOrigin, false => PropertyValue::MaskOrigin(
        mask_items(source, |lists| lists.origin.as_ref(), |layer| layer.origin).into()
    );
    MaskClip, false => PropertyValue::MaskClip(
        mask_items(source, |lists| lists.clip.as_ref(), |layer| layer.clip).into()
    );
    MaskComposite, false => PropertyValue::MaskComposite(
        mask_items(source, |lists| lists.composite.as_ref(), |layer| layer.composite).into()
    );
    MaskMode, false => PropertyValue::MaskMode(
        mask_items(source, |lists| lists.mode.as_ref(), |layer| layer.mode).into()
    );
    ClipPath, false => PropertyValue::ClipPath(dup(&source.clip_path));
    BorderShape, false => PropertyValue::BorderShape(dup(&source.border_shape));
    InitialLetter, false => PropertyValue::InitialLetter(dup(&source.initial_letter));
    Filter, false => PropertyValue::Filter(dup(&source.filter));
    BackdropFilter, false => PropertyValue::BackdropFilter(dup(&source.backdrop_filter));
    TableLayout, false => PropertyValue::TableLayout(dup(&source.table_layout));
    BorderCollapse, true => PropertyValue::BorderCollapse(dup(&source.border_collapse));
    CaptionSide, true => PropertyValue::CaptionSide(dup(&source.caption_side));
    EmptyCells, true => PropertyValue::EmptyCells(dup(&source.empty_cells));
    TextDecorationSkipInk, true => PropertyValue::TextDecorationSkipInk(dup(&source.text_decoration_skip_ink));
    TextDecorationSkipSpaces, true => PropertyValue::TextDecorationSkipSpaces(dup(&source.text_decoration_skip_spaces));
    TextEmphasisPosition, true => PropertyValue::TextEmphasisPosition(dup(&source.text_emphasis_position));
    TextUnderlinePosition, true => PropertyValue::TextUnderlinePosition(dup(&source.text_underline_position));
    ColumnCount, false => PropertyValue::ColumnCount(dup(&source.column_count));
    TextAutospace, true => PropertyValue::TextAutospace(dup(&source.text_autospace));
    HyphenateCharacter, true => PropertyValue::HyphenateCharacter(dup(&source.hyphenate_character));
    HyphenateLimitChars, true => PropertyValue::HyphenateLimitChars(dup(&source.hyphenate_limit_chars));
    TextSpacingTrim, true => PropertyValue::TextSpacingTrim(dup(&source.text_spacing_trim));
    WordSpaceTransform, true => PropertyValue::WordSpaceTransform(dup(&source.word_space_transform));
    TextEmphasisStyle, true => PropertyValue::TextEmphasisStyle(dup(&source.text_emphasis_style));
    FontKerning, true => PropertyValue::FontKerning(dup(&source.font_kerning));
    FontOpticalSizing, true => PropertyValue::FontOpticalSizing(dup(&source.font_optical_sizing));
    FontVariantEmoji, true => PropertyValue::FontVariantEmoji(dup(&source.font_variant_emoji));
    FontLanguageOverride, true => PropertyValue::FontLanguageOverride(dup(&source.font_language_override));
    FontVariantLigatures, true => PropertyValue::FontVariantLigatures(dup(&source.font_variant_ligatures));
    FontSynthesis, true => PropertyValue::FontSynthesis(dup(&source.font_synthesis));
    FontVariantPosition, true => PropertyValue::FontVariantPosition(dup(&source.font_variant_position));
    FontPalette, true => PropertyValue::FontPalette(dup(&source.font_palette));
    FontVariantNumeric, true => PropertyValue::FontVariantNumeric(dup(&source.font_variant_numeric));
    FontVariantEastAsian, true => PropertyValue::FontVariantEastAsian(dup(&source.font_variant_east_asian));
    FontVariationSettings, true => PropertyValue::FontVariationSettings(dup(&source.font_variation_settings));
    ColumnFill, false => PropertyValue::ColumnFill(dup(&source.column_fill));
    FontFeatureSettings, true => PropertyValue::FontFeatureSettings(dup(&source.font_feature_settings));
    TextOverflow, false => PropertyValue::TextOverflow(dup(&source.text_overflow));
    LineClamp, false => PropertyValue::LineClamp(dup(&source.line_clamp));
    WebkitBoxOrient, false => PropertyValue::WebkitBoxOrient(dup(&source.webkit_box_orient));
    RowRuleWidth, false => PropertyValue::RowRuleWidth(Length::Px(source.gap_rules.row_rule.width.px())),
        initial => PropertyValue::RowRuleWidth(Length::Px(BORDER_WIDTH_MEDIUM_PX));
    RowRuleStyle, false => PropertyValue::RowRuleStyle(source.gap_rules.row_rule.style());
    RowRuleColor, false => PropertyValue::RowRuleColor(source.gap_rules.row_rule.color);
    ColumnRuleBreak, false => PropertyValue::ColumnRuleBreak(source.gap_rules.column_break);
    RowRuleBreak, false => PropertyValue::RowRuleBreak(source.gap_rules.row_break);
    ColumnRuleVisibilityItems, false => PropertyValue::ColumnRuleVisibilityItems(source.gap_rules.column_visibility);
    RowRuleVisibilityItems, false => PropertyValue::RowRuleVisibilityItems(source.gap_rules.row_visibility);
    RuleOverlap, false => PropertyValue::RuleOverlap(source.gap_rules.overlap);
    ColumnRuleEdgeInsetStart, false => gap_rule_inset(source, GapRuleInsetSlot::ColumnEdgeStart);
    ColumnRuleEdgeInsetEnd, false => gap_rule_inset(source, GapRuleInsetSlot::ColumnEdgeEnd);
    ColumnRuleInteriorInsetStart, false => gap_rule_inset(source, GapRuleInsetSlot::ColumnInteriorStart);
    ColumnRuleInteriorInsetEnd, false => gap_rule_inset(source, GapRuleInsetSlot::ColumnInteriorEnd);
    RowRuleEdgeInsetStart, false => gap_rule_inset(source, GapRuleInsetSlot::RowEdgeStart);
    RowRuleEdgeInsetEnd, false => gap_rule_inset(source, GapRuleInsetSlot::RowEdgeEnd);
    RowRuleInteriorInsetStart, false => gap_rule_inset(source, GapRuleInsetSlot::RowInteriorStart);
    RowRuleInteriorInsetEnd, false => gap_rule_inset(source, GapRuleInsetSlot::RowInteriorEnd);
    LineHeight, true => PropertyValue::LineHeight(lift_line_height(source.line_height));
    LetterSpacing, true => {
        PropertyValue::LetterSpacing(lift_letter_spacing(source.letter_spacing_computed))
    };
    WordSpacing, true => {
        PropertyValue::WordSpacing(lift_word_spacing(source.word_spacing_computed))
    };
    TabSize, true => PropertyValue::TabSize(lift_tab_size(source.tab_size));
    BorderSpacing, true => PropertyValue::BorderSpacing(lift_border_spacing(source.border_spacing));
    FlexBasis, false => PropertyValue::FlexBasis(lift_flex_basis(source.flex_basis));
    RowGap, false => PropertyValue::RowGap(lift_length_percentage_or_normal(source.row_gap));
    ColumnGap, false => PropertyValue::ColumnGap(lift_length_percentage_or_normal(source.column_gap));
    ContainIntrinsicWidth, false => PropertyValue::ContainIntrinsicWidth(lift_contain_intrinsic_size(source.contain_intrinsic_width));
    ContainIntrinsicHeight, false => PropertyValue::ContainIntrinsicHeight(lift_contain_intrinsic_size(source.contain_intrinsic_height));
    ColumnWidth, false => PropertyValue::ColumnWidth(lift_column_width(source.column_width));
    ColumnHeight, false => PropertyValue::ColumnHeight(lift_column_width(source.column_height));
    ColumnWrap, false => PropertyValue::ColumnWrap(dup(&source.column_wrap));
    OverflowX, false => PropertyValue::OverflowX(source.overflow.x);
    OverflowY, false => PropertyValue::OverflowY(source.overflow.y);
    TextIndent, true => {
        PropertyValue::TextIndent(TextIndentValue {
            length: lift_text_indent(source.text_indent),
            hanging: source.text_indent_hanging,
            each_line: source.text_indent_each_line,
        })
    };
    TextUnderlineOffset, true => {
        PropertyValue::TextUnderlineOffset(lift_text_underline_offset(source.text_underline_offset))
    };
    TextDecorationThickness, false => {
        PropertyValue::TextDecorationThickness(lift_text_decoration_thickness(
            source.text_decoration_thickness,
        ))
    };
    TextDecorationInset, false => {
        PropertyValue::TextDecorationInset(lift_text_decoration_inset(source.text_decoration_inset))
    };
    Content, false => PropertyValue::Content(dup(&source.content));
    StringSet, false => PropertyValue::StringSet(dup(&source.string_set));
    BoxShadow, false => PropertyValue::BoxShadow(lift_box_shadow(&source.box_shadow));
    ObjectPosition, false => PropertyValue::ObjectPosition(lift_css_position(source.object_position));
    Transform, false => PropertyValue::Transform(lift_transform(source.own_transform()));
    Translate, false => PropertyValue::Translate(lift_individual_transform(source.translate));
    Rotate, false => PropertyValue::Rotate(lift_individual_transform(source.rotate));
    Scale, false => PropertyValue::Scale(lift_individual_transform(source.scale));
    TransformOrigin, false => {
        PropertyValue::TransformOrigin(
            lift_css_position(source.transform_origin),
            Length::Px(source.transform_origin_z.0),
        )
    };
    BackgroundImage, false => PropertyValue::BackgroundImage(
        source
            .background_layers()
            .iter()
            .map(|layer| layer.image.clone())
            .collect()
    );
    BackgroundRepeat, false => PropertyValue::BackgroundRepeat(
        layer_items(source, |lists| lists.repeat.as_ref(), |layer| layer.repeat).into()
    );
    BackgroundAttachment, false => PropertyValue::BackgroundAttachment(
        layer_items(source, |lists| lists.attachment.as_ref(), |layer| layer.attachment).into()
    );
    BackgroundClip, false => PropertyValue::BackgroundClip(
        layer_items(source, |lists| lists.clip.as_ref(), |layer| layer.clip).into()
    );
    BackgroundOrigin, false => PropertyValue::BackgroundOrigin(
        layer_items(source, |lists| lists.origin.as_ref(), |layer| layer.origin).into()
    );
    BackgroundBlendMode, false => PropertyValue::BackgroundBlendMode(
        layer_items(source, |lists| lists.blend_mode.as_ref(), |layer| layer.blend_mode).into()
    );
    BackgroundPositionX, false => PropertyValue::BackgroundPositionX(
        layer_items(
            source,
            |lists| lists.position_x.as_ref(),
            |layer| layer.position.horizontal,
        )
        .into_iter()
        .map(lift_css_position_offset)
        .collect()
    );
    BackgroundPositionY, false => PropertyValue::BackgroundPositionY(
        layer_items(
            source,
            |lists| lists.position_y.as_ref(),
            |layer| layer.position.vertical,
        )
        .into_iter()
        .map(lift_css_position_offset)
        .collect()
    );
    BackgroundSize, false => PropertyValue::BackgroundSize(
        layer_items(source, |lists| lists.size.as_ref(), |layer| layer.size.clone())
            .into_iter()
            .map(lift_background_size)
            .collect()
    );
    OutlineWidth, false => PropertyValue::OutlineWidth(Length::Px(source.outline.width().0)),
        initial => PropertyValue::OutlineWidth(Length::Px(BORDER_WIDTH_MEDIUM_PX));
    OutlineStyle, false => PropertyValue::OutlineStyle(source.outline.style());
    OutlineColor, false => PropertyValue::OutlineColor(source.outline.color);
    OutlineOffset, false => PropertyValue::OutlineOffset(Length::Px(source.outline_offset.0));
    TextDecorationColor, false => PropertyValue::TextDecorationColor(source.text_decoration_color);
    TextEmphasisColor, true => PropertyValue::TextEmphasisColor(source.text_emphasis_color);
}

/// The style that the CSS-wide `keyword` on `key` reads: the parent's for
/// `inherit`, the initial one for `initial`, and for `unset` one of the two by
/// whether `key` is inherited.
fn style_read_by(
    key: PropertyKey,
    keyword: CssWideKeyword,
    inherited: &ComputedValues,
) -> &ComputedValues {
    if reads_parent(key, keyword) {
        inherited
    } else {
        &INITIAL
    }
}

/// Whether the CSS-wide `keyword` on `key` takes the parent's value.
fn reads_parent(key: PropertyKey, keyword: CssWideKeyword) -> bool {
    match keyword {
        CssWideKeyword::Inherit => true,
        CssWideKeyword::Initial => false,
        CssWideKeyword::Unset | CssWideKeyword::Revert | CssWideKeyword::RevertLayer => {
            is_inherited(key)
        }
    }
}

/// The value the CSS-wide `keyword` gives the property `key` under the parent
/// style `inherited`, or `None` when the table does not cover `key`.
pub(crate) fn defaulting_value(
    key: PropertyKey,
    keyword: CssWideKeyword,
    inherited: &ComputedValues,
) -> Option<PropertyValue> {
    if !reads_parent(key, keyword)
        && let Some(value) = initial_value(key)
    {
        return Some(value);
    }
    specified_from(key, style_read_by(key, keyword, inherited))
}

/// The `text-wrap` shorthand that a CSS-wide `keyword` gives under the parent
/// style `inherited`, for a keyword that comes from `var()` and so reaches the
/// cascade as one declaration. It reads the fields of the `TextWrap` and
/// `TextWrapStyle` rows.
pub(crate) fn text_wrap_shorthand(
    keyword: CssWideKeyword,
    inherited: &ComputedValues,
) -> TextWrapShorthand {
    let source = style_read_by(PropertyKey::TextWrap, keyword, inherited);
    TextWrapShorthand {
        mode: dup(&source.effective_text_wrap_mode),
        style: dup(&source.text_wrap_style),
    }
}

/// The `text-spacing` shorthand that a CSS-wide `keyword` gives under the
/// parent style `inherited`; see [`text_wrap_shorthand`].
pub(crate) fn text_spacing_shorthand(
    keyword: CssWideKeyword,
    inherited: &ComputedValues,
) -> TextSpacingShorthand {
    let source = style_read_by(PropertyKey::TextSpacingTrim, keyword, inherited);
    TextSpacingShorthand {
        trim: dup(&source.text_spacing_trim),
        autospace: dup(&source.text_autospace),
    }
}
