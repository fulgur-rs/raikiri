use std::cell::Cell;

use raikiri_traits::{LimitKind, ParseError};

use super::*;
use crate::{ParseOptions, parse, parse_fragment, parse_with_sink, xhtml::parse_xhtml};

/// The most attributes any state of a scan over `input` saw in one tag.
fn most_attributes(dialect: Dialect, input: &str) -> u64 {
    let mut scan = Scan::new(dialect);
    let mut most = 0;
    for &byte in input.as_bytes() {
        let fed = scan.feed(&[byte]);
        assert!(!matches!(fed.stop, Some(Stop::Exceeded(_))));
        scan.settle(fed.stop, None);
        most = scan
            .branches
            .iter()
            .map(|b| b.attributes)
            .max()
            .unwrap_or(0)
            .max(most);
    }
    most
}

/// The fewest attributes on one tag whose pairs pass the limit.
const OVER: usize = 46_342;

/// ` a a a ...`: `count` attributes. The parser drops duplicates cheaply,
/// but the scan cannot tell them apart and counts them all.
fn attributes(count: usize) -> String {
    " a".repeat(count)
}

fn attribute_error(result: Result<crate::UncascadedDocument, ParseError>) -> u64 {
    match result {
        Err(ParseError::LimitExceeded {
            kind: LimitKind::AttributePairs,
            limit: MAX_ATTRIBUTE_PAIRS,
            actual,
        }) => actual,
        other => panic!("expected the attribute limit, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn html_counts_the_attributes_of_each_tag() {
    let html = |text: &str| most_attributes(Dialect::Html, text);
    assert_eq!(html("<div a b=1 c='>' d=\"x\"e/f>text"), 6);
    assert_eq!(html("<div =a>"), 1);
    assert_eq!(html("<p a a a a>"), 4, "duplicates are checked too");
    assert_eq!(html("</p a b>"), 2, "end tags take attributes");
    assert_eq!(html("<p a\tb\nc\x0Cd\re/ >"), 5);
    assert_eq!(html("<p a = 'x' b= y>"), 2);
    assert_eq!(html("<p a=><p b c>"), 2);
    assert_eq!(html("<p\na/b>"), 2);
    // `<` not followed by a letter opens no tag.
    assert_eq!(html("a < b c d <1 e f </ g h> <? i j> <! k l>"), 0);
    assert_eq!(html("</>a b"), 0);
}

#[test]
fn html_comments_and_markup_declarations_hold_no_attributes() {
    let html = |text: &str| most_attributes(Dialect::Html, text);
    for text in [
        "<!-- <p a b c> -->",
        "<!---- <p a b> --!-- <p c> --->",
        "<!-- <!-- <p a b> - -- -x --!x -->",
        "<!DOCTYPE html PUBLIC \"<p a b>",
        "<!-x <p a b>",
    ] {
        assert_eq!(html(text), 0, "{text}");
    }
    // Each ends where the tokenizer ends it, and a tag follows.
    for text in [
        "<!--><p a>",
        "<!---><p a>",
        "<!-- x --><p a>",
        "<!-- x --!><p a>",
        "<!doctype html><p a>",
        "<?xml a b c?><p a>",
        "</ a b><p a>",
    ] {
        assert_eq!(html(text), 1, "{text}");
    }
    // CDATA ends at `]]>` in foreign content and at `>` elsewhere, so a tag
    // after either is counted.
    assert_eq!(html("<![CDATA[ x > <p a b> ]] ]]]><p c>"), 2);
}

#[test]
fn html_text_elements_are_followed_both_ways() {
    let html = |text: &str| most_attributes(Dialect::Html, text);
    // The tree builder switches to text after these start tags in HTML
    // content, but not in foreign content or where it ignores the tag, so
    // the tag inside is counted.
    assert_eq!(html("<svg><style><p a b c>"), 3);
    assert_eq!(html("<select><xmp><p a b c>"), 3);
    // After the text's end tag, the end tag's own attributes count.
    assert_eq!(html("<title>x</title a b><p c>"), 2);
    assert_eq!(html("<textarea>x</TEXTAREA/a b>"), 2);
    // A script may not end at its first end tag, and its text may hold a
    // quote or a comment opener that hides the real end tag from the data
    // state; the script's text state still finds it.
    assert_eq!(html("<script>'</script><p a b c>"), 3);
    assert_eq!(html("<style><!--</style><p a b c>"), 3);
    assert_eq!(html("<script><!--<script></script>'</script><p a b c>"), 3);
    // Near misses of the end tag stay text; the data state reads the same
    // text as one end tag `</xm` with three attributes before `a`.
    assert_eq!(html("<xmp></xm</xmpx</<x</xmp\ta>"), 4);
    assert_eq!(html("<plaintext></plaintext><p a b>"), 2);
    // Script text follows the tokenizer's escape states: `</script` ends it
    // unless a `<script>` inside `<!--` double-escaped it.
    assert_eq!(html("<script><!--<script></script a b>--></script c>"), 1);
    assert_eq!(html("<script><!-- x --></script a b>"), 2);
    assert_eq!(html("<script><!--<scripts></script a b>"), 2);
    assert_eq!(html("<script><!--<script>--></script a>"), 1);
    assert_eq!(html("<script><!--<script></scripts></script a>"), 0);
    assert_eq!(html("<script><!-<!--<x--></scriptx</script/a>"), 2);
    assert_eq!(html("<toolongname a><scripts b>"), 1);
}

#[test]
fn steps_the_fast_path_skips_keep_their_state() {
    // Only one byte moves these states on, so a scan in them alone skips
    // the others; a step over another byte, beside a state that has to
    // look at every byte, keeps them.
    let step = |branch: Branch, dialect| {
        let mut next = Vec::new();
        match dialect {
            Dialect::Html => branch.step_html(b'x', &mut next),
            Dialect::Xml => branch.step_xml(b'x', &mut next),
        }
        next
    };
    let quoted = Branch::new(State::ValueQuoted(b'"'));
    for dialect in [Dialect::Html, Dialect::Xml] {
        assert_eq!(step(quoted, dialect), [quoted]);
    }
    let bogus = Branch {
        cdata_bogus: true,
        ..Branch::new(State::BogusComment)
    };
    assert_eq!(step(bogus, Dialect::Html), [bogus]);
}

/// A parser that keeps the text it was given.
struct Collected(String);

impl TendrilSink<UTF8> for Collected {
    type Output = String;

    fn process(&mut self, text: StrTendril) {
        self.0.push_str(&text);
    }

    fn error(&mut self, _desc: Cow<'static, str>) {}

    fn finish(self) -> String {
        self.0
    }
}

#[test]
fn input_after_the_limit_is_dropped() {
    let mut limit = AttributeLimit::new(Collected(String::new()), Dialect::Html);
    limit.process(StrTendril::from("<p>"));
    limit.process(StrTendril::from(format!("<p{}>", attributes(OVER))));
    limit.process(StrTendril::from("more"));
    assert!(limit.signal().get().is_some());
    assert_eq!(limit.finish(), "<p>");
}

#[test]
fn xml_counts_attributes_as_xml5ever_does() {
    let xml = |text: &str| most_attributes(Dialect::Xml, text);
    assert_eq!(xml("<a b ><a c d />"), 2);
    assert_eq!(xml("<a b=><a c d>"), 2);
    assert_eq!(xml("<a b='1' c=\"2\"d=3 e f/>"), 5);
    // A `:` before a name is skipped, and after `/` the tokenizer reads a
    // value.
    assert_eq!(xml("<a :b/c>"), 1);
    assert_eq!(xml("<a b= x c =y>"), 2);
    assert_eq!(xml("<a\r\nb\tc>"), 2);
    // End tags take no attributes in XML.
    assert_eq!(xml("</a b c>"), 0);
    assert_eq!(xml("</a/b c>"), 0);
    for text in [
        "< a b>",
        "<:a b>",
        "</ a b>",
        "</:a b>",
        "<!-- <a b c> -->",
        "<![cdata[ <a b c> ]]>",
        "<!DOCTYPE a [<a b c>",
        "<!x <a b c>",
        "<?pi <a b c>?>",
        "<? <a b c>",
        "<?pi?<a b>??>",
    ] {
        assert_eq!(xml(text), 0, "{text}");
    }
    for text in [
        "<<a b>",
        "<>a b<a c>",
        "</<a b>",
        "</>a<a b>",
        "<a/><a b>",
        "<a b/><a c>",
        "<a b=x/><a c>",
        "<?pi x?><a b>",
        "<?pi?><a b>",
        "<?pi  x??><a b>",
        "<!DOCTYPE a><a b>",
    ] {
        assert_eq!(xml(text), 1, "{text}");
    }
}

#[test]
fn a_tag_over_the_limit_stops_the_parse() {
    let at_limit = format!("<!doctype html><div{} last=x>x</div>", attributes(OVER - 2));
    let document = parse(at_limit.as_bytes(), &ParseOptions::new()).expect("parses");
    assert!(document.dom.preorder(document.dom.root_index()).any(|id| {
        let node = document.dom.get_node(id);
        node.and_then(|node| node.attribute("last")) == Some("x")
    }));
    let pairs = |count: u64| count * (count - 1) / 2;
    let over = format!("<!doctype html><div{}>x</div>", attributes(OVER));
    // A parse pruned by its sink checks the limit after each piece.
    assert!(attribute_error(parse(over.as_bytes(), &ParseOptions::new())) > MAX_ATTRIBUTE_PAIRS);
    let sink = crate::RaikiriTreeSink::new(None);
    assert_eq!(
        attribute_error(parse_with_sink(over.as_bytes(), sink, &ParseOptions::new())),
        pairs(OVER as u64)
    );
    attribute_error(parse_fragment(
        over.as_bytes(),
        &ParseOptions::new(),
        "body",
        "http://www.w3.org/1999/xhtml",
        true,
    ));
    // A fragment in a text element also counts tags, in case its context is
    // foreign.
    let in_text = format!("<p{}>", attributes(OVER));
    attribute_error(parse_fragment(
        in_text.as_bytes(),
        &ParseOptions::new(),
        "textarea",
        "http://www.w3.org/1999/xhtml",
        true,
    ));
    // The pairs of every tag add up.
    let tags = format!("<p{}>", attributes(1_500)).repeat(1_000);
    let sink = crate::RaikiriTreeSink::new(None);
    assert_eq!(
        attribute_error(parse_with_sink(tags.as_bytes(), sink, &ParseOptions::new())),
        pairs(1_500) * 955 + pairs(409)
    );
    attribute_error(parse(tags.as_bytes(), &ParseOptions::new()));
}

#[test]
fn the_tree_builder_rules_out_text_read_as_tags() {
    // In a script, `<n` and the slashes after it read as a tag with one
    // attribute per slash in the data state, which the tokenizer is not in.
    let slashes = "a/".repeat(OVER);
    let script = format!("<!doctype html><script>if (i<n) {slashes};</script><p id=ok>");
    let document = parse(script.as_bytes(), &ParseOptions::new()).expect("parses");
    assert!(document.dom.preorder(document.dom.root_index()).any(|id| {
        document
            .dom
            .get_node(id)
            .and_then(|node| node.attribute("id"))
            == Some("ok")
    }));
    let in_body = parse_fragment(
        script.as_bytes(),
        &ParseOptions::new(),
        "body",
        "http://www.w3.org/1999/xhtml",
        true,
    );
    assert!(in_body.is_ok(), "a fragment is pruned too");
    // A consumer sink reports no progress, so the text counts there.
    let sink = crate::RaikiriTreeSink::new(None);
    attribute_error(parse_with_sink(
        script.as_bytes(),
        sink,
        &ParseOptions::new(),
    ));
    // A style in foreign content is no text element: its tag counts.
    let svg_style = format!("<svg><style><p {slashes}>");
    attribute_error(parse(svg_style.as_bytes(), &ParseOptions::new()));
    // In foreign content, a CDATA section holds text up to `]]>`.
    // Elsewhere the bogus comment ends at the first `>`, so the next tag counts.
    let cdata = |context: &str| format!("<{context}><![CDATA[ x > <p {slashes}]]><p id=ok>");
    let document = parse(cdata("svg").as_bytes(), &ParseOptions::new()).expect("parses");
    assert!(document.dom.preorder(document.dom.root_index()).any(|id| {
        document
            .dom
            .get_node(id)
            .and_then(|node| node.attribute("id"))
            == Some("ok")
    }));
    attribute_error(parse(cdata("div").as_bytes(), &ParseOptions::new()));
    // In a script double-escaped by `<!--<script>`, `</script` stays in
    // the script; after `-->` it ends the script again.
    let escaped = |end: &str| {
        format!(
            "<script><!--<script></script {}>{end}</script><p id=ok>",
            attributes(OVER)
        )
    };
    let document = parse(escaped("-->").as_bytes(), &ParseOptions::new()).expect("parses");
    assert!(document.dom.preorder(document.dom.root_index()).any(|id| {
        document
            .dom
            .get_node(id)
            .and_then(|node| node.attribute("id"))
            == Some("ok")
    }));
    let single = format!("<script><!--</script {}>", attributes(OVER));
    attribute_error(parse(single.as_bytes(), &ParseOptions::new()));
}

#[test]
fn an_xhtml_tag_over_the_limit_stops_the_parse() {
    let xhtml = |count| {
        format!(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body{}/></html>",
            attributes(count)
        )
    };
    parse_xhtml(xhtml(OVER - 1).as_bytes(), &ParseOptions::new()).expect("parses");
    attribute_error(parse_xhtml(xhtml(OVER).as_bytes(), &ParseOptions::new()));
}

/// A token sink that records the most attributes one tag token had before
/// handing the token on.
struct CountingSink<S> {
    inner: S,
    most: Cell<usize>,
    pairs: Cell<u64>,
    /// Attributes the current tag dropped as duplicates.
    duplicates: Cell<usize>,
}

impl<S> CountingSink<S> {
    fn new(inner: S) -> Self {
        Self {
            inner,
            most: Cell::new(0),
            pairs: Cell::new(0),
            duplicates: Cell::new(0),
        }
    }

    /// Counts a tag with `kept` attributes, and the duplicates it dropped:
    /// the parser compared those too.
    fn count_tag(&self, kept: usize) {
        let count = kept + self.duplicates.replace(0);
        self.most.set(self.most.get().max(count));
        let pairs = count * count.saturating_sub(1) / 2;
        self.pairs.set(self.pairs.get() + pairs as u64);
    }

    fn count_error(&self, message: &str) {
        if message == "Duplicate attribute" {
            self.duplicates.set(self.duplicates.get() + 1);
        }
    }
}

impl<S: html5ever::tokenizer::TokenSink> html5ever::tokenizer::TokenSink for CountingSink<S> {
    type Handle = S::Handle;

    fn process_token(
        &self,
        token: html5ever::tokenizer::Token,
        line: u64,
    ) -> html5ever::tokenizer::TokenSinkResult<S::Handle> {
        match &token {
            html5ever::tokenizer::Token::TagToken(tag) => self.count_tag(tag.attrs.len()),
            html5ever::tokenizer::Token::ParseError(message) => self.count_error(message),
            _ => {}
        }
        self.inner.process_token(token, line)
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.inner
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

impl xml5ever::tokenizer::TokenSink for CountingSink<()> {
    type Handle = ();

    fn process_token(
        &self,
        token: xml5ever::tokenizer::Token,
    ) -> xml5ever::tokenizer::ProcessResult<()> {
        match &token {
            xml5ever::tokenizer::Token::Tag(tag) => self.count_tag(tag.attrs.len()),
            xml5ever::tokenizer::Token::ParseError(message) => self.count_error(message),
            _ => {}
        }
        xml5ever::tokenizer::ProcessResult::Continue
    }
}

/// The most attributes html5ever's tokenizer gives one tag of `text`, with
/// the tree builder switching its states.
fn html5ever_attributes(text: &str) -> u64 {
    let builder = html5ever::tree_builder::TreeBuilder::new(
        crate::RaikiriTreeSink::new(None),
        Default::default(),
    );
    let sink = CountingSink::new(builder);
    let tokenizer = html5ever::tokenizer::Tokenizer::new(sink, Default::default());
    let queue = html5ever::tokenizer::BufferQueue::default();
    queue.push_back(StrTendril::from(text));
    while !queue.is_empty() {
        let _ = tokenizer.feed(&queue);
    }
    tokenizer.end();
    tokenizer.sink.most.get() as u64
}

/// The most attributes xml5ever's tokenizer gives one tag of `text`, read
/// `piece` bytes at a time.
fn xml5ever_attributes(text: &str, piece: usize) -> u64 {
    let sink = CountingSink::new(());
    let tokenizer = xml5ever::tokenizer::XmlTokenizer::new(sink, Default::default());
    let queue = xml5ever::buffer_queue::BufferQueue::default();
    let mut start = 0;
    while start < text.len() {
        let mut end = text.len().min(start + piece);
        while !text.is_char_boundary(end) {
            end += 1;
        }
        queue.push_back(StrTendril::from(&text[start..end]));
        let _ = tokenizer.feed(&queue);
        start = end;
    }
    tokenizer.end();
    tokenizer.sink.most.get() as u64
}

/// html5ever's tokenizer and tree builder, as a parser that reports the
/// attribute pairs of every tag the tokenizer gave.
struct PairCounter {
    tokenizer: html5ever::tokenizer::Tokenizer<
        CountingSink<html5ever::tree_builder::TreeBuilder<usize, crate::RaikiriTreeSink>>,
    >,
    queue: html5ever::tokenizer::BufferQueue,
}

impl TendrilSink<UTF8> for PairCounter {
    type Output = u64;

    fn process(&mut self, text: StrTendril) {
        self.queue.push_back(text);
        while let html5ever::TokenizerResult::Script(_) = self.tokenizer.feed(&self.queue) {}
    }

    fn error(&mut self, _desc: Cow<'static, str>) {}

    fn finish(self) -> u64 {
        self.tokenizer.end();
        self.tokenizer.sink.pairs.get()
    }
}

/// The attribute pairs html5ever's tokenizer gives the tags of `text`, and
/// the most the scan keeps after pruning by the tree builder's progress,
/// handing on `piece` bytes at a time.
fn pruned_pairs(text: &str, piece: usize) -> (u64, u64) {
    let builder = html5ever::tree_builder::TreeBuilder::new(
        crate::RaikiriTreeSink::new(None),
        Default::default(),
    );
    let sink = CountingSink::new(builder);
    let parser = PairCounter {
        tokenizer: html5ever::tokenizer::Tokenizer::new(sink, Default::default()),
        queue: html5ever::tokenizer::BufferQueue::default(),
    };
    let mut limit = AttributeLimit::new(parser, Dialect::Html)
        .following(|parser| parser.tokenizer.sink.inner.sink.tokenizer_progress());
    limit.piece_bytes = piece;
    limit.process(StrTendril::from(text));
    let kept = limit.scan.most_pairs();
    (limit.finish(), kept)
}

#[test]
fn scans_never_count_fewer_attributes_than_the_tokenizers() {
    // Random markup from pieces that move the tokenizers between states.
    let pieces = [
        "<",
        ">",
        "/",
        "=",
        "!",
        "'",
        "\"",
        "-",
        "--",
        "[CDATA[",
        "]]",
        "?",
        " ",
        "\t",
        "\r",
        ":",
        "&",
        "é",
        "a",
        "b",
        "c",
        "a1",
        "a2",
        "b1",
        "x",
        "p",
        "script",
        "style",
        "title",
        "textarea",
        "xmp",
        "plaintext",
        "noscript",
        "iframe",
        "frameset",
        "select",
        "svg",
        "math",
        "DOCTYPE",
        "<!--",
        "<!-",
        "-->",
        "<!--<script>",
        "</script ",
        "</scr",
        "<script>",
        "</script>",
        "</style>",
        "<title>",
        "<svg>",
        "<math>",
        "<select>",
        "<table>",
        "<template>",
        "<foreignObject>",
    ];
    // The oracles count the duplicates the tokenizers drop.
    assert_eq!(html5ever_attributes("<p a a a>"), 3);
    assert_eq!(xml5ever_attributes("<p a a a/>", 1), 3);
    let mut seed: u64 = 1955;
    let mut random = |bound: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % bound
    };
    for _ in 0..5_000 {
        let text: String = (0..=random(60))
            .map(|_| pieces[random(pieces.len())])
            .collect();
        for (dialect, actual) in [
            (Dialect::Html, html5ever_attributes(&text)),
            (Dialect::Xml, xml5ever_attributes(&text, text.len())),
            (Dialect::Xml, xml5ever_attributes(&text, 1 + random(8))),
        ] {
            let counted = most_attributes(dialect, &text);
            assert!(
                counted >= actual,
                "{dialect:?} {text:?}: {counted} < {actual}"
            );
        }
        let piece = 1 + random(8);
        let (actual, kept) = pruned_pairs(&text, piece);
        assert!(
            kept >= actual,
            "pruned by {piece} {text:?}: {kept} < {actual}"
        );
    }
}
