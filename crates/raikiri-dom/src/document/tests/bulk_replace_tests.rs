use super::*;

#[test]
fn bulk_replacement_puts_each_new_node_in_place_of_its_old_child() {
    let mut doc = Document::new();
    let parent = doc.append_element(Some(0), "div", None::<&str>);
    let first = doc.append_text(parent, "first");
    let a = doc.append_element(Some(parent), "span", None::<&str>);
    let middle = doc.append_text(parent, "middle");
    let b = doc.append_element(Some(parent), "span", None::<&str>);
    let x = doc.append_element(None, "img", None::<&str>);
    let y = doc.append_element(None, "img", None::<&str>);
    doc.enable_tree_change_tracking();
    doc.layout_dirty = false;
    assert_eq!(doc.replace_children(parent, &[(a, x), (b, y)]), 2);
    assert_eq!(doc.nodes[parent].children, [first, x, middle, y]);
    assert_eq!(doc.parent_of(x), Some(parent));
    assert_eq!(doc.parent_of(y), Some(parent));
    assert!(doc.parent_of(a).is_none() && doc.parent_of(b).is_none());
    let mut changed = doc.take_tree_changes();
    changed.sort_unstable();
    assert_eq!(changed, [a, b, x, y]);
    assert!(doc.layout_dirty);
}

#[test]
fn bulk_replacement_ignores_pairs_it_cannot_apply() {
    let mut doc = Document::new();
    let parent = doc.append_element(Some(0), "div", None::<&str>);
    let a = doc.append_element(Some(parent), "span", None::<&str>);
    let b = doc.append_element(Some(parent), "span", None::<&str>);
    let other = doc.append_element(Some(0), "section", None::<&str>);
    let foreign = doc.append_element(Some(other), "span", None::<&str>);
    let x = doc.append_element(None, "img", None::<&str>);
    let y = doc.append_element(None, "img", None::<&str>);
    let pairs = [
        (foreign, y),    // not a child of parent
        (a, foreign),    // new is attached
        (a, a),          // same node
        (a, 0),          // new is the root, an ancestor of parent
        (a, usize::MAX), // invalid index
        (a, x),          // applied
        (a, y),          // second pair for the same old
        (b, x),          // second pair for the same new
    ];
    assert_eq!(doc.replace_children(parent, &pairs), 1);
    assert_eq!(doc.nodes[parent].children, [x, b]);
    assert_eq!(doc.parent_of(foreign), Some(other));
    assert!(doc.parent_of(y).is_none());
    assert_eq!(doc.replace_children(parent, &[]), 0);
    assert_eq!(doc.nodes[parent].children, [x, b]);
}

#[test]
fn element_attributes_are_borrowed_with_style_last() {
    let mut doc = Document::new();
    let element = doc.append_element(Some(0), "div", None::<&str>);
    doc.set_element_attribute(element, "style", "color: red")
        .unwrap();
    doc.set_element_attribute(element, "id", "a").unwrap();
    doc.set_element_attribute(element, "data-x", "1").unwrap();
    assert_eq!(
        doc.element_attributes(element),
        [("id", "a"), ("data-x", "1"), ("style", "color: red")]
    );
    let text = doc.append_text(element, "t");
    assert!(doc.element_attributes(text).is_empty());
    assert!(doc.element_attributes(usize::MAX).is_empty());
}
