mod automation;
mod editor;
mod expand;
mod export;
mod issue;
mod model;
mod rsa;
mod rules;
mod text;

/// What the Networks column says for a Search campaign: Google search alone, no Search Partners
/// and no Display. Every Search export writes it, whatever the live account reports, so
/// `guardrails.lock_networks` holds by construction.
pub const SEARCH_NETWORKS: &str = "Google search";

pub use automation::{
    AutomationExport, ExportLayout, automation_warnings, export_automation, folder_name,
    image_campaign_gaps,
};
pub use editor::*;
pub use expand::*;
pub use export::*;
pub use issue::*;
pub use model::*;
pub use rsa::*;
pub(crate) use rules::MIN_CAMPAIGN_BUDGET;
pub(crate) use rules::{
    KEYWORD_FORBIDDEN, KEYWORD_WORDS, ProductScope, blocks, is_product_campaign, product_share,
    with_required,
};
pub use rules::{
    MIN_SPECIFIC_DESCRIPTIONS, MIN_SPECIFIC_HEADLINES, Rules, max_asset_texts, variant_themes,
};
pub use text::*;
