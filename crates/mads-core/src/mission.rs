use crate::{agent::MissionSpec, google::Campaign, input::Input};

pub const PLAN_ID: &str = "plan";

const PLAN_CORE: &str = include_str!("../prompts/plan/core.md");
const PLAN_FOCUS: &str = include_str!("../prompts/plan/focus.md");
const PLAN_STRATEGY: &str = include_str!("../prompts/plan/strategy.md");
const PLAN_RESTRICTED: &str = include_str!("../prompts/plan/restricted.md");
const PLAN_APPS: &str = include_str!("../prompts/plan/apps.md");
const PLAN_LIVE: &str = include_str!("../prompts/plan/live.md");
const PLAN_EXISTING_ONLY: &str = include_str!("../prompts/plan/existing-only.md");
const PLAN_SCOPE: &str = include_str!("../prompts/plan/scope.md");
const PLAN_TARGETS: &str = include_str!("../prompts/plan/targets.md");
const PLAN_FINISH: &str = include_str!("../prompts/plan/finish.md");
const PLAN_ALONGSIDE: &str = include_str!("../prompts/plan/alongside.md");
const CAMPAIGN_PROMPT: &str = include_str!("../prompts/campaign.md");
const CAMPAIGN_ALONGSIDE: &str = include_str!("../prompts/campaign-alongside.md");
const IMAGE_CAMPAIGN_PROMPT: &str = include_str!("../prompts/image-campaign.md");

pub fn campaign_id(slug: &str) -> String {
    format!("campaign:{slug}")
}

/// The plan prompt for this run. A section that talks about something the run does not have
/// (a focus, restricted categories, an app, a live account, targets) is left out: every token of
/// it would be read at each step of the mission and bring nothing.
pub fn plan_prompt(input: &Input, live: bool) -> String {
    plan_prompt_for(input, live, false)
}

/// `existing_only` is `mads optimize --no-new-campaigns`.
pub fn plan_prompt_for(input: &Input, live: bool, existing_only: bool) -> String {
    plan_prompt_with(input, live, existing_only, false)
}

/// `scoped` is `mads optimize --only-campaign` or `--only-group`. Its section replaces the one of
/// `existing_only`, which allows the takeover of a campaign outside the run.
pub fn plan_prompt_with(input: &Input, live: bool, existing_only: bool, scoped: bool) -> String {
    let b = &input.budget;
    let targets =
        live && (b.target_cpa.is_some() || b.target_cpi.is_some() || b.target_cpa_in_app.is_some());
    let sections = [
        (true, PLAN_CORE),
        (input.focus.is_some(), PLAN_FOCUS),
        (input.strategy.is_some(), PLAN_STRATEGY),
        (!input.business.restricted.is_empty(), PLAN_RESTRICTED),
        (!input.apps.is_empty(), PLAN_APPS),
        (live, PLAN_LIVE),
        (live && existing_only && !scoped, PLAN_EXISTING_ONLY),
        (live && scoped, PLAN_SCOPE),
        (targets, PLAN_TARGETS),
        (true, PLAN_FINISH),
    ];
    sections
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, text)| text.trim_end())
        .collect::<Vec<_>>()
        .join("\n\n")
        + "\n"
}

/// `live` is true when the run starts from an account that already runs (`mads optimize`).
pub fn plan_mission(input: &Input, live: bool) -> MissionSpec {
    plan_mission_for(input, live, false)
}

pub fn plan_mission_for(input: &Input, live: bool, existing_only: bool) -> MissionSpec {
    plan_mission_with(input, live, existing_only, false)
}

pub fn plan_mission_with(
    input: &Input,
    live: bool,
    existing_only: bool,
    scoped: bool,
) -> MissionSpec {
    MissionSpec {
        id: PLAN_ID.into(),
        system: plan_prompt_with(input, live, existing_only, scoped),
        user: format!(
            "Plan the Google Ads account for {}. Write every ad text in {}. Call get_business first.",
            input.business.name, input.business.language
        ),
        web_search: false,
    }
}

/// The plan mission of a first `--alongside` run: the campaigns are fixed, so it writes the brand
/// kit only. Its prompt is `alongside.md` plus the brand kit section of `finish.md`.
pub fn alongside_plan_mission(input: &Input) -> MissionSpec {
    let kit = PLAN_FINISH
        .split("## Rules of thumb")
        .next()
        .unwrap_or_default();
    MissionSpec {
        id: PLAN_ID.into(),
        system: format!("{}\n\n{}\n", PLAN_ALONGSIDE.trim_end(), kit.trim_end()),
        user: format!(
            "Write the brand kit of the new campaigns of {}. Write every text in {}. Call get_business first.",
            input.business.name, input.business.language
        ),
        web_search: false,
    }
}

pub fn campaign_mission(input: &Input, campaign: &Campaign) -> MissionSpec {
    campaign_mission_with(input, campaign, false)
}

/// `alongside` is a run of `mads generate --alongside` or a later `mads optimize` of one: a Search
/// campaign gets the section of `campaign-alongside.md` after the playbook.
pub fn campaign_mission_with(input: &Input, campaign: &Campaign, alongside: bool) -> MissionSpec {
    let system = if campaign.kind.has_images() {
        IMAGE_CAMPAIGN_PROMPT.into()
    } else if alongside {
        format!(
            "{}\n\n{}\n",
            CAMPAIGN_PROMPT.trim_end(),
            CAMPAIGN_ALONGSIDE.trim_end()
        )
    } else {
        CAMPAIGN_PROMPT.into()
    };
    MissionSpec {
        id: campaign_id(&campaign.slug),
        system,
        user: format!(
            "Build the campaign '{}' of {}. Write every ad text in {}. Call get_brief first.",
            campaign.name, input.business.name, input.business.language
        ),
        web_search: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perf::{AD_GAP_PCT, AD_JUDGE_CLICKS, AD_JUDGE_CONVERSIONS, AD_TEST_DAYS};
    use crate::{
        google::{BidStrategy, Campaign, Cents, Intent},
        testutil,
    };

    fn campaign() -> Campaign {
        Campaign {
            app_store: None,
            kind: Default::default(),
            asset_groups: Vec::new(),
            name: "Vinellu - Catalogo".into(),
            slug: "vinellu-catalogo".into(),
            intent: Intent::Catalog,
            daily_budget: Cents(3000),
            bid_strategy: BidStrategy::ManualCpc,
            rationale: String::new(),
            planned_ad_groups: vec![],
            ad_groups: vec![],
            negatives: vec![],
            assets: None,
        }
    }

    /// An input with everything a section of the plan prompt is about.
    fn full_input() -> crate::input::Input {
        let mut input = testutil::input();
        input.focus = Some(crate::input::Focus {
            name: "Rota".into(),
            urls: vec!["https://example.com/rota".into()],
            terms: vec![],
        });
        input.business.restricted = vec![crate::input::RestrictedCategory::Alcohol];
        input.apps = vec![crate::input::App::installs(
            crate::input::AppStore::GooglePlay,
            "com.example.app",
        )];
        input.budget.target_cpa = Some(Cents(4000));
        input
    }

    #[test]
    fn the_alongside_plan_writes_the_brand_kit_only() {
        let m = alongside_plan_mission(&testutil::input());
        assert_eq!(m.id, "plan");
        assert!(m.user.contains("get_business") && m.user.contains("pt-BR"));
        for needle in [
            "plan_fixed",
            "FIXED",
            "set_brand_kit",
            "finish",
            "## Brand kit",
            "8 to 12 headlines",
        ] {
            assert!(m.system.contains(needle), "{needle}");
        }
        for absent in [
            "## Rules of thumb",
            "Call `set_account_plan` once",
            "A campaign you leave out is paused",
        ] {
            assert!(!m.system.contains(absent), "{absent}");
        }
    }

    #[test]
    fn an_alongside_campaign_gets_its_own_section_and_no_other_campaign_does() {
        let plain = campaign_mission(&testutil::input(), &campaign());
        let m = campaign_mission_with(&testutil::input(), &campaign(), true);
        assert_eq!(m.id, plain.id);
        assert_eq!(m.user, plain.user);
        assert!(
            m.system.starts_with(plain.system.trim_end()),
            "the playbook stays whole"
        );
        for rule in [
            "## A new campaign next to a live account",
            "never touches",
            "already guaranteed",
            "phrase",
            "exact",
            "variations around them",
            "name the product",
            "modifier",
            "business.toml",
            "E52",
            "other match type",
        ] {
            assert!(m.system.contains(rule), "alongside section misses: {rule}");
        }
        for rule in [
            "take it from the searches",
            "Restricted categories",
            "`avoid`",
        ] {
            assert!(
                CAMPAIGN_ALONGSIDE.contains(rule),
                "alongside section misses: {rule}"
            );
        }
        for word in ["price", "where to buy", "review", "vintage"] {
            assert!(
                !CAMPAIGN_ALONGSIDE.contains(word),
                "the searches give the modifiers, not the prompt: {word}"
            );
        }
        assert!(
            !plain
                .system
                .contains("A new campaign next to a live account")
        );
        assert!(!plain.system.contains("E52"));
        let mut images = campaign();
        images.kind = crate::google::CampaignKind::PerformanceMax;
        assert_eq!(
            campaign_mission_with(&testutil::input(), &images, true).system,
            campaign_mission(&testutil::input(), &images).system,
            "the mode builds Search campaigns only"
        );
    }

    #[test]
    fn plan_mission_has_id_language_and_tool_names() {
        let m = plan_mission(&testutil::input(), false);
        assert_eq!(m.id, "plan");
        assert!(m.user.contains("get_business"));
        assert!(m.user.contains("pt-BR"));
        for tool in [
            "get_business",
            "query_catalog",
            "set_brand_kit",
            "set_account_plan",
            "finish",
        ] {
            assert!(m.system.contains(tool), "plan prompt misses {tool}");
        }
    }

    #[test]
    fn campaign_mission_is_scoped_by_slug_and_names_the_campaign() {
        let m = campaign_mission(&testutil::input(), &campaign());
        assert_eq!(m.id, "campaign:vinellu-catalogo");
        assert!(
            m.user.contains("Vinellu - Catalogo")
                && m.user.contains("get_brief")
                && m.user.contains("pt-BR")
        );
        for tool in [
            "get_brief",
            "upsert_ad_group",
            "set_campaign_negatives",
            "set_assets",
            "validate",
            "finish",
        ] {
            assert!(m.system.contains(tool), "campaign prompt misses {tool}");
        }
    }

    #[test]
    fn prompts_carry_the_playbook_rules() {
        let m = campaign_mission(&testutil::input(), &campaign());
        for rule in [
            "30 characters",
            "No `!`",
            "Never invent facts",
            "phrase and exact",
            "cpc_rationale",
            "4 sitelinks",
            "`focus`",
            "business.restricted",
            "E23",
            "first-page bid",
            "E26",
            "LIVE_DETAIL",
            "W09",
            "do not sell",
            "`live`",
            "first_page_bid",
            "thin_rule",
            "live_rules",
            "E28",
            "W10",
            "hidden_terms_cost",
            "get_ad_group_performance",
            "lands on a list page",
            "not_in_run",
            "variants[0]",
            "E34",
            "E35",
            "E36",
            "E37",
            "W15",
            "differentiators",
            "in any order",
            "rsa_needed",
            "In a `competitor` campaign",
            "`required_negatives`",
            "business.third_party_terms",
            "its words in order",
            "Rewriting ads on a live account",
            "rsa.keep_headlines",
            "rsa.keep_descriptions",
            "rsa.headline_pins",
            "rsa.description_pins",
            "LowAssets",
            "TrailingAd",
            "NoBestAsset",
            "E38",
            "E39",
            "E40",
            "E48",
            "Leave one position free",
            "Position 1 is for a headline with the main keyword",
            "W16",
            "not a reason to rewrite",
            "runs as a test",
            "next to the old one",
            "rewrite_only_on_findings",
            "ad numbers",
        ] {
            assert!(
                m.system.contains(rule),
                "campaign prompt misses rule: {rule}"
            );
        }
        for number in [
            format!("{AD_JUDGE_CLICKS} clicks"),
            format!("{AD_JUDGE_CONVERSIONS} conversions"),
            format!("{AD_GAP_PCT} percent"),
            format!("{AD_TEST_DAYS} days"),
        ] {
            assert!(
                m.system.contains(&number),
                "campaign prompt and the ad constants drifted apart: {number}"
            );
        }
        let p = plan_mission(&full_input(), true);
        assert!(p.system.contains("sum exactly") && p.system.contains("10 to 20 percent"));
        for rule in [
            "`research`",
            "expected return",
            "competition",
            "contain a competitor name",
            "Never mix",
            "catch-all",
            "nobody types",
            "live_account",
            "Keep the name",
            "ignored_campaigns",
            "outside_campaigns",
            "`drift`",
            "changed outside mads",
            "E25",
            "Drop <group>:",
            "live_rules",
            "E27",
            "idle_budget",
            "budget_cap",
            "vs_target",
            "target_cpa",
            "target_cpi",
            "target_cpa_in_app",
            "at 90 or more",
            "up to 40",
            "does not spend",
            "`differentiators`",
            "under 20 characters",
            "in any order",
            "W15",
            "every item of the account",
            "TrailingAd",
            "not a reason to rewrite",
            "LowAssets",
            "ad numbers",
            "`guardrails`",
            "room_for_the_run",
            "no_budget_increase",
            "lock_budget",
            "locked_budget",
            "wins over `budget_cap`",
            "lock_final_urls",
            "final_url_allow",
            "E43",
            "E44",
            "final_url_set",
            "E46",
            "rewrite_only_on_findings",
        ] {
            assert!(p.system.contains(rule), "plan prompt misses rule: {rule}");
        }
        let fresh = plan_mission(&full_input(), false);
        assert!(
            !fresh.system.contains("LowAssets"),
            "a run with no live account has no ad findings to talk about"
        );
    }

    #[test]
    fn image_campaigns_get_the_image_prompt_with_their_tools_and_rules() {
        let mut c = campaign();
        c.kind = crate::google::CampaignKind::PerformanceMax;
        let m = campaign_mission(&testutil::input(), &c);
        for needle in [
            "get_brief",
            "upsert_asset_group",
            "set_image_briefs",
            "validate",
            "finish",
            "No text, no logo",
            "`reference`",
            "has_photo",
            "adults only",
            "`design`",
            "brand color",
            "Never invent facts",
            "in English",
            "`live`",
            "Best or Good",
            "get_ad_group_performance",
            "LIVE_DETAIL",
            "LowAssets",
            "E40",
            "W16",
            "no A/B",
            "pauses the old one",
            "keep the ad",
        ] {
            assert!(m.system.contains(needle), "image prompt misses {needle}");
        }
        let p = plan_mission(&full_input(), true);
        for rule in [
            "`kind`",
            "performance_max",
            "demand_gen",
            "image_campaigns.available",
            "conversion_tracking",
            "does not need conversion tracking",
            "app_installs",
            "app_campaigns.available",
            "20 percent of the daily budget",
            "No image campaign:",
            "No app campaign:",
            "business.restricted",
            "NO_APP_REASON",
            "NO_IMAGE_REASON",
            "`apps`",
            "`app_store`",
            "one campaign per store",
            "E30",
            "E31",
            "cannot change the app",
            "cost per install",
            "test share",
            "required_formats",
            "E21",
            "`focus`",
            "E22",
            "E23",
        ] {
            assert!(p.system.contains(rule), "plan prompt misses rule: {rule}");
        }
    }

    fn sample_strategy() -> crate::input::strategy::Strategy {
        crate::input::strategy::Strategy {
            name: "need".into(),
            intent: crate::input::strategy::StrategyIntent::Purchase,
            products: vec!["https://vinellu.com/w/alamos".into()],
            min_share: 80,
            prose: String::new(),
        }
    }

    #[test]
    fn the_strategy_section_comes_only_with_a_strategy() {
        let mut input = testutil::input();
        assert!(!plan_prompt(&input, false).contains("min_share"));
        input.strategy = Some(sample_strategy());
        let p = plan_prompt(&input, false);
        for rule in [
            "`get_business` has `strategy`",
            "campaigns that only hold the strategy products",
            "at least `min_share` percent",
            "Brand and App campaigns are outside that share",
            "Follow the strategy prose",
        ] {
            assert!(p.contains(rule), "plan prompt misses rule: {rule}");
        }
    }

    #[test]
    fn the_campaign_prompt_explains_each_intent() {
        let m = campaign_mission(&testutil::input(), &campaign());
        for needle in [
            "`strategy.intent`",
            "buying words",
            "`consideration` keeps comparison",
            "`discovery` allows category",
            "restricted category rules below still win",
            "`strategy.product_campaign`",
            "`purchase` acts as `consideration`",
        ] {
            assert!(m.system.contains(needle), "campaign prompt misses {needle}");
        }
    }

    #[test]
    fn the_plan_prompt_leaves_out_what_the_run_does_not_have() {
        let lean = plan_prompt(&testutil::input(), false);
        for gone in [
            "`focus`",
            "min_share",
            "business.restricted",
            "app_installs` shows ads",
            "E30",
            "E31",
            "live_account",
            "vs_target",
        ] {
            assert!(!lean.contains(gone), "a plain run does not need: {gone}");
        }
        for kept in [
            "set_account_plan",
            "Brand kit",
            "sum exactly",
            "NO_IMAGE_REASON",
        ] {
            assert!(lean.contains(kept), "every run needs: {kept}");
        }
        let full = plan_prompt(&full_input(), true);
        assert!(full.len() > lean.len() + 5000, "the sections add up");
        let no_targets = plan_prompt(&testutil::input(), true);
        assert!(no_targets.contains("live_account") && !no_targets.contains("vs_target"));
        let first_run = plan_prompt(&full_input(), false);
        assert!(
            !first_run.contains("vs_target"),
            "targets judge a live account only"
        );
    }

    #[test]
    fn an_in_app_target_alone_brings_the_targets_section() {
        let mut input = testutil::input();
        input.budget.target_cpa_in_app = Some(Cents(1250));
        let prompt = plan_prompt(&input, true);
        assert!(prompt.contains("vs_target") && prompt.contains("target_cpa_in_app"));
        assert!(!plan_prompt(&input, false).contains("vs_target"));
    }

    #[test]
    fn mission_ids_are_stable() {
        assert_eq!(PLAN_ID, "plan");
        assert_eq!(campaign_id("x"), "campaign:x");
    }

    #[test]
    fn the_existing_only_section_comes_with_the_mode_only() {
        let on = plan_prompt_for(&full_input(), true, true);
        for needle in ["E45", "no_new_campaigns", "stays unused"] {
            assert!(on.contains(needle), "missing {needle}");
        }
        let off = plan_prompt_for(&full_input(), true, false);
        assert!(!off.contains("E45") && !off.contains("no_new_campaigns"));
        assert!(!plan_prompt_for(&full_input(), false, true).contains("E45"));
    }

    #[test]
    fn the_scope_section_comes_with_a_scope_only_and_replaces_the_existing_only_one() {
        let on = plan_prompt_with(&full_input(), true, true, true);
        for needle in [
            "E47",
            "ignored_campaigns",
            "may NOT be taken over",
            "bid strategy",
        ] {
            assert!(on.contains(needle), "missing {needle}");
        }
        assert!(
            !on.contains("may be taken over, because"),
            "the existing-only section allows what the scope forbids"
        );
        let off = plan_prompt_with(&full_input(), true, true, false);
        assert!(!off.contains("E47") && off.contains("E45"));
        assert!(!plan_prompt_with(&full_input(), false, false, true).contains("E47"));
        assert_eq!(
            plan_prompt_for(&full_input(), true, true),
            plan_prompt_with(&full_input(), true, true, false)
        );
        assert!(
            plan_mission_with(&full_input(), true, true, true)
                .system
                .contains("E47")
        );
    }
}
