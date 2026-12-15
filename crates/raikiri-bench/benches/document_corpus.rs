//! Stage costs of synthetic documents shaped like real use cases.
//!
//! Paged archetypes: parse and cascade, paged layout, and page output
//! extraction (fragments, text runs, paint order and margin boxes of every
//! page). The screen archetype: layout as one page with a fresh DOM per
//! iteration, and paint command recording. Fonts are Lato, M+ 1p and Hasubi
//! Mono from the WPT checkout (see `common/corpus.rs`).

// cov:ignore: bench-only item; workspace tests do not instrument this target.
mod common {
    pub mod corpus;
}

use anyrender::{Scene, recording::RenderCommand};
use common::corpus::{self, Archetype};
use criterion::{BatchSize, Criterion, Throughput};
use raikiri::PageBox;
// cov:ignore: benchmark-only imports; this target is absent from workspace coverage.
use raikiri_html::{
    DocumentLayout, HtmlDocument, LayoutConfig, LayoutOptions, LayoutStatus, PageDefaults,
    RenderResources, layout,
};
use std::{cell::OnceCell, hint::black_box};

/// Each archetype at a small and a large size, chosen so that the large one
/// spans tens of pages and the run stays within a few minutes.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
const CASES: [(Archetype, [usize; 2]); 5] = [
    (Archetype::Report, [5, 20]),
    (Archetype::Invoice, [50, 500]),
    (Archetype::JaBook, [100, 400]),
    (Archetype::Cards, [60, 300]),
    (Archetype::Docs, [10, 40]),
];

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn parse(html: &str, resources: &RenderResources<'_>) -> HtmlDocument {
    raikiri_html::parse_html_with_resources(html.as_bytes(), resources)
        .expect("the corpus document parses and cascades")
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn paged(document: &HtmlDocument, resources: &RenderResources<'_>) -> DocumentLayout {
    let LayoutStatus::Completed(result) = layout(
        document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(resources),
    )
    .expect("paged layout") else {
        panic!("layout aborted without a signal");
    };
    result
}

/// Walk every page the way a PDF consumer does.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn page_output(result: &DocumentLayout) {
    for page in result.pages() {
        for fragment in page.fragments() {
            black_box(fragment);
        }
        let runs = page.text_runs();
        black_box(page.paint_order_for_text_runs(&runs));
        black_box(page.margin_boxes());
        black_box(runs);
    }
}

/// Fail before timing when the output shows lost styles or fonts: too few
/// pages, a page without text, or a .notdef glyph (every character in the
/// corpus is covered by its fonts).
// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn check_paged(result: &DocumentLayout, archetype: Archetype, size: usize) {
    let pages = result.page_count() as usize;
    assert!(
        pages >= archetype.min_pages(size),
        "{}_{size}: {pages} pages, expected at least {}",
        archetype.name(),
        archetype.min_pages(size)
    );
    for (index, page) in result.pages().enumerate() {
        let runs = page.text_runs();
        assert!(
            runs.iter().any(|run| !run.glyphs.is_empty()),
            "{}_{size}: page {index} has no text",
            archetype.name()
        );
        for run in &runs {
            assert!(
                run.glyphs.iter().all(|glyph| glyph.id != 0),
                "{}_{size}: .notdef glyph in {:?}; a corpus font is missing",
                archetype.name(),
                run.text
            );
        }
    }
}

/// A fresh DOM and cascade with the corpus fonts installed, for the direct
/// single-page entry point.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn screen_input(
    html: &str,
    resources: &RenderResources<'_>,
) -> (raikiri::UncascadedDocument, raikiri::CascadeResult, PageBox) {
    let (mut document, cascade) = parse(html, resources).into_parts();
    // Parsing does not install resource fonts; paged layout normally does this.
    document
        .dom
        .set_font_collection(resources.inline_engine_fonts());
    let page = PageBox::from_page_size(cascade.page.size());
    (document, cascade, page)
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn record(dom: &raikiri::Document, cascade: &raikiri::CascadeResult, page: PageBox) -> Scene {
    let mut scene = Scene::new();
    raikiri_paint::paint_single_page(&mut scene, dom, cascade, page).expect("paint");
    scene
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn check_screen(scene: &Scene, archetype: Archetype, size: usize) {
    let glyphs: Vec<u32> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(run) => Some(run.glyphs.iter().map(|glyph| glyph.id)),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        !glyphs.is_empty(),
        "{}_{size}: no glyphs painted",
        archetype.name()
    );
    assert!(
        glyphs.iter().all(|&id| id != 0),
        "{}_{size}: .notdef glyph painted; a corpus font is missing",
        archetype.name()
    );
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn bench_paged(c: &mut Criterion, resources: &RenderResources<'static>) {
    for stage in ["corpus_cascade", "corpus_layout", "corpus_page_output"] {
        let mut group = c.benchmark_group(stage);
        group.sample_size(10);
        for (archetype, sizes) in CASES.iter().filter(|(archetype, _)| archetype.paged()) {
            for size in sizes {
                let (archetype, size) = (*archetype, *size);
                let slot = OnceCell::new();
                group.throughput(Throughput::Elements(size as u64));
                group.bench_function(format!("{}_{size}", archetype.name()), |b| {
                    let (html, document, result) = slot.get_or_init(|| {
                        let html = corpus::document(archetype, size);
                        let document = parse(&html, resources);
                        let result = paged(&document, resources);
                        check_paged(&result, archetype, size);
                        (html, document, result)
                    });
                    match stage {
                        "corpus_cascade" => b.iter(|| black_box(parse(black_box(html), resources))),
                        "corpus_layout" => {
                            b.iter(|| black_box(paged(black_box(document), resources)));
                        }
                        _ => b.iter(|| page_output(black_box(result))),
                    }
                });
            }
        }
        group.finish();
    }
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn bench_screen(c: &mut Criterion, resources: &RenderResources<'static>) {
    for stage in ["corpus_screen_layout", "corpus_screen_paint"] {
        let mut group = c.benchmark_group(stage);
        group.sample_size(10);
        for (archetype, sizes) in CASES.iter().filter(|(archetype, _)| !archetype.paged()) {
            for size in sizes {
                let (archetype, size) = (*archetype, *size);
                let slot = OnceCell::new();
                group.throughput(Throughput::Elements(size as u64));
                group.bench_function(format!("{}_{size}", archetype.name()), |b| {
                    let (html, laid_out) = slot.get_or_init(|| {
                        let html = corpus::document(archetype, size);
                        let (mut document, cascade, page) = screen_input(&html, resources);
                        raikiri_dom::layout_single_page(&mut document.dom, &cascade, page)
                            .expect("probe layout");
                        check_screen(&record(&document.dom, &cascade, page), archetype, size);
                        (html, (document, cascade, page))
                    });
                    if stage == "corpus_screen_layout" {
                        b.iter_batched_ref(
                            || screen_input(html, resources),
                            |(document, cascade, page)| {
                                raikiri_dom::layout_single_page(
                                    &mut document.dom,
                                    cascade,
                                    black_box(*page),
                                )
                                .expect("layout");
                                black_box(&document.dom);
                            },
                            BatchSize::PerIteration,
                        );
                    } else {
                        let (document, cascade, page) = laid_out;
                        b.iter(|| black_box(record(&document.dom, cascade, black_box(*page))));
                    }
                });
            }
        }
        group.finish();
    }
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn main() {
    let resources = corpus::resources();
    let mut c = Criterion::default().configure_from_args();
    bench_paged(&mut c, &resources);
    bench_screen(&mut c, &resources);
    c.final_summary();
}
