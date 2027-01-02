mod income_dividends;
pub mod income_model;
pub mod income_report;
pub mod income_service;

#[cfg(test)]
mod income_report_tests;
#[cfg(test)]
mod income_service_tests;

pub use income_model::*;
pub use income_report::*;
pub use income_service::{IncomeService, IncomeServiceTrait};
