use super::*;
use crate::cascade::cascade;
use crate::property::BorderCollapseValue;
use crate::resolve::ComputedLength;
use crate::ruletree::build_rule_tree;
use crate::test_dom::TestDoc;

mod cellpadding_scaling_tests;

#[test]
fn col_width_attribute_maps_html_dimensions_below_author_css() {
    use crate::resolve::ComputedLengthPercentageOrAuto as Width;
    for (attribute, authored, expected) in [
        ("40", None, Width::Px(40.0)),
        ("50%", None, Width::Percent(50.0)),
        (" 10.5px", None, Width::Px(10.5)),
        ("0", None, Width::Px(0.0)),
        ("-1", None, Width::Auto),
        ("", None, Width::Auto),
        ("40", Some("width:12px"), Width::Px(12.0)),
        ("40", Some("width:auto"), Width::Auto),
    ] {
        let mut doc = TestDoc::new();
        let column = doc.push_element_with_attrs(0, "col", authored, &[("width", attribute)]);
        let result = cascade(&doc, &build_rule_tree(&doc)).unwrap();
        assert_eq!(
            result.computed[column].width, expected,
            "{attribute:?} / {authored:?}"
        );
    }
}

#[test]
fn col_width_hint_is_scoped_to_html_columns() {
    let mut doc = TestDoc::new();
    let foreign =
        doc.push_element_with_namespace(0, "col", "http://www.w3.org/2000/svg", &[("width", "40")]);
    let div = doc.push_element_with_attrs(0, "div", None, &[("width", "40")]);
    let result = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    for node in [foreign, div] {
        assert_eq!(
            result.computed[node].width,
            crate::resolve::ComputedLengthPercentageOrAuto::Auto
        );
    }
}

#[test]
fn parse_non_negative_integer_follows_the_html_integer_rules() {
    assert_eq!(parse_non_negative_integer("0"), Some(0));
    assert_eq!(parse_non_negative_integer("  12px"), Some(12));
    assert_eq!(parse_non_negative_integer("+3"), Some(3));
    assert_eq!(parse_non_negative_integer("-0"), Some(0));
    assert_eq!(parse_non_negative_integer("7.9"), Some(7));
    assert_eq!(parse_non_negative_integer("99999999999"), Some(u32::MAX));
    assert_eq!(
        parse_wide_non_negative_integer("99999999999"),
        Some(99_999_999_999)
    );
    assert_eq!(parse_non_negative_integer("-1"), None);
    assert_eq!(parse_non_negative_integer(""), None);
    assert_eq!(parse_non_negative_integer("x1"), None);
    assert_eq!(parse_non_negative_integer("+"), None);
}

#[test]
fn cellspacing_maps_to_border_spacing() {
    let mut doc = TestDoc::new();
    let zero = doc.push_element_with_attrs(0, "table", None, &[("cellspacing", "0")]);
    let five = doc.push_element_with_attrs(0, "table", None, &[("cellspacing", " 5")]);
    let invalid = doc.push_element_with_attrs(0, "table", None, &[("cellspacing", "-3")]);
    let tree = build_rule_tree(&doc);
    let r = cascade(&doc, &tree).expect("cascade Ok");
    let spacing = |id: usize| {
        let bs = &r.computed[id].border_spacing;
        (bs.horizontal, bs.vertical)
    };
    assert_eq!(spacing(zero), (ComputedLength(0.0), ComputedLength(0.0)));
    assert_eq!(spacing(five), (ComputedLength(5.0), ComputedLength(5.0)));
    // No hint: the initial value stays.
    assert_eq!(spacing(invalid), (ComputedLength(0.0), ComputedLength(0.0)));
}

#[test]
fn author_border_spacing_beats_cellspacing() {
    let mut doc = TestDoc::new();
    let table = doc.push_element_with_attrs(
        0,
        "table",
        Some("border-spacing: 7px"),
        &[("cellspacing", "0")],
    );
    let tree = build_rule_tree(&doc);
    let r = cascade(&doc, &tree).expect("cascade Ok");
    assert_eq!(
        r.computed[table].border_spacing.horizontal,
        ComputedLength(7.0)
    );
}

#[test]
fn rules_attribute_collapses_borders_and_hides_the_table_border() {
    let mut doc = TestDoc::new();
    let groups = doc.push_element_with_attrs(0, "table", None, &[("rules", "GROUPS")]);
    let unknown = doc.push_element_with_attrs(0, "table", None, &[("rules", "some")]);
    let tree = build_rule_tree(&doc);
    let r = cascade(&doc, &tree).expect("cascade Ok");
    let cv = &r.computed[groups];
    assert_eq!(cv.border_collapse, BorderCollapseValue::Collapse);
    for side in [
        cv.border.top.style,
        cv.border.right.style,
        cv.border.bottom.style,
        cv.border.left.style,
    ] {
        assert_eq!(side, BorderStyle::Hidden);
    }
    assert_eq!(
        r.computed[unknown].border_collapse,
        BorderCollapseValue::Separate
    );
}

#[test]
fn table_hints_apply_only_to_html_table() {
    let mut doc = TestDoc::new();
    let div = doc.push_element_with_attrs(0, "div", None, &[("cellspacing", "4")]);
    let tree = build_rule_tree(&doc);
    let r = cascade(&doc, &tree).expect("cascade Ok");
    assert_eq!(
        r.computed[div].border_spacing.horizontal,
        ComputedLength(0.0)
    );
}

#[test]
fn cellpadding_uses_the_nearest_html_table_and_preserves_author_padding() {
    use crate::resolve::ComputedLengthPercentage as Padding;
    for (attribute, expected) in [("0", 0.0), (" 5px", 5.0), ("-1", 0.0), ("", 0.0)] {
        let mut doc = TestDoc::new();
        let table = doc.push_element_with_attrs(0, "TABLE", None, &[("cellpadding", attribute)]);
        let row = doc.push_element(table, "tr", None);
        let cell = doc.push_element(row, "TD", None);
        let header = doc.push_element(row, "th", Some("padding-left:9px"));
        let nested = doc.push_element(cell, "table", None);
        let nested_cell = doc.push_element(nested, "td", None);
        let padded_nested =
            doc.push_element_with_attrs(cell, "table", None, &[("cellpadding", "3")]);
        let padded_cell = doc.push_element(padded_nested, "td", None);
        let foreign = doc.push_element_with_namespace(row, "td", "http://www.w3.org/2000/svg", &[]);
        let unrelated = doc.push_element(row, "div", None);
        let orphan = doc.push_element(0, "td", None);
        let result = cascade(&doc, &build_rule_tree(&doc)).unwrap();
        let cv = &result.computed[cell];
        for side in [
            cv.padding.top.clone(),
            cv.padding.right.clone(),
            cv.padding.bottom.clone(),
            cv.padding.left.clone(),
        ] {
            assert_eq!(side, Padding::Px(expected).into(), "{attribute:?}");
        }
        assert_eq!(
            result.computed[header].padding.top,
            Padding::Px(expected).into()
        );
        assert_eq!(
            result.computed[header].padding.left,
            Padding::Px(9.0).into()
        );
        assert_eq!(
            result.computed[padded_cell].padding.left,
            Padding::Px(3.0).into()
        );
        for node in [nested_cell, foreign, unrelated, orphan] {
            assert_eq!(result.computed[node].padding.left, Padding::Px(0.0).into());
        }
    }
}

/// `(width, style)` of the top, right, bottom and left borders.
fn borders(cv: &crate::ComputedValues) -> [(f32, BorderStyle); 4] {
    let b = &cv.border;
    [b.top, b.right, b.bottom, b.left].map(|side| (side.width.0, side.style))
}

#[test]
fn border_attribute_gives_the_table_an_outset_border_and_its_cells_an_inset_one() {
    use BorderStyle::{Inset, None as NoStyle, Outset};
    // Values as Chromium maps them: a value that does not parse is 1px.
    for (value, table, cell) in [
        ("1", (1.0, Outset), (1.0, Inset)),
        ("5", (5.0, Outset), (1.0, Inset)),
        (" 3px", (3.0, Outset), (1.0, Inset)),
        ("abc", (1.0, Outset), (1.0, Inset)),
        ("-2", (1.0, Outset), (1.0, Inset)),
        ("99999999999", (1.0, Outset), (1.0, Inset)),
        ("0", (0.0, NoStyle), (0.0, NoStyle)),
    ] {
        let mut doc = TestDoc::new();
        let t = doc.push_element_with_attrs(0, "table", None, &[("border", value)]);
        let body = doc.push_element(t, "tbody", None);
        let row = doc.push_element(body, "tr", None);
        let td = doc.push_element(row, "td", None);
        let th = doc.push_element(row, "th", Some("border-left-style: dashed"));
        // A nested table does not take the outer table's cell borders.
        let nested = doc.push_element(td, "table", None);
        let nested_row = doc.push_element(nested, "tr", None);
        let nested_cell = doc.push_element(nested_row, "td", None);
        let tree = build_rule_tree(&doc);
        let r = cascade(&doc, &tree).expect("cascade Ok");
        assert_eq!(borders(&r.computed[t]), [table; 4], "{value:?}");
        assert_eq!(borders(&r.computed[td]), [cell; 4], "{value:?}");
        // Author style beats the hint.
        assert_eq!(borders(&r.computed[th])[0], cell, "{value:?}");
        if cell.0 > 0.0 {
            assert_eq!(borders(&r.computed[th])[3], (1.0, BorderStyle::Dashed));
        }
        assert_eq!(
            borders(&r.computed[nested_cell]),
            [(0.0, NoStyle); 4],
            "{value:?}"
        );
    }
}

#[test]
fn cells_with_a_hinted_border_take_the_table_border_colour() {
    use crate::property::BorderColor;
    for (attrs, inherits) in [
        (&[("border", "1")][..], true),
        (&[("rules", "rows")][..], true),
        (&[("frame", "box")][..], false),
        (&[("border", "0")][..], false),
    ] {
        let mut doc = TestDoc::new();
        let t = doc.push_element_with_attrs(0, "table", Some("border-color: blue"), attrs);
        // The UA stylesheet passes the table's border colour down rows.
        let row = doc.push_element(t, "tr", Some("border-color: inherit"));
        let td = doc.push_element(row, "td", None);
        let th = doc.push_element(row, "th", Some("border-top-color: red"));
        let tree = build_rule_tree(&doc);
        let r = cascade(&doc, &tree).expect("cascade Ok");
        let b = &r.computed[td].border;
        let expected = if inherits {
            r.computed[t].border.top.color
        } else {
            BorderColor::CurrentColor
        };
        for side in [b.top, b.right, b.bottom, b.left] {
            assert_eq!(side.color, expected, "{attrs:?}");
        }
        // Author style beats the hint.
        assert_ne!(r.computed[th].border.top.color, expected, "{attrs:?}");
    }
}

#[test]
fn frame_attribute_draws_the_named_sides_solid() {
    use BorderStyle::{Hidden, Inset, Solid};
    for (attrs, table, cell) in [
        (
            &[("frame", "BOX")][..],
            [(1.0, Solid); 4],
            [(0.0, BorderStyle::None); 4],
        ),
        (
            &[("frame", "hsides"), ("border", "2")][..],
            [(2.0, Solid), (0.0, Hidden), (2.0, Solid), (0.0, Hidden)],
            [(1.0, Inset); 4],
        ),
        // A `border` before `frame` leaves the thin frame width, as the
        // later attribute wins.
        (
            &[("border", "3"), ("frame", "hsides")][..],
            [(1.0, Solid), (0.0, Hidden), (1.0, Solid), (0.0, Hidden)],
            [(1.0, Inset); 4],
        ),
        (
            &[("frame", "lhs"), ("border", "2")][..],
            [(0.0, Hidden), (0.0, Hidden), (0.0, Hidden), (2.0, Solid)],
            [(1.0, Inset); 4],
        ),
        (
            &[("frame", "void"), ("border", "2")][..],
            [(0.0, Hidden); 4],
            [(1.0, Inset); 4],
        ),
        (
            &[("frame", "above")][..],
            [(1.0, Solid), (0.0, Hidden), (0.0, Hidden), (0.0, Hidden)],
            [(0.0, BorderStyle::None); 4],
        ),
        (
            &[("frame", "below")][..],
            [(0.0, Hidden), (0.0, Hidden), (1.0, Solid), (0.0, Hidden)],
            [(0.0, BorderStyle::None); 4],
        ),
        (
            &[("frame", "vsides")][..],
            [(0.0, Hidden), (1.0, Solid), (0.0, Hidden), (1.0, Solid)],
            [(0.0, BorderStyle::None); 4],
        ),
        (
            &[("frame", "rhs")][..],
            [(0.0, Hidden), (1.0, Solid), (0.0, Hidden), (0.0, Hidden)],
            [(0.0, BorderStyle::None); 4],
        ),
        (
            &[("frame", "border")][..],
            [(1.0, Solid); 4],
            [(0.0, BorderStyle::None); 4],
        ),
        // A value that is not a keyword leaves the `border` mapping.
        (
            &[("frame", "sides"), ("border", "2")][..],
            [(2.0, BorderStyle::Outset); 4],
            [(1.0, Inset); 4],
        ),
    ] {
        let mut doc = TestDoc::new();
        let t = doc.push_element_with_attrs(0, "table", None, attrs);
        let row = doc.push_element(t, "tr", None);
        let td = doc.push_element(row, "td", None);
        let tree = build_rule_tree(&doc);
        let r = cascade(&doc, &tree).expect("cascade Ok");
        assert_eq!(borders(&r.computed[t]), table, "{attrs:?}");
        assert_eq!(borders(&r.computed[td]), cell, "{attrs:?}");
    }
}

#[test]
fn rules_attribute_draws_cell_borders_and_keeps_a_drawn_table_border() {
    use BorderStyle::{Hidden, None as NoStyle, Outset, Solid};
    for (attrs, table, cell) in [
        (&[("rules", "ALL")][..], Hidden, [(1.0, Solid); 4]),
        (
            &[("rules", "rows")][..],
            Hidden,
            [(1.0, Solid), (0.0, NoStyle), (1.0, Solid), (0.0, NoStyle)],
        ),
        (
            &[("rules", "cols")][..],
            Hidden,
            [(0.0, NoStyle), (1.0, Solid), (0.0, NoStyle), (1.0, Solid)],
        ),
        (
            &[("rules", "none"), ("border", "2")][..],
            Outset,
            [(0.0, NoStyle); 4],
        ),
        (
            &[("rules", "groups"), ("border", "2")][..],
            Outset,
            [(0.0, NoStyle); 4],
        ),
        (
            &[("rules", "all"), ("frame", "box")][..],
            Solid,
            [(1.0, Solid); 4],
        ),
    ] {
        let mut doc = TestDoc::new();
        let t = doc.push_element_with_attrs(0, "table", None, attrs);
        let row = doc.push_element(t, "tr", None);
        let td = doc.push_element(row, "td", None);
        let tree = build_rule_tree(&doc);
        let r = cascade(&doc, &tree).expect("cascade Ok");
        let cv = &r.computed[t];
        assert_eq!(cv.border_collapse, BorderCollapseValue::Collapse);
        assert!(borders(cv).iter().all(|side| side.1 == table), "{attrs:?}");
        assert_eq!(borders(&r.computed[td]), cell, "{attrs:?}");
    }
}

#[test]
fn cell_width_attributes_ignore_zero_and_yield_to_author_css() {
    use crate::resolve::ComputedLengthPercentageOrAuto as Width;
    for tag in ["td", "TH"] {
        for (attribute, authored, expected) in [
            ("70%", None, Width::Percent(70.0)),
            (" 10.5px", None, Width::Px(10.5)),
            ("0", None, Width::Auto),
            ("0%", None, Width::Auto),
            ("-1", None, Width::Auto),
            ("70%", Some("width:12px"), Width::Px(12.0)),
            ("70%", Some("width:auto"), Width::Auto),
        ] {
            let mut doc = TestDoc::new();
            let cell = doc.push_element_with_attrs(0, tag, authored, &[("width", attribute)]);
            let result = cascade(&doc, &build_rule_tree(&doc)).unwrap();
            assert_eq!(
                result.computed[cell].width, expected,
                "{tag} {attribute:?} / {authored:?}"
            );
        }
    }
}
