//! SQLite storage for entity images (asset, platform and account logos, goal
//! covers), with sync outbox capture.

mod model;
mod repository;

pub use model::EntityImageDB;
pub use repository::EntityImageRepository;
