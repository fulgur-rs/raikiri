use super::*;

#[test]
fn an_element_rebuilt_in_place_keeps_its_index_and_place() {
    let mut doc = Document::new();
    let parent = doc.append_element(Some(0), "div", None::<&str>);
    let before = doc.append_text(parent, "before");
    let math = doc.append_element(
        Some(parent),
        "math",
        Some("http://www.w3.org/1998/Math/MathML"),
    );
    doc.set_element_attribute(math, "display", "block").unwrap();
    let child = doc.append_element(Some(math), "mi", Some("http://www.w3.org/1998/Math/MathML"));
    let after = doc.append_text(parent, "after");
    doc.enable_tree_change_tracking();
    doc.layout_dirty = false;

    assert!(doc.rebuild_as_html_element(
        math,
        "img",
        &[("src", "data:,x"), ("style", "width:1px"), ("alt", "x")]
    ));
    assert_eq!(doc.nodes[parent].children, [before, math, after]);
    assert_eq!(doc.nodes[math].tag_name(), Some("img"));
    assert_eq!(doc.element_namespace_uri(math), Some(XHTML_NAMESPACE_URI));
    assert_eq!(doc.element_attribute(math, "display"), None);
    assert_eq!(doc.element_attribute(math, "src"), Some("data:,x"));
    assert_eq!(
        doc.element_attributes(math),
        [("src", "data:,x"), ("alt", "x"), ("style", "width:1px")]
    );
    assert!(doc.nodes[math].children.is_empty());
    assert!(doc.parent_of(child).is_none());
    assert!(doc.take_tree_changes().contains(&math));
    assert!(doc.layout_dirty);
}

#[test]
fn only_an_element_with_valid_attribute_names_is_rebuilt() {
    let mut doc = Document::new();
    let parent = doc.append_element(Some(0), "div", None::<&str>);
    let text = doc.append_text(parent, "text");
    assert!(!doc.rebuild_as_html_element(text, "img", &[]));
    assert!(!doc.rebuild_as_html_element(parent, "img", &[("a b", "x")]));
    assert!(!doc.rebuild_as_html_element(999, "img", &[]));
    assert_eq!(doc.nodes[parent].tag_name(), Some("div"));
    assert_eq!(doc.nodes[parent].children, [text]);
}

#[test]
fn a_node_that_is_not_an_element_has_no_attributes() {
    let mut doc = Document::new();
    let text = doc.append_text(0, "text");
    assert!(doc.element_attributes(text).is_empty());
    assert!(doc.element_attributes(999).is_empty());
}
