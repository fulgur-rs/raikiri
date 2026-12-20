use super::*;

#[test]
fn a_block_keeps_its_type_and_text() {
    let block = DataBlock::new("application/x-test", "{}");
    assert_eq!(block.mime_type, "application/x-test");
    assert_eq!(block.text, "{}");
}

#[test]
fn an_error_displays_its_message() {
    let error = DataBlockError::new("bad spec");
    assert_eq!(error.to_string(), "bad spec");
    assert_eq!(error, DataBlockError::new(String::from("bad spec")));
    let boxed: Box<dyn std::error::Error> = Box::new(error);
    assert_eq!(boxed.to_string(), "bad spec");
}
