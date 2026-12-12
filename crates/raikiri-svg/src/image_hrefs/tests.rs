use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::take_out;
use crate::parse_tree_with;

/// What a resolver was asked: the `data:` pictures by their decoded bytes, and
/// the strings.
#[derive(Default)]
struct Asked {
    data: AtomicUsize,
    decoded: Mutex<Vec<(String, Vec<u8>)>>,
    strings: Mutex<Vec<String>>,
}

/// A resolver that writes down what it is asked and finds no picture.
fn recording(asked: &Arc<Asked>) -> usvg::ImageHrefResolver<'static> {
    let data = Arc::clone(asked);
    let strings = Arc::clone(asked);
    usvg::ImageHrefResolver {
        resolve_data: Box::new(move |mime, bytes, _| {
            data.data.fetch_add(1, Ordering::Relaxed);
            data.decoded
                .lock()
                .unwrap()
                .push((mime.to_owned(), bytes.to_vec()));
            None
        }),
        resolve_string: Box::new(move |href, _| {
            strings.strings.lock().unwrap().push(href.to_owned());
            None
        }),
    }
}

fn parse(body: &str) -> Arc<Asked> {
    let source = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
                 width="4" height="4">{body}</svg>"##
    );
    let asked = Arc::new(Asked::default());
    parse_tree_with(&source, usvg::FontResolver::default(), recording(&asked)).unwrap();
    asked
}

#[test]
fn a_repeated_data_picture_is_decoded_once() {
    let copies = 50;
    let uses: String = (0..copies)
        .map(|_| r##"<use href="#filtered"/><use href="#pictured"/>"##)
        .collect();
    let asked = parse(&format!(
        r##"<defs>
              <filter id="f"><feImage href="data:image/png;base64,AAAA"/></filter>
              <rect id="filtered" width="1" height="1" filter="url(#f)"/>
              <g id="pictured"><image href="data:image/gif;base64,BBBB" width="1" height="1"/></g>
            </defs>{uses}"##
    ));
    // Before, each copy decoded its payload again: two per pair of copies.
    assert_eq!(asked.data.load(Ordering::Relaxed), 2);
    let mut decoded = asked.decoded.lock().unwrap().clone();
    decoded.sort();
    assert_eq!(
        decoded,
        [
            ("image/gif".to_owned(), vec![0x04, 0x10, 0x41]),
            ("image/png".to_owned(), vec![0x00, 0x00, 0x00]),
        ]
    );
}

#[test]
fn references_reach_the_resolver_as_written() {
    let asked = parse(
        r##"<image href="raikiri-picture:0" width="1" height="1"/>
            <image href="data:image/png;base64,AA==" width="1" height="1"/>
            <image href="a.png" width="1" height="1"/>
            <image href="a.png" width="1" height="1"/>
            <image href="data:image/png;base64,!!!" width="1" height="1"/>
            <image href="#nowhere" width="1" height="1"/>"##,
    );
    // The `data:` URL that does not decode asks for nothing, as in `usvg`.
    assert_eq!(asked.data.load(Ordering::Relaxed), 1);
    assert_eq!(
        *asked.strings.lock().unwrap(),
        ["raikiri-picture:0", "a.png", "#nowhere"]
    );
}

#[test]
fn every_picture_reference_but_fragments_is_named() {
    let source = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
        <image href="a&amp;b.png" xlink:href="data:,x"/>
        <feImage xlink:href="a&amp;b.png"/>
        <image href=" #here"/>
        <use href="a.png"/>
        <image xml:base="a.png"/>
    </svg>"##;
    let (named, references) = take_out(source).unwrap();
    assert_eq!(references, ["a&b.png", "data:,x"]);
    assert!(matches!(references[0], Cow::Owned(_)));
    assert!(matches!(references[1], Cow::Borrowed(_)));
    assert_eq!(
        named,
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
        <image href="raikiri-picture:0" xlink:href="raikiri-picture:1"/>
        <feImage xlink:href="raikiri-picture:0"/>
        <image href=" #here"/>
        <use href="a.png"/>
        <image xml:base="a.png"/>
    </svg>"##
    );
}

#[test]
fn a_source_without_picture_references_is_kept() {
    for source in [
        r#"<svg xmlns="http://www.w3.org/2000/svg"><rect/></svg>"#,
        r##"<svg xmlns="http://www.w3.org/2000/svg"><image href="#a"/></svg>"##,
    ] {
        let (named, references) = take_out(source).unwrap();
        assert!(matches!(named, Cow::Borrowed(_)), "{source}");
        assert!(references.is_empty());
    }
    assert!(take_out("<image").is_err());
}
