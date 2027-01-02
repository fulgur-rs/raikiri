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
    let storage = std::ptr::from_ref(cache.cache.as_deref().unwrap());
    assert!(cache.get(&size).is_some());
    assert!(cache.final_layout_forgotten());
    cache.clear();
    assert!(!cache.final_layout_forgotten());
    assert_eq!(cache.get(&size), None);
    assert_eq!(cache.width(&size), None);
    assert_eq!(std::ptr::from_ref(cache.cache.as_deref().unwrap()), storage);

    let final_input = LayoutInput {
        run_mode: RunMode::PerformLayout,
        ..size
    };
    cache.store(&final_input, LayoutOutput::HIDDEN);
    assert_eq!(std::ptr::from_ref(cache.cache.as_deref().unwrap()), storage);
    assert!(cache.get(&final_input).is_some());
}
