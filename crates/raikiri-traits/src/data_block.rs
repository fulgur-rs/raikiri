//! Data blocks drawn as pictures.
//!
//! A `<script>` element whose `type` is not a JavaScript MIME type, `module`
//! or `importmap` is a data block (HTML LS §4.12.1): the browser never runs it and never renders its
//! text. A consumer can draw such a block instead, for example a chart whose
//! specification is written inline as JSON:
//!
//! ```html
//! <script type="application/vnd.example.chart+json" aria-label="Sales">
//!   {"type": "bar", "data": {"labels": ["A", "B"], "datasets": [{"data": [1, 2]}]}}
//! </script>
//! ```
//!
//! The text of a script element is raw text, so markup characters need no
//! escaping, except that the text must not contain `</script` and should not
//! contain `<!--` or `<script` (HTML LS §4.12.1.3). In JSON, write the `<` of
//! such a sequence as `\u003c`.
//!
//! The renderer returns an SVG document; Raikiri places it where the block
//! stands as an image (see `raikiri_html::RenderResources::data_block_renderer`).

/// One data block to draw.
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub struct DataBlock<'a> {
    /// The essence of the block's `type` attribute: ASCII-lowercased, without
    /// parameters or surrounding whitespace (`application/vnd.example+json`).
    pub mime_type: &'a str,
    /// The text content of the block, as written.
    pub text: &'a str,
}

impl<'a> DataBlock<'a> {
    /// A block of the given MIME type essence and text.
    pub fn new(mime_type: &'a str, text: &'a str) -> Self {
        Self { mime_type, text }
    }
}

/// Why a data block could not be drawn. Rendering goes on without the block,
/// and Raikiri reports the message as a warning.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataBlockError {
    /// Human-readable reason.
    pub message: String,
}

impl DataBlockError {
    /// An error with the given reason.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for DataBlockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DataBlockError {}

/// Consumer-provided drawing of data blocks.
pub trait DataBlockRenderer: Send + Sync {
    /// Whether this renderer draws blocks of `mime_type` (an essence, as in
    /// [`DataBlock::mime_type`]). Blocks of other types stay hidden.
    fn accepts(&self, mime_type: &str) -> bool;

    /// Draws one accepted block as a standalone SVG document. The document's
    /// `width` and `height` are the natural size of the picture.
    fn render_svg(&self, block: DataBlock<'_>) -> Result<String, DataBlockError>;
}

#[cfg(test)]
mod tests;
