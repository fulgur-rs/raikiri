use super::*;

#[test]
fn page_geometry_builders_preserve_metadata_and_page_index() {
    assert!(PageFragment::new().is_empty());
    let mut page_box = PageBox::new();
    page_box.width = 100.0;
    page_box.height = 120.0;
    let margins = PageFragmentInsets::new(10.0, 11.0, 12.0, 13.0);
    let insets = PageFragmentInsets::new(2.0, 3.0, 4.0, 5.0);
    let content_box = PageFragmentRect::new(18.0, 12.0, 74.0, 94.0);
    let geometry = PageFragmentPageGeometry::new(
        0,
        page_box,
        margins,
        insets,
        content_box,
        PageFragmentOrientation::Portrait,
    );
    let shifted = geometry.with_page_index(3);
    assert_eq!(shifted.page_index, 3);
    assert_eq!(shifted.page_box, page_box);
    assert_eq!(shifted.content_box, content_box);

    let page = PageFragment::with_metadata(
        3,
        page_box,
        margins,
        insets,
        content_box,
        240.0,
        Some(String::from("named")),
        PageFragmentOrientation::Portrait,
    );
    assert_eq!(page.page_index, 3);
    assert_eq!(page.page_box, page_box);
    assert_eq!(page.margins, margins);
    assert_eq!(page.content_insets, insets);
    assert_eq!(page.content_box, content_box);
    assert_eq!(page.content_origin_y, 240.0);
    assert_eq!(page.page_name.as_deref(), Some("named"));
}

#[test]
fn fragment_item_split_and_repeat_semantics_are_distinct() {
    let split = PageFragmentItem::new(
        NodeId::new(7),
        PageFragmentRect::new(0.0, 0.0, 10.0, 5.0),
        PageFragmentKind::Box,
        0,
        2,
        false,
    );
    assert!(split.is_split());

    let repeat = PageFragmentItem::new(
        NodeId::new(7),
        PageFragmentRect::new(0.0, 0.0, 10.0, 5.0),
        PageFragmentKind::Box,
        0,
        2,
        true,
    );
    assert!(!repeat.is_split());
    assert!(!PageFragmentLineRange::new(0, 1).is_empty());
    assert!(PageFragmentLineRange::new(1, 1).is_empty());
}

fn ranged(range: Option<(f32, f32)>, flow_axis: FlowAxis) -> PageFragment {
    let mut page = PageFragment::new();
    page.flow_range = range;
    page.flow_axis = flow_axis;
    page
}

fn text_root(painted_shift: f32, lines_along_x: bool) -> ProjectedTextRoot {
    ProjectedTextRoot {
        node: 0,
        x: 0.,
        y: 0.,
        width: 100.,
        lines_along_x,
        is_repeat: false,
        fragmentainer: None,
        fragment_clip: None,
        overflow_chain: None,
        painted_shift,
    }
}

#[test]
fn a_page_lists_the_lines_that_reach_into_it_where_laid_out_and_painted() {
    let first = ranged(Some((0., 100.)), FlowAxis::Y);
    let second = ranged(Some((100., 200.)), FlowAxis::Y);
    let plain = text_root(0., false);
    // The center decides one page; a line crossing the edge reaches both.
    assert!(first.owns_line(&plain, 10., 40.));
    assert!(!second.owns_line(&plain, 10., 40.));
    assert!(first.owns_line(&plain, 80., 110.));
    assert!(second.owns_line(&plain, 80., 110.));
    // A line touching the edge does not reach past it.
    assert!(!second.owns_line(&plain, 70., 100.));
    // Painted 50px lower, the line at 30..60 has its center on the first page
    // but reaches the second only where it is painted.
    let moved = text_root(50., false);
    assert!(first.owns_line(&moved, 30., 60.));
    assert!(!second.owns_line(&moved, 30., 60.));
    // Laid out across the edge and painted inside the second page, it is
    // drawn there only.
    assert!(!first.owns_line(&moved, 80., 110.));
    assert!(second.owns_line(&moved, 80., 110.));
    // The lines of a paragraph that stack along x go with their center.
    let vertical = text_root(0., true);
    assert!(!first.owns_line(&vertical, 90., 120.));
    assert!(second.owns_line(&vertical, 90., 120.));
    // No line without finite geometry or without a flow range.
    assert!(!first.owns_line(&plain, f32::NAN, 40.));
    assert!(!ranged(None, FlowAxis::Y).owns_line(&plain, 10., 40.));
}

#[test]
fn pages_across_the_flow_list_a_line_by_its_center_only() {
    let axis = FlowAxis::X {
        right_to_left: false,
        width: 300.,
        page_width: 100.,
    };
    let root = text_root(0., true);
    let first = ranged(Some((0., 100.)), axis);
    let second = ranged(Some((100., 200.)), axis);
    assert!(!first.owns_line(&root, 90., 120.));
    assert!(second.owns_line(&root, 90., 120.));
}
