use super::*;

#[test]
fn a_single_source_stays_inline_when_its_wrap_mode_changes() {
    let mut map = TextWrapMap::default();
    assert_eq!(map.get(0), None);
    map.insert(0, true);
    assert_eq!(map.get(0), Some(true));
    map.insert(0, false);
    assert!(matches!(map, TextWrapMap::Single(0, false)));
    assert_eq!(map.get(0), Some(false));
    assert_eq!(map.get(1), None);
}

#[test]
fn promotion_preserves_explicit_wrap_and_clones_share_until_changed() {
    let mut map = TextWrapMap::Single(u64::MAX, false);
    map.insert(0, true);
    assert_eq!(map.get(u64::MAX), Some(false));
    assert_eq!(map.get(0), Some(true));
    assert_eq!(map.get(1), None);
    let copy = map.clone();
    let (TextWrapMap::Many(a), TextWrapMap::Many(b)) = (&map, &copy) else {
        panic!("two distinct sources must use the shared map");
    };
    assert!(Arc::ptr_eq(a, b));
    map.insert(0, false);
    map.insert(1, true);
    assert_eq!(copy.get(0), Some(true));
    assert_eq!(copy.get(1), None);
    assert_eq!(map.get(0), Some(false));
    assert_eq!(map.get(1), Some(true));
}
