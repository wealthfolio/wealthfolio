mod addon_traits;
mod github_releases;
pub mod models;
pub mod network;
pub mod redirect_flows;
pub mod service;
pub mod storage_repository;

pub use addon_traits::AddonServiceTrait;
pub use models::*;
pub use service::*;
pub use storage_repository::AddonStorageRepositoryTrait;

#[cfg(test)]
mod tests;
