//! What a `mads generate --alongside` run keeps about the live account next to it: the serving
//! keywords that name its products (E52) and the demand of their searches before and after.

use serde::{Deserialize, Serialize};

use super::{model::Metrics, table::Window};
use crate::google::MatchType;

/// A keyword that serves in a live campaign outside the run and names an approved product. Only
/// phrase and exact are kept: a plan cannot write Broad, so no other match type can repeat it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveKeyword {
    /// The campaign as the reports spell it.
    pub campaign: String,
    /// As `normalize` writes it, accents kept: E52 compares it with `fold_accents`.
    pub text: String,
    pub match_type: MatchType,
}

/// The searches of the approved products over one period, across every campaign of the account.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Demand {
    /// The period of the reports. None when they state none.
    pub window: Option<Window>,
    /// The reports state more than one period.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mixed_windows: bool,
    /// In the order of the run's ad groups.
    pub products: Vec<ProductDemand>,
}

/// The searches `mads gaps`' matcher ties to one product. A search that names several products
/// gives each an equal share, as in `mads gaps`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProductDemand {
    /// Catalog id.
    pub id: String,
    pub name: String,
    /// Every campaign of the account, the run's included.
    pub all: Metrics,
    /// Only the run's campaigns. Zero before they exist.
    pub run: Metrics,
}

impl Demand {
    pub fn product(&self, id: &str) -> Option<&ProductDemand> {
        self.products.iter().find(|p| p.id == id)
    }
}
