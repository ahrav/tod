use std::path::Path;

use super::health::Status;
use super::run::Stepped;

#[derive(Debug, Clone, Copy)]
pub enum Stop<'a> {
    Staging(&'a Path),
    Sink,
    Stores,
    Spool,
    BlobPut,
    Registered,
    Dropped(&'a Path),
    Renamed,
    Written(Status),
    Starting,
    Stepped(&'a Stepped),
}
