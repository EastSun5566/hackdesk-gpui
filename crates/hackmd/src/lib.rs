//! The HackMD API client: accounts, notes, folders, trash, versions, comments and image uploads.
//!
//! [`HackmdService`] is async and runtime-free, so the app can run it on any executor. Cancel a
//! request by dropping its future. The network sits behind [`Transport`]; [`UreqTransport`] is
//! the real one.
//!
//! Reads that the app shows offline fall back to the last value seen (see [`Fetched`]). The
//! values can also be kept on disk through [`Durable`].

mod cache;
mod error;
pub mod folders;
mod http;
mod map;
mod model;
pub mod path;
mod service;

pub use cache::{Durable, Fetched, Key};
pub use error::{
    COMMENTS_UNAVAILABLE, Error, ErrorDetail, ErrorKind, NOTE_NOT_FOUND, Result, TEAM_TRASH_FORBIDDEN,
    VERSION_NOT_NAMED, VERSIONS_UNAVAILABLE, error_detail, error_message,
};
pub use http::{Method, Options, Request, Response, TokenSource, Transport, UreqTransport};
pub use map::{parse_timestamp, to_millis};
pub use model::*;
pub use service::HackmdService;
