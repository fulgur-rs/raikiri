//! Inline formatting context integration: raikiri DOM and cascade in, shodo
//! paragraphs out.

pub(crate) mod assign;
mod atomic_breaks;
pub(crate) mod boxes;
pub(crate) mod ch;
mod clear_breaks;
pub(crate) mod error;
pub(crate) mod first_letter;
pub(crate) mod first_line;
pub(crate) mod flow;
pub(crate) mod font;
pub(crate) mod generated_atomics;
pub(crate) mod generated_blocks;
pub(crate) mod geometry;
pub(crate) mod initial_letter;
pub(crate) mod inline_boxes;
pub(crate) mod parent;
pub(crate) mod positioned_runs;
pub(crate) mod prebreak;
pub(crate) mod projection;
pub(crate) mod records;
pub(crate) mod root;
mod ruby;
pub(crate) mod standalone;
pub(crate) mod style;
pub(crate) mod text_box_trim;
pub(crate) mod text_lines;
mod text_wrap;

// Reuse each layout context across short paragraphs. Aim for at least
// four jobs per worker and cap the minimum so uneven work can still split.
fn min_job_len(paragraphs: usize) -> usize {
    (paragraphs / (rayon::current_num_threads() * 4)).clamp(1, 16)
}

#[cfg(test)]
mod parity_tests;
#[cfg(test)]
pub(crate) mod test_support;

#[cfg(test)]
mod tests;

pub(crate) mod outside_marker;
