//! `Node`, `Element`, and `Document` members.

use boa_engine::{Context, JsResult, JsString, JsValue};
use raikiri_dom::NodeKind;

use super::host::HostError;
use super::interfaces::{Members, wrap, wrap_optional};
use super::node_gc::NodeObject;
use super::webidl::{
    dom_string, guard_node_budget, guard_node_budget_for, host_failure, host_failure_with_message,
    this_document, this_element, this_node, throw_dom_exception, unreachable_mutation_error,
    with_state, with_state_after_sync,
};

/// Record that the DOM changed so the next layout-dependent read flushes,
/// and bump the live-collection generation so cached collections re-walk.
/// `dirty` alone cannot serve live collections: a successful flush clears it
/// while the DOM stays changed.
pub(crate) fn mark_dirty(context: &mut Context) -> JsResult<()> {
    let images = with_state_after_sync(
        context,
        |s| {
            s.dirty = true;
            s.generation = s.generation.wrapping_add(1);
            // A focused element that left the document loses focus for good.
            s.host.document_mut().fix_up_focus();
        },
        |s, ()| {
            // Include host changes from the final sync, and consume before settlement.
            let topology_changed = std::mem::take(&mut s.image_topology_changed);
            topology_changed && (!s.inert_images.is_empty() || !s.active_images.is_empty())
        },
    )?;
    // Attribute and character data updates cannot move images between trees.
    if images {
        super::image::settle_moved_images(context)?;
    }
    Ok(())
}

pub(crate) fn js_str(s: &str) -> JsValue {
    JsValue::from(JsString::from(s))
}

fn kind(context: &mut Context, index: usize) -> JsResult<Option<NodeKind>> {
    with_state(context, |s| {
        s.host.document().get_node(index).map(|n| n.kind())
    })
}

// ---- Node ------------------------------------------------------------

/// `Node.nodeType` (DOM §4.4).
fn node_type(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_node(this, context)?;
    Ok(JsValue::from(match kind(context, index)? {
        Some(NodeKind::Element) => 1,
        Some(NodeKind::Text) => 3,
        Some(NodeKind::ProcessingInstruction) => 7,
        Some(NodeKind::Comment) => 8,
        Some(NodeKind::Document) => 9,
        Some(NodeKind::DocumentFragment) => 11,
        _ => 0,
    }))
}

/// `Node.nodeName` (DOM §4.4). A `ProcessingInstruction`'s `nodeName` is its
/// target, not a fixed string.
fn node_name(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_node(this, context)?;
    let name = with_state(context, |s| {
        let doc = s.host.document();
        let node = doc.get_node(index)?;
        Some(match node.kind() {
            NodeKind::Element => html_uppercased_name(doc, index, node.tag_name()?),
            NodeKind::Text => "#text".to_owned(),
            NodeKind::Comment => "#comment".to_owned(),
            NodeKind::ProcessingInstruction => doc.processing_instruction_target(index)?.to_owned(),
            NodeKind::Document => "#document".to_owned(),
            NodeKind::DocumentFragment => "#document-fragment".to_owned(),
            _ => String::new(),
        })
    })?;
    Ok(name.map_or_else(JsValue::null, |n| js_str(&n)))
}

/// DOM §4.9 "HTML-uppercased qualified name" for HTML-namespace elements.
fn html_uppercased_name(doc: &raikiri_dom::Document, index: usize, tag: &str) -> String {
    let qualified = match doc.element_prefix(index) {
        Some(prefix) => format!("{prefix}:{tag}"),
        None => tag.to_owned(),
    };
    if doc.element_namespace_uri(index) == Some(super::interfaces::HTML_NS) {
        qualified.to_ascii_uppercase()
    } else {
        qualified
    }
}

fn parent_node(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_node(this, context)?;
    let parent = with_state(context, |s| s.host.document().parent_of(index))?;
    wrap_optional(context, parent)
}

fn parent_element(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_node(this, context)?;
    let parent = with_state(context, |s| {
        let doc = s.host.document();
        doc.parent_of(index).filter(|&p| {
            doc.get_node(p)
                .is_some_and(|n| n.kind() == NodeKind::Element)
        })
    })?;
    wrap_optional(context, parent)
}

/// DOM §4.4 "descendant text content" for a DocumentFragment: every Text
/// descendant's data, concatenated in tree order. [`raikiri_dom::Document::
/// element_text_content`] computes the same thing for an Element root but
/// requires an Element index, so a DocumentFragment root needs its own
/// walk; done with an explicit stack, not recursion, the same as every
/// other tree walk in this runtime (a script can build an arbitrarily deep
/// tree, and a native stack overflow there would abort the process rather
/// than raise a catchable error).
fn fragment_text_content(doc: &raikiri_dom::Document, root: usize) -> String {
    let mut out = String::new();
    let Some(root_node) = doc.get_node(root) else {
        return out; // cov:ignore: callers only ever pass an index already resolved to this DocumentFragment's own kind, so it is always present
    };
    let mut stack: Vec<usize> = root_node.children.iter().rev().copied().collect();
    while let Some(index) = stack.pop() {
        let Some(node) = doc.get_node(index) else {
            continue; // cov:ignore: every stack entry comes from `root` or a node's own children, always valid in the same arena
        };
        if let Some(text) = node.text_content() {
            out.push_str(text);
        }
        stack.extend(node.children.iter().rev().copied());
    }
    out
}

fn text_content(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_node(this, context)?;
    let text = with_state(context, |s| {
        let doc = s.host.document();
        match doc.get_node(index).map(|n| n.kind()) {
            Some(NodeKind::Element) => doc.element_text_content(index),
            Some(NodeKind::DocumentFragment) => Some(fragment_text_content(doc, index)),
            Some(NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction) => {
                doc.character_data(index).map(str::to_owned)
            }
            _ => None,
        }
    })?;
    Ok(text.map_or_else(JsValue::null, |t| js_str(&t)))
}

/// `textContent` is typed `DOMString?` (nullable): WebIDL's ES-value
/// conversion for a nullable `DOMString?` maps both `null` and `undefined`
/// to the IDL null value, so either one clears the node the same way,
/// unlike plain `ToString` (which would otherwise stringify `undefined` to
/// `"undefined"`).
fn set_text_content(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_node(this, context)?;
    let value = match args.first() {
        Some(v) if v.is_null() || v.is_undefined() => String::new(),
        _ => dom_string(args, 0, context)?,
    };
    let target_kind = with_state(context, |s| {
        s.host.document().get_node(index).map(|n| n.kind())
    })?;
    match target_kind {
        Some(NodeKind::Element) => {
            // DOM §4.4 textContent setter, DocumentFragment/Element branch:
            // "replace all" within this with a single new Text node, or with
            // nothing for an empty string. Realized here through raikiri-dom's
            // own `set_element_text_content` (clear-then-push-if-nonempty in a
            // single call) rather than through `tree::replace_all` below --
            // both implement the same "replace all" semantics.
            if !value.is_empty() {
                guard_node_budget(context)?;
            }
            let result = with_state(context, |s| {
                let removed = s
                    .host
                    .document()
                    .get_node(index)
                    .map(|n| n.children.clone())
                    .unwrap_or_default();
                let result = s
                    .host
                    .document_mut()
                    .set_element_text_content(index, &value);
                if result.is_ok() {
                    super::stylesheet::note_child_list_change(s, index, &removed);
                }
                result
            })?;
            if result.is_err() {
                // cov:ignore: `set_element_text_content` only rejects an out-of-range or
                // non-Element index; `target_kind` above already resolved this index to Element.
                return Err(unreachable_mutation_error());
            }
            mark_dirty(context)?;
        }
        Some(NodeKind::DocumentFragment) => {
            // DOM §4.4 textContent setter, DocumentFragment/Element branch:
            // "replace all" within this with a single new Text node, or with
            // nothing for an empty string.
            let text_node = if value.is_empty() {
                None
            } else {
                guard_node_budget(context)?;
                Some(with_state(context, |s| {
                    s.host.document_mut().create_detached_text(&value)
                })?)
            };
            super::tree::replace_all(context, index, text_node)?;
            mark_dirty(context)?;
        }
        Some(NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction) => {
            // DOM §4.4 textContent setter, CharacterData branch: replace data outright.
            let result = with_state(context, |s| {
                let result = s.host.document_mut().set_character_data(index, &value);
                if result.is_ok() {
                    super::stylesheet::note_character_data_change(s, index);
                }
                result
            })?;
            if result.is_err() {
                // cov:ignore: `target_kind` above already resolved this index to a
                // Text, Comment, or ProcessingInstruction node.
                return Err(unreachable_mutation_error());
            }
            mark_dirty(context)?;
        }
        // Document and any other kind: DOM §4.4 "Otherwise: do nothing."
        _ => {}
    }
    Ok(JsValue::undefined())
}

// ---- Element -----------------------------------------------------------

fn tag_name(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let name = with_state(context, |s| {
        let doc = s.host.document();
        doc.get_node(index)
            .and_then(|n| n.tag_name())
            .map(|t| html_uppercased_name(doc, index, t))
    })?;
    Ok(name.map_or_else(JsValue::null, |n| js_str(&n)))
}

fn local_name(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let name = with_state(context, |s| {
        s.host
            .document()
            .get_node(index)
            .and_then(|n| n.tag_name())
            .map(str::to_owned)
    })?;
    Ok(name.map_or_else(JsValue::null, |n| js_str(&n)))
}

pub(crate) fn attribute(
    context: &mut Context,
    index: usize,
    name: &str,
) -> JsResult<Option<String>> {
    with_state(context, |s| {
        s.host
            .document()
            .element_attribute(index, name)
            .map(str::to_owned)
    })
}

fn get_attribute(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let name = dom_string(args, 0, context)?;
    Ok(attribute(context, index, &name)?.map_or_else(JsValue::null, |v| js_str(&v)))
}

fn has_attribute(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let name = dom_string(args, 0, context)?;
    let present = with_state(context, |s| {
        s.host.document().element_attribute(index, &name).is_some()
    })?;
    Ok(JsValue::from(present))
}

/// Set an element attribute and mark the host dirty. Shared by
/// `setAttribute` and every `classList` mutator, which all serialize
/// through the `class` attribute. `Element.setAttribute` (DOM §4.9) throws
/// `InvalidCharacterError` for a syntactically invalid name; `class` is
/// always a valid name, so `classList`'s own callers never observe the
/// error branch.
pub(crate) fn write_attribute(
    context: &mut Context,
    index: usize,
    name: &str,
    value: &str,
) -> JsResult<()> {
    let result = with_state(context, |s| {
        let had_css_type = super::stylesheet::has_css_type(s.host.document(), index);
        let result = s
            .host
            .document_mut()
            .set_element_attribute(index, name, value);
        if result.is_ok() {
            super::stylesheet::note_attribute_change(s, index, had_css_type);
        }
        result
    })?;
    if let Err(message) = result {
        return Err(throw_dom_exception(
            context,
            "InvalidCharacterError",
            &message,
        ));
    }
    mark_dirty(context)?;
    note_image_source_change(context, index, name)
}

/// A changed `src` on an `<img>` restarts its request (HTML "relevant
/// mutations" for the image data).
fn note_image_source_change(context: &mut Context, index: usize, name: &str) -> JsResult<()> {
    if name.eq_ignore_ascii_case("src")
        && with_state(context, |s| {
            super::image::is_html_image(s.host.document(), index)
        })?
    {
        super::image::update_image_data(context, index)?;
    }
    Ok(())
}

fn set_attribute(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let name = dom_string(args, 0, context)?;
    let value = dom_string(args, 1, context)?;
    write_attribute(context, index, &name, &value)?;
    super::dispatch::sync_event_handler_for_attribute(context, index, &name, Some(&value))?;
    Ok(JsValue::undefined())
}

/// `Element.setAttributeNS(namespace, qualifiedName, value)` (DOM §4.9):
/// the name is validated and split like `createElementNS`'s, and the
/// attribute is found by namespace and exact local name, never
/// ASCII-lowercased.
fn set_attribute_ns(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let namespace = match args.first() {
        Some(value) if !value.is_null() && !value.is_undefined() => {
            Some(dom_string(args, 0, context)?)
        }
        _ => None,
    };
    let qualified_name = dom_string(args, 1, context)?;
    let value = dom_string(args, 2, context)?;
    let (namespace, prefix, local) = super::document::validate_and_extract(
        context,
        namespace,
        &qualified_name,
        super::document::NameContext::Attribute,
    )?;
    let Some(namespace) = namespace else {
        if !local.bytes().any(|byte| byte.is_ascii_uppercase()) {
            // Without an uppercase letter, the exact name is the one
            // `setAttribute` stores, along with its side effects.
            let args = [
                JsValue::from(JsString::from(local)),
                JsValue::from(JsString::from(value)),
            ];
            return set_attribute(this, &args, context);
        }
        with_state(context, |s| {
            let had_css_type = super::stylesheet::has_css_type(s.host.document(), index);
            // cov:ignore: `validate_and_extract` accepted `local` as an attribute local name.
            let _ = s
                .host
                .document_mut()
                .set_element_attribute_exact(index, local, value);
            super::stylesheet::note_attribute_change(s, index, had_css_type);
        })?;
        mark_dirty(context)?;
        return Ok(JsValue::undefined());
    };
    with_state(context, |s| {
        // cov:ignore: `validate_and_extract` accepted the namespace and name.
        let _ = s.host.document_mut().set_element_namespaced_attribute(
            index,
            namespace,
            prefix.map(Into::into),
            local,
            value,
        );
    })?;
    mark_dirty(context)?;
    Ok(JsValue::undefined())
}

/// `Element.removeAttributeNS(namespace, localName)` (DOM §4.9): removes
/// the attribute with that namespace and exact local name, if any.
fn remove_attribute_ns(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let namespace = match args.first() {
        Some(value) if !value.is_null() && !value.is_undefined() => {
            Some(dom_string(args, 0, context)?).filter(|namespace| !namespace.is_empty())
        }
        _ => None,
    };
    let local = dom_string(args, 1, context)?;
    if namespace.is_none() && !local.bytes().any(|byte| byte.is_ascii_uppercase()) {
        // Without an uppercase letter, `removeAttribute` finds the same
        // attribute and keeps its side effects.
        return remove_attribute(this, &[JsValue::from(JsString::from(local))], context);
    }
    let removed = with_state(context, |s| {
        let had_css_type = super::stylesheet::has_css_type(s.host.document(), index);
        let removed =
            s.host
                .document_mut()
                .remove_element_attribute_ns(index, namespace.as_deref(), &local);
        super::stylesheet::note_attribute_change(s, index, had_css_type);
        removed
    })?;
    if removed.is_some() {
        mark_dirty(context)?;
    }
    Ok(JsValue::undefined())
}

/// `Element.removeAttribute` (DOM §4.9): unlike `setAttribute`, the
/// algorithm never validates `name` — it just looks up an attribute by
/// that name and removes it if found, so a syntactically invalid name (one
/// raikiri-dom's `remove_element_attribute` rejects before touching
/// anything) is simply never found, and this is a silent no-op.
fn remove_attribute(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let name = dom_string(args, 0, context)?;
    let removed = with_state(context, |s| {
        let had_css_type = super::stylesheet::has_css_type(s.host.document(), index);
        let removed = s.host.document_mut().remove_element_attribute(index, &name);
        super::stylesheet::note_attribute_change(s, index, had_css_type);
        removed
    })?;
    if matches!(removed, Ok(Some(_))) {
        mark_dirty(context)?;
        note_image_source_change(context, index, &name)?;
        super::dispatch::sync_event_handler_for_attribute(context, index, &name, None)?;
    }
    Ok(JsValue::undefined())
}

/// `Element.classList`: a `DOMTokenList` backed by the `class` attribute
/// (see `super::token_list`), cached per element so repeated reads return
/// the same object.
fn class_list(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    if let Some(existing) = with_state(context, |s| s.node_object(index, NodeObject::ClassList))? {
        return Ok(existing.into());
    }
    let object = super::token_list::token_list(context, index)?;
    with_state(context, |s| {
        s.set_node_object(index, NodeObject::ClassList, object.clone())
    })?;
    Ok(object.into())
}

/// `Element.classList` on setting: `[PutForwards=value]` (WebIDL §3.7.6)
/// assigns the value to the token list's `value`, which rewrites the
/// `class` attribute.
fn set_class_list(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let list = class_list(this, &[], context)?.to_object(context)?;
    let value = args.first().cloned().unwrap_or_default();
    // Ordinary property assignment honors a script-defined `value` setter on the list.
    list.set(JsString::from("value"), value, true, context)?;
    Ok(JsValue::undefined())
}

/// `Element.namespaceURI` (DOM §4.9): `null` for an element created with a
/// genuinely null namespace (`createElementNS(null, ...)`, represented
/// internally as the empty string, never conflated with `raikiri_dom`'s own
/// `None` == "HTML default" convention).
fn namespace_uri(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let ns = with_state(context, |s| {
        s.host
            .document()
            .element_namespace_uri(index)
            .map(str::to_owned)
    })?;
    Ok(match ns.as_deref() {
        None | Some("") => JsValue::null(),
        Some(uri) => js_str(uri),
    })
}

/// `Element.innerHTML` getter (HTML Standard §8.5.4 "The innerHTML
/// property": getter steps run the fragment serializing algorithm): a live
/// serialization of the element's children, computed fresh on every read
/// from the current arena state rather than a retained source string. An
/// error means malformed arena state under `index` (out-of-range index,
/// non-container parent, bad template fragment link, or a Document child).
/// HTML fragment serialization never validates attribute names (name checks
/// belong to `Element.setAttribute`, DOM §4.9), so digit-leading and other
/// non-XML names serialize as stored.
/// Treated as a host failure, the same as the setter's own fragment-parse
/// failure. `Document::serialize_inner_html`'s own message may name an arena
/// index; that index is an implementation detail and must never be
/// observable from script, so the exception thrown into script carries a
/// fixed message instead, while the harness-facing host failure keeps the
/// original, more specific one.
fn inner_html(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let result = with_state(context, |s| s.host.document().serialize_inner_html(index))?;
    match result {
        Ok(html) => Ok(js_str(&html)),
        Err(message) => Err(host_failure_with_message(
            context,
            HostError(message),
            "innerHTML serialization failed", // cov:ignore: serialize_inner_html fails only for malformed arena unreachable via public JS API
        )),
    }
}

/// `Element.innerHTML` setter (HTML Standard §8.5.4 "The innerHTML
/// property": setter steps run the fragment parsing algorithm with `this`
/// as the context element). `[LegacyNullToEmptyString]` (the attribute's
/// WebIDL type): `null` sets the empty string rather than converting to the
/// string `"null"`. Parses the given markup as an HTML fragment through the
/// host (context element's tag name and namespace), then replaces the
/// element's children with the parsed result. Targeting a `<template>`
/// replaces its template contents instead of its direct children
/// (`Document::replace_children_from`). Before copying, the setter checks the
/// whole live arena plus every node the replacement will allocate, including
/// template-content fragment roots, against the runtime's node limit.
fn set_inner_html(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let markup = match args.first() {
        Some(v) if v.is_null() => String::new(),
        _ => dom_string(args, 0, context)?,
    };
    let remaining = fragment_node_budget(context, 0)?;
    let parsed = with_state(context, |s| {
        let doc = s.host.document();
        let tag = doc
            .get_node(index)
            .and_then(|n| n.tag_name())
            .unwrap_or_default()
            .to_owned();
        let ns = doc
            .element_namespace_uri(index)
            .unwrap_or(super::interfaces::HTML_NS)
            .to_owned();
        s.host
            .parse_fragment_with_budget(&tag, &ns, &markup, remaining)
    })?;
    let fragment = match parsed {
        Ok(fragment) => fragment,
        Err(error) => return Err(fragment_parse_failure(context, error)),
    };
    let root = fragment.root_index();
    guard_fragment_budget(context, &fragment, 0)?;
    with_state(context, |s| {
        let removed = s
            .host
            .document()
            .get_node(index)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        s.host
            .document_mut()
            .replace_children_from(index, &fragment, root);
        super::stylesheet::note_child_list_change(s, index, &removed);
    })?;
    mark_dirty(context)?;
    super::dispatch::sync_event_handlers_in_subtree(context, index)?;
    super::image::update_images_below(context, index)?;
    Ok(JsValue::undefined())
}

/// Remaining live arena capacity after reserving `reserved` future nodes.
pub(crate) fn fragment_node_budget(context: &mut Context, reserved: usize) -> JsResult<usize> {
    let remaining = with_state(context, |s| {
        s.event_loop
            .limits
            .max_nodes
            .checked_sub(s.host.document().node_count())
            .and_then(|remaining| remaining.checked_sub(reserved))
    })?;
    remaining.ok_or_else(|| {
        let reason = super::event_loop::abort(context, super::event_loop::Abort::Nodes);
        super::event_loop::abort_error(reason)
    })
}

/// Preserve typed node-budget failures as sticky runtime aborts.
pub(crate) fn fragment_parse_failure(
    context: &mut Context,
    error: super::host::FragmentParseError,
) -> boa_engine::JsError {
    match error {
        super::host::FragmentParseError::Nodes => {
            let reason = super::event_loop::abort(context, super::event_loop::Abort::Nodes);
            super::event_loop::abort_error(reason)
        }
        super::host::FragmentParseError::Host(error) => host_failure(context, error),
    }
}

/// Abort the run unless the live arena plus every node copying the
/// children of `fragment`'s root will allocate, including template-content
/// fragment roots, stays within the runtime's node limit.
pub(crate) fn guard_fragment_budget(
    context: &mut Context,
    fragment: &raikiri_dom::Document,
    reserved: usize,
) -> JsResult<()> {
    let root = fragment.root_index();
    let remaining = fragment_node_budget(context, reserved)?;
    let within_node_budget = copied_child_node_count(fragment, root, remaining).is_some();
    if !within_node_budget {
        let reason = super::event_loop::abort(context, super::event_loop::Abort::Nodes);
        return Err(super::event_loop::abort_error(reason));
    }
    Ok(())
}

/// Count nodes `replace_children_from` will allocate, returning `None` when
/// the source is malformed or the count exceeds `maximum`. A copied template
/// adds both its element and a new contents-fragment root; fragment nodes in
/// child lists are spliced and do not add a target node.
fn copied_child_node_count(
    document: &raikiri_dom::Document,
    source_parent: usize,
    maximum: usize,
) -> Option<usize> {
    let mut pending = vec![(source_parent, 0usize)];
    let mut count = 0usize;

    while let Some((parent, next_child)) = pending.last_mut() {
        let parent_node = document.get_node(*parent)?;
        if *next_child >= parent_node.children.len() {
            pending.pop();
            continue;
        }

        let child_id = parent_node.children[*next_child];
        *next_child += 1;
        let child = document.get_node(child_id)?;
        match child.kind() {
            NodeKind::Document => return None,
            NodeKind::DocumentFragment => pending.push((child_id, 0)),
            NodeKind::Element => {
                count = count.checked_add(1)?;
                if count > maximum {
                    return None;
                }
                if let Some(contents_id) = child.template_contents() {
                    let contents = document.get_node(contents_id)?;
                    // cov:ignore: Document only creates template contents as fragment roots, and logical snapshots validate this invariant.
                    if contents.kind() != NodeKind::DocumentFragment {
                        return None;
                    }
                    count = count.checked_add(1)?;
                    if count > maximum {
                        return None;
                    }
                    pending.push((contents_id, 0));
                }
                pending.push((child_id, 0));
            }
            _ => {
                count = count.checked_add(1)?;
                if count > maximum {
                    return None;
                }
                pending.push((child_id, 0));
            }
        }
    }

    Some(count)
}

// ---- Document ------------------------------------------------------------

/// The first child of `parent` named `tag`, or the first child element at
/// all when `tag` is `None`. `pub(crate)` for [`super::document`]'s own
/// `head`/document-element lookups (`createElementNS`'s namespace check,
/// `Document.title`'s setter).
pub(crate) fn first_element_child(
    doc: &raikiri_dom::Document,
    parent: usize,
    tag: Option<&str>,
) -> Option<usize> {
    doc.get_node(parent)?.children.iter().copied().find(|&c| {
        doc.get_node(c)
            .and_then(|n| n.tag_name())
            .is_some_and(|t| tag.is_none_or(|want| t == want))
    })
}

fn document_element(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_document(this, context)?;
    let html = with_state(context, |s| {
        first_element_child(s.host.document(), index, None)
    })?;
    wrap_optional(context, html)
}

fn html_child(this: &JsValue, context: &mut Context, tag: &str) -> JsResult<JsValue> {
    let index = this_document(this, context)?;
    let found = with_state(context, |s| {
        let doc = s.host.document();
        let html = first_element_child(doc, index, Some("html"))?;
        first_element_child(doc, html, Some(tag))
    })?;
    wrap_optional(context, found)
}

fn head(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    html_child(this, context, "head")
}

fn body(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    html_child(this, context, "body")
}

/// `Document.createElement` (DOM §4.5). Every element it creates is in the
/// HTML namespace, so a `<template>` always needs the same
/// template-contents fragment root the HTML parser wires for a parsed
/// `<template>` ([`raikiri_dom::Document::allocate_template_fragment_root`]);
/// without it, a later `innerHTML` write would land directly on the
/// template element's own children instead of its (isolated, inert)
/// contents.
fn create_element(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    this_document(this, context)?;
    let name = dom_string(args, 0, context)?.to_ascii_lowercase();
    // A `<template>` also allocates its contents fragment root, so it takes
    // two nodes out of the budget, the same count `cloneNode` charges.
    guard_node_budget_for(context, if name == "template" { 2 } else { 1 })?;
    let result = with_state(context, |s| {
        s.host.document_mut().create_detached_element(&name)
    })?;
    match result {
        Ok(index) => {
            if name == "template" {
                with_state(context, |s| {
                    s.host.document_mut().allocate_template_fragment_root(index);
                })?;
            }
            mark_dirty(context)?;
            Ok(wrap(context, index)?.into())
        }
        Err(message) => Err(throw_dom_exception(
            context,
            "InvalidCharacterError",
            &message,
        )),
    }
}

pub(crate) const NODE_MEMBERS: Members = Members {
    getters: &[
        ("nodeType", node_type),
        ("nodeName", node_name),
        ("parentNode", parent_node),
        ("parentElement", parent_element),
    ],
    accessors: &[("textContent", text_content, set_text_content)],
    methods: &[],
};

pub(crate) const ELEMENT_MEMBERS: Members = Members {
    getters: &[
        ("tagName", tag_name),
        ("localName", local_name),
        ("namespaceURI", namespace_uri),
    ],
    accessors: &[
        ("innerHTML", inner_html, set_inner_html),
        ("classList", class_list, set_class_list),
    ],
    methods: &[
        ("getAttribute", 1, get_attribute),
        ("hasAttribute", 1, has_attribute),
        ("setAttribute", 2, set_attribute),
        ("setAttributeNS", 3, set_attribute_ns),
        ("removeAttributeNS", 2, remove_attribute_ns),
        ("removeAttribute", 1, remove_attribute),
        (
            "getBoundingClientRect",
            0,
            super::style::get_bounding_client_rect,
        ),
        ("getClientRects", 0, super::style::get_client_rects),
        ("animate", 2, super::animation::element_animate),
    ],
};

pub(crate) const DOCUMENT_MEMBERS: Members = Members {
    getters: &[
        ("documentElement", document_element),
        ("head", head),
        ("body", body),
        ("readyState", super::document::ready_state),
        ("currentScript", super::document::current_script),
        ("URL", super::document::url),
        ("documentURI", super::document::document_uri),
        ("styleSheets", super::stylesheet::document_style_sheets),
    ],
    accessors: &[("title", super::document::title, super::document::set_title)],
    methods: &[
        ("createElement", 1, create_element),
        ("createElementNS", 2, super::document::create_element_ns),
        ("write", 0, super::document::write),
        ("writeln", 0, super::document::writeln),
        ("createRange", 0, super::selection::create_range),
        ("createTreeWalker", 2, super::selection::create_tree_walker),
    ],
};

#[cfg(test)]
mod tests;
