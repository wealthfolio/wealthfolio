//! Subscriptions: payments that repeat, found from the transactions, and the
//! user's decisions about them. Found ones are never stored; only a decision
//! is, as a saved subscription.

mod detector;
mod model;
mod schedule;
mod service;
mod traits;

pub use detector::{member_of, Payment, SavedSchedule};
pub use model::{
    resolve_subscriptions, CurrencyRunRate, LatePayment, MonthProgress, NewSubscription,
    PayeePayment, PaymentDirection, PriceChange, RecurringPayments, ResolvedSubscription,
    SeriesPayment, Subscription, SubscriptionProposal, SubscriptionStatus, SubscriptionTotals,
    SubscriptionView, SubscriptionsOverview, UpdateSubscription,
};
pub use schedule::{Cadence, Schedule};
pub use service::SubscriptionService;
pub use traits::SubscriptionRepositoryTrait;
