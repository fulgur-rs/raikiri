use super::*;
use raikiri_layout_style::LayoutStyleView;
use raikiri_layout_style::values::Dimension;
use std::cell::Cell;

/// A reduction that only carries the box's size, counting its runs.
fn counted_size(reads: &Cell<usize>) -> impl Fn(LayoutStyleView<'_>) -> BoxStyle + Copy {
    move |style| {
        reads.set(reads.get() + 1);
        BoxStyle {
            size: style.size(),
            ..BoxStyle::default()
        }
    }
}

fn width_override(px: f32) -> OwnedPropertyOverride {
    OwnedPropertyOverride::length(LengthProperty::Width, L::Px(px), true).unwrap()
}

#[test]
fn a_reduced_physical_style_is_read_once_until_the_next_preparation() {
    let (mut doc, cascade, child, _) = fixture();
    let mut tree = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut tree, &cascade).unwrap();
    let reads = Cell::new(0);
    let reduce = counted_size(&reads);

    let first = tree.reduced_physical_style(child, reduce);
    let second = tree.reduced_physical_style(child, reduce);
    assert_eq!(reads.get(), 1);
    assert_eq!(first.size, second.size);
    assert_eq!(first.size.width, Dimension::length(31.0));

    tree.prepare_style_views();
    tree.reduced_physical_style(child, reduce);
    assert_eq!(reads.get(), 2);
}

#[test]
fn a_scoped_override_hides_the_kept_reduction_only_while_it_applies() {
    let (mut doc, cascade, child, _) = fixture();
    let mut tree = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut tree, &cascade).unwrap();
    let key = tree.nodes.box_key(child).unwrap();
    let reads = Cell::new(0);
    let reduce = counted_size(&reads);
    tree.reduced_physical_style(child, reduce);

    tree.with_overrides(vec![(key, width_override(11.0))], |tree| {
        let inside = tree.reduced_physical_style(child, reduce);
        assert_eq!(inside.size.width, Dimension::length(11.0));
        assert_eq!(reads.get(), 2);
    });

    // Leaving the scope may prepare the views again, which drops the kept
    // reduction; either way the box reads as it did before the scope and is
    // kept again from the first read on.
    let after = tree.reduced_physical_style(child, reduce);
    let reads_after = reads.get();
    assert_eq!(after.size.width, Dimension::length(31.0));
    tree.reduced_physical_style(child, reduce);
    assert_eq!(reads.get(), reads_after);
}

#[test]
fn a_pass_override_ends_the_kept_reduction() {
    let (mut doc, cascade, child, _) = fixture();
    let mut tree = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut tree, &cascade).unwrap();
    let reads = Cell::new(0);
    let reduce = counted_size(&reads);
    tree.reduced_physical_style(child, reduce);

    tree.record_pass_override(child, width_override(50.0));
    for _ in 0..2 {
        let overridden = tree.reduced_physical_style(child, reduce);
        assert_eq!(overridden.size.width, Dimension::length(50.0));
    }
    assert_eq!(reads.get(), 3);
}

#[test]
fn a_percentage_basis_hides_the_kept_reduction_while_edges_are_recorded() {
    let (mut doc, cascade, child, _) = fixture();
    let mut tree = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut tree, &cascade).unwrap();
    let reads = Cell::new(0);
    let reduce = counted_size(&reads);
    tree.reduced_physical_style(child, reduce);

    let previous = tree.begin_edge_recording(child, 100.0);
    tree.reduced_physical_style(child, reduce);
    assert_eq!(reads.get(), 2);
    tree.end_edge_recording(child, previous);

    tree.reduced_physical_style(child, reduce);
    assert_eq!(reads.get(), 2);
}

fn border_override(px: f32) -> OwnedPropertyOverride {
    OwnedPropertyOverride::length(LengthProperty::BorderTop, L::Px(px), true).unwrap()
}

#[test]
fn shared_reductions_leave_nested_borders_and_other_overrides_in_their_scopes() {
    use crate::layout::dispatch::block_flow::style_input;

    let mut doc = Document::new();
    let root = doc.append_element(Some(0), "html", Some("display:block"));
    let a = doc.append_element(Some(root), "p", None::<&str>);
    let b = doc.append_element(Some(root), "p", None::<&str>);
    doc.mark_in_document_flags();
    let mut rules = build_rule_tree(&doc);
    rules.add_stylesheet(
        "p { display:block; width:31px; border:3px solid }",
        raikiri_style::Origin::Author,
    );
    let cascade = cascade(&doc, &rules).unwrap();
    assert!(std::ptr::eq(&cascade.computed[a], &cascade.computed[b]));
    let mut tree = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut tree, &cascade).unwrap();
    let ka = tree.nodes.box_key(a).unwrap();
    let kb = tree.nodes.box_key(b).unwrap();
    let original = style_input::physical(&tree, a);
    assert_eq!(original.size.width, Dimension::length(31.0));
    assert_eq!(original.border.top, LengthPercentage::length(3.0));
    tree.prepare_style_views();
    tree.with_overrides(
        vec![(ka, border_override(4.0)), (kb, border_override(7.0))],
        |tree| {
            let mut first = original.clone();
            first.border.top = LengthPercentage::length(4.0);
            assert_eq!(style_input::physical(tree, a), first);
            for idx in [b, a] {
                let style = tree.reduced_physical_style(idx, |_| {
                    panic!("the first box already supplied the shared style")
                });
                let mut expected = original.clone();
                expected.border = tree.physical_style(idx).border();
                assert_eq!(style, expected);
            }
            assert!(
                tree.style_views
                    .boxes
                    .get(&ka)
                    .unwrap()
                    .physical
                    .get()
                    .is_none()
            );
            tree.with_overrides(vec![(ka, border_override(9.0))], |tree| {
                let mut nested = original.clone();
                nested.border.top = LengthPercentage::length(9.0);
                assert_eq!(style_input::child(tree, a), nested);
                tree.with_overrides(vec![(ka, width_override(16.0))], |tree| {
                    nested.size.width = Dimension::length(16.0);
                    assert_eq!(style_input::physical(tree, a), nested);
                });
            });
            assert_eq!(style_input::physical(tree, a), first);
            let mut second = original.clone();
            second.border.top = LengthPercentage::length(7.0);
            assert_eq!(style_input::physical(tree, b), second);
        },
    );
    assert_eq!(style_input::physical(&tree, b), original);
}

#[test]
fn block_item_edges_use_their_current_basis_without_changing_the_physical_copy() {
    use crate::layout::dispatch::block_flow::style_input;

    let (mut doc, cascade, child, _) = fixture_with_styles(
        "display:block",
        "padding:calc(10% + 2px) 5%; border:3px solid; box-sizing:border-box",
    );
    let parent = doc.nodes[child].parent.unwrap();
    let mut tree = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut tree, &cascade).unwrap();
    let original = style_input::physical(&tree, child);
    let key = tree.nodes.box_key(child).unwrap();
    tree.with_overrides(vec![(key, border_override(11.0))], |tree| {
        for basis in [100.0, 200.0] {
            tree.context
                .block_item_percent_bases
                .push((parent, Some(basis)));
            let item = style_input::child(tree, child);
            assert_eq!(
                item.padding.top,
                LengthPercentage::length(0.1 * basis + 2.0)
            );
            assert_eq!(item.padding.left, original.padding.left);
            assert_eq!(item.border.top, LengthPercentage::length(11.0));
            assert_eq!(item.box_sizing, original.box_sizing);
            assert_eq!(
                style_input::container(tree, child).padding,
                original.padding
            );
            tree.context.block_item_percent_bases.pop();
        }
    });
    assert_eq!(style_input::physical(&tree, child), original);
}
