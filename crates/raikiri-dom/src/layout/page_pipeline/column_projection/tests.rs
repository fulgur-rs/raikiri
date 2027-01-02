use super::*;

fn line(data: &mut ColumnProjection, owner: usize, index: usize, column: u32) {
    let owned = IfcTextLines {
        root: 1,
        width: 20.0,
        lines: Vec::new(),
    };
    let top = index as f32 * 10.0;
    add_line(
        data,
        owner,
        &owned,
        index,
        crate::IfcTextLine {
            line: index,
            top,
            bottom: top + 10.0,
        },
        0.0,
        column,
    );
}

#[test]
fn a_single_owner_keeps_one_group_until_the_column_changes() {
    let mut data = ColumnProjection::default();
    assert!(!data.has_one_owner());
    data.register(3);
    assert_eq!(data.groups(3), Some([].as_slice()));
    assert!(data.groups(7).is_none());
    line(&mut data, 3, 0, 0);
    line(&mut data, 3, 1, 0);
    assert!(data.full.is_none());
    assert!(data.has_one_owner());
    assert_eq!(data.groups(3).unwrap()[0].3.lines.len(), 2);
    line(&mut data, 3, 2, 1);
    line(&mut data, 3, 3, 1);
    line(&mut data, 3, 4, 2);
    assert!(data.single.is_none());
    assert!(data.has_one_owner());
    let groups = data.groups(3).unwrap();
    assert_eq!(
        groups
            .iter()
            .map(|g| (g.1, g.2, g.3.lines.len()))
            .collect::<Vec<_>>(),
        [(0, 0, 2), (2, 1, 2), (4, 2, 1)]
    );
    assert_eq!(data.record_count, 5);
}

#[test]
fn bounds_and_additional_owners_preserve_empty_and_populated_groups() {
    let mut data = ColumnProjection::default();
    data.register(2);
    data.register(3);
    assert_eq!(data.groups(2).unwrap().len(), 0);
    line(&mut data, 3, 0, 1);
    line(&mut data, 3, 1, 1);
    assert_eq!(data.groups(3).unwrap()[0].3.lines.len(), 2);
    let mut data = ColumnProjection::default();
    line(&mut data, 2, 0, 0);
    line(&mut data, 4, 0, 0);
    assert!(!data.has_one_owner());
    assert_eq!(data.owners().count(), 2);
    let mut data = ColumnProjection::default();
    line(&mut data, 2, 0, 0);
    add_bounds(
        &mut data,
        5,
        InlineBounds {
            rect: BoxRect {
                x: 0.,
                y: 0.,
                width: 20.,
                height: 10.,
            },
            column: 0,
            lines_y: None,
        },
        false,
    );
    assert!(data.single.is_none());
    assert_eq!(data.pieces(5).len(), 1);
    assert_eq!(data.groups(2).unwrap()[0].3.lines.len(), 1);
    assert_eq!(data.record_count, 2);
}
