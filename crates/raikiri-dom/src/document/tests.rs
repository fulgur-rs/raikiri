use super::*;

mod attach_child_fragment_tests;
mod canvas_clone_tests;
mod canvas_tests;
mod element_attribute_mutation_tests;
mod element_attribute_ns_tests;
mod extract_nodes_tests;
mod find_body_flat_tree_tests;
mod insert_child_before_fragment_tests;
mod layout_box_keys_tests;
mod layout_fragment_limit_tests;
mod live_base_url_tests;
mod live_dom_mutation_tests;
mod mark_in_document_flags_tests;
mod marker_image_tests;
mod named_element_version_tests;
mod parent_pointer_tests;
mod replace_children_from_tests;
mod send_soundness_tests;
mod serialize_inner_html_tests;
mod shrink_node_storage_tests;
mod stylesheet_source_tests;
mod stylesheets_tests;
mod template_in_document_tests;
mod text_append_tests;
mod tree_changes_tests;

mod bulk_detach_tests;
mod bulk_replace_tests;

thread_local! {
    pub(super) static BULK_CHILD_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static DETACH_SHIFT_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
