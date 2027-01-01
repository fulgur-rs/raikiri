use super::*;
use raikiri_style::{ComputedValues, VerticalLogicalSize, property::WritingMode};

#[test]
fn shortcut_matches_the_full_length_policy_including_vertical_aliases() {
    let mut values = ComputedValues::initial();
    values.width = L::MinContent;
    values.height = L::MaxContent;
    values.min_width = L::FitContent;
    values.max_width = L::MinContent;
    values.max_height = L::MaxContent;
    values.min_height = L::Auto;
    values.min_block_size = Some(L::MinContent);
    values.cssom_writing_mode = WritingMode::VerticalRl;
    values.vertical_logical_size = Some(VerticalLogicalSize {
        width: L::Px(12.0),
        height: L::Px(23.0),
    });
    for flags in [
        StyleFlags::EMPTY,
        StyleFlags::BLOCK,
        StyleFlags::INLINE_BOX,
        StyleFlags::VERTICAL_LOGICAL_SIZE,
        StyleFlags::IGNORE_WIDTH_KEYWORD,
        StyleFlags::IGNORE_HEIGHT_KEYWORD,
        StyleFlags::IGNORE_LIMIT_KEYWORDS,
        StyleFlags::MIN_CONTENT_WIDTH_AUTO,
        StyleFlags::IGNORE_LOGICAL_MIN_BLOCK,
        StyleFlags::SOURCE_VERTICAL_DIRECTION,
    ] {
        let prepared = PreparedStyle::prepare(
            &values,
            StyleMetadata {
                flags,
                ..StyleMetadata::default()
            },
        );
        for layout_wm in [WritingMode::HorizontalTb, WritingMode::VerticalRl] {
            let context = ViewContext {
                layout_wm,
                ..ViewContext::default()
            };
            let view = LayoutStyleView::new(&prepared, context, &[], &[]);
            for &property in LengthProperty::ALL {
                assert_eq!(
                    view.length(property).value,
                    view.adjusted_base_length(property).value,
                    "{property:?} in {layout_wm:?} with {flags:?}"
                );
            }
        }
    }
}
