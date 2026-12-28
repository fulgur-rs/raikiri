use super::*;
use crate::layout::ifc::test_support::{block_fixture, block_fixture_with_ahem, span};
use shodo::geometry::{Direction, WritingMode};
use shodo::style::{
    FontFamily, GenericFamily, LineHeight, TextAlign, TextAlignLast, TextCombineUpright,
    TextOrientation, TextWrapMode, WhiteSpaceCollapse, WordSpaceTransform,
};

fn root_style(extra: &str) -> Result<InlineStyle, IfcError> {
    let fixture = block_fixture(extra, |doc, root| {
        doc.append_text(root, "x");
    });
    inline_style(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
}

fn root_style_with_ahem(extra: &str) -> Result<InlineStyle, IfcError> {
    let fixture = block_fixture_with_ahem(extra, |doc, root| {
        doc.append_text(root, "x");
    });
    inline_style(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
}

fn fonts() -> shodo::font::FontCollection {
    crate::layout::ifc::test_support::ahem_fonts()
}

#[test]
fn font_size_weight_and_family_map() {
    let style = root_style("font-size:12px;font-weight:700;font-family:Ahem, serif").expect("map");
    assert_eq!(style.font_size, 12.0);
    assert_eq!(style.font_weight, 700.0);
    assert_eq!(
        style.font_families,
        vec![
            FontFamily::Named("Ahem".to_owned()),
            FontFamily::Generic(GenericFamily::Serif)
        ]
    );
}

#[test]
fn font_feature_settings_map_to_shodo_and_keep_computed_order() {
    let style = root_style(r#"font-feature-settings: "kern" 1, "liga" 0, "kern" 0, "KERN" 2"#)
        .expect("map");
    assert_eq!(
        style.font_features,
        vec![
            shodo::style::FontFeature {
                tag: *b"KERN",
                value: 2,
            },
            shodo::style::FontFeature {
                tag: *b"kern",
                value: 0,
            },
            shodo::style::FontFeature {
                tag: *b"liga",
                value: 0,
            },
        ]
    );
}

#[test]
fn absolute_letter_and_word_spacing_map() {
    let style = root_style("letter-spacing:2px;word-spacing:3px").expect("map");
    assert_eq!(style.letter_spacing, 2.0);
    assert_eq!(style.word_spacing, 3.0);
}

#[test]
fn word_space_transform_maps_every_computed_value() {
    for (value, expected) in [
        ("none", WordSpaceTransform::None),
        ("space", WordSpaceTransform::Space),
        ("ideographic-space", WordSpaceTransform::IdeographicSpace),
        ("space auto-phrase", WordSpaceTransform::SpaceAutoPhrase),
        (
            "ideographic-space auto-phrase",
            WordSpaceTransform::IdeographicSpaceAutoPhrase,
        ),
    ] {
        let style = root_style(&format!("word-space-transform:{value}")).expect("map");
        assert_eq!(style.word_space_transform, expected, "{value}");
    }
}

#[test]
fn word_space_transform_is_inherited_and_child_values_override_it() {
    let fixture = block_fixture("word-space-transform:space", |doc, root| {
        let inherited = span(doc, root, "display:inline");
        doc.append_text(inherited, "a");
        let none = span(doc, root, "display:inline;word-space-transform:none");
        doc.append_text(none, "b");
        let ideographic = span(
            doc,
            root,
            "display:inline;word-space-transform:ideographic-space auto-phrase",
        );
        doc.append_text(ideographic, "c");
    });
    let children = &fixture.doc.nodes[fixture.root].children;

    let inherited = inline_style(
        &fixture.cascade.computed[children[0]],
        children[0],
        &fonts(),
    )
    .expect("map inherited value");
    assert_eq!(inherited.word_space_transform, WordSpaceTransform::Space);

    let none = inline_style(
        &fixture.cascade.computed[children[1]],
        children[1],
        &fonts(),
    )
    .expect("map child override");
    assert_eq!(none.word_space_transform, WordSpaceTransform::None);

    let ideographic = inline_style(
        &fixture.cascade.computed[children[2]],
        children[2],
        &fonts(),
    )
    .expect("map second child override");
    assert_eq!(
        ideographic.word_space_transform,
        WordSpaceTransform::IdeographicSpaceAutoPhrase
    );
}

#[test]
fn word_spacing_percent_and_calc_terms_map_to_shodo() {
    let percent = root_style("font-size:20px;word-spacing:25%").expect("map percentage");
    assert_eq!(percent.word_spacing, 5.0);
    assert_eq!(percent.word_spacing_percent, 0.0);

    let calc = root_style("font-size:20px;word-spacing:calc(6px + 25%)").expect("map calc");
    assert_eq!(calc.word_spacing, 11.0);
    assert_eq!(calc.word_spacing_percent, 0.0);

    let hundred = root_style("font-size:20px;word-spacing:100%").expect("map 100 percent");
    assert_eq!(hundred.word_spacing, 20.0);
    assert_eq!(hundred.word_spacing_percent, 0.0);
}

#[test]
fn word_spacing_ch_calc_percent_maps_to_absolute_shodo_length() {
    let ch_calc = root_style_with_ahem("font-size:20px;word-spacing:calc(2ch - 1px + 25%)")
        .expect("map calc with ch and percentage");
    assert_eq!(ch_calc.word_spacing, 44.0);
    assert_eq!(ch_calc.word_spacing_percent, 0.0);
}

#[test]
fn line_height_maps_number_and_length() {
    assert_eq!(
        root_style("line-height:1.5").expect("number").line_height,
        LineHeight::Number(1.5)
    );
    assert_eq!(
        root_style("line-height:20px").expect("length").line_height,
        LineHeight::Px(20.0)
    );
}

#[test]
fn ch_spacing_is_measured_with_the_declaring_font() {
    // Ahem at 10px: one ch is 10px.
    let style = root_style_with_ahem("letter-spacing:2ch;word-spacing:1ch").expect("map");
    assert_eq!(style.letter_spacing, 20.0);
    assert_eq!(style.word_spacing, 10.0);
}

#[test]
fn an_inherited_ch_value_keeps_the_declaring_font() {
    // The root declares `2ch` at 10px; the span inherits the computed length
    // and must not re-measure it with its own 20px font.
    let fixture = block_fixture_with_ahem("letter-spacing:2ch;word-spacing:1ch", |doc, root| {
        doc.append_text(root, "x");
        let inner = span(doc, root, "display:inline;font-size:20px");
        doc.append_text(inner, "y");
    });
    let inner = fixture.doc.nodes[fixture.root].children[1];
    let style = inline_style(&fixture.cascade.computed[inner], inner, &fonts()).expect("map");
    assert_eq!(style.letter_spacing, 20.0);
    assert_eq!(style.word_spacing, 10.0);
}

#[test]
fn a_ch_calc_adds_its_length_term() {
    let style = root_style_with_ahem("letter-spacing:calc(1ch + 3px);word-spacing:calc(2ch - 1px)")
        .expect("map");
    assert_eq!(style.letter_spacing, 13.0);
    assert_eq!(style.word_spacing, 19.0);
}

#[test]
fn text_indent_in_ch_is_measured() {
    let fixture = block_fixture_with_ahem("text-indent:3ch", |doc, root| {
        doc.append_text(root, "x");
    });
    let (_, indent) = line_options(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("options");
    assert_eq!(indent, ComputedTextIndent::Px(30.0));
}

#[test]
fn an_inherited_ch_text_indent_keeps_the_declaring_font() {
    let fixture = block_fixture_with_ahem("text-indent:calc(3ch + 1px)", |doc, root| {
        let inner = span(doc, root, "display:block;font-size:20px");
        doc.append_text(inner, "y");
    });
    let inner = fixture.doc.nodes[fixture.root].children[0];
    let (_, indent) =
        line_options(&fixture.cascade.computed[inner], inner, &fonts()).expect("options");
    assert_eq!(indent, ComputedTextIndent::Px(31.0));
}

#[test]
fn a_ch_text_indent_keeps_its_percentage_term() {
    let fixture = block_fixture_with_ahem("text-indent:calc(2ch + 10%)", |doc, root| {
        doc.append_text(root, "x");
    });
    let (_, indent) = line_options(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("options");
    match indent {
        ComputedTextIndent::Calc(calc) => {
            assert_eq!(calc.px, 20.0);
            assert_eq!(calc.percent, 10.0);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn inline_edges_in_ch_are_measured() {
    let fixture = block_fixture_with_ahem("padding-left:2ch;margin-right:1ch", |doc, root| {
        doc.append_text(root, "x");
    });
    let edges = inline_edges(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("edges")
    .0;
    assert_eq!(edges.padding.inline_start, 20.0);
    assert_eq!(edges.margin.inline_end, 10.0);
}

#[test]
fn inline_edges_in_calc_ch_add_the_rest_of_the_sum() {
    let fixture = block_fixture_with_ahem(
        "padding-left:calc(2ch + 3px);margin-right:calc(1ch + 10%)",
        |doc, root| {
            doc.append_text(root, "x");
        },
    );
    let edges = inline_edges(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("edges");
    let (edges, percents) = edges;
    assert_eq!(edges.padding.inline_start, 23.0);
    assert_eq!(percents.padding.inline_start, 0.0);
    // The percentage waits for the containing block's inline size.
    assert_eq!(edges.margin.inline_end, 10.0);
    assert_eq!(percents.margin.inline_end, 0.1);
}

#[test]
fn inline_edges_in_calc_ch_with_a_percentage_keep_a_negative_padding_sum() {
    let fixture = block_fixture_with_ahem("padding-left:calc(1ch + 10% - 100px)", |doc, root| {
        doc.append_text(root, "x");
    });
    let (edges, percents) = inline_edges(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("edges");
    // Only the sum against the basis is clamped, by the engine.
    assert_eq!(edges.padding.inline_start, -90.0);
    assert_eq!(percents.padding.inline_start, 0.1);
}

#[test]
fn inline_edges_in_calc_ch_clamp_negative_padding_but_not_margin() {
    let fixture = block_fixture_with_ahem(
        "padding-left:calc(1ch - 100px);margin-left:calc(1ch - 100px)",
        |doc, root| {
            doc.append_text(root, "x");
        },
    );
    let edges = inline_edges(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("edges")
    .0;
    assert_eq!(edges.padding.inline_start, 0.0);
    assert_eq!(edges.margin.inline_start, -90.0);
}

#[test]
fn inline_edges_in_ch_use_the_declaring_element_font() {
    let fixture = block_fixture_with_ahem("", |doc, root| {
        let inner = span(
            doc,
            root,
            "display:inline;font-size:20px;padding-right:1ch;margin-left:2ch",
        );
        doc.append_text(inner, "y");
    });
    let inner = fixture.doc.nodes[fixture.root].children[0];
    let (edges, _) =
        inline_edges(&fixture.cascade.computed[inner], inner, &fonts()).expect("edges");
    assert_eq!(edges.padding.inline_end, 20.0);
    assert_eq!(edges.margin.inline_start, 40.0);
}

#[test]
fn white_space_pre_maps_to_preserve_and_no_wrap() {
    let style = root_style("white-space:pre").expect("map");
    assert_eq!(style.white_space_collapse, WhiteSpaceCollapse::Preserve);
    assert_eq!(style.text_wrap_mode, TextWrapMode::NoWrap);
}

#[test]
fn a_later_longhand_wins_over_the_legacy_white_space_keyword() {
    let style = root_style("white-space:pre;white-space-collapse:collapse").expect("map");
    assert_eq!(style.white_space_collapse, WhiteSpaceCollapse::Collapse);
    assert_eq!(style.text_wrap_mode, TextWrapMode::NoWrap);
}

#[test]
fn a_later_legacy_keyword_wins_over_an_earlier_longhand() {
    let style = root_style("white-space-collapse:preserve;white-space:nowrap").expect("map");
    assert_eq!(style.white_space_collapse, WhiteSpaceCollapse::Collapse);
    assert_eq!(style.text_wrap_mode, TextWrapMode::NoWrap);
}

#[test]
fn white_space_collapse_discard_collapses_white_space() {
    // shodo has no `discard`; its white space is collapsed.
    let style = root_style("white-space-collapse:discard").expect("discard");
    assert_eq!(style.white_space_collapse, WhiteSpaceCollapse::Collapse);
}

#[test]
fn text_align_and_last_map() {
    let fixture = block_fixture("text-align:center;text-align-last:justify", |doc, root| {
        doc.append_text(root, "x");
    });
    let (options, _) = line_options(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("options");
    assert_eq!(options.text_align, TextAlign::Center);
    assert_eq!(options.text_align_last, TextAlignLast::Justify);
}

#[test]
fn rtl_and_plaintext_bidi_set_the_paragraph_style() {
    let fixture = block_fixture("direction:rtl;unicode-bidi:plaintext", |doc, root| {
        doc.append_text(root, "x");
    });
    let cv = &fixture.cascade.computed[fixture.root];
    let root = inline_style(cv, fixture.root, &fonts()).expect("root style");
    let paragraph = paragraph_style(cv, fixture.root, root).expect("paragraph");
    assert_eq!(paragraph.direction, Direction::Rtl);
    assert!(paragraph.unicode_bidi_plaintext);
}

#[test]
fn a_block_root_drops_embed_and_isolate_but_keeps_override() {
    for (value, expected) in [
        ("isolate", s::UnicodeBidi::Normal),
        ("embed", s::UnicodeBidi::Normal),
        ("bidi-override", s::UnicodeBidi::BidiOverride),
        ("isolate-override", s::UnicodeBidi::IsolateOverride),
    ] {
        let fixture = block_fixture(&format!("unicode-bidi:{value}"), |doc, root| {
            doc.append_text(root, "x");
        });
        let cv = &fixture.cascade.computed[fixture.root];
        let root = inline_style(cv, fixture.root, &fonts()).expect("root style");
        let paragraph = paragraph_style(cv, fixture.root, root).expect("paragraph");
        assert_eq!(paragraph.root.unicode_bidi, expected, "{value}");
        assert!(!paragraph.unicode_bidi_plaintext, "{value}");
    }
}

#[test]
fn supported_vertical_writing_modes_reach_the_paragraph() {
    for (mode, expected) in [
        ("horizontal-tb", WritingMode::HorizontalTb),
        ("vertical-rl", WritingMode::VerticalRl),
        ("vertical-lr", WritingMode::VerticalLr),
    ] {
        let fixture = block_fixture(&format!("writing-mode:{mode}"), |doc, root| {
            doc.append_text(root, "x");
        });
        let cv = &fixture.cascade.computed[fixture.root];
        let root = inline_style(cv, fixture.root, &fonts()).expect("root style");
        let paragraph = paragraph_style(cv, fixture.root, root).expect("paragraph");
        assert_eq!(paragraph.writing_mode, expected, "{mode}");
    }
}

#[test]
fn sideways_writing_modes_lay_lines_out_vertically() {
    use raikiri_style::property as p;

    // `sideways-rl` runs its lines from top to bottom and `sideways-lr` from
    // bottom to top, or the other way in a right-to-left direction.
    for (mode, direction, computed, shodo_mode, inline_edges_px) in [
        (
            "sideways-rl",
            "ltr",
            p::WritingMode::SidewaysRl,
            WritingMode::SidewaysRl,
            (2.0, 3.0),
        ),
        (
            "sideways-lr",
            "ltr",
            p::WritingMode::SidewaysLr,
            WritingMode::SidewaysLr,
            (3.0, 2.0),
        ),
        (
            "sideways-lr",
            "rtl",
            p::WritingMode::SidewaysLr,
            WritingMode::SidewaysLr,
            (2.0, 3.0),
        ),
    ] {
        let fixture = block_fixture(
            &format!(
                "writing-mode:{mode};direction:{direction};padding-top:2px;\
                 padding-bottom:3px;padding-left:4px;padding-right:5px"
            ),
            |doc, root| {
                doc.append_text(root, "x");
            },
        );
        let cv = &fixture.cascade.computed[fixture.root];
        assert_eq!(cv.cssom_writing_mode, computed, "{mode}");
        let root = inline_style(cv, fixture.root, &fonts()).expect("root style");
        let paragraph = paragraph_style(cv, fixture.root, root).expect("paragraph style");
        assert_eq!(paragraph.writing_mode, shodo_mode, "{mode}");
        let (edges, _) = inline_edges(cv, fixture.root, &fonts()).expect("edges");
        assert_eq!(
            (edges.padding.inline_start, edges.padding.inline_end),
            inline_edges_px,
            "{mode}"
        );
    }
}

#[test]
fn text_orientation_and_combine_upright_map() {
    let style = root_style("text-orientation:upright;text-combine-upright:all").expect("map");
    assert_eq!(style.text_orientation, TextOrientation::Upright);
    assert_eq!(style.text_combine_upright, TextCombineUpright::All);
}

#[test]
fn autospace_auto_and_custom_sets_map_to_normal_or_none() {
    use shodo::style::TextAutospace;
    for (css, expected) in [
        ("auto", TextAutospace::Normal),
        ("normal", TextAutospace::Normal),
        ("no-autospace", TextAutospace::NoAutospace),
        ("ideograph-alpha", TextAutospace::Normal),
        ("ideograph-numeric", TextAutospace::Normal),
        ("punctuation", TextAutospace::NoAutospace),
    ] {
        let style = root_style(&format!("text-autospace:{css}")).expect(css);
        assert_eq!(style.text_autospace, expected, "{css}");
    }
}

#[test]
fn inline_edges_swap_sides_for_rtl() {
    let edges = |direction: &str| {
        let fixture = block_fixture(
            &format!("direction:{direction};margin-left:1px;margin-right:2px;padding-top:3px"),
            |doc, root| {
                doc.append_text(root, "x");
            },
        );
        inline_edges(
            &fixture.cascade.computed[fixture.root],
            fixture.root,
            &fonts(),
        )
        .expect("edges")
        .0
    };
    let ltr = edges("ltr");
    assert_eq!((ltr.margin.inline_start, ltr.margin.inline_end), (1.0, 2.0));
    assert_eq!(ltr.padding.block_start, 3.0);
    let rtl = edges("rtl");
    assert_eq!((rtl.margin.inline_start, rtl.margin.inline_end), (2.0, 1.0));
}

#[test]
fn vertical_mappers_are_one_to_one_and_fail_closed() {
    use raikiri_style::property as p;
    assert_eq!(
        map_text_orientation(p::TextOrientation::Sideways),
        Ok(TextOrientation::Sideways)
    );
    assert_eq!(
        map_text_combine_upright(p::TextCombineUpright::None),
        Ok(TextCombineUpright::None)
    );
}

#[test]
fn word_break_manual_and_every_spacing_trim_value_map() {
    use shodo::style::{TextSpacingTrim, WordBreak};
    assert_eq!(
        root_style("word-break:manual").expect("manual").word_break,
        WordBreak::Manual
    );
    for (css, expected) in [
        ("normal", TextSpacingTrim::Normal),
        ("space-all", TextSpacingTrim::SpaceAll),
        ("trim-start", TextSpacingTrim::TrimStart),
        ("space-first", TextSpacingTrim::SpaceFirst),
        ("trim-both", TextSpacingTrim::TrimBoth),
        ("trim-all", TextSpacingTrim::TrimAll),
        ("auto", TextSpacingTrim::Auto),
    ] {
        let style = root_style(&format!("text-spacing-trim:{css}")).expect(css);
        assert_eq!(style.text_spacing_trim, expected, "{css}");
    }
}

#[test]
fn inline_edges_follow_vertical_writing_mode_and_direction() {
    use shodo::node::Sides;

    for (css, expected_margin, expected_padding, expected_border) in [
        (
            "writing-mode:vertical-rl;direction:ltr",
            Sides {
                inline_start: 1.0,
                inline_end: 3.0,
                block_start: 2.0,
                block_end: 4.0,
            },
            Sides {
                inline_start: 5.0,
                inline_end: 7.0,
                block_start: 6.0,
                block_end: 8.0,
            },
            Sides {
                inline_start: 9.0,
                inline_end: 11.0,
                block_start: 10.0,
                block_end: 12.0,
            },
        ),
        (
            "writing-mode:vertical-lr;direction:rtl",
            Sides {
                inline_start: 3.0,
                inline_end: 1.0,
                block_start: 4.0,
                block_end: 2.0,
            },
            Sides {
                inline_start: 7.0,
                inline_end: 5.0,
                block_start: 8.0,
                block_end: 6.0,
            },
            Sides {
                inline_start: 11.0,
                inline_end: 9.0,
                block_start: 12.0,
                block_end: 10.0,
            },
        ),
    ] {
        let fixture = block_fixture(
            &format!(
                "{css};margin:1px 2px 3px 4px;padding:5px 6px 7px 8px;border-style:solid;border-width:9px 10px 11px 12px"
            ),
            |doc, root| {
                doc.append_text(root, "x");
            },
        );
        let edges = inline_edges(
            &fixture.cascade.computed[fixture.root],
            fixture.root,
            &fonts(),
        )
        .expect("vertical")
        .0;
        assert_eq!(edges.margin, expected_margin, "{css}");
        assert_eq!(edges.padding, expected_padding, "{css}");
        assert_eq!(edges.border, expected_border, "{css}");
    }
}

#[test]
fn percentage_and_calc_edges_keep_their_percentage_apart() {
    let fixture = block_fixture(
        "padding-left:10%;padding-right:calc(20% + 3px);margin-left:25%;margin-right:calc(5% + 2px);margin-top:50%;letter-spacing:10%",
        |doc, root| {
            doc.append_text(root, "x");
        },
    );
    let cv = &fixture.cascade.computed[fixture.root];
    let (edges, percents) = inline_edges(cv, fixture.root, &fonts()).expect("edges");
    assert_eq!(
        (edges.padding.inline_start, percents.padding.inline_start),
        (0.0, 0.1)
    );
    assert_eq!(
        (edges.padding.inline_end, percents.padding.inline_end),
        (3.0, 0.2)
    );
    assert_eq!(
        (edges.margin.inline_start, percents.margin.inline_start),
        (0.0, 0.25)
    );
    assert_eq!(
        (edges.margin.inline_end, percents.margin.inline_end),
        (2.0, 0.05)
    );
    assert_eq!(
        (edges.margin.block_start, percents.margin.block_start),
        (0.0, 0.5)
    );
    // Letter spacing keeps its absolute part only.
    let style = inline_style(cv, fixture.root, &fonts()).expect("style");
    assert_eq!(style.letter_spacing, cv.letter_spacing.px());
}

#[test]
fn percentage_edges_follow_the_logical_sides() {
    let percents = |css: &str| {
        let fixture = block_fixture(&format!("{css};padding-left:10%"), |doc, root| {
            doc.append_text(root, "x");
        });
        inline_edges(
            &fixture.cascade.computed[fixture.root],
            fixture.root,
            &fonts(),
        )
        .expect("edges")
        .1
        .padding
    };
    assert_eq!(percents("direction:ltr").inline_start, 0.1);
    assert_eq!(percents("direction:rtl").inline_end, 0.1);
    assert_eq!(percents("writing-mode:vertical-rl").block_end, 0.1);
}

#[test]
fn absolute_edges_have_no_percentage() {
    let fixture = block_fixture("padding:3px;margin:4px auto", |doc, root| {
        doc.append_text(root, "x");
    });
    let (edges, percents) = inline_edges(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("edges");
    assert!(percents.is_zero());
    assert_eq!(edges.padding.inline_start, 3.0);
    assert_eq!(edges.margin.block_start, 4.0);
    assert_eq!(edges.margin.inline_start, 0.0);
}

#[test]
fn a_vertical_align_percentage_resolves_against_the_line_height() {
    // CSS 2.1 10.8.1: 50% of a 20px line height raises the box by 10px.
    let style = root_style("line-height:20px;vertical-align:50%").expect("map");
    assert_eq!(
        style.vertical_align,
        shodo::style::VerticalAlign::Length(10.0)
    );
    let style = root_style("line-height:20px;vertical-align:calc(50% + 1px)").expect("map");
    assert_eq!(
        style.vertical_align,
        shodo::style::VerticalAlign::Length(11.0)
    );
}

#[test]
fn generic_families_shodo_does_not_name_take_the_nearest_one() {
    use shodo::style::{FontFamily, GenericFamily};
    for (css, expected) in [
        ("ui-serif", GenericFamily::Serif),
        ("ui-sans-serif", GenericFamily::SansSerif),
        ("ui-monospace", GenericFamily::Monospace),
        ("ui-rounded", GenericFamily::SansSerif),
        ("math", GenericFamily::Serif),
        ("emoji", GenericFamily::SansSerif),
        ("fangsong", GenericFamily::Serif),
    ] {
        let style = root_style(&format!("font-family:{css}")).expect(css);
        assert_eq!(
            style.font_families,
            [FontFamily::Generic(expected)],
            "{css}"
        );
    }
}

#[test]
fn the_wrap_longhand_after_a_legacy_keyword_changes_only_the_wrap() {
    let style = root_style("white-space:pre-wrap;text-wrap-mode:nowrap").expect("map");
    assert_eq!(style.white_space_collapse, WhiteSpaceCollapse::Preserve);
    assert_eq!(style.text_wrap_mode, TextWrapMode::NoWrap);
}

#[test]
fn word_break_break_word_preserves_its_legacy_keyword_semantics() {
    for (css, expected_wrap) in [
        (
            "word-break:break-word;overflow-wrap:normal",
            s::OverflowWrap::Normal,
        ),
        (
            "word-break:break-word;overflow-wrap:anywhere",
            s::OverflowWrap::Anywhere,
        ),
    ] {
        let style = root_style(css).expect("map");
        assert_eq!(style.word_break, s::WordBreak::BreakWord, "{css}");
        assert_eq!(style.overflow_wrap, expected_wrap, "{css}");
    }
}

#[test]
fn hanging_punctuation_first_maps_to_the_first_flag() {
    let fixture = block_fixture("hanging-punctuation:first", |doc, root| {
        doc.append_text(root, "x");
    });
    let (options, _) = line_options(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("options");
    assert_eq!(
        options.hanging_punctuation,
        s::HangingPunctuation {
            first: true,
            ..s::HangingPunctuation::default()
        }
    );
}

#[test]
fn hanging_punctuation_last_maps_to_the_last_flag() {
    let fixture = block_fixture("hanging-punctuation:last", |doc, root| {
        doc.append_text(root, "x");
    });
    let (options, _) = line_options(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("options");
    assert_eq!(
        options.hanging_punctuation,
        s::HangingPunctuation {
            last: true,
            ..s::HangingPunctuation::default()
        }
    );
}

#[test]
fn every_inline_style_carries_its_own_hanging_punctuation() {
    // An inline box's value replaces the paragraph's, so `none` is explicit.
    assert_eq!(
        root_style("").expect("map").hanging_punctuation,
        Some(s::HangingPunctuation::default())
    );
    assert_eq!(
        root_style("hanging-punctuation:first")
            .expect("map")
            .hanging_punctuation,
        Some(s::HangingPunctuation {
            first: true,
            ..s::HangingPunctuation::default()
        })
    );
    assert_eq!(
        root_style("hanging-punctuation:last")
            .expect("map")
            .hanging_punctuation,
        Some(s::HangingPunctuation {
            last: true,
            ..s::HangingPunctuation::default()
        })
    );
}

#[test]
fn hanging_punctuation_full_grammar_maps_all_root_and_inline_flags() {
    for (css, (first, last, force_end, allow_end)) in [
        ("none", (false, false, false, false)),
        ("first", (true, false, false, false)),
        ("last", (false, true, false, false)),
        ("force-end", (false, false, true, false)),
        ("allow-end", (false, false, false, true)),
        ("first last", (true, true, false, false)),
        ("first force-end", (true, false, true, false)),
        ("first allow-end", (true, false, false, true)),
        ("force-end last", (false, true, true, false)),
        ("allow-end last", (false, true, false, true)),
        ("first force-end last", (true, true, true, false)),
        ("first allow-end last", (true, true, false, true)),
    ] {
        let expected = s::HangingPunctuation {
            first,
            last,
            force_end,
            allow_end,
        };
        let fixture = block_fixture(&format!("hanging-punctuation:{css}"), |doc, root| {
            doc.append_text(root, "x");
        });
        let computed = &fixture.cascade.computed[fixture.root];
        let options = line_options(computed, fixture.root, &fonts())
            .expect("root options")
            .0;
        let inline = inline_style(computed, fixture.root, &fonts()).expect("inline style");
        assert_eq!(options.hanging_punctuation, expected, "root {css}");
        assert_eq!(inline.hanging_punctuation, Some(expected), "inline {css}");
    }
}

#[test]
fn hanging_punctuation_combinations_inherit_and_inline_none_clears_root_flags() {
    let fixture = block_fixture("hanging-punctuation:first force-end last", |doc, root| {
        for css in [
            "display:inline",
            "display:inline;hanging-punctuation:none",
            "display:inline;hanging-punctuation:first allow-end",
        ] {
            let child = span(doc, root, css);
            doc.append_text(child, "x");
        }
    });
    let children = &fixture.doc.nodes[fixture.root].children;
    for (&node, expected) in children.iter().zip([
        s::HangingPunctuation {
            first: true,
            last: true,
            force_end: true,
            allow_end: false,
        },
        s::HangingPunctuation::default(),
        s::HangingPunctuation {
            first: true,
            last: false,
            force_end: false,
            allow_end: true,
        },
    ]) {
        let mapped = inline_style(&fixture.cascade.computed[node], node, &fonts()).expect("map");
        assert_eq!(mapped.hanging_punctuation, Some(expected));
    }
}

#[test]
fn no_hanging_punctuation_leaves_the_flags_clear() {
    let fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "x");
    });
    let (options, _) = line_options(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("options");
    assert_eq!(
        options.hanging_punctuation,
        s::HangingPunctuation::default()
    );
}

#[test]
fn inline_relative_insets_resolve_percentages_against_the_width() {
    let insets = |css: &str| {
        let fixture = block_fixture(&format!("position:relative;{css}"), |doc, root| {
            doc.append_text(root, "x");
        });
        InlineRelativeInsets::of(&fixture.cascade.computed[fixture.root]).expect("relative")
    };
    assert_eq!(
        insets("left:2px;top:3px").offset(200.0, None, false),
        (2.0, 3.0)
    );
    assert_eq!(
        insets("right:2px;bottom:3px").offset(200.0, None, false),
        (-2.0, -3.0)
    );
    assert!(!insets("left:2px;top:3px").has_percentage());
    // A z-index does not drop the offset; the stacking context is not drawn.
    assert_eq!(
        insets("left:2px;z-index:1").offset(200.0, None, false),
        (2.0, 0.0)
    );
    // A horizontal percentage refers to the containing block's width, and
    // `left` wins over `right` before the width is known.
    let percent = insets("left:50%;right:10px");
    assert!(percent.has_percentage());
    assert_eq!(percent.offset(0.0, None, false), (0.0, 0.0));
    assert_eq!(percent.offset(200.0, None, false), (100.0, 0.0));
    assert_eq!(
        insets("right:calc(10% + 1px)").offset(200.0, None, false),
        (-21.0, 0.0)
    );
    // A vertical percentage refers to a definite height, and counts as
    // `auto` without one; `bottom` then applies.
    let vertical = insets("top:50%;bottom:4px");
    assert!(vertical.has_percentage());
    assert_eq!(vertical.offset(200.0, None, false), (0.0, -4.0));
    assert_eq!(vertical.offset(200.0, Some(200.0), false), (0.0, 100.0));
    assert_eq!(
        insets("top:calc(1% + 1px)").offset(200.0, Some(100.0), false),
        (0.0, 2.0)
    );
    // A zero percentage is still a percentage.
    let zero = insets("top:0%;bottom:4px");
    assert!(zero.has_percentage());
    assert_eq!(zero.offset(200.0, None, false), (0.0, -4.0));
    assert_eq!(zero.offset(200.0, Some(100.0), false), (0.0, 0.0));
    // A large percentage is scaled before it is multiplied, so a used value
    // within range does not overflow on the way.
    let (dx, _) = insets("left:1e37%").offset(100.0, None, false);
    assert!((dx / 1e37 - 1.0).abs() < 1e-3, "{dx}");
}

#[test]
fn inline_relative_insets_prefer_right_in_an_rtl_containing_block() {
    let fixture = block_fixture("position:relative;left:5px;right:10%", |doc, root| {
        doc.append_text(root, "x");
    });
    let insets =
        InlineRelativeInsets::of(&fixture.cascade.computed[fixture.root]).expect("relative");
    assert_eq!(insets.offset(200.0, None, false), (5.0, 0.0));
    assert_eq!(insets.offset(200.0, None, true), (-20.0, 0.0));
}

#[test]
fn inline_relative_insets_are_none_for_a_box_that_is_not_relative() {
    let fixture = block_fixture("left:2px", |doc, root| {
        doc.append_text(root, "x");
    });
    assert_eq!(
        InlineRelativeInsets::of(&fixture.cascade.computed[fixture.root]),
        None
    );
}

#[test]
fn values_shodo_does_not_name_map_to_their_equivalents() {
    use shodo::style::{TextAlignLast, TextJustify, TextTransform};
    assert_eq!(
        root_style("text-transform:math-auto")
            .expect("math-auto")
            .text_transform,
        TextTransform::None
    );
    let fixture = block_fixture(
        "text-align-last:match-parent;text-justify:distribute",
        |doc, root| {
            doc.append_text(root, "x");
        },
    );
    let (options, _) = line_options(
        &fixture.cascade.computed[fixture.root],
        fixture.root,
        &fonts(),
    )
    .expect("options");
    assert_eq!(options.text_align_last, TextAlignLast::Auto);
    assert_eq!(options.text_justify, TextJustify::InterCharacter);
}

#[test]
fn text_emphasis_maps_shapes_fill_and_position() {
    use shodo::style::{TextEmphasisPosition as P, TextEmphasisShape as S};
    let emphasis = |css: &str| root_style(css).expect("map").text_emphasis;
    assert_eq!(emphasis(""), None);
    assert_eq!(emphasis("text-emphasis-style:none"), None);
    let dot = emphasis("text-emphasis-style:dot").expect("dot");
    assert_eq!(
        (dot.shape, dot.filled, dot.position),
        (S::Dot, true, P::OverRight)
    );
    let open = emphasis("text-emphasis-style:open triangle;text-emphasis-position:under left")
        .expect("triangle");
    assert_eq!(
        (open.shape, open.filled, open.position),
        (S::Triangle, false, P::UnderLeft)
    );
    for (css, shape) in [
        ("circle", S::Circle),
        ("double-circle", S::DoubleCircle),
        ("sesame", S::Sesame),
    ] {
        let mapped = emphasis(&format!("text-emphasis-style:{css}")).expect("shape");
        assert_eq!(mapped.shape, shape);
    }
    let over_left =
        emphasis("text-emphasis-style:dot;text-emphasis-position:over left").expect("over left");
    assert_eq!(over_left.position, P::OverLeft);
    let under =
        emphasis("text-emphasis-style:dot;text-emphasis-position:under right").expect("under");
    assert_eq!(under.position, P::UnderRight);
    // A fill alone is a circle in horizontal and a sesame in vertical text.
    let open_default = emphasis("text-emphasis-style:open").expect("open");
    assert_eq!(
        (open_default.shape, open_default.filled),
        (S::Circle, false)
    );
    let vertical =
        emphasis("text-emphasis-style:filled;writing-mode:vertical-rl").expect("vertical");
    assert_eq!(vertical.shape, S::Sesame);
    // A string mark is its first character.
    let string = emphasis("text-emphasis-style:'xy'").expect("string");
    assert_eq!((string.shape, string.filled), (S::Custom('x'), true));
    // `auto` stays `over right` without a content language.
    let auto = emphasis("text-emphasis-style:dot;text-emphasis-position:auto").expect("auto");
    assert_eq!(auto.position, P::OverRight);
}

#[test]
fn auto_emphasis_position_is_under_for_horizontal_chinese_only() {
    use shodo::style::TextEmphasisPosition as P;
    let resolve = |css: &str, lang: Option<&str>| {
        let fixture = block_fixture(css, |doc, root| {
            doc.append_text(root, "x");
        });
        let cv = &fixture.cascade.computed[fixture.root];
        let mut style = inline_style(cv, fixture.root, &fonts()).expect("map");
        style.lang = lang.map(str::to_owned);
        resolve_auto_emphasis_position(cv, &mut style);
        style.text_emphasis.map(|emphasis| emphasis.position)
    };
    let auto = "text-emphasis-style:dot;text-emphasis-position:auto";
    assert_eq!(resolve(auto, Some("zh")), Some(P::UnderRight));
    assert_eq!(resolve(auto, Some("zh-hant")), Some(P::UnderRight));
    assert_eq!(resolve(auto, Some("ja")), Some(P::OverRight));
    assert_eq!(resolve(auto, Some("zhx")), Some(P::OverRight));
    assert_eq!(resolve(auto, None), Some(P::OverRight));
    let vertical = format!("{auto};writing-mode:vertical-rl");
    assert_eq!(resolve(&vertical, Some("zh")), Some(P::OverRight));
    // The sideways modes are horizontal typographic modes.
    for mode in ["sideways-rl", "sideways-lr"] {
        let sideways = format!("{auto};writing-mode:{mode}");
        assert_eq!(
            resolve(&sideways, Some("zh")),
            Some(P::UnderRight),
            "{mode}"
        );
    }
    // An explicit position is kept.
    let explicit = "text-emphasis-style:dot;text-emphasis-position:over right";
    assert_eq!(resolve(explicit, Some("zh")), Some(P::OverRight));
    // No marks, nothing to resolve.
    assert_eq!(resolve("text-emphasis-position:auto", Some("zh")), None);
}

#[test]
fn ellipsis_needs_a_non_visible_inline_overflow() {
    let ends = |css: &str| {
        let fixture = block_fixture(css, |doc, root| {
            doc.append_text(root, "x");
        });
        ends_in_ellipsis(&fixture.cascade.computed[fixture.root])
    };
    assert!(ends("text-overflow:ellipsis;overflow:hidden"));
    assert!(ends("text-overflow:ellipsis;overflow-x:clip"));
    assert!(!ends("text-overflow:ellipsis"));
    // The inline axis of vertical and sideways modes is vertical. `clip`
    // keeps the other axis `visible`.
    for mode in ["vertical-rl", "sideways-rl", "sideways-lr"] {
        assert!(
            ends(&format!(
                "writing-mode:{mode};text-overflow:ellipsis;overflow-x:visible;overflow-y:clip"
            )),
            "{mode}"
        );
        assert!(
            !ends(&format!(
                "writing-mode:{mode};text-overflow:ellipsis;overflow-x:clip;overflow-y:visible"
            )),
            "{mode}"
        );
    }
    assert!(!ends("text-overflow:clip;overflow:hidden"));
    assert!(!ends("overflow:hidden"));
}

#[test]
fn inline_relative_insets_prefer_the_start_side_of_a_vertical_containing_block() {
    let fixture = block_fixture(
        "position:relative;left:5px;right:10%;top:3px;bottom:4px",
        |doc, root| {
            doc.append_text(root, "x");
        },
    );
    let insets =
        InlineRelativeInsets::of(&fixture.cascade.computed[fixture.root]).expect("relative");
    assert!(insets.depends_on_containing_block());
    // vertical-rl: right is the block start; top is the inline start in ltr.
    assert_eq!(
        insets.offset_in(200.0, None, WritingMode::VerticalRl, false),
        (-20.0, 3.0)
    );
    assert_eq!(
        insets.offset_in(200.0, None, WritingMode::VerticalRl, true),
        (-20.0, -4.0)
    );
    assert_eq!(
        insets.offset_in(200.0, None, WritingMode::VerticalLr, false),
        (5.0, 3.0)
    );
    // sideways-lr: the inline axis runs bottom to top.
    assert_eq!(
        insets.offset_in(200.0, None, WritingMode::SidewaysLr, false),
        (5.0, -4.0)
    );
}

#[test]
fn comparison_margins_resolve_their_percentages_against_zero_in_inline_edges() {
    // Line layout takes only a linear `px + percent` edge, so a comparison
    // keeps its branches without a percentage and drops the others.
    let mut values = ComputedValues::initial();
    values.margin.left = crate::layout::test_support::compared_length("max(10px, 5%)");
    values.margin.right = crate::layout::test_support::compared_length("min(10px, 5%)");
    let (edges, percents) = inline_edges(&values, 0, &fonts()).expect("edges");
    assert_eq!(edges.margin.inline_start, 10.0);
    assert_eq!(edges.margin.inline_end, 0.0);
    assert_eq!(percents.margin.inline_start, 0.0);
    assert_eq!(percents.margin.inline_end, 0.0);
}

fn root_line_clamp(extra: &str) -> p::LineClamp {
    let fixture = block_fixture(extra, |doc, root| {
        doc.append_text(root, "x");
    });
    effective_line_clamp(&fixture.cascade.computed[fixture.root])
}

#[test]
fn webkit_line_clamp_applies_only_to_a_vertical_webkit_box() {
    let clamped = p::LineClamp::Lines {
        count: 2,
        ellipsis: true,
    };
    for display in ["-webkit-box", "-webkit-inline-box"] {
        assert_eq!(
            root_line_clamp(&format!(
                "display:{display};-webkit-box-orient:vertical;-webkit-line-clamp:2"
            )),
            clamped,
            "{display}"
        );
    }
    for extra in [
        "display:-webkit-box;-webkit-line-clamp:2",
        "display:block;-webkit-box-orient:vertical;-webkit-line-clamp:2",
    ] {
        assert_eq!(
            root_line_clamp(extra),
            p::LineClamp::WebkitLegacy { count: 2 },
            "{extra}"
        );
    }
    assert_eq!(
        root_line_clamp("display:block;line-clamp:3"),
        p::LineClamp::Lines {
            count: 3,
            ellipsis: true,
        }
    );
}

#[test]
fn text_box_edge_maps_each_side_and_reads_auto_as_text() {
    use shodo::style::{TextBoxEdge, TextEdge};
    let edge = |css: &str| root_style(css).expect("map").text_box_edge;
    assert_eq!(edge("text-box-edge:auto"), TextBoxEdge::default());
    assert_eq!(
        edge("text-box-edge:cap alphabetic"),
        TextBoxEdge {
            over: TextEdge::Cap,
            under: TextEdge::Alphabetic
        }
    );
    assert_eq!(
        edge("text-box-edge:ex text"),
        TextBoxEdge {
            over: TextEdge::Ex,
            under: TextEdge::Text
        }
    );
    // `ideographic-ink` has no ink bounds here and trims like `ideographic`.
    assert_eq!(
        edge("text-box-edge:ideographic-ink"),
        TextBoxEdge {
            over: TextEdge::Ideographic,
            under: TextEdge::Ideographic
        }
    );
}
