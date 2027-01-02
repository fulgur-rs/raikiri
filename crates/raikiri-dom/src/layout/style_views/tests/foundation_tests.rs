use super::*;
use crate::layout::box_style_data::LayoutBase;
use crate::node::arena::BoxKey;
use raikiri_layout_style::values::{
    BoxGenerationMode, Dimension, Direction as LayoutDirection, Display,
};

#[test]
fn initial_explicit_preparation_fills_non_element_foundations_without_a_bridge() {
    let (mut doc, cascade, child, text) = fixture();
    let sources = cascade.computed.len();
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    assert!(session.box_style_data.is_ready());
    for source in [0, text] {
        let record = session.box_style_data.get(BoxKey::Source(source)).unwrap();
        assert_eq!(
            record.recipe,
            Some(crate::layout::box_style_data::recipes::RecipeKind::NeutralSource)
        );
        assert!(matches!(record.base, LayoutBase::Synthetic(_)));
        assert_eq!(
            record.metadata.flags,
            raikiri_layout_style::StyleFlags::TEXT
        );
    }
    assert_eq!(
        session.style_view(child).size().width,
        Dimension::length(31.0)
    );
    assert_eq!(cascade.computed.len(), sources);
}

#[test]
fn new_session_refreshes_contents_recipe_from_current_source_direction() {
    use raikiri_style::property::Direction;
    let (mut doc, mut cascade, child, _) =
        fixture_with_styles("display:flex", "display:contents;direction:ltr");
    {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        let record = session.box_style_data.get(BoxKey::Source(child)).unwrap();
        let LayoutBase::Synthetic(values) = &record.base else {
            panic!("contents recipe")
        };
        assert_eq!(values.direction, Direction::Ltr);
    }
    let generation = cascade.generation();
    cascade.computed[child].direction = Direction::Rtl;
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    assert_eq!(cascade.generation(), generation);
    assert!(session.box_style_data.is_ready());
    let record = session.box_style_data.get(BoxKey::Source(child)).unwrap();
    let LayoutBase::Synthetic(values) = &record.base else {
        panic!("contents recipe")
    };
    assert_eq!(values.direction, Direction::Rtl);
}

#[test]
fn new_session_refreshes_spanner_recipe_from_current_source_direction() {
    use raikiri_style::property::Direction;
    let (mut doc, _, wrapper, _) = fixture_with_styles(
        "display:block;column-count:2;width:120px",
        "display:block;direction:ltr",
    );
    doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;column-span:all;height:20px"),
    );
    doc.mark_in_document_flags();
    let mut cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        assert_eq!(
            session
                .box_style_data
                .get(BoxKey::Source(wrapper))
                .unwrap()
                .recipe,
            Some(crate::layout::box_style_data::recipes::RecipeKind::Spanner)
        );
    }
    cascade.computed[wrapper].direction = Direction::Rtl;
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    let LayoutBase::Synthetic(values) = &session
        .box_style_data
        .get(BoxKey::Source(wrapper))
        .unwrap()
        .base
    else {
        panic!("spanner recipe")
    };
    assert_eq!(values.direction, Direction::Rtl);
}

#[test]
fn new_session_refreshes_anonymous_recipes_from_their_explicit_owners() {
    use raikiri_style::property::{Direction, WritingMode};
    let (mut doc, _, owner, _) = fixture_with_styles("display:block", "display:block");
    let row = doc.append_element(Some(owner), "div", Some("display:table-row"));
    doc.append_text(row, "A");
    doc.mark_in_document_flags();
    let mut cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::layout_single_page(
        crate::layout::test_support::with_ahem(&mut doc),
        &cascade,
        crate::layout::test_support::page_box_800x600(),
    )
    .unwrap();
    let owners = [
        doc.table_objects.tables[0].parent,
        doc.table_objects.cells[0].owner,
    ];
    for (i, &owner) in owners.iter().enumerate() {
        cascade.computed[owner].direction = Direction::Rtl;
        doc.nodes[owner].used_writing_mode = WritingMode::VerticalRl;
        // A stale layout value must not override the source style.
        doc.nodes[owner].border_spacing.horizontal = raikiri_style::ComputedLength(99.0);
        cascade.computed[owner].border_spacing.horizontal =
            raikiri_style::ComputedLength(23.0 + i as f32);
    }
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    for (i, key) in [BoxKey::AnonymousTable(0), BoxKey::AnonymousCell(0)]
        .into_iter()
        .enumerate()
    {
        let record = session.box_style_data.get(key).unwrap();
        let LayoutBase::Synthetic(values) = &record.base else {
            panic!("anonymous recipe")
        };
        assert_eq!(values.direction, Direction::Rtl);
        assert_eq!(values.border_spacing.horizontal.0, 23.0 + i as f32);
        assert_eq!(record.metadata.used_writing_mode, WritingMode::VerticalRl);
    }
}

#[test]
fn new_session_refreshes_icb_principal_facts_and_retains_published_dimensions() {
    use raikiri_style::property::{Direction, WritingMode};
    let (mut doc, mut cascade, _, _) = fixture();
    let mut page = crate::layout::test_support::page_box_800x600();
    page.width = 80.0;
    page.height = 120.0;
    crate::layout::layout_single_page(
        crate::layout::test_support::with_ahem(&mut doc),
        &cascade,
        page,
    )
    .unwrap();
    for value in &mut cascade.computed {
        value.direction = Direction::Rtl;
    }
    for node in doc.nodes.iter_mut() {
        node.used_writing_mode = WritingMode::VerticalLr;
    }
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    let record = session
        .box_style_data
        .get(BoxKey::InitialContainingBlock)
        .unwrap();
    let LayoutBase::Synthetic(values) = &record.base else {
        panic!("ICB recipe")
    };
    assert_eq!(values.direction, Direction::Rtl);
    assert_eq!(values.width, L::Px(80.0));
    assert_eq!(values.height, L::Px(120.0));
    assert_eq!(record.metadata.used_writing_mode, WritingMode::VerticalLr);
}

#[test]
fn neutral_recipe_refreshes_metadata_without_replacing_shared_initial_values() {
    use raikiri_style::property::WritingMode;
    let (mut doc, cascade, _, text) = fixture();
    let original = {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        let LayoutBase::Synthetic(values) = &session
            .box_style_data
            .get(BoxKey::Source(text))
            .unwrap()
            .base
        else {
            panic!("neutral recipe")
        };
        values.clone()
    };
    doc.nodes[text].used_writing_mode = WritingMode::VerticalRl;
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    let record = session.box_style_data.get(BoxKey::Source(text)).unwrap();
    let LayoutBase::Synthetic(values) = &record.base else {
        panic!("neutral recipe")
    };
    assert!(std::sync::Arc::ptr_eq(values, &original));
    assert_eq!(record.metadata.used_writing_mode, WritingMode::VerticalRl);
}

#[test]
fn same_recipe_metadata_refresh_preserves_document_pass_entries() {
    use raikiri_style::property::WritingMode;
    let (mut doc, cascade, child, _) = fixture_with_styles("display:flex", "display:contents");
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    session.record_pass_override(child, OwnedPropertyOverride::aspect_ratio(Some(2.0)));
    session.nodes[child].used_writing_mode = WritingMode::VerticalRl;
    session.document.layout_cache_context.publish_metadata();
    session.refresh_style_views();
    let record = session.box_style_data.get(BoxKey::Source(child)).unwrap();
    assert_eq!(record.pass.len(), 1);
    assert_eq!(record.metadata.used_writing_mode, WritingMode::VerticalRl);
}

#[test]
fn changed_anonymous_owner_discards_the_previous_identity_pass_entries() {
    let (mut doc, _, owner, _) = fixture_with_styles("display:block", "display:block");
    let row = doc.append_element(Some(owner), "div", Some("display:table-row"));
    doc.append_text(row, "A");
    doc.mark_in_document_flags();
    let cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::layout_single_page(
        crate::layout::test_support::with_ahem(&mut doc),
        &cascade,
        crate::layout::test_support::page_box_800x600(),
    )
    .unwrap();
    let table = doc.nodes.anonymous_table_key(0);
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    session.record_pass_override(table, OwnedPropertyOverride::aspect_ratio(Some(2.0)));
    assert_eq!(
        session
            .box_style_data
            .get(BoxKey::AnonymousTable(0))
            .unwrap()
            .pass
            .len(),
        1
    );
    session.table_objects.tables[0].parent = row;
    session.document.layout_cache_context.publish_metadata();
    session.refresh_style_views();
    let record = session
        .box_style_data
        .get(BoxKey::AnonymousTable(0))
        .unwrap();
    assert!(record.pass.is_empty());
    assert_eq!(
        record.recipe,
        Some(crate::layout::box_style_data::recipes::RecipeKind::AnonymousTable { owner: row })
    );
}

#[test]
fn changed_wrapper_identity_requires_bridge_and_keeps_old_recipe_until_recovery() {
    use raikiri_style::property::DisplayValue;
    let (mut doc, mut cascade, child, _) = fixture_with_styles("display:flex", "display:contents");
    let old = {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        let LayoutBase::Synthetic(values) = &session
            .box_style_data
            .get(BoxKey::Source(child))
            .unwrap()
            .base
        else {
            panic!("contents recipe")
        };
        std::sync::Arc::downgrade(values)
    };
    cascade.computed[child].display = DisplayValue::Block;
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        session.prepare_style_views()
    }));
    assert!(failed.is_err());
    assert!(!session.box_style_data.is_ready());
    assert!(old.upgrade().is_some());
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    assert!(session.box_style_data.is_ready());
    assert!(old.upgrade().is_none());
    assert!(matches!(
        session
            .box_style_data
            .get(BoxKey::Source(child))
            .unwrap()
            .base,
        LayoutBase::Source
    ));
}

#[test]
fn mismatched_recipe_provenance_cannot_publish_ready_foundations() {
    use crate::layout::box_style_data::recipes;
    for case in [
        "source-base",
        "missing-origin",
        "table-key",
        "cell-key",
        "wrapper-key",
        "icb-key",
        "neutral-kind",
    ] {
        let (mut doc, cascade, child, _) = fixture();
        {
            let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
            apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
            crate::layout::initial_containing_block::prepare(
                session.document,
                &cascade,
                80.0,
                120.0,
            );
            session.prepare_style_views();
        }
        let facts = recipes::BoxFacts {
            direction: LayoutDirection::Ltr,
            metadata: Default::default(),
        };
        match case {
            "missing-origin" => {
                let record = doc.box_style_data.get_mut(BoxKey::Source(child)).unwrap();
                record.base = LayoutBase::Synthetic(std::sync::Arc::new(
                    raikiri_style::ComputedValues::initial(),
                ));
            }
            "source-base" => {
                doc.box_style_data
                    .get_mut(BoxKey::Source(child))
                    .unwrap()
                    .recipe = Some(recipes::RecipeKind::Contents);
            }
            "table-key" | "cell-key" => {
                let table_facts = recipes::TableFacts::from_owner(&doc, &cascade, child, child);
                let recipe = if case == "table-key" {
                    recipes::anonymous_table(table_facts)
                } else {
                    recipes::anonymous_cell(table_facts)
                };
                doc.box_style_data
                    .publish_recipe(BoxKey::Source(child), recipe);
            }
            "wrapper-key" => doc
                .box_style_data
                .publish_recipe(BoxKey::InitialContainingBlock, recipes::contents(facts)),
            "icb-key" => doc.box_style_data.publish_recipe(
                BoxKey::Source(child),
                recipes::initial_containing_block(80.0, 120.0, facts),
            ),
            "neutral-kind" => doc
                .box_style_data
                .publish_recipe(BoxKey::Source(child), recipes::neutral_source(facts)),
            _ => unreachable!(),
        }
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            session.prepare_style_views()
        }));
        assert!(failed.is_err(), "{case}");
        assert!(!session.box_style_data.is_ready(), "{case}");
    }
}

#[test]
fn all_live_boxes_share_document_foundations_and_query_targets() {
    let (mut doc, cascade, child, _) = fixture_with_styles("display:block", "width:31px");
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    assert!(session.box_style_data.is_ready());
    for idx in session.nodes.layout_keys() {
        let key = session.nodes.box_key(idx).unwrap();
        let record = session
            .box_style_data
            .get(key)
            .expect("every live box has a foundation");
        assert_eq!(record.stamp, session.box_style_data.stamp());
        if idx == child {
            assert!(matches!(record.base, LayoutBase::Source));
        }
    }
    assert!(session.has_style_view(child));
    session.record_pass_override(child, OwnedPropertyOverride::aspect_ratio(Some(2.0)));
    assert_eq!(
        session
            .box_style_data
            .get(BoxKey::Source(child))
            .unwrap()
            .pass
            .len(),
        1
    );
}

#[test]
fn new_session_rejects_cache_queries_until_explicit_binding() {
    let (mut doc, cascade, child, _) = fixture();
    {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    }
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    let query = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        session.with_cache_frame(child, Default::default(), |_| {});
    }));
    assert!(query.is_err());
    assert!(!session.box_style_data.is_ready());
    session.prepare_style_views();
    assert!(session.box_style_data.is_ready());
    session.with_cache_frame(child, Default::default(), |_| {});
}

#[test]
fn same_generation_and_address_rebind_changed_scalar_and_calc_values() {
    for (first, second) in [
        (L::Px(10.0), L::Px(20.0)),
        (
            L::Calc(raikiri_style::property::CalcLengthPercentage {
                px: 10.0,
                percent: 0.5,
            }),
            L::Calc(raikiri_style::property::CalcLengthPercentage {
                px: 20.0,
                percent: 0.25,
            }),
        ),
    ] {
        let (mut doc, mut cascade, child, _) = fixture();
        let generation = cascade.generation();
        let address = &cascade as *const _;
        cascade.computed[child].width = first;
        {
            let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
            apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        }
        cascade.computed[child].width = second.clone();
        assert_eq!(cascade.generation(), generation);
        assert_eq!(&cascade as *const _, address);
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        session.prepare_style_views();
        let width = session.style_view(child).size().width;
        match second {
            L::Px(value) => assert_eq!(width, Dimension::length(value)),
            L::Calc(value) => {
                assert_eq!(width.resolve(Some(100.0)), Some(value.px + value.percent))
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn new_session_discards_previous_pass_entries_before_rebinding() {
    let (mut doc, cascade, child, _) = fixture();
    {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        session.record_pass_override(
            child,
            OwnedPropertyOverride::length(LengthProperty::Width, L::Px(99.0), false).unwrap(),
        );
        assert_eq!(
            session.style_view(child).size().width,
            Dimension::length(99.0)
        );
    }
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    assert!(
        session
            .box_style_data
            .get(BoxKey::Source(child))
            .unwrap()
            .pass
            .is_empty()
    );
    assert_eq!(
        session.style_view(child).size().width,
        Dimension::length(31.0)
    );
}

#[test]
fn metadata_refresh_shares_document_prepared_data_and_pass_entries() {
    use std::sync::Arc;
    let (mut doc, cascade, child, _) =
        fixture_with_styles("display:flex", "width:calc(50% + 10px)");
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    let data = session
        .box_style_data
        .get(BoxKey::Source(child))
        .unwrap()
        .prepared
        .clone();
    assert!(Arc::strong_count(&data) >= 3);
    session.record_pass_override(child, OwnedPropertyOverride::aspect_ratio(Some(2.0)));
    session.document.layout_cache_context.publish_metadata();
    session.with_cache_frame(child, Default::default(), |_| {});
    let record = session.box_style_data.get(BoxKey::Source(child)).unwrap();
    assert!(Arc::ptr_eq(&data, &record.prepared));
    assert_eq!(record.pass.len(), 1);
    assert_eq!(session.style_view(child).aspect_ratio(), Some(2.0));
}

#[test]
fn source_wrapper_rebinds_when_the_same_key_becomes_a_spanner_recipe() {
    let (mut doc, _, wrapper, _) = fixture_with_styles(
        "display:block;column-count:2;width:120px",
        "display:block;grid-template-columns:7px 11px",
    );
    let spanner = doc.append_element(Some(wrapper), "div", Some("display:block;height:20px"));
    doc.mark_in_document_flags();
    let cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    super::prepare_for_inspection(&mut session);
    assert!(matches!(
        session
            .box_style_data
            .get(BoxKey::Source(wrapper))
            .unwrap()
            .base,
        LayoutBase::Source
    ));
    assert_eq!(
        session
            .style_view(wrapper)
            .grid_template_columns()
            .unwrap()
            .count(),
        2
    );
    session.record_pass_override(
        wrapper,
        OwnedPropertyOverride::clear(raikiri_style::property::ClearValue::None),
    );
    session.nodes[spanner].column_span_all = true;
    crate::layout::spanner_wrappers::lift_spanner_wrappers(&mut session, &cascade, true);
    super::prepare_for_inspection(&mut session);
    let record = session.box_style_data.get(BoxKey::Source(wrapper)).unwrap();
    assert!(matches!(record.base, LayoutBase::Synthetic(_)));
    assert_eq!(
        record.recipe,
        Some(crate::layout::box_style_data::recipes::RecipeKind::Spanner)
    );
    assert!(record.pass.is_empty());
    assert_eq!(
        session
            .style_view(wrapper)
            .grid_template_columns()
            .unwrap()
            .count(),
        0
    );
    assert_eq!(session.style_view(wrapper).aspect_ratio(), None);
    assert_neutral_getters(
        session.style_view(wrapper),
        &raikiri_layout_style::BoxStyle {
            display: Display::Block,
            ..raikiri_layout_style::BoxStyle::default()
        },
    );
}

fn assert_fresh_copy_rebridges(
    mut copy: Document,
    child: usize,
    old_data: &std::sync::Arc<raikiri_layout_style::PreparedData>,
) {
    assert!(!copy.box_style_data.is_ready());
    assert!(copy.box_style_data.get(BoxKey::Source(child)).is_none());
    copy.mark_in_document_flags();
    let cascade = cascade(&copy, &build_rule_tree(&copy)).unwrap();
    let mut session = LayoutSession::with_cascade(&mut copy, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    assert!(session.box_style_data.is_ready());
    let record = session.box_style_data.get(BoxKey::Source(child)).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&record.prepared, old_data));
    assert!(record.pass.is_empty());
    let width = session.style_view(child).size().width;
    assert_eq!(width.resolve(Some(100.0)), Some(60.0));
}

#[test]
fn cloned_and_extracted_documents_rebuild_their_own_foundations() {
    let (mut doc, cascade, child, _) =
        fixture_with_styles("display:flex", "width:calc(50% + 10px)");
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    session.record_pass_override(child, OwnedPropertyOverride::aspect_ratio(Some(2.0)));
    let data = session
        .box_style_data
        .get(BoxKey::Source(child))
        .unwrap()
        .prepared
        .clone();
    drop(session);
    let copies = [
        doc.clone(),
        doc.extract_nodes(&(0..doc.node_count()).collect::<Vec<_>>()),
    ];
    drop(doc);
    for copy in copies {
        assert_fresh_copy_rebridges(copy, child, &data);
    }
}

#[cfg(feature = "logical-snapshot")]
#[test]
fn snapshot_document_rebuilds_foundations_without_old_bindings() {
    let (mut doc, cascade, child, _) =
        fixture_with_styles("display:flex", "width:calc(50% + 10px)");
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    let data = session
        .box_style_data
        .get(BoxKey::Source(child))
        .unwrap()
        .prepared
        .clone();
    drop(session);
    let copy =
        Document::from_logical_snapshot(doc.logical_snapshot(), doc.node_count() + 1).unwrap();
    drop(doc);
    assert_fresh_copy_rebridges(copy, child, &data);
}

#[test]
fn invalidated_box_identity_publishes_before_parent_cache_lookup() {
    use raikiri_style::property::{DisplayValue, PositionValue};
    let (mut doc, cascade, child, _) = fixture();
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    session.with_cache_frame(child, Default::default(), |_| {});
    let publication = session.layout_cache_context.publication_epoch();
    session
        .document
        .set_box_properties(child, DisplayValue::None, PositionValue::Static);
    session.with_cache_frame(child, Default::default(), |session| {
        assert_ne!(
            session.layout_cache_context.publication_epoch(),
            publication
        );
        assert_eq!(
            session.style_view(child).box_generation_mode(),
            BoxGenerationMode::None
        );
    });
}

#[test]
fn failed_rebinding_keeps_replaced_prepared_data_until_full_recovery() {
    use std::sync::Arc;
    let (mut doc, _, child, _) = fixture_with_styles("display:flex", "width:calc(50% + 10px)");
    let body = doc.nodes[child].parent.unwrap();
    let later = doc.append_element(Some(body), "div", Some("width:7px"));
    doc.mark_in_document_flags();
    let mut cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let old = {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        Arc::downgrade(
            &session
                .box_style_data
                .get(BoxKey::Source(child))
                .unwrap()
                .prepared,
        )
    };
    cascade.computed[child].width = L::Calc(raikiri_style::property::CalcLengthPercentage {
        px: 20.0,
        percent: 25.0,
    });
    // A later missing value interrupts preparation after the first calc rebind.
    let tail: Vec<_> = cascade.computed.iter().skip(later).cloned().collect();
    cascade.computed.truncate(later);
    {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            session.prepare_style_views()
        }));
        assert!(interrupted.is_err());
        assert!(!session.box_style_data.is_ready());
        assert!(old.upgrade().is_some());
    }
    cascade.computed.extend(tail);
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    assert!(session.box_style_data.is_ready());
    assert!(old.upgrade().is_none());
    let width = session.style_view(child).size().width;
    assert_eq!(width.resolve(Some(100.0)), Some(45.0));
}

#[test]
fn shared_empty_bindings_do_not_mix_source_and_recipe_validation() {
    let (mut doc, cascade, child, text) = fixture();
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    let source = session.box_style_data.get(BoxKey::Source(child)).unwrap();
    let recipe = session.box_style_data.get(BoxKey::Source(text)).unwrap();
    assert!(matches!(source.base, LayoutBase::Source));
    assert!(matches!(recipe.base, LayoutBase::Synthetic(_)));
    assert!(Arc::ptr_eq(&source.prepared, &recipe.prepared));
    assert!(!session.style_views.same_inputs(
        (BoxKey::Source(child), source),
        (BoxKey::Source(text), recipe)
    ));
    assert!(!session.style_views.same_inputs(
        (BoxKey::Source(text), recipe),
        (BoxKey::Source(child), source)
    ));
}

#[test]
fn shared_empty_bindings_preserve_per_box_visibility() {
    let mut doc = Document::new();
    let root = doc.append_element(Some(0), "html", Some("display:block"));
    let a = doc.append_element(Some(root), "p", None::<&str>);
    let b = doc.append_element(Some(root), "p", None::<&str>);
    doc.mark_in_document_flags();
    let cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    assert!(std::ptr::eq(&cascade.computed[a], &cascade.computed[b]));
    doc.nodes[a].formatting_context = crate::node::FormattingContext::Block;
    doc.nodes[b].formatting_context = crate::node::FormattingContext::None;
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    use crate::layout::dispatch::block_flow::style_input;
    assert_ne!(
        style_input::physical(&session, a).display,
        style_input::physical(&session, b).display
    );
    assert_eq!(
        session.style_view(a).box_generation_mode(),
        BoxGenerationMode::Normal
    );
    assert_eq!(
        session.style_view(b).box_generation_mode(),
        BoxGenerationMode::None
    );
}

#[test]
fn text_shares_only_equal_metadata_and_detaches_each_writable_layer() {
    let (mut doc, _, child, a) = fixture();
    let parent = doc.nodes[child].parent.unwrap();
    let b = doc.append_text(parent, "second");
    doc.mark_in_document_flags();
    let cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    let same = |tree: &LayoutSession<'_>| {
        let (_, va, ra) = tree.prepared_box(a);
        let (_, vb, rb) = tree.prepared_box(b);
        (std::ptr::eq(va, vb), std::ptr::eq(ra, rb))
    };
    assert_eq!(same(&tree), (true, true));
    let previous = tree.begin_edge_recording(a, 42.0);
    assert_eq!(same(&tree), (false, true));
    assert_ne!(
        tree.style_view(a).context().percent_basis,
        tree.style_view(b).context().percent_basis
    );
    tree.end_edge_recording(a, previous);
    tree.record_pass_override(b, width(77.0).pop().unwrap());
    assert_eq!(same(&tree), (false, false));
    assert_eq!(tree.style_view(b).size().width, Dimension::length(77.0));
    assert!(tree.style_view(a).size().width.is_auto());
    apply_computed_to_style_in_session(&mut tree, &cascade).unwrap();
    tree.prepare_style_views();
    assert_eq!(same(&tree), (true, true));
    assert!(tree.style_view(b).size().width.is_auto());
    tree.nodes[b].formatting_context = crate::node::FormattingContext::None;
    tree.prepare_style_views();
    assert_eq!(same(&tree), (false, false));
    assert_ne!(
        tree.prepared_box(a).2.metadata,
        tree.prepared_box(b).2.metadata
    );
}

#[test]
fn inline_foundations_keep_the_callers_cascade_and_detach_on_write() {
    let mut doc = Document::new();
    let root = doc.append_element(Some(0), "html", Some("display:block"));
    let p = doc.append_element(Some(root), "p", Some("display:block"));
    let a = doc.append_element(Some(p), "span", None::<&str>);
    let b = doc.append_element(Some(p), "span", None::<&str>);
    let c = doc.append_element(Some(p), "span", Some("padding-left:7px"));
    let calc = doc.append_element(Some(p), "span", Some("padding-left:calc(10% + 4px)"));
    for id in [a, b, c, calc] {
        doc.append_text(id, "x");
    }
    doc.mark_in_document_flags();
    let mut cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    {
        let mut tree = LayoutSession::bridged(&mut doc, &cascade);
        assert!(std::ptr::eq(&cascade.computed[a], &cascade.computed[b]));
        assert!(std::ptr::eq(tree.prepared_box(a).1, tree.prepared_box(b).1));
        assert!(std::ptr::eq(tree.prepared_box(a).2, tree.prepared_box(c).2));
        assert!(!std::ptr::eq(
            tree.prepared_box(a).1,
            tree.prepared_box(c).1
        ));
        assert!(!tree.box_style_data.shared_source(BoxKey::Source(calc)));
        assert!(std::ptr::eq(
            tree.source_computed(c).unwrap(),
            &cascade.computed[c]
        ));
        let left = LengthPercentage::length(7.0);
        assert_eq!(tree.style_view(c).padding().left, left);
        assert_eq!(
            tree.finished_style(&cascade, c)
                .unwrap()
                .view()
                .padding()
                .left,
            left
        );
        let frozen = crate::layout::style_views::frozen::FrozenViewInput::capture(
            &mut tree,
            c,
            Default::default(),
        );
        assert_eq!(frozen.view().padding().left, left);
        let prior = tree.begin_edge_recording(a, 20.0);
        assert!(!std::ptr::eq(
            tree.prepared_box(a).1,
            tree.prepared_box(b).1
        ));
        tree.end_edge_recording(a, prior);
        tree.record_pass_override(b, width(42.0).pop().unwrap());
        assert_eq!(tree.prepared_box(b).2.pass.len(), 1);
        assert!(tree.prepared_box(a).2.pass.is_empty());
        tree.prepare_style_views();
        assert_eq!(tree.prepared_box(b).2.pass.len(), 1);
        assert!(tree.prepared_box(c).2.pass.is_empty());
    }
    cascade.computed[a].width = L::Calc(raikiri_style::property::CalcLengthPercentage {
        px: 2.0,
        percent: 5.0,
    });
    let mut tree = LayoutSession::with_cascade(&mut doc, &cascade);
    tree.prepare_style_views();
    assert!(!tree.box_style_data.shared_source(BoxKey::Source(a)));
    assert_ne!(tree.prepared_box(a).2.prepared.owners().len(), 0);
    assert!(tree.prepared_box(c).2.pass.is_empty());
}

#[test]
fn distinct_inline_styles_keep_their_padding_beyond_the_sharing_limit() {
    let mut doc = Document::new();
    let root = doc.append_element(Some(0), "html", Some("display:block"));
    let ids: Vec<_> = (1..=32)
        .map(|n| doc.append_element(Some(root), "span", Some(format!("padding-left:{n}px"))))
        .collect();
    doc.mark_in_document_flags();
    let cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let tree = LayoutSession::bridged(&mut doc, &cascade);
    for (i, id) in ids.into_iter().enumerate() {
        assert_eq!(
            tree.style_view(id).padding().left,
            LengthPercentage::length((i + 1) as f32)
        );
    }
}
