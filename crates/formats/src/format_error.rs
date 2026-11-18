#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("not a Freehold Material package: {0}")]
    BadPackage(String),
    #[error("image: {0}")]
    Image(String),
    #[error("I/O: {0}")]
    Io(String),
}
