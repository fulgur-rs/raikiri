use super::super::vertical_columns::width_at_height;
use super::*;
use crate::layout::test_support::{ahem_table, page_box_800x600, with_ahem, with_resumed_session};

fn with_vertical_cell(css: &str, check: impl FnOnce(&mut LayoutSession<'_>, usize)) {
    let (mut doc, cascade, [_, _, cell]) =
        ahem_table("writing-mode:vertical-rl", css, |doc, id| {
            doc.append_text(id, "AAAA BBBB");
        });
    crate::layout::layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    with_resumed_session(&mut doc, |tree| {
        tree.sync_layout_cache_mutations();
        check(tree, cell);
    });
}

#[test]
fn auto_cell_measurements_keep_the_epoch_and_follow_the_available_height() {
    with_vertical_cell("width:auto;height:auto;padding:0", |tree, cell| {
        let start = tree.layout_cache_context.epoch();
        // Two four-letter words fit beside each other in one column at 90px.
        // At 40px the two columns each take the 10px line height.
        for (height, width) in [(90.0, 10.0), (40.0, 20.0), (90.0, 10.0)] {
            assert_eq!(width_at_height(tree, cell, height), width);
            assert_eq!(tree.layout_cache_context.epoch(), start);
            assert_eq!(tree.override_checkpoint(), 0);
        }
    });
}

#[test]
fn measuring_at_a_given_height_respects_the_width_floor_and_restores_each_axis() {
    for (css, expected) in [
        ("width:32px;padding:0", 32.0),
        ("height:40px;padding:0", 10.0),
        ("width:32px;height:40px;padding:0", 32.0),
    ] {
        with_vertical_cell(css, |tree, cell| {
            let size = tree.table_style(cell).size();
            let start = tree.layout_cache_context.epoch();
            assert_eq!(width_at_height(tree, cell, 90.0), expected, "{css}");
            assert_ne!(tree.layout_cache_context.epoch(), start, "{css}");
            assert_eq!(tree.table_style(cell).size(), size);
            assert_eq!(tree.override_checkpoint(), 0);
        });
    }
}

#[test]
fn a_retained_height_keyword_still_needs_a_temporary_auto_override() {
    with_vertical_cell("height:min-content;padding:0", |tree, cell| {
        assert!(tree.table_style(cell).size().height.is_auto());
        let keyword = tree.retained_height_keyword(cell);
        assert_eq!(keyword, Some(raikiri_style::ContentSizeKeyword::MinContent));
        let start = tree.layout_cache_context.epoch();
        assert_eq!(width_at_height(tree, cell, 90.0), 10.0);
        assert_ne!(tree.layout_cache_context.epoch(), start);
        assert_eq!(tree.retained_height_keyword(cell), keyword);
        assert_eq!(tree.override_checkpoint(), 0);
    });
}

#[test]
fn an_outer_auto_override_keeps_its_scope_during_the_measurement() {
    with_vertical_cell("height:min-content;padding:0", |tree, cell| {
        let key = tree.nodes.box_key(cell).unwrap();
        let auto = length_override(
            raikiri_layout_style::LengthProperty::Height,
            raikiri_style::ComputedLengthPercentageOrAuto::Auto,
        );
        tree.with_overrides(vec![(key, auto)], |tree| {
            let start = tree.layout_cache_context.epoch();
            assert_eq!(tree.retained_height_keyword(cell), None);
            assert_eq!(width_at_height(tree, cell, 40.0), 20.0);
            assert_eq!(tree.layout_cache_context.epoch(), start);
            assert_eq!(tree.override_checkpoint(), 1);
        });
        assert_eq!(tree.override_checkpoint(), 0);
        assert_eq!(
            tree.retained_height_keyword(cell),
            Some(raikiri_style::ContentSizeKeyword::MinContent)
        );
    });
}
