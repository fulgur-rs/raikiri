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
        .map(|_| r##"<use href="#pictured"/>"##)
        .collect();
    let asked = parse(&format!(
        r##"<defs>
              <g id="pictured"><image href="data:image/gif;base64,BBBB" width="1" height="1"/></g>
            </defs>{uses}"##
    ));
    // Before, each copy decoded the payload again.
    assert_eq!(asked.data.load(Ordering::Relaxed), 1);
    assert_eq!(
        *asked.decoded.lock().unwrap(),
        [("image/gif".to_owned(), vec![0x04, 0x10, 0x41])]
    );
}

#[test]
fn the_picture_of_an_fe_image_is_never_asked_for() {
    let copies = 50;
    let uses: String = (0..copies)
        .map(|_| r##"<use href="#data"/><use href="#url"/>"##)
        .collect();
    let asked = parse(&format!(
        r##"<defs>
              <filter id="d"><feImage href="data:image/png;base64,AAAA"/></filter>
              <filter id="u"><feImage xlink:href="https://image.test/a.png"/></filter>
              <rect id="data" width="1" height="1" filter="url(#d)"/>
              <rect id="url" width="1" height="1" filter="url(#u)"/>
            </defs>{uses}"##
    ));
    // Before, each copy decoded the payload again and asked for the URL,
    // which the access of the document never covered.
    assert_eq!(asked.data.load(Ordering::Relaxed), 0);
    assert!(asked.strings.lock().unwrap().is_empty());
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
        <feImage href="data:,x"/>
        <image href=" #here"/>
        <image href="&#xA0;#there"/>
        <use href="a.png"/>
        <image xml:base="a.png"/>
    </svg>"##;
    let (named, references) = take_out(source).unwrap();
    assert_eq!(
        references,
        [
            Some(Cow::Borrowed("a&b.png")),
            Some(Cow::Borrowed("data:,x")),
            None,
            Some(Cow::Borrowed("\u{A0}#there")),
        ]
    );
    assert!(matches!(references[0], Some(Cow::Owned(_))));
    assert!(matches!(references[1], Some(Cow::Borrowed(_))));
    assert_eq!(
        named,
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
        <image href="raikiri-picture:0" xlink:href="raikiri-picture:1"/>
        <feImage xlink:href="raikiri-picture:2"/>
        <feImage href="raikiri-picture:2"/>
        <image href=" #here"/>
        <image href="raikiri-picture:3"/>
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

#[test]
fn a_picture_usvg_decodes_itself_goes_to_the_inner_resolver() {
    // Every `data:` reference is named, so `usvg` decodes none itself; one
    // that it did would still be answered as before.
    let asked = Arc::new(Asked::default());
    let resolver = super::resolver(Vec::new(), recording(&asked));
    let options = usvg::Options::default();
    assert!((resolver.resolve_data)("image/png", Arc::new(vec![1]), &options).is_none());
    assert_eq!(
        *asked.decoded.lock().unwrap(),
        [("image/png".to_owned(), vec![1])]
    );
}

/// The fill of each path of `tree`, in order.
fn fills(tree: &usvg::Tree) -> Vec<Option<usvg::Color>> {
    fn walk(group: &usvg::Group, fills: &mut Vec<Option<usvg::Color>>) {
        for node in group.children() {
            match node {
                usvg::Node::Group(group) => walk(group, fills),
                usvg::Node::Path(path) => {
                    fills.push(path.fill().and_then(|fill| match fill.paint() {
                        usvg::Paint::Color(color) => Some(*color),
                        _ => None,
                    }))
                }
                _ => {}
            }
        }
    }
    let mut fills = Vec::new();
    walk(tree.root(), &mut fills);
    fills
}

#[test]
fn a_stylesheet_still_selects_by_the_reference() {
    let red = Some(usvg::Color::new_rgb(255, 0, 0));
    let black = Some(usvg::Color::black());
    for (style, expected) in [
        (r#"image[href="a.png"] + rect { fill: red }"#, [red, black]),
        (
            r#"image[href="data:image/png;base64,AA=="] + rect { fill: red }"#,
            [black, red],
        ),
        // A stylesheet that names no reference is left to the parser.
        (r#"image + rect { fill: red }"#, [red, red]),
    ] {
        let source = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4">
                  <style>{style}</style>
                  <image href="a.png" width="1" height="1"/>
                  <rect width="1" height="1"/>
                  <image href="data:image/png;base64,AA==" width="1" height="1"/>
                  <rect width="1" height="1"/>
                </svg>"##
        );
        let asked = Arc::new(Asked::default());
        let tree =
            parse_tree_with(&source, usvg::FontResolver::default(), recording(&asked)).unwrap();
        assert_eq!(fills(&tree), expected, "{style}");
        assert_eq!(*asked.strings.lock().unwrap(), ["a.png"], "{style}");
        assert_eq!(asked.data.load(Ordering::Relaxed), 1, "{style}");
    }
}
