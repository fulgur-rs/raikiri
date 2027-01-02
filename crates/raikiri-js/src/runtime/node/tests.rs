use boa_engine::JsString;
use boa_engine::property::Attribute;

use super::super::interfaces::wrap;
use super::super::test_host::StubHost;
use super::super::webidl::with_state;
use super::super::{DomRuntime, RuntimeError};

fn rt() -> DomRuntime {
    let (host, ..) = StubHost::page();
    DomRuntime::new(host).unwrap()
}

/// [`rt`] plus the fixture page's `<body>` arena index, for tests that build
/// non-element nodes directly against the document.
fn rt_with_body() -> (DomRuntime, usize) {
    let (host, _, _, body) = StubHost::page();
    (DomRuntime::new(host).unwrap(), body)
}

fn ok(rt: &mut DomRuntime, src: &str) {
    assert!(
        rt.evaluate(src).unwrap().to_boolean(),
        "expected true: {src}"
    );
}

/// Expose the node at `index` to scripts as global `name`.
fn expose(rt: &mut DomRuntime, name: &str, index: usize) {
    let object = wrap(rt.context_mut(), index).unwrap();
    rt.context_mut()
        .register_global_property(JsString::from(name), object, Attribute::all())
        .unwrap();
}

/// One extra node of every kind `Node`/`Element` cover, added under `body`:
/// a text node, a comment, a processing instruction, a template's detached
/// content-fragment root, and a foreign (SVG) element.
struct OtherKinds {
    text: usize,
    comment: usize,
    pi: usize,
    fragment: usize,
    svg: usize,
}

fn other_kinds(rt: &mut DomRuntime, body: usize) -> OtherKinds {
    with_state(rt.context_mut(), |s| {
        let doc = s.host.document_mut();
        let text = doc.append_text(body, "hi");
        let comment = doc.append_comment(Some(body), "note");
        let pi = doc.append_processing_instruction(Some(body), "target", "data");
        let template = doc.create_detached_element("template").unwrap();
        doc.append_child(body, template).unwrap();
        let fragment = doc.allocate_template_fragment_root(template);
        let svg = doc.create_detached_element("svg").unwrap();
        doc.set_element_namespace(svg, Some("http://www.w3.org/2000/svg".into()));
        doc.append_child(body, svg).unwrap();
        OtherKinds {
            text,
            comment,
            pi,
            fragment,
            svg,
        }
    })
    .unwrap()
}

#[test]
fn wrappers_are_identical_and_keep_expandos() {
    let mut rt = rt();
    ok(&mut rt, "document.body === document.body");
    rt.evaluate("document.body.marker = 'm';").unwrap();
    ok(&mut rt, "document.querySelector('body').marker === 'm'");
    ok(
        &mut rt,
        "document.body instanceof HTMLElement && document.body.parentNode === document.documentElement",
    );
    ok(
        &mut rt,
        "document.documentElement.parentNode === document && document.parentNode === null",
    );
    ok(&mut rt, "document.documentElement.parentElement === null");
}

#[test]
fn create_append_and_attributes_round_trip() {
    let mut rt = rt();
    rt.evaluate("var d = document.createElement('DIV'); d.setAttribute('id', 't'); document.body.appendChild(d);").unwrap();
    ok(
        &mut rt,
        "document.getElementById('t') === d && d.tagName === 'DIV' && d.localName === 'div'",
    );
    ok(
        &mut rt,
        "d.nodeName === 'DIV' && d.nodeType === 1 && d.id === 't'",
    );
    ok(
        &mut rt,
        "d.hasAttribute('id') && d.getAttribute('missing') === null",
    );
    rt.evaluate("d.removeAttribute('id');").unwrap();
    ok(&mut rt, "document.getElementById('t') === null");
    ok(&mut rt, "document.getElementById('') === null");
}

#[test]
fn text_content_reads_and_replaces_descendants() {
    let mut rt = rt();
    rt.evaluate(
        "var p = document.createElement('p'); document.body.appendChild(p); p.textContent = 'ab';",
    )
    .unwrap();
    ok(
        &mut rt,
        "p.textContent === 'ab' && document.body.textContent === 'ab'",
    );
    ok(&mut rt, "document.textContent === null");
}

#[test]
fn text_content_covers_text_nodes_null_clear_and_document_no_op() {
    let (mut rt, body) = rt_with_body();
    let k = other_kinds(&mut rt, body);
    expose(&mut rt, "text", k.text);
    // Text.textContent getter (the `NodeKind::Text` arm).
    ok(&mut rt, "text.textContent === 'hi'");
    // Document.textContent has no setter effect (DOM §4.4 step 1: only
    // DocumentFragment / Element / Attr / CharacterData accept a write).
    rt.evaluate("document.textContent = 'ignored';").unwrap();
    ok(&mut rt, "document.textContent === null");
    // A `null` argument clears the element (`LegacyNullToEmptyString`-like).
    rt.evaluate("var p = document.createElement('p'); document.body.appendChild(p); p.textContent = 'ab'; p.textContent = null;").unwrap();
    ok(&mut rt, "p.textContent === ''");
}

#[test]
fn class_list_add_remove_toggle_contains() {
    let mut rt = rt();
    rt.evaluate("var b = document.body; b.classList.add('x', 'y'); b.classList.remove('x');")
        .unwrap();
    ok(
        &mut rt,
        "b.getAttribute('class') === 'y' && b.classList.contains('y') && !b.classList.contains('x')",
    );
    ok(
        &mut rt,
        "b.classList.toggle('z') === true && b.classList.toggle('z') === false",
    );
    ok(&mut rt, "b.classList === b.classList");
    ok(
        &mut rt,
        "try { b.classList.add('a b'); false } catch (e) { e instanceof DOMException && e.name === 'InvalidCharacterError' }",
    );
    ok(
        &mut rt,
        "try { b.classList.add(''); false } catch (e) { e.name === 'SyntaxError' }",
    );
}

#[test]
fn class_list_toggle_force_argument_short_circuits_without_writing() {
    let mut rt = rt();
    rt.evaluate("var b = document.body; b.classList.add('y');")
        .unwrap();
    // `force` already matches the current membership: no attribute write, `want` returned as-is.
    ok(&mut rt, "b.classList.toggle('y', true) === true");
    ok(&mut rt, "b.classList.toggle('q', false) === false");
    ok(&mut rt, "b.getAttribute('class') === 'y'");
}

#[test]
fn class_list_function_lengths_reflect_webidl_arity() {
    let mut rt = rt();
    // `add`/`remove` take a variadic token list (WebIDL length excludes it);
    // `contains`/`toggle` have one mandatory argument.
    ok(&mut rt, "document.body.classList.add.length === 0");
    ok(&mut rt, "document.body.classList.remove.length === 0");
    ok(&mut rt, "document.body.classList.contains.length === 1");
    ok(&mut rt, "document.body.classList.toggle.length === 1");
}

#[test]
fn hierarchy_and_name_errors_are_dom_exceptions() {
    let mut rt = rt();
    ok(
        &mut rt,
        "try { document.createElement('1bad'); false } catch (e) { e.name === 'InvalidCharacterError' }",
    );
    ok(
        &mut rt,
        "try { document.body.appendChild(document.documentElement); false } catch (e) { e.name === 'HierarchyRequestError' }",
    );
    ok(
        &mut rt,
        "try { document.body.appendChild({}); false } catch (e) { e instanceof TypeError }",
    );
}

#[test]
fn append_child_rejects_non_element_parents_and_document_children() {
    let (mut rt, body) = rt_with_body();
    let k = other_kinds(&mut rt, body);
    expose(&mut rt, "text", k.text);
    // `parent_ok` is false: a Text node cannot receive children.
    ok(
        &mut rt,
        "try { text.appendChild(document.createElement('i')); false } catch (e) { e.name === 'HierarchyRequestError' }",
    );
    // `child_is_document` is true: a Document can never be inserted as a child.
    ok(
        &mut rt,
        "try { document.body.appendChild(document); false } catch (e) { e.name === 'HierarchyRequestError' }",
    );
    ok(
        &mut rt,
        "var e = document.createElement('em'); document.body.appendChild(e) === e",
    );
}

#[test]
fn attribute_names_are_validated_as_dom_exceptions() {
    let mut rt = rt();
    rt.evaluate("var d = document.createElement('div');")
        .unwrap();
    ok(
        &mut rt,
        "try { d.setAttribute('bad name', 'x'); false } catch (e) { e instanceof DOMException && e.name === 'InvalidCharacterError' }",
    );
    // DOM "valid attribute local name" only excludes whitespace, NULL, `/`,
    // `>` and `=`, so a digit-leading or `@` name is accepted.
    ok(
        &mut rt,
        "d.setAttribute('1ok', 'a'); d.setAttribute('data@x', 'b'); \
         d.getAttribute('1ok') === 'a' && d.getAttribute('data@x') === 'b'",
    );
    // DOM §4.9: `removeAttribute` never validates its argument -- it looks
    // an attribute up by name and removes it if found, so a syntactically
    // invalid name is simply never found. Unlike `setAttribute`, this is a
    // silent no-op, not a `DOMException`.
    ok(&mut rt, "d.removeAttribute('bad name') === undefined");
}

#[test]
fn element_member_on_non_element_is_type_error_not_panic() {
    let mut rt = rt();
    let err = rt.evaluate("Element.prototype.getAttribute.call(document, 'x')");
    assert!(
        matches!(err, Err(RuntimeError::JavaScript(ref m)) if m.contains("TypeError")),
        "{err:?}"
    );
    ok(&mut rt, "document.body !== null");
}

#[test]
fn document_head_and_body_parent_element() {
    let mut rt = rt();
    ok(&mut rt, "document.head.localName === 'head'");
    ok(
        &mut rt,
        "document.body.parentElement === document.documentElement",
    );
}

#[test]
fn node_name_covers_every_kind() {
    let (mut rt, body) = rt_with_body();
    let k = other_kinds(&mut rt, body);
    expose(&mut rt, "text", k.text);
    expose(&mut rt, "comment", k.comment);
    expose(&mut rt, "pi", k.pi);
    expose(&mut rt, "fragment", k.fragment);
    expose(&mut rt, "svg", k.svg);
    ok(&mut rt, "document.nodeName === '#document'");
    ok(&mut rt, "text.nodeName === '#text'");
    ok(&mut rt, "comment.nodeName === '#comment'");
    // A ProcessingInstruction's `nodeName` is its target, not a fixed string.
    ok(&mut rt, "pi.nodeName === 'target'");
    ok(&mut rt, "fragment.nodeName === '#document-fragment'");
    // A non-HTML-namespace element's tag name is not uppercased.
    ok(&mut rt, "svg.nodeName === 'svg'");
}

#[test]
fn mutations_mark_the_host_dirty_once_per_read() {
    let (host, ..) = StubHost::page();
    let flushes = host.flushes.clone();
    let mut rt = DomRuntime::new(host).unwrap();
    rt.evaluate("document.body.setAttribute('class', 'q');")
        .unwrap();
    assert_eq!(flushes.get(), 0, "mutations alone never flush");
}

fn is_dirty(rt: &mut DomRuntime) -> bool {
    with_state(rt.context_mut(), |s| s.dirty).unwrap()
}

fn clear_dirty(rt: &mut DomRuntime) {
    with_state(rt.context_mut(), |s| s.dirty = false).unwrap();
}

#[test]
fn inner_html_serializes_and_replaces_children_through_the_host_parser() {
    let mut rt = rt();
    rt.evaluate(
        "var p = document.createElement('p'); document.body.appendChild(p); p.textContent = 'a<b';",
    )
    .unwrap();
    ok(&mut rt, "p.innerHTML === 'a&lt;b'");
    // `StubHost::parse_fragment` turns markup into a single text child.
    rt.evaluate("p.innerHTML = 'xyz';").unwrap();
    ok(&mut rt, "p.textContent === 'xyz'");
}

/// `document.createElement('template')` must allocate a template-contents
/// fragment root the same way the HTML parser does, so `innerHTML` writes
/// end up in that fragment rather than as the template element's own
/// children: a script-created `<template>` has no visible `textContent`.
#[test]
fn create_element_wires_a_template_contents_fragment_for_script_created_templates() {
    let mut rt = rt();
    rt.evaluate(
        "var t = document.createElement('template'); document.body.appendChild(t); t.innerHTML = 'x';",
    )
    .unwrap();
    // The markup did land somewhere (in the template's contents fragment,
    // per `Document::serialize_inner_html`'s own template handling) --
    // `textContent` being empty is not just `innerHTML` silently dropping it.
    ok(&mut rt, "t.innerHTML === 'x' && t.textContent === ''");
}

/// `[LegacyNullToEmptyString]` (the `innerHTML` attribute's WebIDL type):
/// `null` sets the empty string, not the string `"null"` that plain
/// `ToString` conversion would otherwise produce.
#[test]
fn inner_html_setter_treats_null_as_the_empty_string() {
    let mut rt = rt();
    rt.evaluate(
        "var p = document.createElement('p'); document.body.appendChild(p); p.innerHTML = null;",
    )
    .unwrap();
    ok(&mut rt, "p.textContent === ''");
}

/// HTML fragment serialization never validates attribute names (name checks
/// belong to `Element.setAttribute`, DOM §4.9). A real HTML parser can produce
/// a digit-leading name; `1bad` is planted directly (bypassing `setAttribute`'s
/// own XML `Name` validation, since `Document::set_element_attributes` -- the
/// plural form `replace_children_from` uses -- performs none) to model that,
/// without depending on a fragment-parsing host implementation. Reading
/// `innerHTML` must serialize it instead of failing.
#[test]
fn inner_html_getter_serializes_digit_leading_attribute_names() {
    let (mut rt, body) = rt_with_body();
    with_state(rt.context_mut(), |s| {
        let doc = s.host.document_mut();
        let child = doc.create_detached_element("div").unwrap();
        doc.append_child(body, child).unwrap();
        doc.set_element_attributes(child, vec![("1bad".into(), "x".into())]);
    })
    .unwrap();
    ok(
        &mut rt,
        "document.body.innerHTML === '<div 1bad=\"x\"></div>'",
    );
}

/// HTML escaping-a-string (section 13.3) through the `innerHTML` getter:
/// attribute values keep `<` and `>` raw while `"` and `&` are escaped,
/// and no-break space becomes `&nbsp;` in both modes (`'` stays raw,
/// covered by the `raikiri-dom` attribute-mode test).
#[test]
fn inner_html_getter_escapes_per_html_escaping_a_string() {
    let mut rt = rt();
    rt.evaluate(
        "var d = document.createElement('div'); document.body.appendChild(d); d.setAttribute('title', 'a<b>c\"d&e\\u00a0g'); d.textContent = 'x\\u00a0y';",
    )
    .unwrap();
    ok(
        &mut rt,
        "d.innerHTML === 'x&nbsp;y' && d.getAttribute('title') === 'a<b>c\"d&e\\u00a0g'",
    );
    // Read back the serialized element through the parent: the attribute keeps
    // angle brackets raw, while `"`/`&`/NBSP are escaped.
    ok(
        &mut rt,
        "document.body.innerHTML === '<div title=\"a<b>c&quot;d&amp;e&nbsp;g\">x&nbsp;y</div>'",
    );
}

#[test]
fn inner_html_host_failure_is_reported_as_host_error() {
    use std::any::Any;

    use super::super::host::{BoxGeometry, DocumentHost, HostError};

    /// A host whose fragment parser always fails, to exercise the
    /// `innerHTML` setter's host-failure path.
    struct FailingParse(StubHost);
    impl DocumentHost for FailingParse {
        fn document(&self) -> &raikiri_dom::Document {
            self.0.document()
        }
        fn document_mut(&mut self) -> &mut raikiri_dom::Document {
            self.0.document_mut()
        }
        fn flush(&mut self) -> Result<(), HostError> {
            self.0.flush()
        }
        fn box_geometry(&mut self, node: usize) -> Result<Option<BoxGeometry>, HostError> {
            self.0.box_geometry(node)
        }
        fn computed_value(
            &mut self,
            node: usize,
            property: &str,
        ) -> Result<Option<String>, HostError> {
            self.0.computed_value(node, property)
        }
        fn parse_fragment(
            &mut self,
            _context_tag: &str,
            _context_ns: &str,
            _markup: &str,
        ) -> Result<raikiri_dom::Document, HostError> {
            Err(HostError("parser unavailable".into()))
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
        fn into_any(self: Box<Self>) -> Box<dyn Any> {
            self
        }
    }

    let (host, ..) = StubHost::page();
    let mut rt = DomRuntime::new(FailingParse(host)).unwrap();
    let err = rt.evaluate("document.body.innerHTML = '<p></p>';");
    assert_eq!(err, Err(RuntimeError::Host("parser unavailable".into())));
}

#[test]
fn mutations_set_dirty_and_reads_and_no_op_writes_do_not() {
    let mut rt = rt();
    rt.evaluate(
        "var d = document.createElement('div'); document.body.appendChild(d);
         d.setAttribute('id', 't');",
    )
    .unwrap();

    clear_dirty(&mut rt);
    rt.evaluate("d.setAttribute('class', 'q');").unwrap();
    assert!(is_dirty(&mut rt), "setAttribute should mark dirty");

    clear_dirty(&mut rt);
    rt.evaluate("document.body.appendChild(document.createElement('span'));")
        .unwrap();
    assert!(is_dirty(&mut rt), "appendChild should mark dirty");

    clear_dirty(&mut rt);
    rt.evaluate("d.textContent = 'x';").unwrap();
    assert!(is_dirty(&mut rt), "textContent= should mark dirty");

    clear_dirty(&mut rt);
    rt.evaluate("d.classList.add('y');").unwrap();
    assert!(is_dirty(&mut rt), "classList.add should mark dirty");

    clear_dirty(&mut rt);
    rt.evaluate("d.getAttribute('id'); document.querySelector('div');")
        .unwrap();
    assert!(!is_dirty(&mut rt), "reads should not mark dirty");

    clear_dirty(&mut rt);
    rt.evaluate("d.removeAttribute('bad name');").unwrap();
    assert!(
        !is_dirty(&mut rt),
        "an invalid removeAttribute name is a no-op, not a mutation"
    );

    clear_dirty(&mut rt);
    // `d`'s class is `y` (set above); `force` already matches, so this is a no-write no-op.
    rt.evaluate("d.classList.toggle('y', true);").unwrap();
    assert!(
        !is_dirty(&mut rt),
        "a toggle matching the current state should not write"
    );

    clear_dirty(&mut rt);
    rt.evaluate("d.innerHTML = '<span></span>';").unwrap();
    assert!(is_dirty(&mut rt), "innerHTML= should mark dirty");

    clear_dirty(&mut rt);
    rt.evaluate("d.innerHTML;").unwrap();
    assert!(
        !is_dirty(&mut rt),
        "reading innerHTML should not mark dirty"
    );
}

#[test]
fn class_list_assignment_forwards_to_its_value() {
    let (host, ..) = StubHost::page();
    let mut rt = DomRuntime::new(host).unwrap();
    rt.evaluate("var b = document.body; var list = b.classList; b.classList = 'p  q';")
        .unwrap();
    ok(
        &mut rt,
        "b.classList === list && b.getAttribute('class') === 'p  q' && list.length === 2",
    );
    rt.evaluate("'use strict'; document.body.classList = undefined;")
        .unwrap();
    ok(
        &mut rt,
        "document.body.getAttribute('class') === 'undefined'",
    );
    // Assigning to `classList` invokes the list's custom `value` setter.
    ok(
        &mut rt,
        "var seen; Object.defineProperty(list, 'value', { set(v) { seen = v; }, configurable: true }); \
         b.classList = 'r'; seen === 'r' && b.getAttribute('class') === 'undefined'",
    );
    ok(
        &mut rt,
        "Object.defineProperty(list, 'value', { set(v) { throw new RangeError('no'); } }); \
         (function() { try { b.classList = 's'; return false; } \
         catch (e) { return e instanceof RangeError; } })()",
    );
}

#[test]
fn set_attribute_ns_keeps_case_and_namespaces_apart() {
    let (host, _, _, body) = StubHost::page();
    let mut rt = DomRuntime::new(host).unwrap();
    clear_dirty(&mut rt);
    rt.evaluate(
        "var b = document.body; b.setAttributeNS('', 'RESULT', 'upper'); \
         b.setAttributeNS(null, 'result', 'lower'); \
         b.setAttributeNS('http://www.w3.org/XML/1998/namespace', 'xml:lang', 'zh'); \
         b.setAttributeNS('http://www.w3.org/XML/1998/namespace', 'xml:lang', 'en'); \
         b.setAttributeNS(undefined, 'id', 'main');",
    )
    .unwrap();
    assert!(is_dirty(&mut rt));
    with_state(rt.context_mut(), |s| {
        let doc = s.host.document();
        let node = doc.get_node(body).unwrap();
        assert_eq!(node.attribute("RESULT"), Some("upper"));
        assert_eq!(node.attribute("result"), Some("lower"));
        assert_eq!(
            doc.element_attribute_ns(body, "http://www.w3.org/XML/1998/namespace", "lang"),
            Some("en")
        );
    })
    .unwrap();
    ok(
        &mut rt,
        "b.getAttribute('result') === 'lower' && b.id === 'main' && \
         document.getElementById('main') === b && b.setAttributeNS.length === 3",
    );
    clear_dirty(&mut rt);
    rt.evaluate(
        "b.removeAttributeNS('http://www.w3.org/XML/1998/namespace', 'lang'); \
         b.removeAttributeNS('', 'RESULT'); b.removeAttributeNS(null, 'id');",
    )
    .unwrap();
    assert!(is_dirty(&mut rt));
    with_state(rt.context_mut(), |s| {
        let doc = s.host.document();
        let node = doc.get_node(body).unwrap();
        assert_eq!(node.attribute("RESULT"), None);
        assert_eq!(node.attribute("result"), Some("lower"));
        assert_eq!(node.attribute("id"), None);
        assert_eq!(
            doc.element_attribute_ns(body, "http://www.w3.org/XML/1998/namespace", "lang"),
            None
        );
    })
    .unwrap();
    clear_dirty(&mut rt);
    rt.evaluate("b.removeAttributeNS('urn:none', 'missing');")
        .unwrap();
    assert!(!is_dirty(&mut rt), "removing nothing changes nothing");
    ok(
        &mut rt,
        "b.removeAttributeNS.length === 2 && \
         (b.setAttribute('undefined', 'u'), b.removeAttributeNS(), !b.hasAttribute('undefined'))",
    );
    for (call, error) in [
        ("b.setAttributeNS(null, 'a:b', 'x')", "NamespaceError"),
        (
            "b.setAttributeNS('urn:x', 'xml:lang', 'x')",
            "NamespaceError",
        ),
        (
            "b.setAttributeNS(null, 'a=b', 'x')",
            "InvalidCharacterError",
        ),
    ] {
        ok(
            &mut rt,
            &format!(
                "(function() {{ try {{ {call}; return false; }} \
                 catch (e) {{ return e.name === '{error}'; }} }})()"
            ),
        );
    }
}

#[test]
fn has_attribute_keeps_case_namespace_and_empty_value_lookup() {
    let mut rt = rt();
    ok(
        &mut rt,
        "(()=>{const e=document.createElement('div');e.setAttribute('DATA-EMPTY','');return e.hasAttribute('data-empty')&&e.hasAttribute('DaTa-EmPtY')&&!e.hasAttribute('missing')&&!e.hasAttribute('bad name')&&e.getAttribute('data-empty')==='';})()",
    );
    ok(
        &mut rt,
        "(()=>{const e=document.createElementNS('http://www.w3.org/2000/svg','svg');e.setAttribute('viewBox','');return e.hasAttribute('viewBox')&&!e.hasAttribute('viewbox')&&!e.hasAttribute('VIEWBOX');})()",
    );
    ok(
        &mut rt,
        "(()=>{const e=document.createElement('div');e.setAttributeNS('urn:test','p:flag','namespaced');if(e.hasAttribute('flag')||e.hasAttribute('p:flag'))return false;e.setAttribute('flag','');return e.hasAttribute('flag')&&!e.hasAttribute('p:flag');})()",
    );
}

#[test]
fn has_attribute_keeps_brand_and_string_conversion_order() {
    let mut rt = rt();
    ok(
        &mut rt,
        "(()=>{let calls=0;const name={toString(){calls++;return 'id';}};try{Element.prototype.hasAttribute.call({},name);return false;}catch(e){return e instanceof TypeError&&calls===0;}})()",
    );
    ok(
        &mut rt,
        "(()=>{const e=document.createElement('div');let calls=0;const added=e.hasAttribute({toString(){calls++;e.setAttribute('flag','');return 'flag';}});const removed=e.hasAttribute({toString(){calls++;e.removeAttribute('flag');return 'flag';}});return added&&!removed&&calls===2;})()",
    );
    ok(
        &mut rt,
        "(()=>{const e=document.createElement('div');const sentinel={};try{e.hasAttribute({toString(){throw sentinel;}});return false;}catch(error){return error===sentinel;}})()",
    );
    ok(
        &mut rt,
        "(()=>{const e=document.createElement('div');e.setAttribute('undefined','');e.setAttribute('null','');return e.hasAttribute()&&e.hasAttribute(undefined)&&e.hasAttribute(null);})()",
    );
}
