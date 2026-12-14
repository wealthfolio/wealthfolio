//! The Spending page of the dashboard, worked out for a native client.
//!
//! The web page derives these figures from reports in TypeScript
//! (`features/spending/components/spending-tab-content.tsx` and the cards beside
//! it). The same rules live here over the same reports. Each part is its own
//! read, so one that fails leaves the others on screen.

mod bars;
mod budget_card;
mod categories;
mod event_card;
mod model;
mod recent;
mod service;

pub use model::*;
pub use service::SpendingDashboardService;
