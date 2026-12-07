//! First-party helpers for plugin authors, built only on the kernel's
//! public API.
//!
//! - [`OpenRequests`]: a provider's own table of the Requests it has
//!   received and not yet answered or stopped, each with the provider's
//!   state for it. Answering through the table answers each Request once,
//!   [`OpenRequests::respond_all`] answers everything still open, and
//!   [`OpenRequests::stopped_all`] reports it all stopped, as on
//!   [`Stopping`](ganzir::Stopping).
//! - [`SentRequests`]: a requester's own table of the Requests it has sent
//!   and not yet had answered, the mirror of `OpenRequests`. Sending through
//!   the table records each Request, its `Answer` handler removes it with
//!   [`SentRequests::answered`], and [`SentRequests::cancel_all`] cancels
//!   everything still in it.
//!
//! Nothing here needs anything the kernel keeps private, so an application can replace any
//! of it with its own code, or not use it at all.
//!
//! ```toml
//! [dependencies]
//! ganzir-requests = "0.1"
//! ```
// design-basis:admission
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

mod open;
mod sent;

pub use open::OpenRequests;
pub use sent::SentRequests;
