use super::*;
use raikiri_dom::{GeneratedKind, RunSource};

/// The text of the `::after` of each element with an `id`, page by page.
fn after_texts(html: &str) -> Vec<(String, String)> {
    let document = dom(html);
    let laid_out = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    let mut texts: Vec<(String, String)> = Vec::new();
    for page in laid_out.pages() {
        let view = page.dom();
        for run in page.text_runs() {
            let RunSource::Generated(node, GeneratedKind::After) = run.source else {
                continue;
            };
            let id = view.attr(node, "id").unwrap_or_default().to_owned();
            match texts.last_mut() {
                Some((last, text)) if *last == id => text.push_str(run.text),
                _ => texts.push((id, run.text.to_owned())),
            }
        }
    }
    texts
}

#[test]
fn target_counter_releases_the_old_layout_before_resolving_images_again() {
    use std::sync::{Arc, Mutex};

    // Each layout copy shares the canvas pixels with the source document.
    // Resolving the image lets us count these owners inside each pass.
    struct Images {
        bitmap: Arc<raikiri_dom::CanvasBitmap>,
        owners: Mutex<Vec<usize>>,
    }

    impl raikiri_traits::ReplacedResolver for Images {
        fn resolve(
            &self,
            _request: raikiri_traits::ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            self.owners
                .lock()
                .unwrap()
                .push(Arc::strong_count(&self.bitmap));
            Ok(raikiri_traits::ResolvedIntrinsic::new(
                raikiri_traits::IntrinsicBox::new(10.0, 10.0),
                raikiri_traits::ResolveDisposition::Ok,
            ))
        }
    }

    let mut document = dom("<style>@page{size:300px 200px;margin:20px}\
         a::after{content:target-counter('#end', page)}\
         h2{break-before:page}</style>\
         <a>See page </a><canvas width=1 height=1></canvas>\
         <img src='https://example.invalid/icon.png'><h2 id=end>End</h2>");
    let source = &mut document.uncascaded.dom;
    let canvas = (0..source.node_count())
        .find(|&id| source.get_node(id).unwrap().tag_name() == Some("canvas"))
        .unwrap();
    source.try_ensure_canvas_bitmap(canvas).unwrap();
    let images = Images {
        bitmap: source.canvas_bitmap_snapshot(canvas).unwrap(),
        owners: Mutex::default(),
    };
    let resources = crate::RenderResources::new().replaced_resolver(&images);
    let result = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new().resources(&resources),
        )
        .unwrap(),
    );
    assert!(result.page(0).unwrap().text_runs().iter().any(|run| {
        matches!(run.source, RunSource::Generated(_, GeneratedKind::After)) && run.text == "2"
    }));
    let owners = images.owners.lock().unwrap();
    assert!(owners.len() >= 2);
    assert_eq!(owners[0], *owners.last().unwrap());
}

#[test]
fn target_counter_shows_the_page_of_its_target() {
    let texts = after_texts(
        "<style>@page{size:300px 200px;margin:20px}body{margin:0;font:10px/10px serif}\
         a::after{content:' p.' target-counter('#c', page)}\
         a#b::after{content:' p.' target-counter('#b2', page)}\
         a#none::after{content:' p.' target-counter('#missing', page)}\
         h2{margin:0;break-before:page}</style>\
         <a id=a href='#c'>A</a><a id=b href='#b2'>B</a><a id=none>N</a>\
         <h2 id=b2>B2</h2><h2 id=c>C</h2>",
    );
    assert_eq!(
        texts,
        [
            ("a".to_owned(), " p.3".to_owned()),
            ("b".to_owned(), " p.2".to_owned()),
            ("none".to_owned(), " p.".to_owned()),
        ]
    );
}

#[test]
fn target_counter_reads_the_url_from_an_attribute() {
    // A table of contents in the usual paged-media form.
    let texts = after_texts(
        "<style>@page{size:300px 200px;margin:20px}body{margin:0;font:10px/10px serif}\
         a::after{content:' p.' target-counter(attr(href), page)}\
         h2{margin:0;page-break-before:always}</style>\
         <a id=intro-link href='#intro'>Introduction</a>\
         <a id=methods-link href='#methods'>Methods</a>\
         <a id=results-link href='#results'>Results</a>\
         <a id=external href='other.html#intro'>Other</a><a id=bare>Bare</a>\
         <h2 id=intro>Introduction</h2><h2 id=methods>Methods</h2><h2 id=results>Results</h2>",
    );
    assert_eq!(
        texts,
        [
            ("intro-link".to_owned(), " p.2".to_owned()),
            ("methods-link".to_owned(), " p.3".to_owned()),
            ("results-link".to_owned(), " p.4".to_owned()),
            ("external".to_owned(), " p.".to_owned()),
            ("bare".to_owned(), " p.".to_owned()),
        ]
    );
}

#[test]
fn target_counter_alone_generates_content() {
    let texts = after_texts(
        "<style>@page{size:300px 200px;margin:20px}body{margin:0;font:10px/10px serif}\
         a::after{content:target-counter(attr(href), page, lower-roman)}\
         h2{margin:0;break-before:page}</style>\
         <a id=a href='#c'>A</a><h2>B</h2><h2 id=c>C</h2>",
    );
    assert_eq!(texts, [("a".to_owned(), "iii".to_owned())]);
}

#[test]
fn target_counters_read_the_counters_of_their_target() {
    let texts = after_texts(
        "<style>@page{size:300px 200px;margin:20px}body{margin:0;font:10px/10px serif}\
         section{counter-increment:chapter}h3{counter-increment:part}\
         section{counter-reset:part}\
         a::after{content:' ' target-counter(attr(href), chapter) ' '\
           target-counters(attr(href), part, '.', upper-roman) ' '\
           target-counter(attr(href), missing)}</style>\
         <a id=one href='#s2p1'>x</a><a id=two href='#s1'>y</a><a id=gone href='#nowhere'>z</a>\
         <section id=s1><h3>A</h3></section>\
         <section><h3 id=s2p1>B</h3><h3>C</h3></section>",
    );
    assert_eq!(
        texts,
        [
            ("one".to_owned(), " 2 I 0".to_owned()),
            ("two".to_owned(), " 1 0 0".to_owned()),
            ("gone".to_owned(), " ".to_owned()),
        ]
    );
}

#[test]
fn page_counter_of_a_target_follows_counter_reset() {
    let texts = after_texts(
        "<style>@page{size:300px 200px;margin:20px}html{counter-reset:page 9}\
         body{margin:0;font:10px/10px serif}\
         a::after{content:target-counter(attr(href), page)}\
         h2{margin:0;break-before:page}</style>\
         <a id=a href='#c'>A</a><h2 id=c>C</h2>",
    );
    assert_eq!(texts, [("a".to_owned(), "11".to_owned())]);
}

#[test]
fn targets_are_named_by_anchor_names_and_encoded_ids() {
    let texts = after_texts(
        "<style>@page{size:300px 200px;margin:20px}body{margin:0;font:10px/10px serif}\
         section{counter-increment:chapter}\
         a[href]::after{content:target-counter(attr(href), page) '/'\
           target-counter(attr(href), chapter)}\
         section{break-before:page}</style>\
         <a id=named href='#ch2'>x</a><a id=encoded href='#%C3%A9t%C3%A9'>y</a>\
         <a id=hidden href='#gone'>z</a>\
         <section><a name=ch2></a>A</section><section id=été>B</section>\
         <section id=gone style=display:none>C</section>",
    );
    assert_eq!(
        texts,
        [
            ("named".to_owned(), "2/1".to_owned()),
            ("encoded".to_owned(), "3/2".to_owned()),
            // A target without a box is on no page, and the counter walk
            // skips it (CSS Lists 3 §4.5), so it has no chapter either.
            ("hidden".to_owned(), "/0".to_owned()),
        ]
    );
}

#[test]
fn pages_counter_of_a_target_is_the_number_of_pages() {
    let texts = after_texts(
        "<style>@page{size:300px 200px;margin:20px}body{margin:0;font:10px/10px serif}\
         a::after{content:' ' target-counter(attr(href), page) '/' target-counter(attr(href), pages)}\
         h2{margin:0;break-before:page}</style>\
         <a id=a href='#c'>A</a><a id=none href='#missing'>N</a>\
         <h2 id=b>B</h2><h2 id=c>C</h2>",
    );
    assert_eq!(
        texts,
        [
            ("a".to_owned(), " 3/3".to_owned()),
            ("none".to_owned(), " /".to_owned()),
        ]
    );
}
