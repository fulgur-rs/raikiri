use std::collections::HashMap;
use std::sync::Arc;

/// A paragraph usually has just one text source in a table cell. Keep its
/// wrap mode here and share larger maps across copies of the paragraph.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum TextWrapMap {
    #[default]
    Empty,
    Single(u64, bool),
    Many(Arc<HashMap<u64, bool>>),
}

impl TextWrapMap {
    pub(super) fn insert(&mut self, id: u64, nowrap: bool) {
        match self {
            Self::Empty => *self = Self::Single(id, nowrap),
            Self::Single(key, value) if *key == id => *value = nowrap,
            Self::Single(key, value) => {
                *self = Self::Many(Arc::new(HashMap::from([(*key, *value), (id, nowrap)])));
            }
            Self::Many(entries) => {
                Arc::make_mut(entries).insert(id, nowrap);
            }
        }
    }

    /// An explicit wrap mode of false still identifies a registered source.
    pub(crate) fn get(&self, id: u64) -> Option<bool> {
        match self {
            Self::Empty => None,
            Self::Single(key, value) => (*key == id).then_some(*value),
            Self::Many(entries) => entries.get(&id).copied(),
        }
    }
}

#[cfg(test)]
mod tests;
