//! `Document::extract_nodes`: copying part of a tree into a new document.

use super::*;

#[test]
fn listed_nodes_are_copied_in_order_with_their_tree_and_data() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let before = doc.append_element(Some(body), "p", None::<&str>);
    doc.append_text(before, "skipped");
    let kept = doc.append_element(Some(body), "div", None::<&str>);
    let span = doc.append_element(Some(kept), "span", None::<&str>);
    let text = doc.append_text(span, "kept");
    let after = doc.append_element(Some(body), "p", None::<&str>);
    let img = doc.append_element(Some(kept), "img", None::<&str>);
    let url = url::Url::parse("https://example.test/a.png").expect("url");
    doc.resolved_image_urls
        .insert(img, ("a.png".to_owned(), url.clone(), 1.0));
    doc.resolved_image_urls
        .insert(after, ("b.png".to_owned(), url.clone(), 1.0));
    let fragment = doc.append_element(None, "template-contents", None::<&str>);
    doc.nodes[kept]
        .data
        .as_element_mut()
        .expect("element")
        .template_contents = Some(fragment);

    let nodes = [0, html, body, kept, span, text, img];
    let mut copy = doc.extract_nodes(&nodes);
    copy.mark_in_document_flags();

    assert_eq!(copy.node_count(), nodes.len());
    assert_eq!(copy.root_index(), 0);
    let children = |id: usize| copy.get_node(id).expect("node").children.clone();
    assert_eq!(children(0), vec![1]);
    assert_eq!(children(1), vec![2]);
    // Only the listed children of <body> remain.
    assert_eq!(children(2), vec![3]);
    assert_eq!(children(3), vec![4, 6]);
    assert_eq!(children(4), vec![5]);
    for (new, &old) in nodes.iter().enumerate().skip(1) {
        let parent = copy.parent_of(new).expect("attached");
        assert_eq!(nodes[parent], doc.parent_of(old).expect("source parent"));
        assert!(copy.get_node(new).expect("node").is_in_document());
    }
    assert!(matches!(
        &copy.get_node(5).expect("text").data,
        NodeData::Text(data) if data.text_content.as_str() == "kept"
    ));
    // Per-node side data follows the node; data of nodes left out does not.
    assert_eq!(
        copy.resolved_image_urls.keys().copied().collect::<Vec<_>>(),
        vec![6]
    );
    assert_eq!(copy.resolved_image_urls[&6].1, url);
    // `<template>` contents live outside the tree and are not copied.
    assert_eq!(
        copy.get_node(3)
            .and_then(|node| match &node.data {
                NodeData::Element(element) => Some(element.template_contents),
                _ => None,
            })
            .expect("element"),
        None
    );
    assert!(copy.layout_dirty);
}

#[test]
fn a_node_listed_without_its_parent_is_detached() {
    let mut doc = Document::new();
    let outer = doc.append_element(Some(0), "div", None::<&str>);
    let inner = doc.append_element(Some(outer), "span", None::<&str>);
    let mut copy = doc.extract_nodes(&[0, inner]);
    copy.mark_in_document_flags();
    assert_eq!(copy.parent_of(1), None);
    assert!(copy.get_node(0).expect("root").children.is_empty());
    assert!(!copy.get_node(1).expect("node").is_in_document());
}

#[test]
fn focus_follows_the_element_while_it_is_in_the_tree() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let button = doc.append_element(Some(html), "button", None::<&str>);
    let text = doc.append_text(html, "x");
    let detached = doc.append_element(None, "button", None::<&str>);
    assert_eq!(doc.focused_element(), None);
    doc.set_focused_element(Some(button));
    assert_eq!(doc.focused_element(), Some(button));
    let visible = |doc: &Document| raikiri_style::StyleDom::focus_visible_element(doc);
    assert_eq!(
        visible(&doc),
        Some(raikiri_style::StyleNodeId::new(button as u64))
    );
    doc.set_focus_visible(false);
    assert_eq!(doc.focused_element(), Some(button));
    assert_eq!(visible(&doc), None);
    // Moving focus indicates it again.
    doc.set_focused_element(Some(button));
    assert_eq!(doc.focus_visible_element(), Some(button));
    // An extracted copy keeps focus on the copied element.
    assert_eq!(
        doc.extract_nodes(&[0, html, button]).focused_element(),
        Some(2)
    );
    assert_eq!(doc.extract_nodes(&[0, html]).focused_element(), None);
    // Without its ancestor, the copied element is detached and loses focus,
    // so attaching it later does not bring focus back.
    assert_eq!(doc.extract_nodes(&[0, button]).focused, None);
    for unfocusable in [detached, text, usize::MAX] {
        doc.set_focused_element(Some(unfocusable));
        assert_eq!(doc.focused_element(), None);
    }
    doc.set_focused_element(None);
    assert_eq!(doc.focused_element(), None);
}

#[test]
fn moving_the_focused_element_clears_focus() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let div = doc.append_element(Some(html), "div", None::<&str>);
    let button = doc.append_element(Some(html), "button", None::<&str>);
    doc.set_focused_element(Some(button));
    doc.append_child(div, button).unwrap();
    assert_eq!(doc.parent_of(button), Some(div));
    assert_eq!(doc.focused_element(), None);
    // Moving a node outside the focused subtree keeps focus.
    let span = doc.append_element(Some(html), "span", None::<&str>);
    doc.set_focused_element(Some(button));
    doc.append_child(div, span).unwrap();
    assert_eq!(doc.focused_element(), Some(button));
}

#[test]
fn window_node_index_translation_excludes_absent_source_nodes() {
    let mut doc = Document::new();
    let id = doc.append_element(Some(0), "tbody", None::<&str>);
    assert_eq!(doc.local_node_index(id), Some(id));
    assert_eq!(doc.source_node_index(id), Some(id));
    assert_eq!(doc.local_node_index(7), None);
    assert_eq!(doc.source_node_index(7), None);
    doc.set_window_source_ids(vec![0, 7]);
    assert_eq!(doc.local_node_index(7), Some(id));
    assert_eq!(doc.source_node_index(id), Some(7));
    assert_eq!(doc.local_node_index(id), None);
    assert_eq!(doc.source_node_index(7), None);
}

#[test]
fn continuation_indices_are_distinct_from_table_source_ids() {
    let mut dom = Document::new();
    let html = dom.append_element(Some(0), "html", None::<&str>);
    let omitted = dom.append_element(Some(html), "p", None::<&str>);
    let kept = dom.append_element(Some(html), "p", None::<&str>);
    let ids = vec![0, html, kept];
    assert!(dom.extract_continuation(vec![html]).is_none());
    let window = dom.extract_continuation(ids.clone()).unwrap();
    assert!(window.is_continuation_window());
    assert_eq!(window.source_node_index(2), Some(kept));
    assert_eq!(window.local_node_index(kept), Some(2));
    assert_eq!(window.local_node_index(omitted), None);
    assert!(window.extract_continuation(vec![0]).is_none());
    dom.set_window_source_ids(vec![0, 1, 9, 10]);
    assert!(!dom.is_continuation_window());
    assert!(dom.extract_continuation(ids).is_none());
}
