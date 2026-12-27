use super::*;

fn tree() -> (Document, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    (doc, body)
}

fn block(doc: &mut Document, parent: usize) -> usize {
    doc.append_element(Some(parent), "div", Some("display:block"))
}

fn prepare(doc: &mut Document) -> CascadeResult {
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(doc);
    let cascade = raikiri_style::cascade(doc, &rules).unwrap();
    layout_single_page(doc, &cascade, raikiri_traits::PageBox::new()).unwrap();
    cascade
}

fn register(session: &LayoutSession<'_>, cascade: &CascadeResult, body: usize) -> Vec<usize> {
    let mut parents = Vec::new();
    unpaginated_content_overflow(session, cascade, body, 100.0, &mut parents);
    parents
}

fn set_gap(doc: &mut Document, parent: usize, gap: f32) {
    let first = doc.nodes[parent].children[0];
    let second = doc.nodes[parent].children[1];
    doc.nodes[parent].layout.size.height = 100.0;
    doc.nodes[first].layout.size.height = 0.0;
    doc.nodes[second].layout.location.y = gap;
    doc.nodes[second].layout.margin.top = gap;
}

#[test]
fn siblings_add_in_reverse_tree_order_through_a_single_child() {
    let (mut doc, body) = tree();
    let wrapper = block(&mut doc, body);
    let parent = block(&mut doc, wrapper);
    let children = [
        block(&mut doc, parent),
        block(&mut doc, parent),
        block(&mut doc, parent),
    ];
    for id in children {
        block(&mut doc, id);
        block(&mut doc, id);
    }
    let cascade = prepare(&mut doc);
    let mut session = LayoutSession::resumed(&mut doc, &cascade);
    let parents = register(&session, &cascade, body);
    assert_eq!(parents, [parent, children[0], children[1], children[2]]);
    // Change geometry after registration. Adding the two half-ULPs first
    // would produce a different sum at the parent.
    for (id, gap) in children
        .into_iter()
        .zip([f32::EPSILON / 2.0, f32::EPSILON / 2.0, 1.0])
    {
        set_gap(&mut session, id, gap);
    }
    session.nodes[wrapper].layout.size.height = 100.0;
    session.nodes[parent].layout.size.height = 100.0;
    let rooms = from_parents(&session, &cascade, body, &parents).unwrap();
    assert_eq!(rooms[&parent].to_bits(), 1.0f32.to_bits());
    assert_eq!(rooms[&wrapper], 1.0);
    assert_eq!(rooms.len(), 5);
    assert_eq!(rooms, collect(&session, &cascade, body, None, &[]));
}

#[test]
fn a_flow_root_inside_flex_or_grid_excludes_the_entire_subtree() {
    for css in ["display:flex", "display:grid"] {
        let (mut doc, body) = tree();
        let container = doc.append_element(Some(body), "div", Some(css));
        let root = block(&mut doc, container);
        let inner = block(&mut doc, root);
        block(&mut doc, inner);
        block(&mut doc, inner);
        let cascade = prepare(&mut doc);
        set_gap(&mut doc, inner, 10.0);
        let session = LayoutSession::resumed(&mut doc, &cascade);
        let parents = register(&session, &cascade, root);
        assert_eq!(parents, vec![inner]);
        assert_eq!(
            margins_between_children(&session, &cascade, root, inner),
            10.0
        );
        let rooms = from_parents(&session, &cascade, root, &parents).unwrap();
        assert!(rooms.is_empty());
        assert_eq!(rooms, collect(&session, &cascade, root, None, &[]));
    }
}

#[test]
fn constraints_and_item_boundaries_stop_propagation() {
    for css in [
        "display:block;height:100px",
        "display:block;min-height:96px",
        "display:flex",
        "display:grid",
    ] {
        let (mut doc, body) = tree();
        let outer = doc.append_element(Some(body), "div", Some(css));
        let inner = block(&mut doc, outer);
        block(&mut doc, inner);
        block(&mut doc, inner);
        let cascade = prepare(&mut doc);
        set_gap(&mut doc, inner, 10.0);
        doc.nodes[outer].layout.size.height = 100.0;
        let session = LayoutSession::resumed(&mut doc, &cascade);
        let parents = register(&session, &cascade, body);
        let rooms = from_parents(&session, &cascade, body, &parents).unwrap();
        assert_eq!(rooms, collect(&session, &cascade, body, None, &[]));
        match css {
            "display:flex" | "display:grid" => assert!(rooms.is_empty()),
            "display:block;height:100px" => assert_eq!(rooms, HashMap::from([(inner, 10.0)])),
            _ => assert_eq!(rooms, HashMap::from([(inner, 10.0), (outer, 4.0)])),
        }
    }
}

#[test]
fn closing_edge_margin_can_start_on_a_single_child_block() {
    let (mut doc, body) = tree();
    let parent = block(&mut doc, body);
    block(&mut doc, parent);
    let cascade = prepare(&mut doc);
    doc.nodes[parent].layout.size.height = 50.0;
    let session = LayoutSession::resumed(&mut doc, &cascade);
    let parents = register(&session, &cascade, body);
    assert!(parents.is_empty());
    let edge = candidates::EdgesBreak {
        node_id: parent,
        before: 0,
        raw_y: 0.0,
        edges: 1.0,
        margin_above: 10.0,
        margin_kept: 2.0,
        margin_reach: 0.0,
        clip_end: f32::INFINITY,
        clip_room: f32::INFINITY,
        beside: None,
    };
    assert_eq!(
        collect(&session, &cascade, body, Some(&parents), &[edge]),
        HashMap::from([(parent, 8.0)])
    );
}

#[test]
fn deep_shared_path_restarts_without_double_counting() {
    let (mut doc, body) = tree();
    let mut parent = body;
    for _ in 0..16 {
        parent = block(&mut doc, parent);
    }
    let mut groups = Vec::new();
    for _ in 0..8 {
        let child = block(&mut doc, parent);
        block(&mut doc, child);
        block(&mut doc, child);
        groups.push(child);
    }
    let cascade = prepare(&mut doc);
    for child in groups {
        set_gap(&mut doc, child, 1.0);
    }
    doc.nodes[parent].layout.size.height = 100.0;
    let session = LayoutSession::resumed(&mut doc, &cascade);
    let parents = register(&session, &cascade, body);
    assert!(from_parents(&session, &cascade, body, &parents).is_none());
    let rooms = collect(&session, &cascade, body, Some(&parents), &[]);
    assert_eq!(rooms[&parent], 8.0);
    assert_eq!(rooms, collect(&session, &cascade, body, None, &[]));
}
