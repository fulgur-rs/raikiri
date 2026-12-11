use super::super::*;
use crate::document::Document;
use raikiri_traits::Dom;

#[test]
fn child_ids_know_their_length_and_reach_either_end_at_once() {
    let mut doc = Document::new();
    let html = doc.create_detached_element("html").unwrap();
    doc.append_child(doc.root_index(), html).unwrap();
    let root = html;
    let children: Vec<usize> = (0..4)
        .map(|_| {
            let child = doc.create_detached_element("p").unwrap();
            doc.append_child(root, child).unwrap();
            child
        })
        .collect();
    let id = |index: usize| NodeId::new(children[index] as u64);
    let all = Dom::child_ids(&doc, NodeId::new(root as u64));
    assert_eq!(all.len(), 4);
    assert_eq!(all.size_hint(), (4, Some(4)));
    assert_eq!(
        Dom::child_ids(&doc, NodeId::new(root as u64)).last(),
        Some(id(3))
    );
    let mut rest = Dom::child_ids(&doc, NodeId::new(root as u64));
    assert_eq!(rest.nth(1), Some(id(1)));
    assert_eq!(rest.next_back(), Some(id(3)));
    assert_eq!(rest.collect::<Vec<_>>(), vec![id(2)]);
}
