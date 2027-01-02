use super::*;
use BoxKey::{AnonymousCell, AnonymousTable, InitialContainingBlock, Source};

#[test]
fn promotion_and_swap_removal_keep_the_reverse_index() {
    let mut table = BoxSparseTable::default();
    assert_eq!(size_of_val(&table), size_of::<usize>());
    assert_eq!(size_of::<Page>(), 256);
    assert_eq!(table.remove(Source(0)), None);
    assert!(table.0.is_none());

    for key in [0, 63, 64, 65, 128, 129, 130, 131] {
        table.get_or_insert_with(Source(key), || key);
    }
    table.get_or_insert_with(Source(63), || unreachable!());
    assert!(table.0.as_ref().unwrap().pages.is_empty());
    table.get_or_insert_with(Source(257), || 257);
    let pages = &table.0.as_ref().unwrap().pages;
    assert_eq!(pages.len(), 5);
    assert!(pages[3].is_none());
    assert_eq!(table.remove(Source(192)), None);
    assert_eq!(table.remove(Source(999)), None);
    assert_eq!(table.remove(Source(62)), None);
    assert_eq!(table.remove(Source(63)), Some(63));
    assert_eq!(table.remove(Source(63)), None);
    *table.get_or_insert_with(Source(257), || unreachable!()) += 1;
    assert_eq!(table.remove(Source(257)), Some(258));
    table.get_or_insert_with(Source(63), || 73);
    assert_eq!(table.remove(Source(63)), Some(73));
    for key in [64, 131, 129, 0, 130, 128, 65] {
        assert_eq!(table.remove(Source(key)), Some(key));
    }
    assert!(table.0.is_none());
}

#[test]
fn generated_keys_are_independent_of_source_and_each_other() {
    let mut table = BoxSparseTable::default();
    for (key, value) in [
        (Source(0), 1),
        (AnonymousTable(0), 2),
        (AnonymousCell(0), 3),
        (InitialContainingBlock, 4),
        (AnonymousCell(3), 5),
    ] {
        table.get_or_insert_with(key, || value);
    }
    *table.get_or_insert_with(AnonymousCell(0), || unreachable!()) += 7;
    let mut copy = table.clone();
    copy.clear_tables();
    assert_eq!(copy.remove(AnonymousTable(0)), None);
    assert_eq!(copy.remove(AnonymousCell(1)), None);
    assert_eq!(copy.remove(AnonymousCell(3)), Some(5));
    assert_eq!(copy.remove(AnonymousCell(0)), Some(10));
    assert_eq!(copy.remove(InitialContainingBlock), Some(4));
    assert_eq!(copy.remove(Source(0)), Some(1));
    assert!(copy.0.is_none());

    table.clear_cells();
    assert_eq!(table.remove(AnonymousCell(0)), None);
    assert_eq!(table.remove(AnonymousTable(0)), Some(2));
    table.clear();
    assert!(table.0.is_none());
    table.get_or_insert_with(AnonymousTable(1), || 1);
    table.clear_tables();
    assert!(table.0.is_none());
    table.get_or_insert_with(AnonymousCell(1), || 1);
    table.clear_cells();
    assert!(table.0.is_none());
}

#[test]
fn mixed_updates_match_a_map_across_pages_and_reuse() {
    use std::collections::HashMap;
    let mut table = BoxSparseTable::default();
    let mut expected = HashMap::new();
    for round in 0..12 {
        for i in 0..257 {
            let key = Source((i * 71 + round * 13) % 257);
            if (i + round) % 3 == 0 {
                assert_eq!(table.remove(key), expected.remove(&key));
            } else {
                *table.get_or_insert_with(key, || 0) += i;
                *expected.entry(key).or_insert(0) += i;
            }
        }
    }
    for i in 0..257 {
        assert_eq!(table.remove(Source(i)), expected.remove(&Source(i)));
    }
    assert!(table.0.is_none());
}
