//! Learning which route answers a link fastest, and remembering it.

mod book;
mod memory;

pub(crate) use book::{Key, Outcome, Task};
pub use book::{Route, RouteReport, RouteStanding};
pub(crate) use memory::Memory;
pub use memory::RouteSummary;
