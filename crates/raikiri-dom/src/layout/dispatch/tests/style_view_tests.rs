use crate::layout::protocol::{AvailableSpace, LayoutInput, NodeId, RunMode};
use crate::layout::{context::LayoutSession, style_views::tests::fixture_with_styles};
use raikiri_layout_geometry::Size;
use raikiri_layout_style::values::{Dimension, LengthPercentageAuto, MaybeResolve};

use super::super::intrinsic_scopes::with_ratio_height_probe;

#[test]
fn flex_intrinsic_probe_records_and_restores_its_temporary_limit() {
    let (mut doc, cascade, child, _) =
        fixture_with_styles("display:flex;max-width:50px", "width:10px");
    let parent = doc.nodes[child].parent.unwrap();
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    let original = tree.style_view(parent).max_size();
    super::super::with_flex_intrinsic_probe(&mut tree, NodeId::from(parent), |tree| {
        assert!(tree.style_view(parent).max_size().width.is_auto());
        assert_eq!(
            tree.style_view(parent).max_size(),
            tree.style_view(parent).max_size()
        );
    });
    assert_eq!(tree.style_view(parent).max_size(), original);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::super::with_flex_intrinsic_probe(&mut tree, NodeId::from(parent), |_| {
            panic!("flex probe unwind")
        });
    }));
    assert!(panic.is_err());
    assert_eq!(tree.style_view(parent).max_size(), original);
    assert!(tree.context.flex_intrinsic_probe.is_none());
}

#[test]
fn ratio_height_probe_records_its_container_and_restores_the_outer_one_on_return_and_unwind() {
    let (mut doc, cascade, child, _) = fixture_with_styles("display:flex", "width:10px");
    let parent = doc.nodes[child].parent.unwrap();
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    assert!(tree.context.ratio_height_probe.is_none());
    let seen = with_ratio_height_probe(&mut tree, NodeId::from(parent), |tree| {
        let outer = tree.context.ratio_height_probe;
        with_ratio_height_probe(tree, NodeId::from(child), |tree| {
            assert_eq!(tree.context.ratio_height_probe, Some(child));
        });
        (outer, tree.context.ratio_height_probe)
    });
    assert_eq!(seen, (Some(parent), Some(parent)));
    assert!(tree.context.ratio_height_probe.is_none());
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_ratio_height_probe(&mut tree, NodeId::from(parent), |_| {
            panic!("ratio height probe unwind")
        });
    }));
    assert!(panic.is_err());
    assert!(tree.context.ratio_height_probe.is_none());
}

#[test]
fn flex_basis_bounds_record_only_changed_values_and_restore_on_error_and_unwind() {
    let (mut doc, cascade, child, _) = fixture_with_styles(
        "display:flex",
        "flex:1 0 20px;width:10px;min-width:3px;max-width:30px",
    );
    let parent = doc.nodes[child].parent.unwrap();
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    let original = (
        tree.style_view(child).size(),
        tree.style_view(child).min_size(),
        tree.style_view(child).max_size(),
        tree.style_view(child).flex_shrink(),
    );
    let result: Result<(), ()> = super::super::with_flex_item_basis_bounds(
        &mut tree,
        NodeId::from(parent),
        super::super::RowAxis::WIDTH,
        None,
        AvailableSpace::MaxContent,
        |tree| {
            let view = tree.style_view(child);
            assert_eq!(view.size().width, Dimension::length(20.0));
            assert_eq!(view.min_size().width, LengthPercentageAuto::length(20.0));
            assert_eq!(view.max_size(), original.2);
            assert_eq!(view.flex_shrink(), 1.0);
            Err(())
        },
    );
    assert!(result.is_err());
    let restored = |tree: &LayoutSession<'_>| {
        (
            tree.style_view(child).size(),
            tree.style_view(child).min_size(),
            tree.style_view(child).max_size(),
            tree.style_view(child).flex_shrink(),
        )
    };
    assert_eq!(restored(&tree), original);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::super::with_flex_item_basis_bounds(
            &mut tree,
            NodeId::from(parent),
            super::super::RowAxis::WIDTH,
            None,
            AvailableSpace::MaxContent,
            |_| panic!("flex bound unwind"),
        );
    }));
    assert!(panic.is_err());
    assert_eq!(restored(&tree), original);
}

#[test]
fn flex_item_container_resolves_edges_during_indefinite_main_axis_measurement() {
    let (mut doc, cascade, child, _) = fixture_with_styles(
        "display:flex;width:100px",
        "display:flex;width:20px;height:10px;padding-left:10%",
    );
    crate::layout::test_support::with_ahem(&mut doc);
    let parent = doc.nodes[child].parent.unwrap();
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    let padding = tree.style_view(child).padding();
    tree.context.flex_item_percent_bases.push((
        parent,
        Size {
            width: Some(100.0),
            height: Some(100.0),
        },
    ));
    let output = tree.compute_child_layout_with_block_ctx(
        NodeId::from(child),
        LayoutInput {
            run_mode: RunMode::ComputeSize,
            parent_size: Size {
                width: None,
                height: Some(100.0),
            },
            ..LayoutInput::HIDDEN
        },
        None,
    );
    assert_eq!(output.size.width, 30.0);
    assert_eq!(tree.style_view(child).padding(), padding);
    assert_eq!(tree.style_view(child).padding().left, padding.left);
}

#[test]
fn ratio_percentage_heights_restore_authored_values_after_layout_and_unwind() {
    let (mut doc, cascade, child, _) = fixture_with_styles(
        "display:flex;width:100px;aspect-ratio:2/1",
        "height:150%;min-height:125%;max-height:200%",
    );
    let parent = doc.nodes[child].parent.unwrap();
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    let heights = |tree: &LayoutSession<'_>| {
        let style = tree.physical_style(child);
        [
            style.size().height.maybe_resolve(Some(100.0)),
            style.min_size().height.maybe_resolve(Some(100.0)),
            style.max_size().height.maybe_resolve(Some(100.0)),
        ]
    };
    assert_eq!(heights(&tree), [Some(150.0), Some(125.0), Some(200.0)]);
    super::super::intrinsic_scopes::with_ratio_percentage_heights(
        &mut tree,
        NodeId::from(parent),
        Some(50.0),
        RunMode::PerformLayout,
        |tree| assert_eq!(heights(tree), [Some(75.0), Some(62.5), Some(100.0)]),
    );
    assert_eq!(heights(&tree), [Some(150.0), Some(125.0), Some(200.0)]);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::super::intrinsic_scopes::with_ratio_percentage_heights(
            &mut tree,
            NodeId::from(parent),
            Some(50.0),
            RunMode::PerformLayout,
            |tree| {
                assert_eq!(heights(tree), [Some(75.0), Some(62.5), Some(100.0)]);
                panic!("ratio percentage height unwind");
            },
        );
    }));
    assert!(panic.is_err());
    assert_eq!(heights(&tree), [Some(150.0), Some(125.0), Some(200.0)]);
}

#[test]
fn a_layout_after_ratio_percentage_scope_rebuilds_descendant_geometry() {
    let (mut doc, _, child, _) =
        fixture_with_styles("display:flex;width:100px;aspect-ratio:2/1", "height:150%");
    let parent = doc.nodes[child].parent.unwrap();
    let grandchild = doc.append_element(Some(child), "div", Some("display:block;height:50%"));
    doc.mark_in_document_flags();
    let cascade = crate::layout::test_support::cascaded(&doc);
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    let inputs = LayoutInput {
        run_mode: RunMode::PerformLayout,
        known_dimensions: Size {
            width: Some(100.0),
            height: None,
        },
        known_dimensions_are_definite: Size {
            width: true,
            height: false,
        },
        parent_size: Size {
            width: Some(100.0),
            height: Some(100.0),
        },
        available_space: Size {
            width: AvailableSpace::Definite(100.0),
            height: AvailableSpace::MaxContent,
        },
        ..LayoutInput::HIDDEN
    };
    let node = NodeId::from(child);
    assert_eq!(tree.compute_child_layout(node, inputs).size.height, 150.0);
    assert_eq!(tree.nodes[grandchild].layout.size.height, 75.0);
    super::super::intrinsic_scopes::with_ratio_percentage_heights(
        &mut tree,
        NodeId::from(parent),
        Some(50.0),
        RunMode::PerformLayout,
        |tree| {
            assert_eq!(tree.compute_child_layout(node, inputs).size.height, 75.0);
            assert_eq!(tree.nodes[grandchild].layout.size.height, 37.5);
        },
    );
    assert_eq!(tree.compute_child_layout(node, inputs).size.height, 150.0);
    assert_eq!(tree.nodes[grandchild].layout.size.height, 75.0);
}

#[test]
fn block_percent_basis_distinguishes_known_and_definite_axes() {
    let (mut doc, cascade, child, _) = fixture_with_styles(
        "display:block",
        "box-sizing:content-box;width:50%;height:20px;min-height:30px;padding:3px 5px;border:2px solid",
    );
    let tree = LayoutSession::bridged(&mut doc, &cascade);
    let mut input = LayoutInput {
        run_mode: RunMode::PerformLayout,
        parent_size: Size {
            width: Some(200.0),
            height: Some(300.0),
        },
        ..LayoutInput::HIDDEN
    };
    let basis = |input: &LayoutInput| tree.block_percent_basis(child, input);
    assert_eq!(
        basis(&input),
        Size {
            width: Some(100.0),
            height: Some(30.0)
        }
    );
    input.known_dimensions = Size {
        width: Some(150.0),
        height: Some(90.0),
    };
    for (width, height) in [(true, true), (true, false), (false, true), (false, false)] {
        input.known_dimensions_are_definite = Size { width, height };
        assert_eq!(
            basis(&input),
            Size {
                width: width.then_some(136.0),
                height: Some(if height { 80.0 } else { 30.0 }),
            }
        );
    }
}
