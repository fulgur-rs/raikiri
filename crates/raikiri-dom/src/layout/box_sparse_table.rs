use crate::node::arena::BoxKey;

const SMALL_LIMIT: usize = 8;
const PAGE_SIZE: usize = 64;
type Page = [u32; PAGE_SIZE];

/// Document-owned values indexed by box kind. Only live keys from the
/// arena may be inserted. A lookup miss never allocates.
#[derive(Debug, Clone)]
pub(crate) struct BoxSparseTable<T>(Option<Box<Entries<T>>>);

impl<T> Default for BoxSparseTable<T> {
    fn default() -> Self {
        Self(None)
    }
}

#[derive(Debug, Clone)]
struct Entries<T> {
    source: Vec<(usize, T)>,
    // Empty for small tables. Otherwise each occupied slot stores the
    // one-based position in source. Removal can change that position.
    pages: Vec<Option<Box<Page>>>,
    tables: Vec<Option<T>>,
    cells: Vec<Option<T>>,
    icb: Option<T>,
}

impl<T> Entries<T> {
    fn position(&self, key: usize) -> Option<usize> {
        if self.pages.is_empty() {
            return self.source.iter().position(|entry| entry.0 == key);
        }
        let page = self.pages.get(key / PAGE_SIZE)?.as_ref()?;
        (page[key % PAGE_SIZE] as usize).checked_sub(1)
    }

    fn index(&mut self, pos: usize) {
        let key = self.source[pos].0;
        let page = key / PAGE_SIZE;
        if page >= self.pages.len() {
            self.pages.resize_with(page + 1, || None);
        }
        let slots = self.pages[page].get_or_insert_with(|| Box::new([0; PAGE_SIZE]));
        slots[key % PAGE_SIZE] = u32::try_from(pos + 1).expect("too many box entries");
    }

    fn insert_source(&mut self, key: usize, value: T) -> usize {
        let pos = self.source.len();
        self.source.push((key, value));
        if !self.pages.is_empty() {
            self.index(pos);
        } else if pos == SMALL_LIMIT {
            for i in 0..=pos {
                self.index(i);
            }
        }
        pos
    }

    fn remove_source(&mut self, key: usize) -> Option<T> {
        let pos = self.position(key)?;
        let (_, value) = self.source.swap_remove(pos);
        if !self.pages.is_empty() {
            self.pages[key / PAGE_SIZE].as_mut().unwrap()[key % PAGE_SIZE] = 0;
            if pos < self.source.len() {
                self.index(pos);
            }
        }
        Some(value)
    }

    fn is_empty(&self) -> bool {
        self.source.is_empty()
            && self.tables.is_empty()
            && self.cells.is_empty()
            && self.icb.is_none()
    }
}

fn take_generated<T>(values: &mut Vec<Option<T>>, index: usize) -> Option<T> {
    let value = values.get_mut(index)?.take();
    while values.last().is_some_and(Option::is_none) {
        values.pop();
    }
    value
}

impl<T> BoxSparseTable<T> {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub(crate) fn get(&self, key: BoxKey) -> Option<&T> {
        let entries = self.0.as_ref()?;
        match key {
            BoxKey::Source(index) => Some(&entries.source[entries.position(index)?].1),
            BoxKey::AnonymousTable(index) => entries.tables.get(index)?.as_ref(),
            BoxKey::AnonymousCell(index) => entries.cells.get(index)?.as_ref(),
            BoxKey::InitialContainingBlock => entries.icb.as_ref(),
        }
    }

    pub(crate) fn get_mut(&mut self, key: BoxKey) -> Option<&mut T> {
        let entries = self.0.as_mut()?;
        match key {
            BoxKey::Source(index) => {
                let pos = entries.position(index)?;
                Some(&mut entries.source[pos].1)
            }
            BoxKey::AnonymousTable(index) => entries.tables.get_mut(index)?.as_mut(),
            BoxKey::AnonymousCell(index) => entries.cells.get_mut(index)?.as_mut(),
            BoxKey::InitialContainingBlock => entries.icb.as_mut(),
        }
    }

    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.0.iter_mut().flat_map(|entries| {
            entries
                .source
                .iter_mut()
                .map(|(_, value)| value)
                .chain(
                    entries
                        .tables
                        .iter_mut()
                        .chain(&mut entries.cells)
                        .flatten(),
                )
                .chain(&mut entries.icb)
        })
    }

    pub(crate) fn clear_generated(&mut self) {
        if let Some(entries) = self.0.as_mut() {
            entries.tables.clear();
            entries.cells.clear();
            entries.icb = None;
            self.release_if_empty();
        }
    }

    pub(crate) fn clear_sources(&mut self) {
        if let Some(entries) = self.0.as_mut() {
            entries.source.clear();
            entries.pages.clear();
            self.release_if_empty();
        }
    }

    pub(crate) fn get_or_insert_with(&mut self, key: BoxKey, make: impl FnOnce() -> T) -> &mut T {
        let entries = self.0.get_or_insert_with(|| {
            Box::new(Entries {
                source: Vec::new(),
                pages: Vec::new(),
                tables: Vec::new(),
                cells: Vec::new(),
                icb: None,
            })
        });
        let (values, index) = match key {
            BoxKey::Source(index) => {
                let pos = entries
                    .position(index)
                    .unwrap_or_else(|| entries.insert_source(index, make()));
                return &mut entries.source[pos].1;
            }
            BoxKey::AnonymousTable(index) => (&mut entries.tables, index),
            BoxKey::AnonymousCell(index) => (&mut entries.cells, index),
            BoxKey::InitialContainingBlock => return entries.icb.get_or_insert_with(make),
        };
        if values.len() <= index {
            values.resize_with(index + 1, || None);
        }
        values[index].get_or_insert_with(make)
    }

    pub(crate) fn remove(&mut self, key: BoxKey) -> Option<T> {
        let entries = self.0.as_mut()?;
        let value = match key {
            BoxKey::Source(index) => entries.remove_source(index),
            BoxKey::AnonymousTable(index) => take_generated(&mut entries.tables, index),
            BoxKey::AnonymousCell(index) => take_generated(&mut entries.cells, index),
            BoxKey::InitialContainingBlock => entries.icb.take(),
        };
        self.release_if_empty();
        value
    }

    fn release_if_empty(&mut self) {
        if self.0.as_ref().is_some_and(|entries| entries.is_empty()) {
            self.clear();
        }
    }

    pub(crate) fn clear_tables(&mut self) {
        if let Some(entries) = self.0.as_mut() {
            entries.tables.clear();
            self.release_if_empty();
        }
    }

    pub(crate) fn clear_cells(&mut self) {
        if let Some(entries) = self.0.as_mut() {
            entries.cells.clear();
            self.release_if_empty();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests;
