//! Bounds the attribute comparisons of a parse before the parser tokenizes
//! the input.
//!
//! html5ever and xml5ever check every new attribute of a tag against all the
//! attributes the tag already has (a duplicate is dropped), so a tag with `n`
//! attributes costs `n(n-1)/2` name comparisons. No other budget sees this:
//! one start tag of a megabyte holds a single DOM node.
//!
//! [`AttributeLimit`] follows the tokenizer's tag, comment, and
//! character-data states over the input before handing it on, counts the
//! attributes each tag starts, and stops the parse with
//! [`LimitKind::AttributePairs`] once the pairs of attributes that share a
//! tag, summed over the document, pass [`MAX_ATTRIBUTE_PAIRS`]. The
//! tokenizers keep their state private, so the scan repeats their state
//! machines: for XML it follows xml5ever, also both ways where xml5ever's
//! reading of `\r` in a value depends on how it buffers the input. For HTML the tree builder
//! also decides some tokenizer states, depending on where an element sits:
//! it switches to raw text after elements such as `script` or `style`, and
//! reads `<![CDATA[` as a CDATA section only in foreign content. The scan
//! follows every state the tokenizer may be in and takes the largest count,
//! so it never counts fewer attributes than the tokenizer sees. Where the
//! tree builder's sink reports its progress, the scan hands the input on in
//! small pieces and drops, after each, the states the tree builder ruled
//! out, before it checks the limit; otherwise text such as a script's may
//! count as tags.

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use html5ever::QualName;
use html5ever::tendril::fmt::UTF8;
use html5ever::tendril::{StrTendril, TendrilSink};
use raikiri_traits::{LimitKind, ParseError};

use crate::open_elements::HeldElements;

/// Most pairs of attributes that share a tag, summed over a document.
/// Comparing them all takes the parser about half a second; a document
/// reaches it with one tag of about 46,000 attributes, or with a million
/// tags of 46 each.
pub(crate) const MAX_ATTRIBUTE_PAIRS: u64 = 1 << 30;

/// Bytes handed on at a time while the tree builder's progress prunes the
/// scan. A state the tree builder rules out gains fewer attributes than
/// this before it is dropped.
const PIECE_BYTES: usize = 1024;

/// What the HTML tree builder's sink reports after the parser took input:
/// whether an element whose start tag switched the tokenizer to text (see
/// [`switches_tokenizer_to_text`]) is still open, and how many comments
/// were created.
pub(crate) type TokenizerProgress<P> = fn(&P) -> (bool, u64);

/// The markup language whose tokenizer the scan follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Dialect {
    Html,
    Xml,
}

/// Whether the HTML tree builder switches the tokenizer to text after the
/// start tag of an element named `name` that it creates, with scripting
/// enabled, as html5ever's default options have it.
pub(crate) fn switches_tokenizer_to_text(name: &QualName) -> bool {
    name.ns == html5ever::ns!(html) && RawKind::of(name.local.as_bytes()).is_some()
}

/// A parser front end that stops passing input on once the attribute pairs
/// pass [`MAX_ATTRIBUTE_PAIRS`].
///
/// The input piece that holds the attribute over the limit and everything
/// after it are dropped, so the document the parser finishes is incomplete:
/// callers check [`Self::signal`] and report the limit instead of using it.
pub(crate) struct AttributeLimit<P> {
    parser: P,
    scan: Scan,
    progress: Option<TokenizerProgress<P>>,
    piece_bytes: usize,
    /// The comments created when the scan last met `<![CDATA[`.
    cdata_comments: Option<u64>,
    /// The first count over the limit, shared with the caller.
    exceeded: Rc<Cell<Option<u64>>>,
}

impl<P> AttributeLimit<P> {
    pub(crate) fn new(parser: P, dialect: Dialect) -> Self {
        Self {
            parser,
            scan: Scan::new(dialect),
            progress: None,
            piece_bytes: PIECE_BYTES,
            cdata_comments: None,
            exceeded: Rc::new(Cell::new(None)),
        }
    }

    /// Prunes the HTML scan by the tree builder's `progress`, which must
    /// describe a document parse with scripting enabled.
    pub(crate) fn following(mut self, progress: TokenizerProgress<P>) -> Self {
        self.progress = Some(progress);
        // A state over the limit may be one the tree builder rules out at
        // the end of the piece.
        self.scan.stop_at_limit = false;
        self
    }

    /// An HTML fragment parser for the context element `context_local_name`,
    /// pruned by the tree builder's `progress`. The tokenizer starts in the
    /// context element's text state, if it has one, where no end tag leaves
    /// it; the scan then also follows data, and the tree builder cannot
    /// prune it, as its sink holds the context element open throughout.
    pub(crate) fn fragment(
        parser: P,
        context_local_name: &str,
        progress: TokenizerProgress<P>,
    ) -> Self {
        let mut limit = Self::new(parser, Dialect::Html);
        match RawKind::of(context_local_name.as_bytes()) {
            Some(kind) => limit.scan.branches.push(Branch::raw(kind)),
            None => limit = limit.following(progress),
        }
        limit
    }

    /// The parser behind the limit.
    pub(crate) fn parser(&self) -> &P {
        &self.parser
    }

    /// The first attribute pair count over the limit, once one was seen.
    pub(crate) fn signal(&self) -> Rc<Cell<Option<u64>>> {
        Rc::clone(&self.exceeded)
    }

    /// The limit and the count over it, once the limit was exceeded.
    pub(crate) fn limit_error(&self) -> Option<(u64, u64)> {
        self.exceeded
            .get()
            .map(|actual| (MAX_ATTRIBUTE_PAIRS, actual))
    }
}

/// The error for a parse over [`MAX_ATTRIBUTE_PAIRS`], once `signal`
/// reports one.
pub(crate) fn attribute_limit_error(signal: &Cell<Option<u64>>) -> Option<ParseError> {
    signal.get().map(|actual| ParseError::LimitExceeded {
        kind: LimitKind::AttributePairs,
        limit: MAX_ATTRIBUTE_PAIRS,
        actual,
    })
}

impl<P: TendrilSink<UTF8>> AttributeLimit<P> {
    /// Scans all of `text` before the parser takes any of it.
    fn process_whole(&mut self, text: StrTendril) {
        let mut start = 0;
        while start < text.len() {
            let fed = self.scan.feed(&text.as_bytes()[start..]);
            if let Some(Stop::Exceeded(actual)) = fed.stop {
                self.exceeded.set(Some(actual));
                return;
            }
            self.scan.settle(fed.stop, None);
            start += fed.consumed;
        }
        self.parser.process(text);
    }

    /// Hands `text` on in pieces, and prunes the scan by the tree builder's
    /// progress after each.
    fn process_in_pieces(&mut self, text: StrTendril, progress: TokenizerProgress<P>) {
        let mut start = 0;
        while start < text.len() {
            let mut end = text.len().min(start + self.piece_bytes);
            while !text.is_char_boundary(end) {
                end += 1;
            }
            let fed = self.scan.feed(&text.as_bytes()[start..end]);
            let piece = text.subtendril(tendril_index(start), tendril_index(fed.consumed));
            self.parser.process(piece);
            start += fed.consumed;
            let (in_text, comments) = progress(&self.parser);
            self.scan.keep_text(in_text);
            // A CDATA section creates no comment where a bogus comment
            // would, by its first `>`.
            let cdata = match fed.stop {
                Some(Stop::CdataOpened) => {
                    self.cdata_comments = Some(comments);
                    None
                }
                Some(Stop::CdataClosed) => {
                    self.cdata_comments.take().map(|before| comments == before)
                }
                _ => None,
            };
            self.scan.settle(fed.stop, cdata);
            let pairs = self.scan.most_pairs();
            if pairs > MAX_ATTRIBUTE_PAIRS {
                self.exceeded.set(Some(pairs));
                return;
            }
        }
    }
}

/// `index` as a tendril offset: tendrils hold at most `u32::MAX` bytes.
fn tendril_index(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

impl<P: TendrilSink<UTF8>> TendrilSink<UTF8> for AttributeLimit<P> {
    type Output = P::Output;

    fn process(&mut self, text: StrTendril) {
        if self.exceeded.get().is_some() {
            return;
        }
        match self.progress {
            Some(progress) => self.process_in_pieces(text, progress),
            None => self.process_whole(text),
        }
    }

    fn error(&mut self, desc: Cow<'static, str>) {
        self.parser.error(desc);
    }

    fn finish(self) -> Self::Output {
        self.parser.finish()
    }
}

impl<P: HeldElements> HeldElements for AttributeLimit<P> {
    fn held_elements(&self) -> usize {
        self.parser.held_elements()
    }
}

/// Why a scan stopped before the end of its input.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stop {
    /// A state's attribute pairs passed the limit, at this count.
    Exceeded(u64),
    /// An HTML `<![CDATA[` was read, which is a CDATA section or a bogus
    /// comment.
    CdataOpened,
    /// The bogus comment that `<![CDATA[` may open ended.
    CdataClosed,
}

/// How far a scan got.
struct Fed {
    consumed: usize,
    stop: Option<Stop>,
}

/// The states the tokenizer may be in, each with the attributes its current
/// tag has started.
struct Scan {
    dialect: Dialect,
    branches: Vec<Branch>,
    next: Vec<Branch>,
    /// Whether [`Scan::feed`] stops once a state passes the limit.
    stop_at_limit: bool,
}

impl Scan {
    fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            branches: vec![Branch::new(State::Data)],
            next: Vec::new(),
            stop_at_limit: true,
        }
    }

    /// The most attribute pairs any state has.
    fn most_pairs(&self) -> u64 {
        self.branches
            .iter()
            .map(|branch| branch.pairs)
            .max()
            .unwrap_or(0)
    }

    /// Moves every state on over `bytes`, up to the first byte after which
    /// the scan has to stop.
    fn feed(&mut self, bytes: &[u8]) -> Fed {
        let mut index = 0;
        while index < bytes.len() {
            index += self.unchanged_run(&bytes[index..]);
            let Some(&byte) = bytes.get(index) else {
                break;
            };
            index += 1;
            self.next.clear();
            for index in 0..self.branches.len() {
                let branch = self.branches[index];
                match self.dialect {
                    Dialect::Html => branch.step_html(byte, &mut self.next),
                    Dialect::Xml => branch.step_xml(byte, &mut self.next),
                }
            }
            std::mem::swap(&mut self.branches, &mut self.next);
            let mut pairs = 0;
            let mut stop = None;
            for branch in &self.branches {
                pairs = pairs.max(branch.pairs);
                if branch.mark {
                    stop = Some(if branch.state == State::Cdata {
                        Stop::CdataOpened
                    } else {
                        Stop::CdataClosed
                    });
                }
            }
            if self.stop_at_limit && pairs > MAX_ATTRIBUTE_PAIRS {
                stop = Some(Stop::Exceeded(pairs));
            }
            if stop.is_some() {
                return Fed {
                    consumed: index,
                    stop,
                };
            }
        }
        Fed {
            consumed: index,
            stop: None,
        }
    }

    /// Keeps the states that match the tree builder: in an element's text,
    /// or in the end tag that may close it, or out of it.
    fn keep_text(&mut self, in_text: bool) {
        self.keep(|branch| {
            let raw = matches!(branch.state, State::Raw { .. } | State::Script(_));
            if in_text {
                raw || branch.raw_exit
            } else {
                !raw
            }
        });
    }

    /// Clears the marks of a stop, after dropping the side of a
    /// `<![CDATA[` the tree builder ruled out: `cdata` tells whether it
    /// opened a CDATA section.
    fn settle(&mut self, stop: Option<Stop>, cdata: Option<bool>) {
        match cdata {
            Some(true) => self.keep(|branch| !branch.mark),
            Some(false) => self.keep(|branch| !branch.state.in_cdata()),
            None => {}
        }
        let closed = stop == Some(Stop::CdataClosed);
        for branch in &mut self.branches {
            branch.mark = false;
            branch.cdata_bogus &= !closed;
        }
    }

    /// Keeps the states for which `keep` holds, unless none does: the scan
    /// never drops every state.
    fn keep(&mut self, keep: impl Fn(&Branch) -> bool) {
        if self.branches.iter().any(&keep) {
            self.branches.retain(keep);
        }
    }

    /// How many bytes at the start of `bytes` leave every state as it is:
    /// in text, comments, and quoted values only one byte can move the
    /// tokenizer on.
    fn unchanged_run(&self, bytes: &[u8]) -> usize {
        // Every byte that can move a state on is ASCII.
        let mut wanted = 0u128;
        for branch in &self.branches {
            let Some(bytes) = branch.state.next_change() else {
                return 0;
            };
            wanted |= bytes;
        }
        bytes
            .iter()
            .position(|&byte| byte < 128 && wanted >> byte & 1 == 1)
            .unwrap_or(bytes.len())
    }
}

impl State {
    /// The bytes that move the tokenizer out of this state, as a set of
    /// ASCII bytes, for the states that most bytes leave as they are.
    fn next_change(self) -> Option<u128> {
        let byte = |byte: u8| Some(1 << byte);
        match self {
            State::Data | State::Raw { at: 0, .. } | State::Script(ScriptState::Data) => byte(b'<'),
            State::Script(ScriptState::Escaped | ScriptState::DoubleEscaped) => {
                Some(1 << b'<' | 1 << b'-')
            }
            State::ValueQuoted(quote) => byte(quote),
            State::Comment => byte(b'-'),
            State::BogusComment => byte(b'>'),
            State::Cdata => byte(b']'),
            State::PiData => byte(b'?'),
            _ => None,
        }
    }

    fn in_cdata(self) -> bool {
        matches!(self, State::Cdata | State::CdataBracket | State::CdataEnd)
    }
}

/// An element whose start tag may switch the HTML tokenizer out of the data
/// state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RawKind {
    Title,
    Textarea,
    Style,
    Xmp,
    Iframe,
    Noembed,
    Noframes,
    Noscript,
    Script,
    /// Never ends: the rest of the input is text.
    Plaintext,
}

impl RawKind {
    const ALL: [RawKind; 10] = [
        RawKind::Title,
        RawKind::Textarea,
        RawKind::Style,
        RawKind::Xmp,
        RawKind::Iframe,
        RawKind::Noembed,
        RawKind::Noframes,
        RawKind::Noscript,
        RawKind::Script,
        RawKind::Plaintext,
    ];

    fn name(self) -> &'static [u8] {
        match self {
            RawKind::Title => b"title",
            RawKind::Textarea => b"textarea",
            RawKind::Style => b"style",
            RawKind::Xmp => b"xmp",
            RawKind::Iframe => b"iframe",
            RawKind::Noembed => b"noembed",
            RawKind::Noframes => b"noframes",
            RawKind::Noscript => b"noscript",
            RawKind::Script => b"script",
            RawKind::Plaintext => b"plaintext",
        }
    }

    /// The tokenizer state at the start of the element's text.
    fn text(self) -> State {
        match self {
            RawKind::Script => State::Script(ScriptState::Data),
            kind => State::Raw { kind, at: 0 },
        }
    }

    /// The kind named by the lowercase tag name `name`.
    fn of(name: &[u8]) -> Option<RawKind> {
        RawKind::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// The longest tag name the scan keeps; a longer name names no [`RawKind`].
const NAME_BYTES: usize = 9;

/// One state the tokenizer may be in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Branch {
    state: State,
    /// Attributes the current tag has started.
    attributes: u64,
    /// Pairs of attributes that share a tag, over every tag so far.
    pairs: u64,
    /// The lowercase name of the current start tag, while it may name a
    /// [`RawKind`]; `len` past [`NAME_BYTES`] once it cannot.
    name: [u8; NAME_BYTES],
    len: u8,
    /// Whether the current tag is an end tag.
    end_tag: bool,
    /// Whether the current tag is an end tag that may close an element's
    /// text.
    raw_exit: bool,
    /// Whether this is the bogus comment that `<![CDATA[` may open.
    cdata_bogus: bool,
    /// Whether the last byte opened a CDATA section or closed the bogus
    /// comment of a `<![CDATA[`.
    mark: bool,
}

/// A tokenizer state. HTML and XML share the names where the states agree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Data,
    TagOpen,
    EndTagOpen,
    TagName,
    BeforeAttrName,
    AttrName,
    AfterAttrName,
    BeforeAttrValue,
    ValueQuoted(u8),
    ValueUnquoted,
    /// HTML only: after the closing quote of a value.
    AfterValueQuoted,
    /// After `/` in a tag.
    SelfClosing,
    /// XML only: after an end tag's name.
    EndTagNameAfter,
    /// After `<!`, with the bytes of `--` or `[CDATA[` matched so far.
    MarkupOpen {
        cdata: bool,
        matched: u8,
    },
    CommentStart,
    CommentStartDash,
    Comment,
    CommentEndDash,
    CommentEnd,
    CommentEndBang,
    /// A bogus comment or a DOCTYPE: both end at the next `>`.
    BogusComment,
    Cdata,
    CdataBracket,
    CdataEnd,
    /// XML processing instruction states.
    Pi,
    PiTarget,
    PiTargetAfter,
    PiData,
    PiAfter,
    /// HTML text after the start tag of `kind`. `at` is 0 in text, 1 after
    /// `<`, and 2 plus the bytes of the end tag's name matched after `</`.
    Raw {
        kind: RawKind,
        at: u8,
    },
    /// HTML script text.
    Script(ScriptState),
}

/// The HTML tokenizer's script data states, in which `<!--` and a nested
/// `<script>` decide whether `</script>` ends the script.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ScriptState {
    Data,
    LessThan,
    EscapeStart,
    EscapeStartDash,
    Escaped,
    EscapedDash,
    EscapedDashDash,
    EscapedLessThan,
    /// After `</`, with the bytes of `script` matched so far (see
    /// [`match_script`]), in escaped text or not.
    EndTag {
        escaped: bool,
        matched: u8,
    },
    /// After `<` and a letter in escaped text, with `script` matched so far.
    DoubleEscapeStart(u8),
    DoubleEscaped,
    DoubleEscapedDash,
    DoubleEscapedDashDash,
    DoubleEscapedLessThan,
    /// After `</` in double-escaped text, with `script` matched so far.
    DoubleEscapeEnd(u8),
}

/// The letters of a tag name matched against `script`: `matched` bytes
/// matched so far, then `byte`. Past 6 the name is no longer `script`.
fn match_script(matched: u8, byte: u8) -> u8 {
    let fits = b"script"
        .get(usize::from(matched))
        .is_some_and(|&expected| expected == byte.to_ascii_lowercase());
    if fits { matched + 1 } else { 7 }
}

/// Whether `byte` ends a tag name in the HTML tokenizer.
fn ends_tag_name(byte: u8) -> bool {
    html_space(byte) || byte == b'/' || byte == b'>'
}

/// HTML tokenizer whitespace; the tokenizer turns `\r` into `\n` first.
fn html_space(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\x0C' | b'\r' | b' ')
}

/// XML tokenizer whitespace in tags.
fn xml_space(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\r' | b' ')
}

impl Branch {
    fn new(state: State) -> Self {
        Self {
            state,
            attributes: 0,
            pairs: 0,
            name: [0; NAME_BYTES],
            len: 0,
            end_tag: false,
            raw_exit: false,
            cdata_bogus: false,
            mark: false,
        }
    }

    /// A new state outside any tag, which keeps the attribute pairs so far.
    fn reset(self, state: State) -> Self {
        Self {
            pairs: self.pairs,
            ..Self::new(state)
        }
    }

    fn raw(kind: RawKind) -> Self {
        Self::new(kind.text())
    }

    fn to(self, state: State) -> Self {
        Self { state, ..self }
    }

    /// A new tag, start or end.
    fn tag(self, end_tag: bool) -> Self {
        Self {
            end_tag,
            ..self.reset(State::TagName)
        }
    }

    /// A new attribute of the current tag, which the parser compares with
    /// every attribute the tag already has.
    fn attribute(self) -> Self {
        Self {
            state: State::AttrName,
            attributes: self.attributes + 1,
            pairs: self.pairs.saturating_add(self.attributes),
            ..self
        }
    }

    fn push_name(&mut self, byte: u8) {
        if let Some(slot) = self.name.get_mut(usize::from(self.len)) {
            *slot = byte.to_ascii_lowercase();
        }
        self.len = self.len.saturating_add(1);
    }

    /// The HTML text kind the current start tag may switch to.
    fn raw_kind(&self) -> Option<RawKind> {
        if self.end_tag {
            return None;
        }
        self.name.get(..usize::from(self.len)).and_then(RawKind::of)
    }

    /// Ends the current HTML tag: the tokenizer goes back to data, or, after
    /// the start tag of a [`RawKind`], to its text when the tree builder
    /// switches to it.
    fn emit_html(self, next: &mut Vec<Branch>) {
        if let Some(kind) = self.raw_kind() {
            push(next, self.reset(kind.text()));
        }
        push(next, self.reset(State::Data));
    }

    fn step_html(self, byte: u8, next: &mut Vec<Branch>) {
        match self.state {
            State::Data => push(
                next,
                self.to(if byte == b'<' {
                    State::TagOpen
                } else {
                    State::Data
                }),
            ),
            State::TagOpen => match byte {
                b'!' => push(
                    next,
                    self.to(State::MarkupOpen {
                        cdata: false,
                        matched: 0,
                    }),
                ),
                b'/' => push(next, self.to(State::EndTagOpen)),
                b'?' => push(next, self.to(State::BogusComment)),
                _ if byte.is_ascii_alphabetic() => {
                    let mut tag = self.tag(false);
                    tag.push_name(byte);
                    push(next, tag);
                }
                _ => self.reset(State::Data).step_html(byte, next),
            },
            State::EndTagOpen => match byte {
                b'>' => push(next, self.reset(State::Data)),
                _ if byte.is_ascii_alphabetic() => push(next, self.tag(true)),
                _ => push(next, self.to(State::BogusComment)),
            },
            State::TagName => match byte {
                _ if html_space(byte) => push(next, self.to(State::BeforeAttrName)),
                b'/' => push(next, self.to(State::SelfClosing)),
                b'>' => self.emit_html(next),
                _ => {
                    let mut tag = self;
                    tag.push_name(byte);
                    push(next, tag);
                }
            },
            State::BeforeAttrName => match byte {
                _ if html_space(byte) => push(next, self),
                b'/' | b'>' => self.to(State::AfterAttrName).step_html(byte, next),
                _ => push(next, self.attribute()),
            },
            State::AttrName => match byte {
                _ if html_space(byte) => push(next, self.to(State::AfterAttrName)),
                b'/' | b'>' => self.to(State::AfterAttrName).step_html(byte, next),
                b'=' => push(next, self.to(State::BeforeAttrValue)),
                _ => push(next, self),
            },
            State::AfterAttrName => match byte {
                _ if html_space(byte) => push(next, self),
                b'/' => push(next, self.to(State::SelfClosing)),
                b'=' => push(next, self.to(State::BeforeAttrValue)),
                b'>' => self.emit_html(next),
                _ => push(next, self.attribute()),
            },
            State::BeforeAttrValue => match byte {
                _ if html_space(byte) => push(next, self),
                b'"' | b'\'' => push(next, self.to(State::ValueQuoted(byte))),
                b'>' => self.emit_html(next),
                _ => push(next, self.to(State::ValueUnquoted)),
            },
            State::ValueQuoted(quote) => push(
                next,
                if byte == quote {
                    self.to(State::AfterValueQuoted)
                } else {
                    self
                },
            ),
            State::ValueUnquoted => match byte {
                _ if html_space(byte) => push(next, self.to(State::BeforeAttrName)),
                b'>' => self.emit_html(next),
                _ => push(next, self),
            },
            State::AfterValueQuoted => match byte {
                _ if html_space(byte) => push(next, self.to(State::BeforeAttrName)),
                b'/' => push(next, self.to(State::SelfClosing)),
                b'>' => self.emit_html(next),
                _ => self.to(State::BeforeAttrName).step_html(byte, next),
            },
            State::SelfClosing => match byte {
                b'>' => self.emit_html(next),
                _ => self.to(State::BeforeAttrName).step_html(byte, next),
            },
            State::MarkupOpen { cdata, matched } => {
                self.markup_open(byte, cdata, matched, false, next);
            }
            State::Raw { kind, at } => self.step_raw(byte, kind, at, next),
            State::Script(script) => self.step_script(byte, script, next),
            // XML-only states never occur in an HTML scan.
            _ => self.step_shared(byte, next),
        }
    }

    /// After `<!`: `--` opens a comment and `[CDATA[` a CDATA section (HTML
    /// opens one only in foreign content, so the scan also follows the bogus
    /// comment it is elsewhere); anything else is a bogus comment or a
    /// DOCTYPE, which both end at the next `>`.
    fn markup_open(self, byte: u8, cdata: bool, matched: u8, xml: bool, next: &mut Vec<Branch>) {
        let target: &[u8] = match (matched, byte) {
            (0, b'-') => b"--",
            (0, b'[') => b"[CDATA[",
            _ if cdata => b"[CDATA[",
            _ => b"--",
        };
        let fits = target.get(usize::from(matched)).is_some_and(|&expected| {
            if xml {
                expected.eq_ignore_ascii_case(&byte)
            } else {
                expected == byte
            }
        });
        if !fits {
            self.to(State::BogusComment).step_shared(byte, next);
            return;
        }
        let matched = matched + 1;
        let cdata = target.len() == 7;
        if usize::from(matched) < target.len() {
            push(next, self.to(State::MarkupOpen { cdata, matched }));
        } else if cdata && xml {
            push(next, self.to(State::Cdata));
        } else if cdata {
            push(
                next,
                Branch {
                    mark: true,
                    ..self.to(State::Cdata)
                },
            );
            push(
                next,
                Branch {
                    cdata_bogus: true,
                    ..self.to(State::BogusComment)
                },
            );
        } else {
            push(next, self.to(State::CommentStart));
        }
    }

    /// HTML script text, which the tokenizer leaves at `</script` unless a
    /// `<script>` inside `<!--` double-escaped it.
    fn step_script(self, byte: u8, script: ScriptState, next: &mut Vec<Branch>) {
        use ScriptState as S;
        let reconsume = |script, next: &mut Vec<Branch>| {
            self.to(State::Script(script)).step_html(byte, next);
        };
        let script = match (script, byte) {
            (S::Data, b'<') => S::LessThan,
            (S::Data, _) => S::Data,
            (S::LessThan, b'/') => S::EndTag {
                escaped: false,
                matched: 0,
            },
            (S::LessThan, b'!') => S::EscapeStart,
            (S::EscapeStart, b'-') => S::EscapeStartDash,
            (S::EscapeStartDash | S::EscapedDash | S::EscapedDashDash, b'-') => S::EscapedDashDash,
            (S::LessThan | S::EscapeStart | S::EscapeStartDash, _) => {
                return reconsume(S::Data, next);
            }
            (S::Escaped, b'-') => S::EscapedDash,
            (S::Escaped | S::EscapedDash | S::EscapedDashDash, b'<') => S::EscapedLessThan,
            (S::EscapedDashDash, b'>') => S::Data,
            (S::EscapedLessThan, b'/') => S::EndTag {
                escaped: true,
                matched: 0,
            },
            (S::EscapedLessThan, _) if byte.is_ascii_alphabetic() => {
                return reconsume(S::DoubleEscapeStart(0), next);
            }
            (S::EscapedLessThan, _) => return reconsume(S::Escaped, next),
            (S::EndTag { escaped, matched }, _) if byte.is_ascii_alphabetic() => S::EndTag {
                escaped,
                matched: match_script(matched, byte),
            },
            (S::EndTag { matched: 6, .. }, _) if ends_tag_name(byte) => {
                return Branch {
                    raw_exit: true,
                    ..self.tag(true)
                }
                .step_html(byte, next);
            }
            (S::EndTag { escaped, .. }, _) => {
                return reconsume(if escaped { S::Escaped } else { S::Data }, next);
            }
            (S::DoubleEscapeStart(matched), _) if byte.is_ascii_alphabetic() => {
                S::DoubleEscapeStart(match_script(matched, byte))
            }
            (S::DoubleEscapeStart(6), _) if ends_tag_name(byte) => S::DoubleEscaped,
            (S::DoubleEscapeStart(_), _) if ends_tag_name(byte) => S::Escaped,
            (S::DoubleEscapeStart(_), _) => return reconsume(S::Escaped, next),
            (S::DoubleEscaped, b'-') => S::DoubleEscapedDash,
            (S::DoubleEscapedDash | S::DoubleEscapedDashDash, b'-') => S::DoubleEscapedDashDash,
            (S::DoubleEscaped | S::DoubleEscapedDash | S::DoubleEscapedDashDash, b'<') => {
                S::DoubleEscapedLessThan
            }
            (S::DoubleEscapedDashDash, b'>') => S::Data,
            (S::DoubleEscapedLessThan, b'/') => S::DoubleEscapeEnd(0),
            (S::DoubleEscapedLessThan, _) => return reconsume(S::DoubleEscaped, next),
            (S::DoubleEscapeEnd(matched), _) if byte.is_ascii_alphabetic() => {
                S::DoubleEscapeEnd(match_script(matched, byte))
            }
            (S::DoubleEscapeEnd(6), _) if ends_tag_name(byte) => S::Escaped,
            (S::DoubleEscapeEnd(_), _) if ends_tag_name(byte) => S::DoubleEscaped,
            (S::DoubleEscapeEnd(_), _) => return reconsume(S::DoubleEscaped, next),
            (S::Escaped | S::EscapedDash | S::EscapedDashDash, _) => S::Escaped,
            (S::DoubleEscaped | S::DoubleEscapedDash | S::DoubleEscapedDashDash, _) => {
                S::DoubleEscaped
            }
        };
        push(next, self.to(State::Script(script)));
    }

    /// HTML text after the start tag of `kind`, which only the matching end
    /// tag ends.
    fn step_raw(self, byte: u8, kind: RawKind, at: u8, next: &mut Vec<Branch>) {
        let name = kind.name();
        let raw = |at| self.to(State::Raw { kind, at });
        if kind == RawKind::Plaintext {
            push(next, self);
            return;
        }
        let matched = usize::from(at).saturating_sub(2);
        match at {
            0 => push(next, raw(u8::from(byte == b'<'))),
            1 if byte == b'/' => push(next, raw(2)),
            _ if at >= 2 && matched < name.len() && name[matched] == byte.to_ascii_lowercase() => {
                push(next, raw(at + 1));
            }
            _ if matched == name.len() && ends_tag_name(byte) => {
                Branch {
                    raw_exit: true,
                    ..self.tag(true)
                }
                .step_html(byte, next);
            }
            _ => push(next, raw(u8::from(byte == b'<'))),
        }
    }

    fn step_xml(self, byte: u8, next: &mut Vec<Branch>) {
        match self.state {
            State::Data => push(
                next,
                self.to(if byte == b'<' {
                    State::TagOpen
                } else {
                    State::Data
                }),
            ),
            State::TagOpen => match byte {
                b'!' => push(
                    next,
                    self.to(State::MarkupOpen {
                        cdata: false,
                        matched: 0,
                    }),
                ),
                b'/' => push(next, self.to(State::EndTagOpen)),
                b'?' => push(next, self.to(State::Pi)),
                b':' | b'<' | b'>' => self.reset(State::Data).step_xml(byte, next),
                _ if xml_space(byte) => push(next, self.reset(State::Data)),
                _ => push(next, self.tag(false)),
            },
            State::EndTagOpen => match byte {
                b'>' => push(next, self.reset(State::Data)),
                b':' | b'<' => self.reset(State::Data).step_xml(byte, next),
                _ if xml_space(byte) => push(next, self.reset(State::Data)),
                _ => push(next, self.tag(true)),
            },
            State::TagName if self.end_tag => match byte {
                b'/' => push(next, self.to(State::EndTagNameAfter)),
                b'>' => push(next, self.reset(State::Data)),
                _ if xml_space(byte) => push(next, self.to(State::EndTagNameAfter)),
                _ => push(next, self),
            },
            State::EndTagNameAfter => {
                push(
                    next,
                    if byte == b'>' {
                        self.reset(State::Data)
                    } else {
                        self
                    },
                );
            }
            State::TagName => match byte {
                b'>' => push(next, self.reset(State::Data)),
                b'/' => push(next, self.to(State::SelfClosing)),
                _ if xml_space(byte) => push(next, self.to(State::BeforeAttrName)),
                _ => push(next, self),
            },
            State::SelfClosing => match byte {
                b'>' => push(next, self.reset(State::Data)),
                _ => self.to(State::BeforeAttrValue).step_xml(byte, next),
            },
            State::BeforeAttrName => match byte {
                b'>' => push(next, self.reset(State::Data)),
                b'/' => push(next, self.to(State::SelfClosing)),
                b':' => push(next, self),
                _ if xml_space(byte) => push(next, self),
                _ => push(next, self.attribute()),
            },
            State::AttrName => match byte {
                b'=' => push(next, self.to(State::BeforeAttrValue)),
                b'>' => push(next, self.reset(State::Data)),
                b'/' => push(next, self.to(State::SelfClosing)),
                _ if xml_space(byte) => push(next, self.to(State::AfterAttrName)),
                _ => push(next, self),
            },
            State::AfterAttrName => match byte {
                b'=' => push(next, self.to(State::BeforeAttrValue)),
                b'>' => push(next, self.reset(State::Data)),
                b'/' => push(next, self.to(State::SelfClosing)),
                _ if xml_space(byte) => push(next, self),
                _ => push(next, self.attribute()),
            },
            State::BeforeAttrValue => match byte {
                b'"' | b'\'' => push(next, self.to(State::ValueQuoted(byte))),
                b'>' => push(next, self.reset(State::Data)),
                _ if xml_space(byte) => push(next, self),
                _ => push(next, self.to(State::ValueUnquoted)),
            },
            State::ValueQuoted(quote) => push(
                next,
                if byte == quote {
                    self.to(State::BeforeAttrName)
                } else {
                    self
                },
            ),
            State::ValueUnquoted => match byte {
                b'>' => push(next, self.reset(State::Data)),
                // xml5ever reads `\r` here as a value byte, unless it just
                // reread a byte or turned a `\r` into a line feed: then it
                // ends the value as whitespace.
                b'\r' => {
                    push(next, self.to(State::BeforeAttrName));
                    push(next, self);
                }
                _ if xml_space(byte) => push(next, self.to(State::BeforeAttrName)),
                _ => push(next, self),
            },
            State::MarkupOpen { cdata, matched } => {
                if matched == 0 && byte.eq_ignore_ascii_case(&b'd') {
                    // A DOCTYPE, like anything else after `<!`, ends at `>`.
                    push(next, self.to(State::BogusComment));
                } else {
                    self.markup_open(byte, cdata, matched, true, next);
                }
            }
            State::Pi => match byte {
                _ if xml_space(byte) => push(next, self.to(State::BogusComment)),
                _ => push(next, self.to(State::PiTarget)),
            },
            State::PiTarget => match byte {
                b'?' => push(next, self.to(State::PiAfter)),
                _ if xml_space(byte) => push(next, self.to(State::PiTargetAfter)),
                _ => push(next, self),
            },
            State::PiTargetAfter => match byte {
                _ if xml_space(byte) => push(next, self),
                _ => self.to(State::PiData).step_xml(byte, next),
            },
            State::PiData => {
                push(
                    next,
                    if byte == b'?' {
                        self.to(State::PiAfter)
                    } else {
                        self
                    },
                );
            }
            State::PiAfter => match byte {
                b'>' => push(next, self.reset(State::Data)),
                b'?' => push(next, self),
                _ => push(next, self.to(State::PiData)),
            },
            _ => self.step_shared(byte, next),
        }
    }

    /// Comment, bogus comment, and CDATA states, which HTML and XML share.
    fn step_shared(self, byte: u8, next: &mut Vec<Branch>) {
        let state = match (self.state, byte) {
            (State::CommentStart | State::CommentStartDash | State::CommentEnd, b'>')
            | (State::CommentEndBang | State::BogusComment | State::CdataEnd, b'>') => State::Data,
            (State::CommentStart, b'-') => State::CommentStartDash,
            (State::CommentStartDash | State::CommentEndDash, b'-') => State::CommentEnd,
            (State::Comment | State::CommentEndBang, b'-') => State::CommentEndDash,
            (State::CommentEnd, b'!') => State::CommentEndBang,
            (State::CommentEnd, b'-') => State::CommentEnd,
            (State::BogusComment, _) => State::BogusComment,
            (State::Cdata, b']') => State::CdataBracket,
            (State::CdataBracket | State::CdataEnd, b']') => State::CdataEnd,
            (State::Cdata | State::CdataBracket | State::CdataEnd, _) => State::Cdata,
            // Every other byte of a comment is comment text.
            _ => State::Comment,
        };
        let mut branch = self.reset(state);
        if self.cdata_bogus {
            if state == State::Data {
                branch.mark = true;
            } else {
                branch.cdata_bogus = true;
            }
        }
        push(next, branch);
    }
}

/// Adds `branch` to `next`, or raises the counts of the same state already
/// there: the larger counts are the ones the limit must see.
fn push(next: &mut Vec<Branch>, branch: Branch) {
    let uncounted = |branch: &Branch| Branch {
        attributes: 0,
        pairs: 0,
        ..*branch
    };
    match next
        .iter_mut()
        .find(|other| uncounted(other) == uncounted(&branch))
    {
        Some(other) => {
            other.attributes = other.attributes.max(branch.attributes);
            other.pairs = other.pairs.max(branch.pairs);
        }
        None => next.push(branch),
    }
}

#[cfg(test)]
mod tests;
