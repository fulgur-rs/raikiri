use raikiri_js::runtime::{DocumentHost, DomRuntime};

use super::WptDocumentHost;
use crate::reftest::{DEFAULT_REFTTEST_HEIGHT, DEFAULT_REFTTEST_WIDTH, prepare_wpt_live_document};

/// Builds a runtime over `html`, returning the backing `TempDir` alongside it
/// so page/font resolution paths captured at setup time stay valid for the
/// runtime's lifetime.
fn runtime(html: &str) -> (tempfile::TempDir, DomRuntime) {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        html,
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let rt = DomRuntime::new(WptDocumentHost::new(setup, dir.path())).unwrap();
    (dir, rt)
}

fn num(rt: &mut DomRuntime, src: &str) -> f64 {
    rt.evaluate(src).unwrap().as_number().unwrap()
}

fn text(rt: &mut DomRuntime, src: &str) -> String {
    rt.evaluate(src)
        .unwrap()
        .as_string()
        .unwrap()
        .to_std_string_escaped()
}

/// Depth-first search for the element carrying `id`, for tests that need a
/// concrete arena index without going through the runtime's opaque JS handles.
fn find_by_id(document: &raikiri_dom::Document, id: &str) -> usize {
    let mut pending = vec![document.root_index()];
    while let Some(index) = pending.pop() {
        if document.element_attribute(index, "id") == Some(id) {
            return index;
        }
        if let Some(node) = document.get_node(index) {
            pending.extend(node.children.iter().copied());
        }
    }
    panic!("no element with id={id:?} in the test document");
}

#[test]
fn class_change_relayouts_before_geometry_reads() {
    let (_dir, mut rt) =
        runtime("<style>.tall { height: 50px }</style><div id=t style='height:10px'></div>");
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        10.0
    );
    rt.evaluate(
        "var t = document.getElementById('t'); t.removeAttribute('style'); t.classList.add('tall');",
    )
    .unwrap();
    assert_eq!(num(&mut rt, "t.offsetHeight"), 50.0);
    rt.evaluate("t.setAttribute('class', '');").unwrap();
    assert_eq!(num(&mut rt, "t.offsetHeight"), 0.0);
}

#[test]
fn style_inner_html_replaces_sheet_and_template_inner_html_adds_none() {
    let (_dir, mut rt) = runtime(
        "<style id=s>#t { height: 5px }</style><template id=tp></template><div id=t></div>",
    );
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        5.0
    );
    rt.evaluate("document.getElementById('s').innerHTML = '#t { height: 7px }';")
        .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        7.0
    );
    rt.evaluate("document.getElementById('tp').innerHTML = '<style>#t { height: 99px }</style>';")
        .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        7.0
    );
}

/// A `<template>` created by script, not parsed from source, must still get
/// a template-contents fragment root: without one, `innerHTML` on it writes
/// directly to the template element's own children, and a `<style>` in
/// there would be walked by the live-document stylesheet resync and wrongly
/// become an active author stylesheet once the template is connected.
#[test]
fn script_created_template_inner_html_adds_no_stylesheet() {
    let (_dir, mut rt) = runtime("<div id=t></div>");
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        0.0
    );
    rt.evaluate(
        "var tp = document.createElement('template'); document.body.appendChild(tp); \
         tp.innerHTML = '<style>#t { height: 99px }</style>';",
    )
    .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        0.0
    );
}

#[test]
fn detached_style_applies_only_after_connection() {
    let (_dir, mut rt) = runtime("<div id=t></div>");
    rt.evaluate("var s = document.createElement('style'); s.textContent = '#t { height: 12px }';")
        .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        0.0
    );
    rt.evaluate("document.head.appendChild(s);").unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        12.0
    );
}

#[test]
fn unsupported_computed_property_does_not_flush() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<div id=t></div>",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let host = WptDocumentHost::new(setup, dir.path());
    let flushes = host.flushes.clone();
    let mut rt = DomRuntime::new(host).unwrap();
    rt.evaluate("getComputedStyle(document.getElementById('t')).getPropertyValue('no-such-prop')")
        .unwrap();
    assert_eq!(flushes.get(), 0);
    rt.evaluate("getComputedStyle(document.getElementById('t')).getPropertyValue('white-space')")
        .unwrap();
    assert_eq!(flushes.get(), 1);
}

/// The removed/added stylesheet diff must also handle a pure removal (an
/// active `<style>` disappearing with nothing new taking its place), not
/// just the replace-in-place case the innerHTML test above exercises.
#[test]
fn removing_a_style_element_from_the_tree_stops_applying_its_rules() {
    let (_dir, mut rt) =
        runtime("<div id=host><style>#t { height: 5px }</style></div><div id=t></div>");
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        5.0
    );
    rt.evaluate("document.getElementById('host').innerHTML = '';")
        .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        0.0
    );
}

/// `computed_value` is documented to be robust against being called before
/// any flush (the runtime always flushes first, but the host must not
/// panic if it doesn't). Only a direct call, bypassing `DomRuntime`'s own
/// flush-before-read wrapper, can reach this path.
#[test]
fn computed_value_before_any_flush_is_a_host_error() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<div id=t></div>",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    assert!(host.computed_value(0, "white-space").is_err());
}

/// Symmetric with the computed-value case above: geometry reads before any
/// flush must also fail cleanly rather than panicking on the absent scene.
#[test]
fn box_geometry_before_any_flush_is_a_host_error() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<div id=t></div>",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    assert!(host.box_geometry(0).is_err());
    assert!(host.is_fixed_to_viewport(0).is_err());
}

/// `getComputedStyle` on the runtime pre-checks the property name itself and
/// never reaches the host for an unsupported one (see
/// `unsupported_computed_property_does_not_flush` above), so the host's own
/// defensive `None` return for an unsupported name is only reachable through
/// a direct call.
#[test]
fn computed_value_returns_none_for_an_unsupported_property_name() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<div id=t></div>",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    host.flush().unwrap();
    assert_eq!(host.computed_value(0, "no-such-prop").unwrap(), None);
}

/// A `ch`-authored length is resolved to px during cascade.
#[test]
fn computed_letter_spacing_in_ch_units_measures_font_advance() {
    let (_dir, mut rt) = runtime("<div id=t style='letter-spacing: 1ch'>x</div>");
    let value = text(
        &mut rt,
        "getComputedStyle(document.getElementById('t')).getPropertyValue('letter-spacing')",
    );
    assert!(
        value.ends_with("px"),
        "expected a measured px length, got {value:?}"
    );
}

/// An element with no generated box (here, `display: none`) reports `None`
/// rather than a zero-sized geometry, distinct from a genuinely zero-height
/// box. `DomRuntime`'s own JS-facing `offsetHeight` collapses both cases to
/// `0`, so only a direct call observes the distinction.
#[test]
fn box_geometry_returns_none_for_an_element_with_no_box() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<div id=hidden style='display:none'>x</div>",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    let hidden = find_by_id(host.document(), "hidden");
    host.flush().unwrap();
    assert_eq!(host.box_geometry(hidden).unwrap(), None);
}

/// Elements layout never renders, such as HTML `script`, elements HTML's
/// `hidden` rendering rules hide, and SVG `defs` and `title` with their
/// descendants, are not being rendered even though no stylesheet gives them
/// `display: none`.
#[test]
fn non_rendered_html_elements_are_not_being_rendered() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<div id=shown>x</div><script id=code tabindex=0></script>\
         <svg><rect id=drawn width=5 height=5 /><defs><rect id=template tabindex=0 /></defs>\
         <title id=label>t</title></svg><button id=gone hidden></button>\
         <div id=found hidden=UNTIL-FOUND>y</div><input id=field type=HIDDEN tabindex=0>\
         <embed id=plugin hidden><script id=shown_code style='display:block'></script>\
         <template id=boxed style='display:block'></template>",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    let shown = find_by_id(host.document(), "shown");
    let code = find_by_id(host.document(), "code");
    let [drawn, template, label, gone, found, field, plugin] = [
        "drawn", "template", "label", "gone", "found", "field", "plugin",
    ]
    .map(|id| find_by_id(host.document(), id));
    host.flush().unwrap();
    assert!(host.is_being_rendered(shown).unwrap());
    assert!(!host.is_being_rendered(code).unwrap());
    assert!(host.is_being_rendered(drawn).unwrap());
    assert!(!host.is_being_rendered(template).unwrap());
    assert!(!host.is_being_rendered(label).unwrap());
    assert!(!host.is_being_rendered(gone).unwrap());
    assert!(host.is_being_rendered(found).unwrap());
    assert!(!host.is_being_rendered(field).unwrap());
    assert!(host.is_being_rendered(plugin).unwrap());
    // An author display renders a script, as browsers do; a template's
    // contents stay hidden whatever its display.
    let shown_code = find_by_id(host.document(), "shown_code");
    let boxed = find_by_id(host.document(), "boxed");
    assert!(host.is_being_rendered(shown_code).unwrap());
    assert!(!host.is_being_rendered(boxed).unwrap());
}

/// Visibility is the element's own computed value, so a visible descendant
/// of a hidden element is visible again.
#[test]
fn visibility_reads_the_computed_value() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<div id=shown>x</div><div id=veiled style='visibility:hidden'>\
         <span id=restored style='visibility:visible'>y</span></div>\
         <div id=folded style='visibility:collapse'></div>",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    let [shown, veiled, restored, folded] =
        ["shown", "veiled", "restored", "folded"].map(|id| find_by_id(host.document(), id));
    host.flush().unwrap();
    assert!(host.is_visible(shown).unwrap());
    assert!(!host.is_visible(veiled).unwrap());
    assert!(host.is_visible(restored).unwrap());
    assert!(!host.is_visible(folded).unwrap());
}

/// CSSOM View metrics over a real layout, checked against CSS 2.1 box-model
/// arithmetic:
///
/// - `o`'s border box is 3 + 5 + 100 + 5 + 3 = 116 wide and
///   3 + 5 + 50 + 5 + 3 = 66 tall; its padding box is 110 x 60 and its
///   border widths (`clientTop`/`clientLeft`) are 3.
/// - `o` is `position: relative`, so it is `i`'s offsetParent. `o`'s
///   border and padding keep `i`'s 7px top margin from collapsing through
///   it (CSS 2.1 §8.3.1), so `i`'s border edge sits 5 + 7 = 12 below `o`'s
///   top padding edge and 5 (the left padding) right of its left one.
/// - `o.offsetTop` is 10 and `o.offsetLeft` is 18, because its offsetParent
///   is the body and the result is relative to the initial containing block.
///   CSS 2.1 with the UA stylesheet's `body { margin: 8px }` gives 10 at the
///   top through margin collapsing (max(8, 10) per section 8.3.1) and
///   8 + 10 = 18 at the left (horizontal margins never collapse). Layout
///   places the body's content inside its margins, so a lone `margin: 5px`
///   block sits at 8 (max(8, 5)) vertically and 13 (8 + 5) horizontally.
/// - `i` (100 x 200) fits horizontally inside `o`'s 110px padding box, so
///   `scrollWidth` is the padding box width. Vertically, `i`'s border box
///   ends 5 + 7 + 200 = 212 below `o`'s top padding edge, and scrollable
///   overflow also includes the box's own end-side padding after that
///   content (CSS Overflow 3 §3.3 "Scrollable Overflow"), so
///   `scrollHeight` is 212 + 5 = 217.
/// - `s` is a non-atomic inline box, so its `client*` metrics are all 0
///   (CSSOM View §6) while its border box still has a size.
#[test]
fn cssom_view_metrics_follow_the_css_box_model() {
    let (_dir, mut rt) = runtime(
        "<div id=o style='position:relative; margin:10px; border:3px solid; padding:5px; \
         width:100px; height:50px'><div id=i style='margin-top:7px; height:200px'></div></div>\
         <div><span id=s style='border:2px solid; padding:1px'>x</span></div>",
    );
    rt.evaluate("var o = document.getElementById('o'), i = document.getElementById('i');")
        .unwrap();
    for (src, expected) in [
        ("i.offsetTop", 12.0),
        ("i.offsetLeft", 5.0),
        ("o.offsetTop", 10.0),
        ("o.offsetLeft", 18.0),
        ("o.offsetWidth", 116.0),
        ("o.offsetHeight", 66.0),
        ("o.clientTop", 3.0),
        ("o.clientLeft", 3.0),
        ("o.clientWidth", 110.0),
        ("o.clientHeight", 60.0),
        ("o.scrollWidth", 110.0),
        ("o.scrollHeight", 217.0),
        ("document.getElementById('s').clientTop", 0.0),
        ("document.getElementById('s').clientLeft", 0.0),
        ("document.getElementById('s').clientWidth", 0.0),
        ("document.getElementById('s').clientHeight", 0.0),
        ("i.scrollHeight", 200.0),
    ] {
        assert_eq!(num(&mut rt, src), expected, "{src}");
    }
    assert_eq!(
        rt.evaluate(
            "i.offsetParent === o && o.offsetParent === document.body \
             && document.getElementById('s').offsetWidth > 0"
        )
        .unwrap()
        .as_boolean(),
        Some(true)
    );
}

/// An absolutely positioned inline or ruby element is blockified (CSS
/// Display 3 §2.7), so it has client metrics although its computed display
/// is inline-level.
#[test]
fn blockified_inline_boxes_have_client_metrics() {
    let (_dir, mut rt) = runtime(
        "<span id=s style='position:absolute; width:40px; height:20px; border:2px solid'>x</span>\
         <ruby id=r style='position:absolute; width:30px; height:10px; border:1px solid'>a</ruby>",
    );
    for (src, expected) in [
        ("document.getElementById('s').clientWidth", 40.0),
        ("document.getElementById('s').clientTop", 2.0),
        ("document.getElementById('r').clientWidth", 30.0),
        ("document.getElementById('r').clientHeight", 10.0),
    ] {
        assert_eq!(num(&mut rt, src), expected, "{src}");
    }
}

/// An unstyled block sits at the UA body margin.
///
/// This is the `data-offset-x=8` shape that WPT check-layout fixtures pin:
/// with `body { margin: 8px }` from the UA sheet and no author margin, the
/// border edge is 8px from the initial containing block on both axes, and
/// `getBoundingClientRect` reports the same origin.
#[test]
fn body_margin_places_unstyled_block_at_8px() {
    let (_dir, mut rt) = runtime("<div id=b style='width:10px; height:10px'></div>");
    for (src, expected) in [
        ("document.getElementById('b').offsetLeft", 8.0),
        ("document.getElementById('b').offsetTop", 8.0),
        ("document.getElementById('b').offsetWidth", 10.0),
        ("document.getElementById('b').offsetHeight", 10.0),
    ] {
        assert_eq!(num(&mut rt, src), expected, "{src}");
    }
    assert_eq!(
        rt.evaluate(
            "var r = document.getElementById('b').getBoundingClientRect(); \
             r.left === 8 && r.top === 8 && r.width === 10 && r.height === 10"
        )
        .unwrap()
        .as_boolean(),
        Some(true)
    );
}

/// Every computed `position` keyword the host maps, including the ones
/// (`absolute`, `fixed`, `sticky`) whose layout is not implemented yet: the
/// metrics only need the computed value.
#[test]
fn position_kind_maps_each_computed_position() {
    use raikiri_js::runtime::PositionKind;
    use raikiri_style::property::PositionValue as P;
    for (value, expected) in [
        (P::Static, PositionKind::Static),
        (P::Running("header".into()), PositionKind::Static),
        (P::Relative, PositionKind::Relative),
        (P::Absolute, PositionKind::Absolute),
        (P::Fixed, PositionKind::Fixed),
        (P::Sticky, PositionKind::Sticky),
    ] {
        assert_eq!(super::position_kind(&value), expected, "{value:?}");
    }
}

/// A host over an empty document in `page_dir`, with `wpt_root` as the
/// checkout root.
fn host_at(page_dir: &std::path::Path, wpt_root: &std::path::Path) -> WptDocumentHost {
    let setup = prepare_wpt_live_document(
        "",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        page_dir,
        wpt_root,
    )
    .unwrap();
    WptDocumentHost::new(setup, wpt_root)
}

/// A WPT-root-like temp directory with `resources/helper.js` and
/// `css/page/local.js`, plus the canonical root path.
fn script_root() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("resources")).unwrap();
    std::fs::create_dir_all(root.join("css/page")).unwrap();
    std::fs::write(root.join("resources/helper.js"), "var helper = 1;").unwrap();
    std::fs::write(root.join("css/page/local.js"), "var local = 1;").unwrap();
    (dir, root)
}

fn file_url(path: &std::path::Path) -> String {
    raikiri::Url::from_file_path(path).unwrap().to_string()
}

#[test]
fn document_url_is_the_page_url_or_else_the_base_url() {
    let (_dir, root) = script_root();
    let host = host_at(&root.join("css/page"), &root);
    assert_eq!(
        host.document_url(),
        Some(file_url(&root.join("css/page")) + "/")
    );
    let page = raikiri::Url::from_file_path(root.join("css/page/t.html")).unwrap();
    let host = host.with_page_url(page.clone());
    assert_eq!(host.document_url(), Some(page.to_string()));
}

#[test]
fn fetch_script_reads_a_path_inside_the_root_as_given() {
    let (_dir, root) = script_root();
    let mut host = host_at(&root.join("css/page"), &root);
    let url = file_url(&root.join("css/page/local.js"));
    assert_eq!(host.fetch_script(&url).unwrap(), "var local = 1;");
}

#[test]
fn fetch_script_reroots_a_root_relative_path_at_the_wpt_root() {
    let (_dir, root) = script_root();
    let mut host = host_at(&root.join("css/page"), &root);
    assert_eq!(
        host.fetch_script("file:///resources/helper.js").unwrap(),
        "var helper = 1;"
    );
}

#[test]
fn fetch_script_serves_the_embedded_report_script_without_a_file() {
    let (_dir, root) = script_root();
    let mut host = host_at(&root.join("css/page"), &root);
    let expected = crate::testharness_page::REPORT_SCRIPT;
    assert_eq!(
        host.fetch_script("file:///resources/testharnessreport.js")
            .unwrap(),
        expected
    );
    let as_given = file_url(&root.join("resources/testharnessreport.js"));
    assert_eq!(host.fetch_script(&as_given).unwrap(), expected);
}

#[test]
fn fetch_script_refuses_paths_outside_the_root() {
    let (_dir, root) = script_root();
    let outside = tempfile::tempdir().unwrap();
    let secret = std::fs::canonicalize(outside.path())
        .unwrap()
        .join("secret.js");
    std::fs::write(&secret, "var secret = 1;").unwrap();
    let mut host = host_at(&root.join("css/page"), &root);
    // An absolute path outside the root.
    let error = host.fetch_script(&file_url(&secret)).unwrap_err();
    assert!(
        error.0.contains("no such file inside the WPT root"),
        "{error:?}"
    );
    // `..` segments climbing out of the root from the page's directory.
    let climbing = format!(
        "{}/../../../../../../../../../../..{}",
        file_url(&root.join("css/page")),
        secret.display()
    );
    assert!(host.fetch_script(&climbing).is_err());
    // A symlink inside the root pointing outside it.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, root.join("resources/link.js")).unwrap();
        assert!(
            host.fetch_script("file:///resources/link.js").is_err(),
            "a symlink must not escape the root"
        );
    }
}

#[test]
fn fetch_script_refuses_non_file_and_unusable_urls() {
    let (_dir, root) = script_root();
    let mut host = host_at(&root.join("css/page"), &root);
    for (url, reason) in [
        ("https://example.test/a.js", "only file: URLs are fetched"),
        ("not a url", "not an absolute URL"),
        ("file://remote-host/a.js", "not a local file path"),
    ] {
        let error = host.fetch_script(url).unwrap_err();
        assert!(error.0.contains(reason), "{url}: {error:?}");
    }
}

#[test]
fn fetch_script_reports_read_failures_and_a_missing_root() {
    let (_dir, root) = script_root();
    let mut host = host_at(&root.join("css/page"), &root);
    let error = host.fetch_script("file:///resources/").unwrap_err();
    assert!(error.0.contains("read failed"), "{error:?}");
    std::fs::write(root.join("resources/latin1.js"), [0xff, 0xfe]).unwrap();
    let error = host
        .fetch_script("file:///resources/latin1.js")
        .unwrap_err();
    assert!(error.0.contains("read failed"), "{error:?}");

    let missing = root.join("no-such-root");
    let mut host = host_at(&root.join("css/page"), &missing);
    let error = host
        .fetch_script("file:///resources/helper.js")
        .unwrap_err();
    assert!(error.0.contains("the WPT root does not exist"), "{error:?}");
}

#[test]
fn scroll_content_extents_match_a_brute_force_walk() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<div id=o style='position:relative; border:3px solid; padding:5px; width:100px; height:50px'>\
         <div id=i style='margin-top:7px; height:200px'></div>\
         <div id=hidden style='display:none'><div id=inner style='height:99px'></div></div></div>",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    host.flush().unwrap();
    let count = host.document().node_count();
    assert_eq!(host.scroll_content_extents.len(), count);
    for node in 0..count {
        let (expected_right, expected_bottom) = {
            let scene = host.page_scene.as_ref().unwrap();
            let document = host.document();
            let (mut expected_right, mut expected_bottom) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            let mut pending: Vec<usize> = document
                .get_node(node)
                .map(|n| n.children.clone())
                .unwrap_or_default();
            // The end margins of the node's own children count as well.
            for &child in &pending {
                if let (Some(border_box), Some(child_node)) =
                    (super::border_box_of(scene, child), document.get_node(child))
                {
                    let margin = child_node.layout().margin;
                    expected_right = expected_right.max(border_box.right + f64::from(margin.right));
                    expected_bottom =
                        expected_bottom.max(border_box.bottom + f64::from(margin.bottom));
                }
            }
            while let Some(index) = pending.pop() {
                if let Some(descendant) = super::border_box_of(scene, index) {
                    expected_right = expected_right.max(descendant.right);
                    expected_bottom = expected_bottom.max(descendant.bottom);
                }
                if let Some(n) = document.get_node(index) {
                    pending.extend(n.children.iter().copied());
                }
            }
            (expected_right, expected_bottom)
        };
        let (cached_right, cached_bottom) = host.scroll_content_extents[node]
            .map_or((f64::NEG_INFINITY, f64::NEG_INFINITY), |content| {
                (content.right, content.bottom)
            });
        assert_eq!(cached_right, expected_right, "right content of node {node}");
        assert_eq!(
            cached_bottom, expected_bottom,
            "bottom content of node {node}"
        );
        let geometry = host.box_geometry(node).unwrap();
        if let Some(geometry) = geometry {
            let padding = host
                .document()
                .get_node(node)
                .map(|n| n.layout().padding)
                .unwrap_or_default();
            let right = geometry
                .padding_box
                .right
                .max(expected_right + f64::from(padding.right));
            let bottom = geometry
                .padding_box
                .bottom
                .max(expected_bottom + f64::from(padding.bottom));
            assert_eq!(
                geometry.scroll_width,
                right - geometry.padding_box.left,
                "scroll width of node {node}"
            );
            assert_eq!(
                geometry.scroll_height,
                bottom - geometry.padding_box.top,
                "scroll height of node {node}"
            );
        }
    }
}

#[test]
fn scroll_extents_are_cached_per_flush_and_invalidated_by_flush() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<div id=o style='width:100px; height:50px'><div id=i style='height:200px'></div></div>",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    host.flush().unwrap();
    let before = host.scroll_content_extents.clone();
    assert_eq!(before.len(), host.document().node_count());
    let o = find_by_id(host.document(), "o");
    let first = host.box_geometry(o).unwrap().unwrap();
    for _ in 0..10 {
        let geometry = host.box_geometry(o).unwrap().unwrap();
        assert_eq!(geometry.scroll_width, first.scroll_width);
        assert_eq!(geometry.scroll_height, first.scroll_height);
    }
    assert_eq!(
        host.scroll_content_extents, before,
        "geometry reads must not recompute the cache"
    );
    let tall = host.document_mut().create_detached_element("div").unwrap();
    host.document_mut()
        .set_element_attribute(tall, "style", "height:400px")
        .unwrap();
    host.document_mut().append_child(o, tall).unwrap();
    host.flush().unwrap();
    let after = host.box_geometry(o).unwrap().unwrap();
    assert!(
        after.scroll_height > first.scroll_height,
        "expected growth, first {} then {}",
        first.scroll_height,
        after.scroll_height
    );
    assert_ne!(
        host.scroll_content_extents, before,
        "a flush must recompute the cache"
    );
}

#[test]
fn deep_offset_top_reads_through_cached_extents() {
    const DEPTH: usize = 150;
    let mut html = String::from("<div id=o0 style='position:relative'>");
    for i in 1..DEPTH {
        html.push_str(&format!("<div id=o{i}>"));
    }
    html.push_str("<div id=deep style='height:5px'>x</div>");
    for _ in 1..DEPTH {
        html.push_str("</div>");
    }
    html.push_str("</div>");
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        &html,
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let host = WptDocumentHost::new(setup, dir.path());
    let flushes = host.flushes.clone();
    let mut rt = DomRuntime::new(host).unwrap();
    let top = num(&mut rt, "document.getElementById('deep').offsetTop");
    assert!(top.is_finite(), "deep offsetTop did not resolve");
    assert_eq!(
        rt.evaluate(
            "document.getElementById('deep').offsetParent === document.getElementById('o0')"
        )
        .unwrap()
        .as_boolean(),
        Some(true)
    );
    assert_eq!(
        flushes.get(),
        1,
        "deep read must flush once, not per ancestor"
    );
}

/// An `innerHTML`-inserted `<style>` keeps the fragment parser's `@import`
/// expansion when the host reconciles at flush. Without expansion the import
/// stays opaque and the probe keeps height 0.
#[test]
fn inner_html_style_expands_leading_import() {
    let (dir, mut rt) = runtime("<div id=t></div>");
    std::fs::write(dir.path().join("imported.css"), "#t { height: 33px }").unwrap();
    rt.evaluate(r#"document.head.innerHTML = '<style>@import "imported.css";</style>';"#)
        .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        33.0
    );
}

#[test]
fn inner_html_media_import_preserves_namespace_supports() {
    let (dir, mut rt) = runtime("<div id=t></div>");
    std::fs::write(dir.path().join("imported.css"),
        "@namespace svg 'http://www.w3.org/2000/svg'; @supports selector(svg|rect) {#t {height:37px}}").unwrap();
    rt.evaluate(r#"document.head.innerHTML = '<style media="screen">@import "imported.css" screen;</style>';"#).unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        37.0
    );
    rt.evaluate("document.head.querySelector('style').setAttribute('media', 'print');")
        .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        0.0
    );
}

/// An SVG-namespace `<style>` connected by script reaches the cascade like the
/// fragment parser's `stylesheet_sources` projection, which keeps SVG styles.
#[test]
fn svg_namespace_style_connected_by_script_applies() {
    let (_dir, mut rt) = runtime("<div id=t></div>");
    rt.evaluate(
        "var s = document.createElementNS('http://www.w3.org/2000/svg', 'style');          s.textContent = '#t { height: 21px }'; document.body.appendChild(s);",
    )
    .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        21.0
    );
}

/// Author order follows tree order. A script-connected `<style>` inserted
/// before an existing sheet loses to it; appending the same buggy behavior
/// at the end of the author list would let the earlier sheet win instead.
#[test]
fn inserted_style_before_existing_sheet_follows_tree_order() {
    let (_dir, mut rt) = runtime("<style id=a>#t { height: 5px }</style><div id=t></div>");
    rt.evaluate(
        "var s = document.createElement('style'); s.textContent = '#t { height: 12px }';          var a = document.getElementById('a'); a.parentNode.insertBefore(s, a);",
    )
    .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        5.0
    );
}

/// The `DocumentHost` downcast hooks recover the concrete WPT host from a
/// runtime or a boxed trait object, with its mutated document.
#[test]
fn concrete_wpt_host_recovers_from_the_runtime() {
    use raikiri_js::runtime::DocumentHost;

    let (_dir, mut rt) = runtime("<div id=t></div>");
    rt.evaluate("document.getElementById('t').textContent = 'hi';")
        .unwrap();
    let host: WptDocumentHost = rt
        .try_into_host::<WptDocumentHost>()
        .unwrap_or_else(|_| panic!("expected the runtime to hold a WptDocumentHost"));
    let found = find_by_id(host.document(), "t");
    assert_eq!(
        host.document().element_text_content(found).as_deref(),
        Some("hi")
    );
    let (_dir, rt) = runtime("<div></div>");
    let mut boxed = rt.into_host();
    assert!(boxed.downcast_ref::<WptDocumentHost>().is_some());
    assert!(boxed.downcast_mut::<WptDocumentHost>().is_some());
    assert!(boxed.downcast::<WptDocumentHost>().is_ok());
}

#[test]
fn parsed_body_onload_and_inner_html_onclick_wire_handlers() {
    // Real parser path for raikiri-spike-4nhl.129.1: <body onload> from
    // parsed HTML fires on the window load event, and an innerHTML-inserted
    // onclick attribute dispatches.
    let (_dir, mut rt) = runtime("<body onload=\"window.fired = true\"><div id=t></div></body>");
    assert!(
        rt.evaluate("window.fired === undefined")
            .unwrap()
            .to_boolean()
    );
    let report = rt.run_document();
    assert_eq!(report.aborted, None, "{report:?}");
    assert!(rt.evaluate("window.fired === true").unwrap().to_boolean());
    rt.evaluate("document.body.innerHTML = '<div id=x onclick=\"window.n = 41\"></div>';")
        .unwrap();
    assert!(
        rt.evaluate(
            "document.getElementById('x').dispatchEvent(new Event('click')); window.n === 41"
        )
        .unwrap()
        .to_boolean()
    );
}

#[test]
fn fetch_script_serves_embedded_reftest_wait_when_common_is_missing() {
    let (_dir, root) = script_root();
    let mut host = host_at(&root.join("css/page"), &root);
    let source = host.fetch_script("file:///common/reftest-wait.js").unwrap();
    for expected in [
        "function takeScreenshot()",
        "function takeScreenshotDelayed(timeout)",
        "function failIfNot(condition, msg)",
        "classList.remove(\"reftest-wait\")",
    ] {
        assert!(
            source.contains(expected),
            "embedded reftest-wait.js should contain {expected:?}"
        );
    }
    // The disk copy wins when it exists: a future `/common` checkout change
    // takes effect without code churn.
    std::fs::create_dir_all(root.join("common")).unwrap();
    std::fs::write(root.join("common/reftest-wait.js"), "var custom = 1;").unwrap();
    assert_eq!(
        host.fetch_script("file:///common/reftest-wait.js").unwrap(),
        "var custom = 1;"
    );
}

#[test]
fn fetch_script_still_fails_closed_for_other_missing_common_files() {
    let (_dir, root) = script_root();
    let mut host = host_at(&root.join("css/page"), &root);
    let error = host
        .fetch_script("file:///common/no-such-helper.js")
        .unwrap_err();
    assert!(
        error.0.contains("no such file inside the WPT root"),
        "{error:?}"
    );
}

#[test]
fn reftest_wait_helper_removes_wait_and_reports_no_fetch_error() {
    // Genuine helper availability: the embedded script runs and clears the
    // class, so a live `reftest-wait` document does not fail closed on a
    // fetch error. Other missing files still report fetch errors (see the
    // test above), so this never suppresses a real failure.
    let html = "<html class=reftest-wait><head></head><body></body></html>";
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        html,
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut rt = DomRuntime::new(WptDocumentHost::new(setup, dir.path())).unwrap();
    let report = rt.run_document();
    assert!(
        report.fetch_errors.is_empty(),
        "no fetch errors without external scripts: {report:?}"
    );
    rt.evaluate(super::REFTEST_WAIT_JS).unwrap();
    rt.evaluate("takeScreenshot();").unwrap();
    let waiting = rt
        .evaluate("document.documentElement.classList.contains('reftest-wait')")
        .unwrap()
        .as_boolean();
    assert_eq!(waiting, Some(false));
}

#[test]
fn viewport_review_live_fetched_and_mutated_styles_use_requested_viewport() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sheet.css"),
        "@media screen and (width:100vw){html,body{margin:0}#t{width:50vw;height:25vh}}",
    )
    .unwrap();
    let setup = prepare_wpt_live_document(
        "<link rel=stylesheet href=sheet.css><div id=t></div>",
        800,
        600,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut rt = DomRuntime::new(WptDocumentHost::new(setup, dir.path())).unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetWidth"),
        400.0
    );
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        150.0
    );
    rt.evaluate(
        "document.head.innerHTML='<style>@import url(sheet.css) screen; #t{width:25vw}</style>'",
    )
    .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetWidth"),
        200.0
    );
    rt.evaluate("document.head.innerHTML='<style>#t{width:100px;height:10vh}</style>'")
        .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetWidth"),
        100.0
    );
    assert_eq!(
        num(&mut rt, "document.getElementById('t').offsetHeight"),
        60.0
    );
}

#[test]
fn viewport_review_live_logical_units_recompute_after_root_mode_changes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sheet.css"),
        "@media screen and (width:100vi){#external{width:50vi;height:50vb}}",
    )
    .unwrap();
    let setup=prepare_wpt_live_document("<link rel=stylesheet href=sheet.css><div id=external></div><div id=inline style='width:25vi;height:10vb'></div>",800,600,dir.path(),dir.path()).unwrap();
    let mut rt = DomRuntime::new(WptDocumentHost::new(setup, dir.path())).unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('external').offsetWidth"),
        400.0
    );
    assert_eq!(
        num(&mut rt, "document.getElementById('inline').offsetWidth"),
        200.0
    );
    rt.evaluate("document.documentElement.style.writingMode='vertical-rl'")
        .unwrap();
    assert_eq!(
        num(&mut rt, "document.getElementById('external').offsetWidth"),
        300.0
    );
    assert_eq!(
        num(&mut rt, "document.getElementById('external').offsetHeight"),
        400.0
    );
    assert_eq!(
        num(&mut rt, "document.getElementById('inline').offsetWidth"),
        150.0
    );
    assert_eq!(
        num(&mut rt, "document.getElementById('inline').offsetHeight"),
        80.0
    );
}

#[test]
fn live_flush_prepares_marker_images_and_discards_stale_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let file = std::fs::File::create(dir.path().join("marker.png")).unwrap();
    let mut encoder = png::Encoder::new(file, 8, 8);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&[255, 0, 0, 255].repeat(64))
        .unwrap();
    writer.finish().unwrap();
    let setup = prepare_wpt_live_document(
        r#"<style>.authored::marker{content:'custom'}</style>
        <li id=t style='list-style:inside url(marker.png)'>body</li>
        <li id=authored class=authored style='list-style:inside url(missing.png)'>body</li>
        <li id=invalid style="list-style:inside url('http://[')">body</li>"#,
        100,
        100,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    let item = find_by_id(host.document(), "t");
    assert!(host.document().list_marker_image(item).is_none());
    host.flush().unwrap();
    let image = host.document().list_marker_image(item).unwrap();
    assert_eq!((image.width, image.height), (8, 8));
    assert_eq!(image.rgba, [255, 0, 0, 255].repeat(64));
    for id in ["authored", "invalid"] {
        assert!(
            host.document()
                .list_marker_image(find_by_id(host.document(), id))
                .is_none()
        );
    }
    host.document_mut()
        .set_element_attribute(item, "style", "list-style:inside none")
        .unwrap();
    host.flush().unwrap();
    assert!(host.document().list_marker_image(item).is_none());
}

#[test]
fn live_flush_prepares_generated_content_images() {
    let dir = tempfile::tempdir().unwrap();
    let file = std::fs::File::create(dir.path().join("icon.png")).unwrap();
    let mut encoder = png::Encoder::new(file, 4, 2);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&[0, 0, 255, 255].repeat(8))
        .unwrap();
    writer.finish().unwrap();
    let setup = prepare_wpt_live_document(
        "<style>#t::before{content:url(icon.png)}</style><p id=t>body</p>",
        100,
        100,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    let p = find_by_id(host.document(), "t");
    let before = raikiri_style::PseudoElem::Before;
    host.flush().unwrap();
    let image = host.document().content_image(p, before, 0).unwrap();
    assert_eq!((image.width, image.height), (4, 2));
    assert_eq!(image.rgba, [0, 0, 255, 255].repeat(8));
    // A later flush prepares the image again rather than dropping it.
    host.flush().unwrap();
    assert!(host.document().content_image(p, before, 0).is_some());
}

#[test]
fn a_live_flush_lays_out_an_image_that_fails_to_load_as_broken() {
    let dir = tempfile::tempdir().unwrap();
    let setup = prepare_wpt_live_document(
        "<img src=\"missing.png\"><img src=\"\">",
        DEFAULT_REFTTEST_WIDTH,
        DEFAULT_REFTTEST_HEIGHT,
        dir.path(),
        dir.path(),
    )
    .unwrap();
    let mut host = WptDocumentHost::new(setup, dir.path());
    host.flush().unwrap();
}

/// A 1x1 green PNG, and the same bytes as a `data:` URL.
const GREEN_PNG_BYTES: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 96, 104, 96, 0, 0, 1, 4, 0,
    129, 112, 246, 199, 165, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
const GREEN_PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgaGAAAAEEAIFw9selAAAAAElFTkSuQmCC";

#[test]
fn load_image_decodes_data_and_checkout_images_and_rejects_the_rest() {
    let (_dir, root) = script_root();
    std::fs::write(root.join("css/page/broken.png"), "not a png").unwrap();
    let mut host = host_at(&root.join("css/page"), &root);
    host.load_image(GREEN_PNG).unwrap();
    std::fs::write(root.join("css/page/green.png"), GREEN_PNG_BYTES).unwrap();
    host.load_image(&file_url(&root.join("css/page/green.png")))
        .unwrap();
    host.load_image("file:///css/page/green.png").unwrap();
    for url in [
        file_url(&root.join("css/page/missing.png")),
        file_url(&root.join("css/page/broken.png")),
        "not a url".to_owned(),
    ] {
        assert!(host.load_image(&url).is_err(), "{url}");
    }
    // Without a checkout root, even an image that exists on disk is refused.
    let mut host = host_at(&root.join("css/page"), &root.join("no-such-root"));
    let error = host
        .load_image(&file_url(&root.join("css/page/green.png")))
        .unwrap_err();
    assert!(error.0.contains("the WPT root does not exist"), "{error:?}");
}

#[test]
fn image_pixels_decodes_the_images_load_image_accepts() {
    let (_dir, root) = script_root();
    std::fs::write(root.join("css/page/broken.png"), "not a png").unwrap();
    let mut host = host_at(&root.join("css/page"), &root);
    let pixels = host
        .image_pixels(GREEN_PNG, (300.0, 150.0))
        .expect("decoded pixels");
    assert_eq!(pixels.size, (1.0, 1.0));
    assert_eq!((pixels.image.width, pixels.image.height), (1, 1));
    assert_eq!(
        pixels.image.rgba,
        [0, 128, 0, 255],
        "the pixel is CSS green"
    );
    assert!(
        host.image_pixels(&file_url(&root.join("css/page/broken.png")), (300.0, 150.0))
            .is_none()
    );
    // An SVG with only an aspect ratio is contain-fitted into the default
    // size the canvas passes, not into the 300x150 default object size.
    std::fs::write(
        root.join("css/page/ratio.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><rect width="20" height="10" fill="lime"/></svg>"#,
    )
    .unwrap();
    let pixels = host
        .image_pixels(&file_url(&root.join("css/page/ratio.svg")), (100.0, 100.0))
        .expect("rasterized svg");
    assert_eq!(pixels.size, (100.0, 50.0));
    assert_eq!((pixels.image.width, pixels.image.height), (100, 50));
    // A fractional concrete size keeps its exact value; only the raster
    // rounds up to whole pixels.
    std::fs::write(
        root.join("css/page/ratio3.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10" fill="lime"/></svg>"#,
    )
    .unwrap();
    let pixels = host
        .image_pixels(&file_url(&root.join("css/page/ratio3.svg")), (100.0, 100.0))
        .expect("rasterized svg");
    assert_eq!(pixels.size, (100.0, 100.0 / 3.0));
    assert_eq!((pixels.image.width, pixels.image.height), (100, 34));
    let mut host = host_at(&root.join("css/page"), &root.join("no-such-root"));
    assert!(host.image_pixels(GREEN_PNG, (300.0, 150.0)).is_none());
}

#[test]
fn flush_resolves_against_a_base_element_added_after_the_parse() {
    let (_dir, root) = script_root();
    let page = raikiri::Url::from_file_path(root.join("css/page/t.html")).unwrap();
    let mut host = host_at(&root.join("css/page"), &root).with_page_url(page.clone());
    let document = host.document_mut();
    let head = (0..document.node_count())
        .find(|&index| {
            document
                .get_node(index)
                .is_some_and(|node| node.tag_name() == Some("head"))
        })
        .unwrap();
    let base = document.append_element(Some(head), "base", None::<&str>);
    document
        .set_element_attribute(base, "href", "../../resources/")
        .unwrap();
    host.flush().unwrap();
    assert_eq!(
        host.setup.document_base_url,
        Some(raikiri::Url::from_directory_path(root.join("resources")).unwrap())
    );
    // The document URL itself does not move with the base.
    assert_eq!(host.document_url(), Some(page.to_string()));

    host.document_mut()
        .remove_element_attribute(base, "href")
        .unwrap();
    host.flush().unwrap();
    assert_eq!(host.setup.document_base_url, Some(page));
}

#[test]
fn an_overflowing_scroll_container_takes_focus() {
    let (_dir, mut rt) = runtime(
        "<div id=scroller style='overflow:auto;height:50px'><div style='height:200px'></div></div>\
         <div id=clipped style='overflow:hidden;height:50px'><div style='height:200px'></div></div>\
         <div id=short style='overflow:scroll;height:50px'></div>",
    );
    let focused = text(
        &mut rt,
        "['clipped', 'short', 'scroller'].map(function (id) {\
           document.getElementById(id).focus(); return document.activeElement.id;\
         }).join()",
    );
    assert_eq!(focused, ",,scroller");
}

#[test]
fn scroll_into_view_aligns_the_viewport_with_the_element() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style><div style='height:2000px'></div>\
         <div id=target style='height:50px'></div><div style='height:2000px'></div>",
    );
    let offsets = text(
        &mut rt,
        "var t = document.getElementById('target'); t.scrollIntoView();\
         var start = scrollY; t.scrollIntoView(false);\
         start + ',' + scrollY",
    );
    let height = f64::from(DEFAULT_REFTTEST_HEIGHT);
    assert_eq!(offsets, format!("2000,{}", 2050.0 - height));
}

#[test]
fn viewport_scrolling_stops_at_the_bottom_of_the_content() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style><div style='height:2000px'></div>\
         <div style='position:fixed;top:5000px;height:10px'></div>",
    );
    let offset = text(&mut rt, "scrollTo(0, 99999); scrollX + ',' + scrollY");
    let height = f64::from(DEFAULT_REFTTEST_HEIGHT);
    assert_eq!(offset, format!("0,{}", 2000.0 - height));
}

#[test]
fn a_right_to_left_root_scrolls_to_negative_offsets() {
    let (_dir, mut rt) = runtime(
        "<html dir=rtl><style>body{margin:0}</style>\
         <div id=wide style='width:3000px;height:10px'></div></html>",
    );
    let offsets = text(
        &mut rt,
        "var left = document.getElementById('wide').getBoundingClientRect().left;\
         scrollTo(99999, 0); var high = scrollX; scrollTo(-99999, 0);\
         left + ',' + high + ',' + scrollX",
    );
    let width = f64::from(DEFAULT_REFTTEST_WIDTH);
    assert_eq!(offsets, format!("{},0,{}", width - 3000.0, width - 3000.0));
}

#[test]
fn the_viewport_scrolling_area_reaches_descendant_margin_edges() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div style='position:absolute;top:0;height:1000px;margin-bottom:500px'></div>",
    );
    let offset = text(&mut rt, "scrollTo(0, 99999); String(scrollY)");
    let height = f64::from(DEFAULT_REFTTEST_HEIGHT);
    assert_eq!(offset, format!("{}", 1500.0 - height));
}

#[test]
fn a_fixed_box_inside_a_transformed_ancestor_counts_toward_the_scrolling_area() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div style='transform:translateX(0)'>\
         <div style='position:fixed;top:3000px;height:10px'></div></div>",
    );
    let offset = text(&mut rt, "scrollTo(0, 99999); String(scrollY)");
    let height = f64::from(DEFAULT_REFTTEST_HEIGHT);
    assert_eq!(offset, format!("{}", 3010.0 - height));
}

#[test]
fn scroll_into_view_moves_the_viewport_for_a_fixed_box_inside_a_transform() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div style='transform:translateX(0)'>\
         <div id='contained' style='position:fixed;top:2000px;height:10px'></div></div>\
         <div id='pinned' style='position:fixed;top:1500px;height:10px'></div>\
         <div style='height:3000px'></div>",
    );
    let offsets = text(
        &mut rt,
        "document.getElementById('pinned').scrollIntoView(); var pinned = scrollY;\
         document.getElementById('contained').scrollIntoView();\
         pinned + ' ' + scrollY",
    );
    assert_eq!(offsets, "0 2000");
}

#[test]
fn a_containing_block_above_a_fixed_box_does_not_release_a_fixed_ancestor() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div style='position:fixed;top:0;height:10px'>\
         <div style='transform:translateX(0)'>\
         <div id='target' style='position:fixed;top:2000px;height:10px'></div></div></div>\
         <div style='height:3000px'></div>",
    );
    let offset = text(
        &mut rt,
        "document.getElementById('target').scrollIntoView(); String(scrollY)",
    );
    assert_eq!(offset, "0");
}

#[test]
fn a_translated_descendant_extends_the_scrolling_area_and_scroll_height() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div id='box' style='height:100px;overflow:hidden'>\
         <div style='height:50px;transform:translateY(400px)'></div></div>\
         <div style='height:10px;transform:translateY(3000px)'></div>",
    );
    let metrics = text(
        &mut rt,
        "var box = document.getElementById('box');\
         scrollTo(0, 99999); box.scrollHeight + ' ' + scrollY",
    );
    let height = f64::from(DEFAULT_REFTTEST_HEIGHT);
    assert_eq!(metrics, format!("450 {}", 3110.0 - height));
}

#[test]
fn a_relatively_offset_box_counts_once_toward_the_scrolling_area() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div id='box' style='position:relative;top:2000px;height:10px'></div>",
    );
    let metrics = text(
        &mut rt,
        "scrollTo(0, 99999);\
         document.getElementById('box').getBoundingClientRect().top + scrollY + ' ' + scrollY",
    );
    let height = f64::from(DEFAULT_REFTTEST_HEIGHT);
    assert_eq!(metrics, format!("2000 {}", 2010.0 - height));
}

#[test]
fn rotated_descendants_add_their_bounding_box_in_the_container_space() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div id='moved' style='height:100px;overflow:hidden;transform:translateY(100px)'>\
         <div style='height:300px'></div></div>\
         <div id='turned' style='height:100px;width:400px;overflow:hidden'>\
         <div style='width:400px;height:10px;transform:rotate(90deg)'></div></div>",
    );
    let metrics = text(
        &mut rt,
        "document.getElementById('moved').scrollHeight + ' ' +\
         document.getElementById('turned').scrollHeight",
    );
    // The 400x10 box turns about its center, 5px below the container's top,
    // and then reaches 200px below that center.
    assert_eq!(metrics, "300 205");
}

#[test]
fn generated_boxes_in_a_paragraph_extend_the_scroll_size_and_area() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0;line-height:20px}\
         #box::before{content:'';display:inline}\
         #box::after{content:'';display:block;height:2500px}</style>\
         <div id='box' style='height:100px;overflow:hidden'>text</div>",
    );
    let metrics = text(
        &mut rt,
        "scrollTo(0, 99999); document.getElementById('box').scrollHeight + ' ' + scrollY",
    );
    let height = f64::from(DEFAULT_REFTTEST_HEIGHT);
    assert_eq!(metrics, format!("2520 {}", 2520.0 - height));
}

#[test]
fn generated_floats_and_items_extend_the_scroll_size_and_area() {
    // The `::after` of a block container with block children floats among
    // them below the first child; the one of a flex container is its item.
    // The one of a table is a block in an anonymous cell. Chromium gives
    // each box a scroll height that reaches the bottom of the pseudo-element.
    for (container, after, height) in [
        ("", "float:left;width:10px;height:2500px", 2520),
        ("display:flex;", "width:10px;height:2500px", 2500),
        (
            "display:table;width:100px;",
            "display:block;height:2500px",
            2520,
        ),
    ] {
        let (_dir, mut rt) = runtime(&format!(
            "<style>body{{margin:0;line-height:20px}}\
             #box::after{{content:'';{after}}}</style>\
             <div id='box' style='{container}height:100px;overflow:hidden'><div>t</div></div>"
        ));
        let metrics = text(
            &mut rt,
            "String(document.getElementById('box').scrollHeight)",
        );
        assert_eq!(metrics, height.to_string(), "{container}");
    }
}

#[test]
fn absolutely_positioned_generated_boxes_extend_the_scroll_size_of_their_containing_block() {
    // The box of an absolutely positioned `::after` is placed against its
    // containing block: the scroller itself, or, for the pseudo-element of
    // a child with block children or of an inline element, still the
    // scroller. Chromium gives the scroller a scroll size of 330 by 2050.
    for (owner, content) in [
        ("#box", "<div>t</div>"),
        (
            "#inner",
            "<div id='inner' style='margin:5px'><div>t</div></div>",
        ),
        ("#s", "t <span id='s'>A</span>"),
    ] {
        let (_dir, mut rt) = runtime(&format!(
            "<style>body{{margin:0;line-height:20px}}\
             {owner}::after{{content:'';position:absolute;top:50px;left:30px;width:300px;height:2000px}}</style>\
             <div id='box' style='position:relative;width:100px;height:100px;overflow:hidden'>{content}</div>"
        ));
        let metrics = text(
            &mut rt,
            "var box = document.getElementById('box'); box.scrollWidth + ' ' + box.scrollHeight",
        );
        assert_eq!(metrics, "330 2050", "{owner}");
    }
}

#[test]
fn the_generated_float_of_an_inline_element_extends_the_scroll_size_from_its_paragraph() {
    // The float of the `::before` of the span is a float of the paragraph of
    // the box: too wide for the rest of the first line, it starts at the
    // left of the next line, whatever the span's place on the line.
    // Chromium gives the box a scroll size of 300 by 2520.
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0;line-height:20px}\
         #s::before{content:'';float:left;width:300px;height:2500px}</style>\
         <div id='box' style='width:100px;height:100px;overflow:hidden'>XXXX <span id='s'>A</span></div>",
    );
    let metrics = text(
        &mut rt,
        "var box = document.getElementById('box'); box.scrollWidth + ' ' + box.scrollHeight",
    );
    assert_eq!(metrics, "300 2520");
}

#[test]
fn the_generated_float_of_an_inline_element_in_an_anonymous_cell_sits_below_the_row() {
    // The span's paragraph is an anonymous cell below a 30px row: its float
    // reaches 2530px down, as Chromium gives the scroll height of the box.
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0;line-height:20px}\
         #s::before{content:'';float:left;width:10px;height:2500px}</style>\
         <div id='box' style='width:100px;height:100px;overflow:hidden'>\
         <div style='display:table;width:100px'><div style='display:table-row'>\
         <div style='display:table-cell;height:30px'></div></div><span id='s'>A</span></div></div>",
    );
    let metrics = text(
        &mut rt,
        "var box = document.getElementById('box'); box.scrollWidth + ' ' + box.scrollHeight",
    );
    assert_eq!(metrics, "100 2530");
}

#[test]
fn a_generated_float_that_overflows_to_the_start_adds_no_scroll_size() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}\
         #box::before{content:'';float:right;width:2000px;height:10px}</style>\
         <div id='box' style='width:100px;height:100px;overflow:hidden'></div>",
    );
    let metrics = text(
        &mut rt,
        "var box = document.getElementById('box'); box.scrollWidth + ' ' + box.scrollHeight",
    );
    assert_eq!(metrics, "100 100");
}

#[test]
fn a_transformed_generated_box_extends_the_scroll_size_where_it_is_drawn() {
    let style = "<style>body{margin:0;line-height:20px}\
         #box::before{content:'x';display:inline-block;TRANSFORM}</style>\
         <div id='box' style='height:100px;overflow:hidden'>text</div>";
    let scroll_height = |transform: &str| {
        let (_dir, mut rt) = runtime(&style.replace("TRANSFORM", transform));
        text(
            &mut rt,
            "String(document.getElementById('box').scrollHeight)",
        )
    };
    let moved: f64 = scroll_height("transform:translateY(3000px)")
        .parse()
        .expect("scroll height");
    assert!(moved > 3000.0, "translated box at {moved}");
    // A singular transform draws nothing, so the box adds nothing either.
    assert_eq!(
        scroll_height("transform:translateY(3000px) scale(0)"),
        "100"
    );
}

#[test]
fn boxes_a_singular_transform_hides_add_only_their_layout_box() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div id='box' style='height:100px;overflow:hidden'>\
         <div style='height:500px;transform:scale(0)'><div style='height:900px'></div></div></div>",
    );
    let height = text(
        &mut rt,
        "String(document.getElementById('box').scrollHeight)",
    );
    // The hidden child adds where layout put it, but none of its content.
    assert_eq!(height, "500");
}

#[test]
fn a_hidden_scroll_container_keeps_its_own_scroll_height() {
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div style='transform:scale(0)'>\
         <div id='box' style='height:100px;overflow:hidden'>\
         <div style='height:500px'></div></div></div>",
    );
    let height = text(
        &mut rt,
        "String(document.getElementById('box').scrollHeight)",
    );
    assert_eq!(height, "500");
}

#[test]
fn a_hidden_scroll_container_follows_the_motions_inside_the_hidden_subtree() {
    let scroll_height = |inner: &str| {
        let (_dir, mut rt) = runtime(&format!(
            "<style>body{{margin:0}}</style>\
             <div style='transform:scale(0)'>\
             <div id='box' style='height:100px;overflow:hidden'>{inner}</div></div>"
        ));
        text(
            &mut rt,
            "String(document.getElementById('box').scrollHeight)",
        )
    };
    // Transforms and relative offsets inside the hidden subtree still move
    // the boxes that make up the scroll size.
    assert_eq!(
        scroll_height("<div style='height:50px;transform:translateY(400px)'></div>"),
        "450"
    );
    assert_eq!(
        scroll_height("<div style='height:50px;position:relative;top:300px'></div>"),
        "350"
    );
    assert_eq!(
        scroll_height(
            "<div style='height:50px;transform:translateY(200px)'>\
             <div style='height:50px;transform:translateY(400px)'></div></div>"
        ),
        "650"
    );
    // A box its own singular transform hides adds nothing there either.
    assert_eq!(
        scroll_height("<div style='height:50px;transform:translateY(3000px) scale(0)'></div>"),
        "100"
    );
    // Its descendants still make its own scroll size.
    let (_dir, mut rt) = runtime(
        "<style>body{margin:0}</style>\
         <div style='transform:scale(0)'>\
         <div id='box' style='height:100px;overflow:hidden;transform:scale(0)'>\
         <div style='height:50px;transform:translateY(400px)'></div></div></div>",
    );
    let height = text(
        &mut rt,
        "String(document.getElementById('box').scrollHeight)",
    );
    assert_eq!(height, "450");
}

#[test]
fn a_singular_root_transform_keeps_scroll_sizes_inside_it() {
    let (_dir, mut rt) = runtime(
        "<style>html{transform:scale(0)}body{margin:0}</style>\
         <div id='box' style='height:100px;overflow:hidden'>\
         <div style='height:50px;transform:translateY(400px)'></div></div>",
    );
    let height = text(
        &mut rt,
        "String(document.getElementById('box').scrollHeight)",
    );
    assert_eq!(height, "450");
}

#[test]
fn inverse_undoes_an_affine_transform_and_refuses_a_singular_one() {
    use raikiri_traits::PaintTransform;
    let transform = PaintTransform::new(2.0, 0.0, 1.0, 4.0, 10.0, -6.0);
    let undone = super::inverse(transform).unwrap() * transform;
    assert_eq!(undone.apply((3.0, 5.0)), (3.0, 5.0));
    assert!(super::inverse(PaintTransform::new(1.0, 2.0, 2.0, 4.0, 0.0, 0.0)).is_none());
}

#[test]
fn the_root_transform_moves_the_scrolling_area_and_a_singular_one_empties_it() {
    let (_dir, mut rt) = runtime(
        "<style>html{transform:translateY(2000px)}body{margin:0}</style>\
         <div style='height:3000px'></div>",
    );
    // The content is taller than the page, so the moved canvas ends at the
    // translation plus the content height whatever the root boxes measure.
    let offset = text(&mut rt, "scrollTo(0, 99999); String(scrollY)");
    assert_eq!(offset, "4400");
    let (_dir, mut rt) = runtime(
        "<style>html{transform:scale(0)}body{margin:0}</style>\
         <div style='height:3000px'></div>",
    );
    let offset = text(&mut rt, "scrollTo(0, 99999); String(scrollY)");
    assert_eq!(offset, "0");
}

#[test]
fn document_write_parses_markup_after_the_script_with_the_real_parser() {
    let (_dir, mut rt) = runtime(
        "<div id='out'><script>document.write(Array(4).join('&#x2685;'), '<b>bold</b>',\
         '<script>document.write(\"[\" + document.currentScript.parentNode.id + \"]\")<\\/script>')\
         </script></div>",
    );
    let report = rt.run_document();
    assert!(report.uncaught_errors.is_empty(), "{report:?}");
    let written = text(
        &mut rt,
        "Array.from(document.getElementById('out').childNodes, function (n) { \
             return n.nodeName === 'SCRIPT' ? 'script' : n.textContent; \
         }).join('|')",
    );
    assert_eq!(written, "script|\u{2685}\u{2685}\u{2685}|bold|script|[out]");
}

#[test]
fn fragment_parser_budget_counts_templates_and_keeps_live_arena_unchanged() {
    use raikiri_js::runtime::FragmentParseError;
    let dir = tempfile::tempdir().unwrap();
    let mut host = host_at(dir.path(), dir.path());
    let before = host.document().node_count();
    for (markup, count) in [("<b>x</b>", 2), ("<template>x</template>", 3)] {
        assert!(
            host.parse_fragment_with_budget("div", "http://www.w3.org/1999/xhtml", markup, count)
                .is_ok()
        );
        assert!(matches!(
            host.parse_fragment_with_budget(
                "div",
                "http://www.w3.org/1999/xhtml",
                markup,
                count - 1
            ),
            Err(FragmentParseError::Nodes)
        ));
    }
    assert_eq!(host.document().node_count(), before);
}

#[test]
fn legacy_fragment_entry_preserves_input_byte_errors_and_live_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = host_at(dir.path(), dir.path());
    let before = host.document().node_count();
    let fragment = host
        .parse_fragment("div", "http://www.w3.org/1999/xhtml", "<b>ok</b>")
        .unwrap();
    assert!(fragment.node_count() > 3);
    let cap = raikiri_traits::RenderLimits::default()
        .max_input_bytes
        .unwrap();
    let markup = "x".repeat(usize::try_from(cap).unwrap() + 1);
    let error = host
        .parse_fragment("div", "http://www.w3.org/1999/xhtml", &markup)
        .unwrap_err();
    assert!(error.0.contains("InputBytes"), "{error:?}");
    assert_eq!(host.document().node_count(), before);
}

#[test]
fn cssom_edits_relayout_from_current_sources_without_changing_dom_text() {
    let (_dir, mut rt) = runtime("<style id=s>#t { height: 5px }</style><div id=t></div>");
    rt.evaluate(
        "var s=document.getElementById('s'), t=document.getElementById('t'); \
        var original=s.firstChild, sheet=s.sheet, rule=sheet.cssRules[0]; \
        rule.style.height='17px';",
    )
    .unwrap();
    assert_eq!(num(&mut rt, "t.offsetHeight"), 17.0);
    assert!(
        rt.evaluate(
            "s.firstChild===original && original.parentNode===s && \
        s.textContent==='#t { height: 5px }'"
        )
        .unwrap()
        .to_boolean()
    );
    rt.evaluate("sheet.deleteRule(0);").unwrap();
    assert_eq!(num(&mut rt, "t.offsetHeight"), 0.0);
    rt.evaluate("sheet.insertRule('#t { height: 23px }');")
        .unwrap();
    assert_eq!(num(&mut rt, "t.offsetHeight"), 23.0);
    rt.evaluate("original.data='#t { height: 11px }'; rule.style.height='99px';")
        .unwrap();
    assert_eq!(num(&mut rt, "t.offsetHeight"), 11.0);
    rt.evaluate(
        "var empty=document.createElement('style'); document.head.appendChild(empty); \
        empty.sheet.insertRule('#t { height: 29px }');",
    )
    .unwrap();
    assert_eq!(num(&mut rt, "t.offsetHeight"), 29.0);
    assert_eq!(text(&mut rt, "empty.textContent"), "");
}

/// A scroll container's scrolling area takes in where layout put each of its
/// in-flow children (floats included), before their transforms and relative
/// or sticky offsets move them, with their end margins; an absolutely
/// positioned child adds only where it is drawn, and a grandchild only where
/// it is drawn. The expected sizes are Chromium's.
#[test]
fn scroll_sizes_take_in_where_layout_put_in_flow_children() {
    let cases: &[(&str, (u32, u32))] = &[
        (
            "<div style='height:500px;transform:scale(0)'><div style='height:900px'></div></div>",
            (100, 500),
        ),
        (
            "<div style='height:500px;transform:translateY(-1000px)'></div>",
            (100, 500),
        ),
        (
            "<div style='height:500px;transform:scale(0.1)'></div>",
            (100, 500),
        ),
        (
            "<div style='height:500px;position:relative;top:-1000px'></div>",
            (100, 500),
        ),
        (
            "<div style='height:50px;width:500px;position:relative;left:-1000px'></div>",
            (500, 100),
        ),
        (
            "<div style='position:absolute;height:500px;transform:scale(0)'></div>",
            (100, 100),
        ),
        (
            "<div style='height:200px;margin-bottom:300px;transform:translateY(-1000px)'></div>",
            (100, 500),
        ),
        (
            "<div style='height:200px;margin-bottom:300px'></div>",
            (100, 500),
        ),
        (
            "<div><div style='height:500px;transform:translateY(-1000px)'></div></div>",
            (100, 500),
        ),
        (
            "<div style='float:left;width:10px;height:500px;transform:translateY(-1000px)'></div>",
            (100, 500),
        ),
        (
            "<div style='width:500px;height:10px;transform:translateX(-1000px)'></div>",
            (500, 100),
        ),
        (
            "<div style='height:500px;position:sticky;top:-1000px'></div>",
            (100, 500),
        ),
        (
            "<div style='height:50px;position:relative;top:450px'></div>",
            (100, 500),
        ),
        (
            "<div style='height:0'><div style='height:500px;transform:translateY(-1000px)'></div></div>",
            (100, 100),
        ),
        (
            "<div style='height:0'><div style='height:500px;position:relative;top:-1000px'></div></div>",
            (100, 100),
        ),
        (
            "<div style='height:0;transform:translateY(-1000px)'><div style='height:500px'></div></div>",
            (100, 100),
        ),
        (
            "<div style='height:0;transform:scale(0)'><div style='height:500px'></div></div>",
            (100, 100),
        ),
        (
            "<div style='height:0'><div style='height:200px;margin-bottom:300px'></div></div>",
            (100, 200),
        ),
        (
            "<div style='position:absolute;top:0;height:0'><div style='height:500px;transform:translateY(-1000px)'></div></div>",
            (100, 100),
        ),
        (
            "<div style='height:0;position:relative;top:-1000px'><div style='height:500px'></div></div>",
            (100, 100),
        ),
        (
            "<span style='position:relative;top:-1000px'>x</span><div style='height:0'></div>",
            (100, 100),
        ),
        (
            "<div style='width:200px;height:10px;margin-right:300px;transform:translateX(-1000px)'></div>",
            (500, 100),
        ),
        (
            "<div style='float:left;width:200px;height:10px;margin-right:300px'></div>",
            (500, 100),
        ),
        (
            "<div style='display:contents'><div style='height:500px;transform:translateY(-1000px)'></div></div>",
            (100, 500),
        ),
        (
            "<style>#box::after{content:'';display:block;height:500px;transform:translateY(-1000px)}</style>",
            (100, 500),
        ),
        (
            "<span></span><div style='height:500px;transform:translateY(-1000px)'></div>",
            (100, 500),
        ),
        (
            "<div style='display:none;position:relative;top:-1000px'></div>",
            (100, 100),
        ),
        // Negative end margins pull the reach in, even past the border
        // box, as in Chromium.
        (
            "<div style='width:500px;height:10px;margin-right:-500px;transform:translateX(-1000px)'></div>",
            (100, 100),
        ),
        (
            "<div style='width:500px;height:10px;margin-right:-200px;transform:translateX(-1000px)'></div>",
            (300, 100),
        ),
        (
            "<div style='width:500px;height:10px;margin-right:-200px;position:relative;left:-1000px'></div>",
            (300, 100),
        ),
        (
            "<div style='width:500px;height:500px;margin-bottom:-200px;position:relative;top:-1000px'></div>",
            (500, 300),
        ),
        (
            "<div style='width:500px;height:500px;margin-bottom:-700px;transform:translateY(-1000px)'></div>",
            (500, 100),
        ),
    ];
    for (inner, (width, height)) in cases {
        let (_dir, mut rt) = runtime(&format!(
            "<style>body{{margin:0}}</style>\
             <div id='box' style='height:100px;width:100px;overflow:hidden;position:relative'>{inner}</div>"
        ));
        let size = text(
            &mut rt,
            "(b => b.scrollWidth + 'x' + b.scrollHeight)(document.getElementById('box'))",
        );
        assert_eq!(size, format!("{width}x{height}"), "{inner}");
    }
}
