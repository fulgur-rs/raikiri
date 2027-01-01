use super::*;
use crate::layout::ifc::test_support::{block_fixture, sheet_fixture};
use shodo::style::TextBoxTrim as T;

/// The trim of the `<p>` that `build` returns, inside a root `<div>` styled
/// with `root_style`.
fn trim_of(root_style: &str, build: impl FnOnce(&mut Document, usize) -> usize) -> T {
    let mut target = None;
    let fixture = block_fixture(root_style, |doc, root| target = Some(build(doc, root)));
    let target = target.expect("target");
    let own = fixture.cascade.computed[target].text_box_trim;
    effective_trim(&fixture.doc, &fixture.cascade, target, own)
}

fn paragraph(doc: &mut Document, parent: usize, style: &str) -> usize {
    let p = doc.append_element(Some(parent), "p", Some(format!("display:block;{style}")));
    doc.append_text(p, "text");
    p
}

#[test]
fn an_only_child_takes_both_sides_of_its_parent() {
    let trim = trim_of("text-box-trim:trim-both", |doc, root| {
        paragraph(doc, root, "")
    });
    assert_eq!(trim, T::TrimBoth);
}

#[test]
fn without_a_trimming_ancestor_a_box_keeps_its_own_trim() {
    let trim = trim_of("", |doc, root| {
        paragraph(doc, root, "text-box-trim:trim-start")
    });
    assert_eq!(trim, T::TrimStart);
}

#[test]
fn the_childs_own_padding_or_border_stops_that_side() {
    let padded = trim_of("text-box-trim:trim-both", |doc, root| {
        paragraph(doc, root, "padding-top:1px")
    });
    assert_eq!(padded, T::TrimEnd);
    let bordered = trim_of("text-box-trim:trim-both", |doc, root| {
        paragraph(doc, root, "border-bottom:1px solid")
    });
    assert_eq!(bordered, T::TrimStart);
}

#[test]
fn block_start_follows_the_childs_writing_mode() {
    let rl = trim_of(
        "text-box-trim:trim-both;writing-mode:vertical-rl",
        |doc, root| paragraph(doc, root, "padding-right:1px"),
    );
    assert_eq!(rl, T::TrimEnd);
    let lr = trim_of(
        "text-box-trim:trim-both;writing-mode:vertical-lr",
        |doc, root| paragraph(doc, root, "padding-right:1px"),
    );
    assert_eq!(lr, T::TrimStart);
}

#[test]
fn a_sibling_before_or_after_keeps_that_side() {
    let first = trim_of("text-box-trim:trim-both", |doc, root| {
        let first = paragraph(doc, root, "");
        doc.append_element(Some(root), "div", Some("display:block"));
        first
    });
    assert_eq!(first, T::TrimStart);
    let last = trim_of("text-box-trim:trim-both", |doc, root| {
        doc.append_text(root, "lead");
        paragraph(doc, root, "")
    });
    assert_eq!(last, T::TrimEnd);
}

#[test]
fn collapsible_white_space_floats_and_hidden_boxes_take_no_space() {
    let trim = trim_of("text-box-trim:trim-both", |doc, root| {
        doc.append_text(root, "\n  ");
        doc.append_element(Some(root), "div", Some("display:block;float:left"));
        doc.append_element(Some(root), "div", Some("display:block;position:absolute"));
        doc.append_element(Some(root), "div", Some("display:none"));
        let p = paragraph(doc, root, "");
        doc.append_text(root, "\n");
        p
    });
    assert_eq!(trim, T::TrimBoth);
}

#[test]
fn an_out_of_flow_box_takes_no_trim_from_its_parent() {
    let floated = trim_of("text-box-trim:trim-both", |doc, root| {
        paragraph(doc, root, "float:left")
    });
    assert_eq!(floated, T::None);
    let positioned = trim_of("text-box-trim:trim-both", |doc, root| {
        paragraph(doc, root, "position:absolute")
    });
    assert_eq!(positioned, T::None);
}

#[test]
fn a_flex_container_passes_no_trim_to_its_items() {
    let trim = trim_of("text-box-trim:trim-both;display:flex", |doc, root| {
        paragraph(doc, root, "")
    });
    assert_eq!(trim, T::None);
}

#[test]
fn trim_passes_through_nested_blocks() {
    let trim = trim_of("text-box-trim:trim-start", |doc, root| {
        let middle = doc.append_element(Some(root), "div", Some("display:block"));
        let p = paragraph(doc, middle, "");
        doc.append_element(Some(root), "div", Some("display:block"));
        p
    });
    assert_eq!(trim, T::TrimStart);
    let blocked = trim_of("text-box-trim:trim-end", |doc, root| {
        let middle = doc.append_element(Some(root), "div", Some("display:block"));
        let p = paragraph(doc, middle, "");
        doc.append_element(Some(middle), "div", Some("display:block"));
        p
    });
    assert_eq!(blocked, T::None);
}

#[test]
fn generated_content_before_or_after_keeps_that_side() {
    let mut target = None;
    let fixture = sheet_fixture(
        "body > div::before{content:'x'}",
        "text-box-trim:trim-both",
        |doc, root| {
            target = Some(paragraph(doc, root, ""));
        },
    );
    let target = target.expect("target");
    let trim = effective_trim(&fixture.doc, &fixture.cascade, target, TextBoxTrim::None);
    assert_eq!(trim, T::TrimEnd);
}
