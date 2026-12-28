//! Google Ads reports of a live account, read for `mads optimize` and `mads gaps`.

mod alongside;
mod app_events;
mod conversions;
mod detail;
mod digest;
mod drift;
mod model;
mod networks;
mod outside;
mod table;
mod target;

pub use alongside::{Demand, LiveKeyword, ProductDemand};
pub use app_events::{AppEvents, AppPerf, StoreEvents, attach as attach_app_events};
pub use conversions::{ConversionActionPerf, NO_ACTION_FOR_STORE};
pub use detail::{AccountDetail, DETAIL_REPORTS, account_detail};
pub(crate) use digest::match_type;
pub use digest::{ReportInput, digest};
pub use drift::{
    AdDrift, Base, CampaignDrift, DRIFT_BUDGET_PCT, DRIFT_SOURCE, Drift, DriftKind, drift_since,
};
pub use model::*;
pub use networks::{DISPLAY_CTR_PCT, DISPLAY_MIN_CLICKS, Network, NetworkPerf};
pub use outside::{OUTSIDE_COST_SHARE_PCT, no_budget_message, no_campaigns_report_message};
pub use table::{ReportKind, Table, Window, read_table};
pub use target::{NO_RESULT_TARGETS, VsTarget, vs_target, vs_target_in_app};

#[cfg(test)]
mod tests;
