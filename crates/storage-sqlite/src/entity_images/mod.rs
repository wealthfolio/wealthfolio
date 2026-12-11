//! SQLite storage for entity images (asset, platform, account and payee
//! logos, goal covers), with sync outbox capture.

mod model;
mod repository;

pub use model::EntityImageDB;
pub use repository::EntityImageRepository;
