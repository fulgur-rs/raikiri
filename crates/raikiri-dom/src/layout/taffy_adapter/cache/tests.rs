use super::*;

#[test]
fn only_cacheable_modes_allocate_and_a_clear_reuses_storage() {
    let mut cache = LayoutCache::new();
    let size = LayoutInput {
        run_mode: RunMode::ComputeSize,
        ..LayoutInput::HIDDEN
    };
    cache.clear();
    cache.forget_final_layout();
    assert_eq!(cache.get(&size), None);
    cache.store(&LayoutInput::HIDDEN, LayoutOutput::HIDDEN);
    cache.store_width(&size, 20.0);
    assert_eq!(cache.width(&size), Some(20.0));
    assert!(cache.final_layout_forgotten());
    assert!(cache.cache.is_none());

    cache.store(&size, LayoutOutput::HIDDEN);
    let storage = storage_ptr(&cache);
    assert!(cache.get(&size).is_some());
    assert!(cache.final_layout_forgotten());
    cache.clear();
    assert!(!cache.final_layout_forgotten());
    assert_eq!(cache.get(&size), None);
    assert_eq!(cache.width(&size), None);
    assert_eq!(storage_ptr(&cache), storage);

    let final_input = LayoutInput {
        run_mode: RunMode::PerformLayout,
        ..size
    };
    cache.store(&final_input, LayoutOutput::HIDDEN);
    assert_eq!(storage_ptr(&cache), storage);
    assert!(cache.get(&final_input).is_some());
}

fn storage_ptr(cache: &LayoutCache) -> *const taffy::Cache {
    let Some(Results::Full(storage)) = &cache.cache else {
        panic!("expected full cache")
    };
    std::ptr::from_ref(storage.as_ref())
}

#[test]
fn a_cell_reuses_one_slot_until_two_stores_survive_a_clear() {
    let mut cache = LayoutCache::new();
    let size = LayoutInput {
        run_mode: RunMode::ComputeSize,
        ..LayoutInput::HIDDEN
    };
    let layout = LayoutInput {
        run_mode: RunMode::PerformLayout,
        ..size
    };
    let address = |cache: &LayoutCache| {
        let Some(Results::Single(slot)) = &cache.cache else {
            panic!("expected single slot")
        };
        std::ptr::from_ref(slot.as_ref())
    };
    cache.store_cell(&LayoutInput::HIDDEN, LayoutOutput::HIDDEN);
    assert!(cache.cache.is_none());
    cache.store_cell(&size, LayoutOutput::HIDDEN);
    let slot = address(&cache);
    assert!(cache.get(&size).is_some());
    cache.clear();
    assert!(cache.get(&size).is_none());
    cache.store_cell(&layout, LayoutOutput::HIDDEN);
    assert_eq!(address(&cache), slot);
    assert!(cache.get(&layout).is_some());
    cache.store_cell(&size, LayoutOutput::HIDDEN);
    assert!(matches!(cache.cache, Some(Results::Full(_))));
    assert!(cache.get(&size).is_some());
    assert!(cache.get(&layout).is_some());
    cache.forget_final_layout();
    assert!(cache.get(&layout).is_none());
    assert!(cache.get(&size).is_some());
}
