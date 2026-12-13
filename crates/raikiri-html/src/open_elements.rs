//! Bounds the elements html5ever's tree builder holds open.
//!
//! The HTML tree-construction algorithm checks whether an element is "in
//! scope" by walking the stack of open elements from the top until it reaches
//! a scope boundary. A start tag such as `<div>` runs such a walk ("has a `p`
//! element in button scope"), and so does an end tag without a matching open
//! element, such as `</li>`. A `<div>` is not a boundary, so every walk in a
//! chain of nested `<div>` elements visits the whole stack, and a parse of `n`
//! nested elements costs on the order of `n²` element-name lookups. The active
//! formatting elements list is walked the same way.
//!
//! [`OpenElementLimit`] stops the parse once the tree builder holds more than
//! [`MAX_OPEN_ELEMENTS`] distinct elements, about twice what a document needs
//! to reach the deepest tree layout accepts, and the same depth at which
//! Blink stops nesting elements. The tree builder keeps its stack private, so
//! the limit is checked from outside between pieces of at most
//! [`CHECK_BYTES`] of input: no piece can push more than a few hundred
//! elements past the limit, which keeps the walks of the piece that crosses
//! it short.
//!
//! The XHTML parser bounds its depth in the tree sink instead (see
//! [`crate::xhtml`]): xml5ever pops every element it creates, and
//! html5ever's tree builder does not report every element it removes from
//! the stack.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use html5ever::driver::Parser;
use html5ever::tendril::fmt::UTF8;
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tree_builder::{TreeBuilder, TreeSink};
use markup5ever::interface::Tracer;
use raikiri_traits::{LimitKind, ParseError};

/// Most distinct elements the HTML tree builder may hold, counting its stack
/// of open elements, its active formatting elements, and its head and form
/// element pointers.
pub(crate) const MAX_OPEN_ELEMENTS: u64 = 512;

/// Most input bytes handed to the parser between two checks of the limit.
const CHECK_BYTES: u32 = 1024;

/// A parser whose tree builder can report the elements it holds.
pub(crate) trait HeldElements {
    /// The number of distinct elements the tree builder holds.
    fn held_elements(&self) -> usize;
}

impl<S: TreeSink> HeldElements for Parser<S>
where
    S::Handle: HandleId,
{
    fn held_elements(&self) -> usize {
        distinct_held_elements(&self.tokenizer.sink)
    }
}

/// A tree-sink handle that names an element by its arena index.
pub(crate) trait HandleId: Clone {
    fn id(&self) -> usize;
}

impl HandleId for usize {
    fn id(&self) -> usize {
        *self
    }
}

impl HandleId for Rc<Cell<usize>> {
    fn id(&self) -> usize {
        self.get()
    }
}

/// The number of distinct elements `builder` holds: those on its stack of
/// open elements and in its list of active formatting elements, which
/// mostly overlap, and those its head and form element pointers name.
pub(crate) fn distinct_held_elements<H: HandleId, S: TreeSink<Handle = H>>(
    builder: &TreeBuilder<H, S>,
) -> usize {
    struct Collect<H>(RefCell<Vec<usize>>, std::marker::PhantomData<H>);
    impl<H: HandleId> Tracer for Collect<H> {
        type Handle = H;
        fn trace_handle(&self, node: &H) {
            self.0.borrow_mut().push(node.id());
        }
    }
    let collect = Collect(RefCell::new(Vec::new()), std::marker::PhantomData);
    builder.trace_handles(&collect);
    let mut handles = collect.0.into_inner();
    // The first handle is the document, which is not an element.
    handles.remove(0);
    handles.sort_unstable();
    handles.dedup();
    handles.len()
}

/// A parser front end that stops passing input on once the tree builder
/// holds more than [`MAX_OPEN_ELEMENTS`] elements.
///
/// Input after that point is dropped, so the document the parser finishes
/// is incomplete: callers check [`Self::signal`] and report
/// [`LimitKind::DomDepth`] instead of using it.
pub(crate) struct OpenElementLimit<P> {
    parser: P,
    /// The first count over the limit, shared with the caller.
    exceeded: Rc<Cell<Option<u64>>>,
}

impl<P> OpenElementLimit<P> {
    pub(crate) fn new(parser: P) -> Self {
        Self {
            parser,
            exceeded: Rc::new(Cell::new(None)),
        }
    }

    /// The parser behind the limit.
    pub(crate) fn parser(&self) -> &P {
        &self.parser
    }

    /// The first held-element count over the limit, once one was seen.
    pub(crate) fn signal(&self) -> Rc<Cell<Option<u64>>> {
        Rc::clone(&self.exceeded)
    }

    /// The limit and the count over it, once the limit was exceeded.
    pub(crate) fn limit_error(&self) -> Option<(u64, u64)> {
        self.exceeded
            .get()
            .map(|actual| (MAX_OPEN_ELEMENTS, actual))
    }
}

/// The error for a parse whose tree builder held more elements than
/// [`MAX_OPEN_ELEMENTS`], once `signal` reports one.
pub(crate) fn open_element_error(signal: &Cell<Option<u64>>) -> Option<ParseError> {
    signal.get().map(|actual| ParseError::LimitExceeded {
        kind: LimitKind::DomDepth,
        limit: MAX_OPEN_ELEMENTS,
        actual,
    })
}

impl<P: TendrilSink<UTF8> + HeldElements> TendrilSink<UTF8> for OpenElementLimit<P> {
    type Output = P::Output;

    fn process(&mut self, text: StrTendril) {
        let len = text.len32();
        let mut start = 0;
        while start < len && self.exceeded.get().is_none() {
            let mut end = start.saturating_add(CHECK_BYTES).min(len);
            while !text.is_char_boundary(end as usize) {
                end += 1;
            }
            self.parser.process(text.subtendril(start, end - start));
            start = end;
            let held = self.parser.held_elements() as u64;
            if held > MAX_OPEN_ELEMENTS {
                self.exceeded.set(Some(held));
            }
        }
    }

    fn error(&mut self, desc: Cow<'static, str>) {
        self.parser.error(desc);
    }

    fn finish(self) -> Self::Output {
        self.parser.finish()
    }
}

#[cfg(test)]
mod tests;
