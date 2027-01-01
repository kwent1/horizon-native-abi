//! The API vocabulary re-exported by `horizon-mod-api`.
#![deny(missing_docs)]
#![forbid(unsafe_code)]
#![deny(ambiguous_glob_reexports)]
extern crate self as mod_api;

use std::sync::{Arc, OnceLock};

use serde_json::{Map, Value};
use std::time::Duration;

// hidden: the launcher, the generated code and the host put mixins in line with it; mods don't call it.
#[doc(hidden)]
pub mod line_up;

mod generated_host {
    include!(concat!(env!("OUT_DIR"), "/mod_api_generated_host.rs"));
}

// no wire: type alias inherits the Wire policy of its tuple or Result target.
/// Result of accessing or decoding an attachment.
pub type AttachmentResult<T> = std::result::Result<T, AttachmentError>;

mod generated {
    include!(concat!(env!("OUT_DIR"), "/mod_api_generated.rs"));
}

include!(concat!(env!("OUT_DIR"), "/mod_api_exports_root.rs"));
include!(concat!(env!("OUT_DIR"), "/wire_generated.rs"));
#[cfg(feature = "native-bridge")]
include!(concat!(env!("OUT_DIR"), "/wire_native_generated.rs"));
