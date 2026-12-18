//! Contract tests for consumer-supplied page defaults.

use raikiri_html::{
    DocumentLayout, LayoutConfig, LayoutOptions, LayoutStatus, PageDefaults, PageOrientation,
    PageRotation, RenderResources, layout, parse_html_with_resources,
};
use raikiri_traits::PageBox;

fn completed(html: &str, defaults: PageDefaults) -> DocumentLayout {
    let resources = RenderResources::new();
    let document = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    match layout(
        &document,
        defaults,
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap()
    {
        LayoutStatus::Completed(result) => result,
        _ => panic!("expected a completed layout"),
    }
}

fn first_page_box(html: &str, page_box: PageBox) -> (f32, f32) {
    let result = completed(html, PageDefaults::builder().page_box(page_box).build());
    let geometry = result.pages().next().unwrap().geometry();
    (geometry.page_box.width, geometry.page_box.height)
}

#[test]
fn ua_chosen_page_sizes_use_the_default_page_box() {
    let letter = PageBox::US_LETTER;
    for (css, expected) in [
        ("", (816.0, 1056.0)),
        ("@page { size: auto }", (816.0, 1056.0)),
        ("@page { size: portrait }", (816.0, 1056.0)),
        ("@page { size: landscape }", (1056.0, 816.0)),
        ("@page { size: 300px 200px }", (300.0, 200.0)),
    ] {
        let html = format!("<style>{css}</style><p>text</p>");
        assert_eq!(first_page_box(&html, letter), expected, "{css}");
    }
}

#[test]
fn named_page_sizes_ignore_the_default_page_box() {
    let html = "<style>@page { size: A4 landscape }</style><p>text</p>";
    let (width, height) = first_page_box(html, PageBox::US_LETTER);
    assert!((width - PageBox::A4.height).abs() < 0.01, "{width}");
    assert!((height - PageBox::A4.width).abs() < 0.01, "{height}");
}

#[test]
fn orientation_override_preserves_paper_and_display_rotation() {
    for (size, expected) in [
        ("auto", (1056.0, 816.0)),
        ("portrait", (1056.0, 816.0)),
        ("A5 portrait", (210.0 * 96.0 / 25.4, 148.0 * 96.0 / 25.4)),
        ("200pt 300pt", (400.0, 200.0 * 96.0 / 72.0)),
        ("300px 200px", (300.0, 200.0)),
    ] {
        let defaults = PageDefaults::builder()
            .page_box(PageBox::US_LETTER)
            .orientation_override(PageOrientation::Landscape)
            .build();
        let html = format!(
            "<style>@page {{ size: {size}; margin: 10px; page-orientation: rotate-right }}</style>text"
        );
        let result = completed(&html, defaults);
        let page = result.pages().next().unwrap();
        let paper = page.geometry().page_box;
        assert!((paper.width - expected.0).abs() < 0.01, "{size}: {paper:?}");
        assert!(
            (paper.height - expected.1).abs() < 0.01,
            "{size}: {paper:?}"
        );
        assert_eq!(
            page.page_style().page_orientation(),
            Some(PageRotation::RotateRight)
        );
    }
}

#[test]
fn override_applies_before_pagination_and_to_each_page_size() {
    let html = "<style>
        @page { size: 200px 300px; margin: 0 }
        @page :first { size: 180px 260px }
        body { margin: 0 }
        div { height: 120px; break-inside: avoid }
    </style><div></div><div></div>";
    let pages = |defaults| {
        completed(html, defaults)
            .pages()
            .map(|page| {
                let area = page.geometry().content_box;
                (area.width, area.height)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(pages(PageDefaults::default()), [(180.0, 260.0)]);
    let defaults = PageDefaults::builder()
        .orientation_override(PageOrientation::Landscape)
        .build();
    assert_eq!(pages(defaults), [(260.0, 180.0), (300.0, 200.0)]);
}
