//! Margins that pagination may truncate inside a block (CSS Fragmentation 3 §5.2).

use super::*;
use crate::layout::context::LayoutSession;

// A cut may shrink an auto-height block only down to its minimum height.
fn limited_room(document: &LayoutSession<'_>, id: usize, available: f32) -> Option<f32> {
    if available <= 0.0
        || !(height_follows_content(document, id) || min_height_left_behind(document, id))
    {
        return None;
    }
    let (min_height, _) = border_box_height_bounds(document, id);
    let room = available.min(document.nodes[id].layout.size.height - min_height);
    (room > 0.0).then_some(room)
}

// The margins above closing edges can also occur on single-child blocks.
// In that case start with those margins and visit every block in tree order.
pub(super) fn collect(
    document: &LayoutSession<'_>,
    cascade: &CascadeResult,
    body: usize,
    parents: Option<&[usize]>,
    edges: &[candidates::EdgesBreak],
) -> HashMap<usize, f32> {
    let initial: HashMap<_, _> = edges
        .iter()
        .map(|edge| (edge.node_id, edge.margin_above - edge.margin_kept))
        .filter(|&(_, room)| room > 0.0)
        .collect();
    if initial.is_empty()
        && let Some(parents) = parents
        && let Some(rooms) = from_parents(document, cascade, body, parents)
    {
        return rooms;
    }
    full_walk(document, cascade, body, initial)
}

fn from_parents(
    document: &LayoutSession<'_>,
    cascade: &CascadeResult,
    body: usize,
    parents: &[usize],
) -> Option<HashMap<usize, f32>> {
    let mut rooms = HashMap::new();
    if document
        .parent_of(body)
        .is_some_and(|id| is_flex_or_grid(document, id))
    {
        return Some(rooms);
    }

    // Bound repeated walks through shared ancestors by the cost of one
    // full walk. No geometry has been changed if we have to start over.
    let mut budget = document.nodes.len();
    'parent: for &id in parents.iter().rev() {
        let gaps = margins_between_children(document, cascade, body, id);
        let mut available = rooms.get(&id).copied().unwrap_or(0.0) + gaps;
        if available <= 0.0 {
            continue;
        }
        let mut ancestor = id;
        while ancestor != body {
            budget = budget.checked_sub(1)?;
            ancestor = document.parent_of(ancestor)?;
            if is_flex_or_grid(document, ancestor) {
                continue 'parent;
            }
        }

        // A single-child ancestor has no other contribution. Stop at
        // the next registered parent so siblings add their rooms in
        // reverse tree order, including the original f32 rounding.
        let mut current = id;
        loop {
            let Some(room) = limited_room(document, current, available) else {
                rooms.remove(&current);
                break;
            };
            rooms.insert(current, room);
            let parent = document.parent_of(current)?;
            if parent == body {
                break;
            }
            if document.nodes[parent].children.len() >= 2 {
                *rooms.entry(parent).or_default() += room;
                break;
            }
            current = parent;
            available = room;
        }
    }
    Some(rooms)
}

fn full_walk(
    document: &LayoutSession<'_>,
    cascade: &CascadeResult,
    body: usize,
    mut rooms: HashMap<usize, f32>,
) -> HashMap<usize, f32> {
    let order: Vec<_> = document.preorder(body).collect();
    let mut in_items = vec![false; document.nodes.len()];
    for &id in &order {
        in_items[id] = document
            .parent_of(id)
            .is_some_and(|parent| in_items[parent] || is_flex_or_grid(document, parent));
    }
    for &id in order.iter().rev() {
        if id == body || in_items[id] {
            rooms.remove(&id);
            continue;
        }
        let gaps = margins_between_children(document, cascade, body, id);
        let available = rooms.get(&id).copied().unwrap_or(0.0) + gaps;
        let Some(room) = limited_room(document, id, available) else {
            rooms.remove(&id);
            continue;
        };
        rooms.insert(id, room);
        if let Some(parent) = document.parent_of(id) {
            *rooms.entry(parent).or_default() += room;
        }
    }
    rooms
}

#[cfg(test)]
mod tests;
