use super::*;
use crate::{
    google::{
        Account, AdGroup, BidStrategy, Campaign, CampaignKind, Cents, Intent, Keyword, MatchType,
        Rsa,
    },
    input::AppStore,
};

fn kw(text: &str, match_type: MatchType) -> Keyword {
    Keyword {
        text: text.into(),
        match_type,
    }
}

fn campaign(name: &str, groups: &[(&str, Vec<Keyword>)]) -> Campaign {
    Campaign {
        app_store: None,
        kind: Default::default(),
        asset_groups: Vec::new(),
        name: name.into(),
        slug: crate::input::slugify(name),
        intent: Intent::Generic,
        daily_budget: Cents(5000),
        bid_strategy: BidStrategy::ManualCpc,
        rationale: "r".into(),
        planned_ad_groups: Vec::new(),
        ad_groups: groups
            .iter()
            .map(|(g, keywords)| AdGroup {
                main_keyword: String::new(),
                name: (*g).into(),
                default_cpc: Cents(120),
                cpc_rationale: String::new(),
                final_url: String::new(),
                keywords: keywords.clone(),
                negatives: Vec::new(),
                rsa: Rsa::default(),
            })
            .collect(),
        negatives: vec![kw("emprego", MatchType::Phrase)],
        assets: None,
    }
}

fn account() -> Account {
    Account {
        brand_kit: None,
        campaigns: vec![
            campaign(
                "Catálogo: uvas",
                &[(
                    "Uvas tintas",
                    vec![
                        kw("malbec", MatchType::Phrase),
                        kw("malbec", MatchType::Exact),
                    ],
                )],
            ),
            campaign("Marca Vinellu", &[("Vinellu marca", vec![])]),
        ],
    }
}

const CAMPAIGNS: &str = "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Status,Motivos do status,Custo,Conversões,Impr.,Cliques\nAtivada,\"Catálogo: uvas\",\"70,00\",Qualificado (limitado),a maioria dos anúncios foi limitada pela política,\"178,93\",\"0,00\",\"5.874\",156\nAtivada,Marca Vinellu,\"25,00\",Qualificado,,\"0,00\",\"0,00\",0,0\nPausada,Rotulos antigo,\"250,00\",Pausado,campanha pausada,\"0,00\",\"0,00\",0,0\nTotal: Conta,,,,,\"178,93\",\"0,00\",\"5.874\",156\n";

const KEYWORDS: &str = "Relatório de palavras-chave da rede de pesquisa\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da palavra-chave,Palavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Status,Motivos do status,CPC máx.,Impr.,Custo,Cliques,Conversões\nAtivado,\"\"\"malbec\"\"\",Correspondência de frase,\"Catálogo: uvas\",Uvas tintas,Limitado,abaixo do lance de primeira página,\"1,20\",\"2.296\",\"76,94\",65,\"0,00\"\nAtivado,\"\"\"vinellu\"\"\",Correspondência de frase,Marca Vinellu,Vinellu marca,Não qualificado,raramente exibido; baixa qualidade,\"0,60\",0,\"0,00\",0,\"0,00\"\n";

fn terms() -> String {
    let mut s = String::from(
        "Relatório de termos de pesquisa\n3 de outubro de 2026 - 5 de outubro de 2026\nTermo de pesquisa,Tipo de corresp.,Adicionada/excluída,Campanha,Grupo de anúncios,Cliques,Impr.,Custo,Conversões\n",
    );
    s.push_str("malbec,Correspondência exata,Nenhum,\"Catálogo: uvas\",Uvas tintas,4,74,\"4,74\",\"0,00\"\n");
    s.push_str("vagas emprego vinho,Correspondência de frase,Nenhum,\"Catálogo: uvas\",Uvas tintas,1,3,\"1,10\",\"0,00\"\n");
    s.push_str("vinho chato,Correspondência de frase,Excluída,\"Catálogo: uvas\",Uvas tintas,1,2,\"1,00\",\"0,00\"\n");
    for i in 0..35 {
        s.push_str(&format!(
            "malbec rotulo {i},Correspondência de frase,Nenhum,\"Catálogo: uvas\",Uvas tintas,1,5,\"0,{:02}\",\"0,00\"\n",
            i + 10
        ));
    }
    s
}

fn digest_all() -> Performance {
    let files: Vec<ReportInput> = vec![
        ("campanha.csv".into(), read_table(CAMPAIGNS.as_bytes())),
        ("palavras.csv".into(), read_table(KEYWORDS.as_bytes())),
        ("termos.csv".into(), read_table(terms().as_bytes())),
        ("notas.csv".into(), read_table(b"foo,bar\n1,2\n")),
    ];
    digest(&files, &account())
}

#[test]
fn campaigns_follow_the_run_and_others_are_ignored() {
    let p = digest_all();
    assert_eq!(p.window.as_ref().map(|w| w.days), Some(3));
    assert_eq!(p.reports.len(), 3);
    assert_eq!(p.unknown_files.len(), 1);
    assert!(p.unknown_files[0].starts_with("notas.csv: "));
    assert_eq!(p.ignored_campaigns, ["Rotulos antigo"]);
    let names: Vec<&str> = p.campaigns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Catálogo: uvas", "Marca Vinellu"]);

    let c = p.campaign("catálogo: UVAS").unwrap();
    assert_eq!(c.live_status, Some(LiveStatus::Enabled));
    assert!(c.status_reasons.contains("política"));
    assert_eq!(c.budget, Some(70.0));
    assert_eq!(c.metrics.clicks, 156);
    assert_eq!(c.metrics.impressions, 5874);
    assert_eq!(c.metrics.avg_cpc, Some(1.15));
    assert!(c.thin, "3 days is too little to judge");
}

#[test]
fn keywords_carry_their_signals() {
    let p = digest_all();
    let k = &p.campaigns[0].ad_groups[0].keywords[0];
    assert_eq!(
        (k.text.as_str(), k.match_type),
        ("malbec", Some(ReportedMatch::Phrase))
    );
    assert_eq!(k.signals, [Signal::BelowFirstPage]);
    assert_eq!(k.max_cpc, Some(1.2));
    assert_eq!(k.metrics.cost, 76.94);
    let brand = &p.campaigns[1].ad_groups[0].keywords[0];
    assert_eq!(brand.signals, [Signal::RarelyShown, Signal::LowQuality]);
}

#[test]
fn keywords_keep_broad_and_the_status_of_the_keyword_itself() {
    let text = "Relatório de palavras-chave\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da palavra-chave,Palavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Status,Cliques\nAtivado,malbec,Correspondência ampla,\"Catálogo: uvas\",Uvas tintas,Limitado,3\nPausado,\"\"\"malbec\"\"\",Correspondência de frase,\"Catálogo: uvas\",Uvas tintas,Qualificado,2\nRemovido,[malbec],Correspondência exata,\"Catálogo: uvas\",Uvas tintas,Qualificado,1\nAtivado,syrah,Correspondência modificada,\"Catálogo: uvas\",Uvas tintas,Qualificado,1\n";
    let files: Vec<ReportInput> = vec![("palavras.csv".into(), read_table(text.as_bytes()))];
    let p = digest(&files, &account());
    let seen: Vec<_> = p.campaigns[0].ad_groups[0]
        .keywords
        .iter()
        .map(|k| (k.text.as_str(), k.match_type, k.live_status))
        .collect();
    assert_eq!(
        seen,
        [
            (
                "malbec",
                Some(ReportedMatch::Broad),
                Some(LiveStatus::Enabled)
            ),
            (
                "malbec",
                Some(ReportedMatch::Phrase),
                Some(LiveStatus::Paused)
            ),
            (
                "malbec",
                Some(ReportedMatch::Exact),
                Some(LiveStatus::Removed)
            ),
            ("syrah", None, Some(LiveStatus::Enabled)),
        ],
        "the serving status in the Status column is not the keyword status"
    );
    assert!(p.reports.iter().any(|r| r.kind == ReportKind::Keywords));
}

#[test]
fn a_keywords_report_without_a_status_column_leaves_the_status_empty() {
    let text = "Keyword report\nKeyword,Match type,Campaign,Ad group,Clicks\nmalbec,Broad match,\"Catálogo: uvas\",Uvas tintas,3\n";
    let files: Vec<ReportInput> = vec![("kw.csv".into(), read_table(text.as_bytes()))];
    let p = digest(&files, &account());
    let k = &p.campaigns[0].ad_groups[0].keywords[0];
    assert_eq!(
        (k.match_type, k.live_status),
        (Some(ReportedMatch::Broad), None)
    );
}

#[test]
fn search_terms_are_marked_cut_and_summed() {
    let p = digest_all();
    let c = &p.campaigns[0];
    let g = &c.ad_groups[0];
    assert_eq!(g.search_terms_total, 38);
    assert_eq!(g.search_terms.len(), TERMS_PER_GROUP);
    assert_eq!(g.search_terms[0].text, "malbec", "most expensive first");
    let state = |t: &str| g.search_terms.iter().find(|x| x.text == t).map(|x| x.state);
    assert_eq!(state("malbec"), Some(TermState::Keyword));
    assert_eq!(state("vagas emprego vinho"), Some(TermState::Negative));
    assert_eq!(state("vinho chato"), Some(TermState::Excluded));
    assert_eq!(state("malbec rotulo 34"), Some(TermState::New));
    let listed: f64 = 4.74 + 1.10 + 1.00 + (10..45).map(|c| c as f64 / 100.0).sum::<f64>();
    assert!((g.cost_without_conversions - listed).abs() < 1e-6);
    let hidden = c.hidden_terms_cost.unwrap();
    assert!((hidden - (178.93 - listed)).abs() < 0.01, "{hidden}");
}

#[test]
fn without_a_campaign_report_totals_come_from_keywords() {
    let files: Vec<ReportInput> = vec![("k.csv".into(), read_table(KEYWORDS.as_bytes()))];
    let p = digest(&files, &account());
    assert_eq!(p.campaigns[0].metrics.clicks, 65);
    assert_eq!(p.campaigns[0].hidden_terms_cost, None);
    assert_eq!(p.campaigns[0].live_status, None);
}

const AD_GROUPS: &str = "Relatório do grupo de anúncios\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus do grupo de anúncios,Grupo de anúncios,Campanha,Código da moeda,CPC máx. padrão,Impr.,Custo,Cliques,Conversões,Valor conv.\nAtivado,Uvas tintas,\"Catálogo: uvas\",BRL,\"1,20\",\"2.300\",\"80,00\",70,\"2,00\",\"0,00\"\nAtivado,Grupo antigo,Rotulos antigo,BRL,\"1,00\",10,\"1,00\",1,\"0,00\",\"0,00\"\nTotal: Pesquisa,,,BRL,,\"2.310\",\"81,00\",71,\"2,00\",\"0,00\"\n";

#[test]
fn an_ad_group_report_gives_group_totals_and_no_keywords() {
    let files: Vec<ReportInput> = vec![("g.csv".into(), read_table(AD_GROUPS.as_bytes()))];
    let p = digest(&files, &account());
    assert_eq!(p.reports[0].kind, ReportKind::AdGroups);
    assert_eq!(p.ignored_campaigns, ["Rotulos antigo"]);
    let g = &p.campaigns[0].ad_groups[0];
    assert_eq!(g.name, "Uvas tintas");
    let m = g.metrics.as_ref().unwrap();
    assert_eq!((m.impressions, m.clicks, m.cost), (2300, 70, 80.0));
    assert_eq!(m.conversions, 2.0);
    assert!(g.keywords.is_empty() && g.search_terms.is_empty());
    assert_eq!(
        p.campaigns[0].metrics.clicks, 70,
        "without a campaign report, totals come from the groups"
    );
    assert_eq!(
        p.blind_reports(),
        ["Keywords", "SearchTerms"],
        "group totals say nothing about keywords"
    );
}

#[test]
fn enough_days_and_clicks_is_not_thin() {
    let csv = CAMPAIGNS
        .replace(
            "3 de outubro de 2026 - 5 de outubro de 2026",
            "1 de setembro de 2026 - 30 de setembro de 2026",
        )
        .replace(",156\n", ",1560\n");
    let files: Vec<ReportInput> = vec![("c.csv".into(), read_table(csv.as_bytes()))];
    let p = digest(&files, &account());
    assert_eq!(p.window.as_ref().map(|w| w.days), Some(30));
    assert!(!p.campaigns[0].thin);
    let brand = &p.campaigns[1];
    assert!(
        !brand.thin && brand.stalled,
        "a month without impressions is broken, not thin"
    );
}

const LOST: &str = "Parc. impr. perdidas na rede de pesquisa (orçamento)";

fn by_day(rows: &[(&str, &str)]) -> String {
    let mut s = format!(
        "Campanha por dia\n3 de outubro de 2026 - 5 de outubro de 2026\nCampanha,Dia,Cliques,{LOST}\n"
    );
    for (day, lost) in rows {
        s.push_str(&format!("Marca Vinellu,{day},1,\"{lost}%\"\n"));
    }
    s
}

#[test]
fn campaign_report_lost_share_wins_over_day_rows_in_any_file_order() {
    let campaigns = format!(
        "Relatório\n3 de outubro de 2026 - 5 de outubro de 2026\nCampanha,Cliques,{LOST}\nMarca Vinellu,3,\"40,00%\"\n"
    );
    let days = by_day(&[("2026-10-03", "10,00"), ("2026-10-05", "0,00")]);
    for files in [
        vec![("a.csv", campaigns.clone()), ("b.csv", days.clone())],
        vec![("a.csv", days.clone()), ("b.csv", campaigns.clone())],
    ] {
        let inputs: Vec<ReportInput> = files
            .iter()
            .map(|(n, t)| (n.to_string(), read_table(t.as_bytes())))
            .collect();
        let p = digest(&inputs, &account());
        assert_eq!(p.campaigns[1].lost_to_budget_pct, Some(40.0));
    }
}

#[test]
fn day_rows_alone_average_the_lost_share() {
    let days = by_day(&[
        ("2026-10-03", "10,00"),
        ("2026-10-04", "20,00"),
        ("2026-10-05", "0,00"),
    ]);
    let p = digest(&[("d.csv".into(), read_table(days.as_bytes()))], &account());
    assert_eq!(p.campaigns[1].lost_to_budget_pct, Some(10.0));
    assert_eq!(p.campaigns[1].metrics.clicks, 3);
}

#[test]
fn reports_of_different_periods_are_flagged_and_hidden_cost_is_not_guessed() {
    let terms = terms().replace(
        "3 de outubro de 2026 - 5 de outubro de 2026",
        "1 de outubro de 2026 - 5 de outubro de 2026",
    );
    let files: Vec<ReportInput> = vec![
        ("c.csv".into(), read_table(CAMPAIGNS.as_bytes())),
        ("t.csv".into(), read_table(terms.as_bytes())),
    ];
    let p = digest(&files, &account());
    assert!(p.mixed_windows);
    assert_eq!(p.campaigns[0].hidden_terms_cost, None);
    let windows: Vec<u32> = p
        .reports
        .iter()
        .filter_map(|r| r.window.as_ref().map(|w| w.days))
        .collect();
    assert_eq!(windows, [3, 5]);
    assert!(!digest_all().mixed_windows);
}

#[test]
fn assets_report_gives_each_text_its_label() {
    let csv = "Relatório de recursos\n3 de outubro de 2026 - 5 de outubro de 2026\nRecurso,Tipo de recurso,Campanha,Grupo de anúncios,Classificação de desempenho,Impr.\nDescubra seu vinho,Título,\"Catálogo: uvas\",Uvas tintas,Melhor,\"1.200\"\nTexto fraco,Descrição,\"Catálogo: uvas\",Uvas tintas,Baixo,40\n";
    let p = digest(&[("a.csv".into(), read_table(csv.as_bytes()))], &account());
    let assets = &p.campaigns[0].ad_groups[0].assets;
    assert_eq!(assets.len(), 2);
    assert_eq!(
        (
            assets[0].text.as_str(),
            assets[0].kind.as_str(),
            assets[0].label,
            assets[0].label_text.as_str(),
            assets[0].impressions
        ),
        (
            "Descubra seu vinho",
            "Título",
            AssetLabel::Best,
            "Melhor",
            1200
        )
    );
    assert_eq!(assets[1].label, AssetLabel::Low);
}

#[test]
fn asset_labels_read_in_both_languages() {
    for (text, want) in [
        ("Melhor", AssetLabel::Best),
        ("Best", AssetLabel::Best),
        ("Bom", AssetLabel::Good),
        ("Good", AssetLabel::Good),
        ("Baixo", AssetLabel::Low),
        ("Low", AssetLabel::Low),
        ("Aprendendo", AssetLabel::Learning),
        ("Learning", AssetLabel::Learning),
        ("Pendente", AssetLabel::Pending),
        ("Pending", AssetLabel::Pending),
        ("", AssetLabel::Unknown),
        ("--", AssetLabel::Unknown),
        ("Excelente", AssetLabel::Unknown),
    ] {
        assert_eq!(AssetLabel::parse(text), want, "{text:?}");
    }
}

#[test]
fn an_asset_carries_its_numbers_pin_and_status() {
    let csv = "Relatório de recursos\n3 de outubro de 2026 - 5 de outubro de 2026\nRecurso,Tipo de recurso,Campanha,Grupo de anúncios,Status do recurso,Posição fixada,Classificação de desempenho,Impr.,Cliques,Custo,Conversões\nDescubra seu vinho,Título,\"Catálogo: uvas\",Uvas tintas,Ativado,Posição 1,Melhor,\"1.200\",60,\"30,50\",\"2,00\"\nSem pin,Título,\"Catálogo: uvas\",Uvas tintas,Pausado,--,Bom,0,0,\"0,00\",\"0,00\"\n";
    let p = digest(&[("a.csv".into(), read_table(csv.as_bytes()))], &account());
    let a = &p.campaigns[0].ad_groups[0].assets;
    assert_eq!(a[0].clicks, 60);
    assert_eq!(a[0].cost, Cents(3050));
    assert_eq!(a[0].conversions, 2.0);
    assert_eq!(a[0].ctr_pct, Some(5.0));
    assert_eq!(a[0].pinned, Some(1));
    assert_eq!(a[0].status, Some(LiveStatus::Enabled));
    assert_eq!(a[1].pinned, None);
    assert_eq!(a[1].status, Some(LiveStatus::Paused));
    assert_eq!(a[1].ctr_pct, None);
    assert_eq!(a[1].cost, Cents(0));
}

#[test]
fn asset_group_assets_of_an_image_campaign_are_read() {
    let csv = "Asset group asset report\nOct 3, 2026 - Oct 5, 2026\nAsset,Asset type,Asset group,Campaign,Performance,Impr.,Clicks,Cost\nhero.png,Image,Tintos,\"Catálogo: uvas\",Low,\"2,000\",10,12.40\n";
    let p = digest(&[("a.csv".into(), read_table(csv.as_bytes()))], &account());
    let g = &p.campaigns[0].ad_groups[0];
    assert_eq!(g.name, "Tintos");
    assert_eq!(g.assets[0].text, "hero.png");
    assert_eq!(g.assets[0].kind, "Image");
    assert_eq!(g.assets[0].label, AssetLabel::Low);
    assert_eq!(g.assets[0].cost, Cents(1240));
}

#[test]
fn app_ad_assets_read_the_field_type() {
    let csv = "Relatório de recursos\n3 de outubro de 2026 - 5 de outubro de 2026\nRecurso,Tipo de campo,Campanha,Grupo de anúncios,Desempenho,Impr.\nBaixe agora,Título,\"Catálogo: uvas\",Uvas tintas,Aprendendo,100\n";
    let p = digest(&[("a.csv".into(), read_table(csv.as_bytes()))], &account());
    let a = &p.campaigns[0].ad_groups[0].assets[0];
    assert_eq!(a.kind, "Título");
    assert_eq!(a.label, AssetLabel::Learning);
}

const ADS_PT: &str = "Relatório de anúncios\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus do anúncio,Código do anúncio,URL final,Título 1,Posição do título 1,Título 2,Posição do título 2,Título 3,Descrição 1,Posição da descrição 1,Descrição 2,Campanha,Grupo de anúncios,Status,Qualidade do anúncio,Tipo de anúncio,Impr.,Cliques,Custo,Conversões\nAtivado,111,https://x.test,Vinho,Posição 1,Malbec,--,--,Compre já,--,Entrega rápida,\"Catálogo: uvas\",Uvas tintas,Qualificado,Média,Anúncio responsivo de pesquisa,\"1.000\",50,\"20,00\",\"3,00\"\nPausado,222,https://x.test,Outro,--,--,--,--,Texto,Posição 2,--,\"Catálogo: uvas\",Uvas tintas,Qualificado,Ruim,Anúncio responsivo de pesquisa,5,0,\"0,00\",\"0,00\"\nAtivado,333,https://x.test,Fora,--,--,--,--,Texto,--,--,Outra campanha,G,Qualificado,Boa,Anúncio responsivo de pesquisa,5,0,\"0,00\",\"0,00\"\n";

#[test]
fn an_ads_report_gives_each_ad_of_the_group() {
    let p = digest(
        &[("ads.csv".into(), read_table(ADS_PT.as_bytes()))],
        &account(),
    );
    assert_eq!(p.reports[0].kind, ReportKind::Ads);
    assert_eq!(p.ignored_campaigns, ["Outra campanha"]);
    let ads = &p.campaigns[0].ad_groups[0].ads;
    assert_eq!(ads.len(), 2);
    assert_eq!(ads[0].id, "111");
    assert_eq!(ads[0].status, Some(LiveStatus::Enabled));
    assert_eq!(ads[0].ad_strength, AdStrength::Average);
    assert_eq!(ads[0].final_url, "https://x.test");
    let h: Vec<(&str, Option<u8>)> = ads[0]
        .headlines
        .iter()
        .map(|t| (t.text.as_str(), t.pin))
        .collect();
    assert_eq!(h, [("Vinho", Some(1)), ("Malbec", None)]);
    let d: Vec<(&str, Option<u8>)> = ads[1]
        .descriptions
        .iter()
        .map(|t| (t.text.as_str(), t.pin))
        .collect();
    assert_eq!(d, [("Texto", Some(2))]);
    assert_eq!(ads[0].descriptions.len(), 2);
    assert_eq!(ads[0].metrics.clicks, 50);
    assert_eq!(ads[0].metrics.cost, 20.0);
    assert_eq!(ads[0].metrics.ctr_pct, Some(5.0));
    assert_eq!(ads[1].status, Some(LiveStatus::Paused));
    assert_eq!(ads[1].ad_strength, AdStrength::Poor);
}

#[test]
fn an_english_ads_report_reads_the_same() {
    let csv = "Ads report\nOct 3, 2026 - Oct 5, 2026\nAd status,Ad ID,Final URL,Headline 1,Headline 1 position,Description 1,Description 1 position,Campaign,Ad group,Ad strength,Ad type,Impr.,Clicks,Cost\nEnabled,9,https://x.test,Wine,3,Buy,--,\"Catálogo: uvas\",Uvas tintas,Good,Responsive search ad,\"1,000\",10,5.50\n";
    let p = digest(&[("a.csv".into(), read_table(csv.as_bytes()))], &account());
    let ad = &p.campaigns[0].ad_groups[0].ads[0];
    assert_eq!(ad.ad_strength, AdStrength::Good);
    assert_eq!(ad.headlines[0].pin, Some(3));
    assert_eq!(ad.descriptions[0].pin, None);
    assert_eq!(ad.ad_type, "Responsive search ad");
}

#[test]
fn an_app_ad_row_with_no_final_url_is_kept_in_its_group() {
    let mut app = campaign("Loja App", &[("Instalar", vec![])]);
    app.kind = CampaignKind::AppInstalls;
    let account = Account {
        brand_kit: None,
        campaigns: vec![app],
    };
    let csv = "Ads report\nOct 3, 2026 - Oct 5, 2026\nAd status,Ad ID,Final URL,Headline 1,Description 1,Campaign,Ad group,Ad type,Impr.,Clicks,Conversions\nEnabled,11,--,Install now,Free to try,Loja App,Instalar,App ad,100,5,1\nEnabled,12,--,--,--,Loja App,Instalar,App ad,50,2,0\n";
    let p = digest(&[("ads.csv".into(), read_table(csv.as_bytes()))], &account);
    let ads = &p.campaign("Loja App").unwrap().ad_groups[0].ads;
    assert_eq!(ads.len(), 2);
    assert!(ads.iter().all(|a| a.final_url.is_empty()));
    assert!(ads.iter().all(|a| a.ad_type == "App ad"));
    assert_eq!(ads[0].headlines[0].text, "Install now");
    assert!(ads[1].headlines.is_empty() && ads[1].descriptions.is_empty());
}

#[test]
fn the_other_pt_br_names_of_the_ad_columns_read_and_pins_stay_in_range() {
    let csv = "Relatório de anúncios\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus do anúncio,ID do anúncio,Título 1,Posição do título 1,Título 2,Posição do título 2,Descrição 1,Posição da descrição 1,Descrição 2,Posição da descrição 2,Campanha,Grupo de anúncios,Eficácia do anúncio,Impr.\nAtivado,7,Vinho,Posição 3,Malbec,Posição 12,Compre,Posição 3,Entrega,Posição 2,\"Catálogo: uvas\",Uvas tintas,Ruim,100\n";
    let p = digest(&[("a.csv".into(), read_table(csv.as_bytes()))], &account());
    let ad = &p.campaigns[0].ad_groups[0].ads[0];
    assert_eq!(ad.id, "7");
    assert_eq!(ad.ad_strength, AdStrength::Poor);
    assert_eq!(ad.headlines[0].pin, Some(3));
    assert_eq!(ad.headlines[1].pin, None, "12 is no position");
    assert_eq!(ad.descriptions[0].pin, None, "descriptions stop at 2");
    assert_eq!(ad.descriptions[1].pin, Some(2));
}

/// The by-day campaign report Google exports with `Segment > Day`: one row per campaign per day.
fn campaigns_by_day(rows: &[(&str, &str, &str, &str, &str, &str, &str)]) -> String {
    let mut s = String::from(
        "Relatório de campanha\n25 de setembro de 2026 - 9 de outubro de 2026\nDia,Status da campanha,Campanha,Orçamento,Status,Motivos do status,Custo,Conversões,Impr.,Cliques\n",
    );
    for (day, campaign, budget, reasons, cost, conversions, impressions) in rows {
        let clicks = if *impressions == "0" { "0" } else { "40" };
        s.push_str(&format!(
            "{day},Ativada,\"{campaign}\",\"{budget}\",Qualificado,{reasons},\"{cost}\",\"{conversions}\",{impressions},{clicks}\n"
        ));
    }
    s
}

fn live_by_day() -> Performance {
    let mut rows = Vec::new();
    for day in ["2026-09-25", "2026-10-01"] {
        rows.push((day, "Catálogo: uvas", "70,00", "", "0,00", "0,00", "0"));
        rows.push((
            day,
            "Marca Vinellu",
            "25,00",
            "Nenhum anúncio",
            "0,00",
            "0,00",
            "0",
        ));
    }
    for day in ["2026-10-02", "2026-10-05", "2026-10-09"] {
        rows.push((day, "Catálogo: uvas", "70,00", "", "30,00", "0,00", "900"));
    }
    rows.push((
        "2026-10-09",
        "Marca Vinellu",
        "25,00",
        "Nenhum anúncio",
        "0,00",
        "0,00",
        "0",
    ));
    let csv = campaigns_by_day(&rows);
    digest(&[("d.csv".into(), read_table(csv.as_bytes()))], &account())
}

#[test]
fn day_rows_alone_carry_the_budget_and_status_of_the_last_day() {
    let p = live_by_day();
    let brand = p.campaign("Marca Vinellu").unwrap();
    assert_eq!(brand.budget, Some(25.0));
    assert_eq!(brand.live_status, Some(LiveStatus::Enabled));
    assert_eq!(brand.status_reasons, "Nenhum anúncio");
}

#[test]
fn daily_cost_counts_the_days_since_the_first_impression() {
    let p = live_by_day();
    let c = p.campaign("Catálogo: uvas").unwrap();
    assert_eq!(c.days_running, Some(8), "2 to 9 October");
    assert_eq!(c.avg_daily_cost, Some(11.25), "90 over 8 days");
    assert_eq!(c.budget_use_pct, Some(16.07));
}

#[test]
fn no_impressions_for_a_week_or_no_ads_is_stalled_not_thin() {
    let p = live_by_day();
    let brand = p.campaign("Marca Vinellu").unwrap();
    assert!(brand.stalled);
    assert!(!brand.thin, "a broken campaign is not waiting for data");
    assert!(!p.campaign("Catálogo: uvas").unwrap().stalled);

    // A campaign report with a status reason of no ads is stalled whatever the days.
    let csv = CAMPAIGNS.replace("Qualificado,,", "Não qualificado,Nenhum anúncio,");
    let p = digest(&[("c.csv".into(), read_table(csv.as_bytes()))], &account());
    assert!(p.campaigns[1].stalled);
}

#[test]
fn clicks_without_conversions_while_another_campaign_converts_is_untracked() {
    let csv = CAMPAIGNS.replace(
        "Marca Vinellu,\"25,00\",Qualificado,,\"0,00\",\"0,00\",0,0",
        "Marca Vinellu,\"25,00\",Qualificado,,\"80,00\",\"40,00\",900,120",
    );
    let p = digest(&[("c.csv".into(), read_table(csv.as_bytes()))], &account());
    assert!(p.campaign("Catálogo: uvas").unwrap().untracked);
    assert!(!p.campaign("Marca Vinellu").unwrap().untracked);
    assert!(
        !p.campaign("Marca Vinellu").unwrap().thin,
        "40 conversions are enough to judge in 3 days"
    );

    // Nothing converts in the account: no campaign is singled out.
    assert!(!digest_all().campaigns[0].untracked);
}

#[test]
fn idle_budget_is_what_enabled_campaigns_leave_unspent() {
    let p = live_by_day();
    // Catálogo spends 11.25 of 70, Marca 0 of 25.
    assert_eq!(p.idle_budget, Some(83.75));
    assert_eq!(
        digest_all().idle_budget,
        Some(35.36),
        "3 days: 70 - 59.64 and 25 - 0"
    );
}

#[test]
fn missing_reports_are_named() {
    let p = live_by_day();
    assert_eq!(
        p.missing_reports,
        [
            ReportKind::Keywords,
            ReportKind::SearchTerms,
            ReportKind::Assets,
            ReportKind::Ads
        ]
    );
    assert_eq!(
        digest_all().missing_reports,
        [ReportKind::Assets, ReportKind::Ads]
    );
}

#[test]
fn findings_name_what_needs_attention() {
    let f = live_by_day().findings();
    assert!(
        f.iter()
            .any(|l| l.starts_with("stalled") && l.contains("Marca Vinellu")),
        "{f:?}"
    );
    assert!(
        f.iter().any(|l| l == "budget unspent every day: 83.75"),
        "{f:?}"
    );
    assert!(
        f.iter().any(|l| l.contains("Keywords, SearchTerms")),
        "{f:?}"
    );
    assert!(
        digest_all()
            .findings()
            .iter()
            .all(|l| !l.starts_with("missing"))
    );
}

const STRATEGY: &str = "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Tipo de estratégia de lances,Custo,Conversões,Impr.,Cliques\nAtivada,\"Catálogo: uvas\",\"70,00\",Maximizar as conversões,\"10,00\",\"0,00\",100,10\nAtivada,Marca Vinellu,\"25,00\",CPC manual,\"0,00\",\"0,00\",0,0\n";

#[test]
fn the_campaign_report_says_how_each_campaign_bids_today() {
    let files: Vec<ReportInput> = vec![("c.csv".into(), read_table(STRATEGY.as_bytes()))];
    let p = digest(&files, &account());
    let (catalog, brand) = (&p.campaigns[0], &p.campaigns[1]);
    assert_eq!(catalog.bid_strategy, "Maximizar as conversões");
    assert!(catalog.bids_unlike("Manual CPC"), "changed by hand");
    assert!(!catalog.bids_unlike("Maximize conversions"));
    assert!(!brand.bids_unlike("Manual CPC"));
    assert!(brand.bids_unlike("Maximize clicks"));
}

#[test]
fn a_report_without_the_strategy_column_says_nothing_about_bidding() {
    let files: Vec<ReportInput> = vec![("c.csv".into(), read_table(CAMPAIGNS.as_bytes()))];
    let p = digest(&files, &account());
    assert_eq!(p.campaigns[0].bid_strategy, "");
    assert!(!p.campaigns[0].bids_unlike("Manual CPC"));
}

#[test]
fn value_bidding_is_not_conversion_bidding() {
    let c = CampaignPerf {
        bid_strategy: "Maximizar o valor da conversão".into(),
        ..Default::default()
    };
    assert!(c.bids_unlike("Maximize conversions"));
}

const GROUP_STATUS: &str = "Relatório do grupo de anúncios\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus do grupo de anúncios,Grupo de anúncios,Campanha,Impr.,Custo,Cliques,Conversões\nAtivado,Uvas tintas,\"Catálogo: uvas\",10,\"1,00\",1,\"0,00\"\nPausado,Uvas paradas,\"Catálogo: uvas\",0,\"0,00\",0,\"0,00\"\nRemovido,Uvas mortas,\"Catálogo: uvas\",0,\"0,00\",0,\"0,00\"\n";

#[test]
fn the_ad_group_report_gives_the_status_of_each_group() {
    let files: Vec<ReportInput> = vec![("g.csv".into(), read_table(GROUP_STATUS.as_bytes()))];
    let p = digest(&files, &account());
    let status: Vec<Option<LiveStatus>> = p.campaigns[0]
        .ad_groups
        .iter()
        .map(|g| g.live_status)
        .collect();
    assert_eq!(
        status,
        [
            Some(LiveStatus::Enabled),
            Some(LiveStatus::Paused),
            Some(LiveStatus::Removed)
        ]
    );
}

const ASSET_GROUPS: &str = "Relatório de grupos de recursos\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus do grupo de recursos,Grupo de recursos,Campanha,Impr.,Custo,Conversões\nENABLED,Tintos,\"Catálogo: uvas\",100,\"5,00\",\"1,00\"\nENABLED,Brancos,\"Catálogo: uvas\",50,\"2,00\",\"0,00\"\n";

#[test]
fn an_asset_group_report_gives_group_totals_not_campaign_totals() {
    let files: Vec<ReportInput> = vec![("a.csv".into(), read_table(ASSET_GROUPS.as_bytes()))];
    let p = digest(&files, &account());
    assert_eq!(p.reports[0].kind, ReportKind::AdGroups);
    let c = &p.campaigns[0];
    let names: Vec<&str> = c.ad_groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["Tintos", "Brancos"]);
    assert_eq!(c.ad_groups[0].live_status, Some(LiveStatus::Enabled));
    assert_eq!(
        c.metrics.cost, 7.0,
        "the sum of the groups, not the last row"
    );
    assert_eq!(p.missing_reports[0], ReportKind::Campaigns);
}

/// An Android App campaign, an iOS one and a Search campaign: an account whose goal is installs.
fn app_account() -> Account {
    let app = |name: &str, store| {
        let mut c = campaign(name, &[]);
        c.kind = CampaignKind::AppInstalls;
        c.app_store = Some(store);
        c
    };
    Account {
        brand_kit: None,
        campaigns: vec![
            app("App Android", AppStore::GooglePlay),
            app("App iOS", AppStore::AppStore),
            campaign("Busca", &[]),
        ],
    }
}

const WINDOW_PT: &str = "1 de outubro de 2026 - 30 de outubro de 2026";

fn app_campaigns(ios_clicks: u32) -> String {
    format!(
        "Relatório de campanha\n{WINDOW_PT}\nCampanha,Orçamento,Custo,Conversões,Impr.,Cliques\nApp Android,\"50,00\",\"300,00\",\"400,00\",\"20.000\",900\nApp iOS,\"50,00\",\"200,00\",\"0,00\",\"15.000\",{ios_clicks}\nBusca,\"20,00\",\"100,00\",\"30,00\",\"5.000\",300\n"
    )
}

const ACTIONS_PT: &str = "Relatório de campanha\n1 de outubro de 2026 - 30 de outubro de 2026\nCampanha,Ação de conversão,Categoria de conversão,Conversões,Todas as conv.\nApp Android,App (Android) primeira abertura,Download,\"400,00\",\"410,00\"\nApp iOS,--,--,\"0,00\",\"0,00\"\nBusca,Compra no site,Compra,\"20,00\",\"20,00\"\nBusca,Contato,Contato,\"10,00\",\"12,00\"\nBusca,App (Android) primeira abertura,Download,\"0,00\",\"1,00\"\nTotal: Conta,,,\"430,00\",\"443,00\"\n";

fn digest_apps(campaigns: &str, actions: Option<&str>, account: &Account) -> Performance {
    let mut files: Vec<ReportInput> = vec![("c.csv".into(), read_table(campaigns.as_bytes()))];
    if let Some(actions) = actions {
        files.push(("a.csv".into(), read_table(actions.as_bytes())));
    }
    digest(&files, account)
}

#[test]
fn each_campaign_lists_the_conversion_actions_it_counted_most_first() {
    let p = digest_apps(&app_campaigns(600), Some(ACTIONS_PT), &app_account());
    assert_eq!(p.reports[1].kind, ReportKind::ConversionActions);
    let busca = p.campaign("Busca").unwrap();
    let names: Vec<&str> = busca
        .conversion_actions
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Compra no site",
            "Contato",
            "App (Android) primeira abertura"
        ]
    );
    assert_eq!(busca.conversion_actions[1].conversions, 10.0);
    assert_eq!(busca.conversion_actions[1].all_conversions, Some(12.0));
    assert_eq!(busca.conversion_actions[1].category, "Contato");
    assert!(
        p.campaign("App iOS").unwrap().conversion_actions.is_empty(),
        "-- is no action"
    );
    assert_eq!(p.campaigns[0].metrics.conversions, 400.0, "totals stay");
}

#[test]
fn the_conversion_actions_kept_per_campaign_are_capped() {
    let mut csv = String::from(
        "Campaign report\nOct 1, 2026 - Oct 30, 2026\nCampaign,Conversion action,Conversions\n",
    );
    for i in 0..8 {
        csv.push_str(&format!("Busca,Action {i},{}\n", i + 1));
    }
    let p = digest_apps(&app_campaigns(600), Some(&csv), &app_account());
    let kept = &p.campaign("Busca").unwrap().conversion_actions;
    assert_eq!(kept.len(), crate::perf::conversions::ACTIONS_PER_CAMPAIGN);
    assert_eq!(kept[0].name, "Action 7", "the most conversions stay");
}

#[test]
fn an_app_campaign_with_no_action_for_its_store_is_untracked_with_the_reason() {
    let p = digest_apps(&app_campaigns(600), Some(ACTIONS_PT), &app_account());
    let ios = p.campaign("App iOS").unwrap();
    assert!(ios.untracked);
    assert_eq!(ios.untracked_reason.as_deref(), Some(NO_ACTION_FOR_STORE));
    let android = p.campaign("App Android").unwrap();
    assert!(!android.untracked && android.untracked_reason.is_none());
    assert!(!p.campaign("Busca").unwrap().untracked);

    let f = p.findings();
    assert!(
        f.iter().any(|l| {
            l.starts_with("untracked, no conversion action for this store")
                && l.ends_with("App iOS")
        }),
        "{f:?}"
    );
    assert!(
        f.iter()
            .all(|l| !(l.starts_with("clicks without conversions") && l.contains("App iOS"))),
        "the generic line does not repeat it: {f:?}"
    );
    assert!(
        f.iter().any(|l| l.starts_with(
            "conversion actions of App Android: App (Android) primeira abertura (400)"
        )),
        "{f:?}"
    );
}

#[test]
fn an_action_that_names_the_other_store_does_not_count() {
    let csv = ACTIONS_PT.replace(
        "App iOS,--,--,\"0,00\",\"0,00\"",
        "App iOS,App (Android) primeira abertura,Download,\"5,00\",\"5,00\"",
    );
    let p = digest_apps(&app_campaigns(600), Some(&csv), &app_account());
    assert_eq!(
        p.campaign("App iOS").unwrap().untracked_reason.as_deref(),
        Some(NO_ACTION_FOR_STORE)
    );
    let ok = csv.replace("App iOS,App (Android)", "App iOS,App (iOS)");
    let p = digest_apps(&app_campaigns(600), Some(&ok), &app_account());
    assert_eq!(p.campaign("App iOS").unwrap().untracked_reason, None);
}

#[test]
fn clicks_not_enough_to_judge_or_no_conversion_report_leave_the_reason_out() {
    let few = digest_apps(&app_campaigns(50), Some(ACTIONS_PT), &app_account());
    assert_eq!(few.campaign("App iOS").unwrap().untracked_reason, None);

    let without = digest_apps(&app_campaigns(600), None, &app_account());
    let ios = without.campaign("App iOS").unwrap();
    assert!(ios.untracked, "the generic rule still applies");
    assert_eq!(ios.untracked_reason, None);
    assert!(
        without
            .findings()
            .iter()
            .all(|l| !l.contains("for this store"))
    );
}

#[test]
fn an_app_campaign_without_any_action_is_flagged_even_when_nothing_converts() {
    let nothing = app_campaigns(600).replace("\"400,00\"", "\"0,00\"");
    let actions = "Campaign report\nOct 1, 2026 - Oct 30, 2026\nCampaign,Conversion action,Conversions\nBusca,Contact,0.00\n";
    let p = digest_apps(&nothing, Some(actions), &app_account());
    for name in ["App Android", "App iOS"] {
        let c = p.campaign(name).unwrap();
        assert_eq!(
            c.untracked_reason.as_deref(),
            Some(NO_ACTION_FOR_STORE),
            "{name}"
        );
    }
}

#[test]
fn search_and_demand_gen_campaigns_counting_what_is_not_installs_are_named() {
    let p = digest_apps(&app_campaigns(600), Some(ACTIONS_PT), &app_account());
    let busca = p.campaign("Busca").unwrap();
    assert_eq!(busca.off_goal_actions, ["Compra no site", "Contato"]);
    assert!(
        p.campaign("App Android")
            .unwrap()
            .off_goal_actions
            .is_empty()
    );
    let f = p.findings();
    assert!(
        f.iter().any(|l| {
            l.starts_with("Busca optimizes on conversions that are not the goal")
                && l.ends_with("Compra no site, Contato")
        }),
        "{f:?}"
    );

    let mut account = app_account();
    account.campaigns[2].kind = CampaignKind::DemandGen;
    let p = digest_apps(&app_campaigns(600), Some(ACTIONS_PT), &account);
    assert_eq!(p.campaign("Busca").unwrap().off_goal_actions.len(), 2);

    account.campaigns[2].kind = CampaignKind::PerformanceMax;
    let p = digest_apps(&app_campaigns(600), Some(ACTIONS_PT), &account);
    assert!(p.campaign("Busca").unwrap().off_goal_actions.is_empty());
}

#[test]
fn without_an_app_campaign_the_goal_is_not_installs() {
    let site = Account {
        brand_kit: None,
        campaigns: vec![campaign("App Android", &[]), campaign("Busca", &[])],
    };
    let p = digest_apps(&app_campaigns(600), Some(ACTIONS_PT), &site);
    assert!(p.campaigns.iter().all(|c| c.off_goal_actions.is_empty()));
    assert!(p.campaigns.iter().all(|c| c.untracked_reason.is_none()));
    assert!(p.findings().iter().all(|l| !l.contains("not the goal")));
}

fn networks_pt(display_clicks: u32) -> String {
    format!(
        "Relatório de campanha\n{WINDOW_PT}\nCampanha,Rede (com parceiros de pesquisa),Impr.,Cliques,Custo,Conversões\nApp Android,Pesquisa Google,\"10.000\",400,\"150,00\",\"300,00\"\nApp Android,Rede de Display,\"5.000\",{display_clicks},\"150,00\",\"100,00\"\nTotal: Conta,,\"15.000\",1300,\"300,00\",\"400,00\"\n"
    )
}

fn digest_networks(csv: &str, account: &Account) -> Performance {
    digest(&[("n.csv".into(), read_table(csv.as_bytes()))], account)
}

#[test]
fn the_network_report_gives_each_campaign_its_shares_and_ctr() {
    let p = digest_networks(&networks_pt(750), &app_account());
    assert_eq!(p.reports[0].kind, ReportKind::Networks);
    let nets = &p.campaign("App Android").unwrap().networks;
    assert_eq!(nets.len(), 2);
    assert_eq!(
        nets[0].network,
        Network::Search,
        "a tie goes by network order"
    );
    assert_eq!(nets[0].cost_share_pct, Some(50.0));
    assert_eq!(nets[0].conversions_share_pct, Some(75.0));
    assert_eq!(nets[0].ctr_pct, Some(4.0));
    assert_eq!(nets[1].network, Network::Display);
    assert_eq!(nets[1].conversions_share_pct, Some(25.0));
    assert_eq!(nets[1].ctr_pct, Some(15.0));
    assert!(p.campaign("Busca").unwrap().networks.is_empty());
    assert_eq!(
        p.campaigns[0].metrics.clicks, 0,
        "a network report does not stand in for the campaign totals"
    );
}

#[test]
fn display_ctr_on_an_app_campaign_is_flagged_above_the_line_and_not_at_it() {
    let at = digest_networks(&networks_pt(750), &app_account());
    assert!(
        !at.campaign("App Android")
            .unwrap()
            .accidental_display_clicks
    );
    assert!(at.findings().iter().all(|l| !l.starts_with("Display CTR")));

    let above = digest_networks(&networks_pt(751), &app_account());
    assert!(
        above
            .campaign("App Android")
            .unwrap()
            .accidental_display_clicks
    );
    let f = above.findings();
    assert!(
        f.iter().any(|l| {
            l.starts_with("Display CTR of App Android is 15.02%, above 15%")
                && l.contains("do not raise its budget on cost per install alone")
        }),
        "{f:?}"
    );
    let line = "networks of App Android: search 50% of cost, 75% of conversions, CTR 4%; display 50% of cost";
    assert!(f.iter().any(|l| l.starts_with(line)), "{f:?}");
}

#[test]
fn display_ctr_is_flagged_the_same_in_an_english_report() {
    let csv = "Campaign report\nOct 1, 2026 - Oct 30, 2026\nCampaign,Network (with search partners),Impr.,Clicks,Cost,Conversions\nApp iOS,Display Network,\"5,000\",900,150.00,10.00\nApp iOS,Search Partners,\"1,000\",20,10.00,1.00\n";
    let p = digest_networks(csv, &app_account());
    let ios = p.campaign("App iOS").unwrap();
    assert!(ios.accidental_display_clicks);
    assert_eq!(ios.networks[0].network, Network::Display);
    assert_eq!(ios.networks[1].network, Network::SearchPartners);
}

#[test]
fn display_ctr_on_a_search_campaign_is_only_a_number() {
    let csv = networks_pt(900).replace("App Android", "Busca");
    let p = digest_networks(&csv, &app_account());
    let busca = p.campaign("Busca").unwrap();
    assert!(!busca.accidental_display_clicks);
    assert_eq!(busca.networks.len(), 2);
}

#[test]
fn a_single_network_gets_no_line_of_its_own() {
    let csv = "Campaign report\nOct 1, 2026 - Oct 30, 2026\nCampaign,Network,Impr.,Clicks,Cost\nBusca,Google search,\"1,000\",50,10.00\n";
    let p = digest_networks(csv, &app_account());
    assert_eq!(p.campaign("Busca").unwrap().networks.len(), 1);
    assert!(p.findings().iter().all(|l| !l.starts_with("networks of")));
}

const OUTSIDE_REPORT: &str = "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Custo,Conversões,Impr.,Cliques\nAtivada,\"Catálogo: uvas\",\"70,00\",\"100,00\",\"5,00\",\"5.000\",200\nAtivada,Antiga sem medir,\"40,00\",\"60,00\",\"0,00\",\"3.000\",150\nPausada,Antiga pausada,\"40,00\",\"60,00\",\"0,00\",\"3.000\",150\nRemovida,Antiga removida,\"40,00\",\"60,00\",\"0,00\",\"3.000\",150\nTotal: Conta,,,,,,\n";

#[test]
fn campaigns_outside_the_run_keep_their_numbers_and_the_blind_ones_are_flagged() {
    let files = vec![("c.csv".to_string(), read_table(OUTSIDE_REPORT.as_bytes()))];
    let p = digest(&files, &account());
    assert_eq!(p.ignored_campaigns.len(), 3);
    assert_eq!(p.outside.len(), 3);
    let by = |name: &str| p.outside.iter().find(|o| o.name == name).unwrap();
    let blind = by("Antiga sem medir");
    assert!(blind.spends_blind);
    assert_eq!(blind.live_status, Some(LiveStatus::Enabled));
    assert_eq!(blind.budget, Some(40.0));
    assert_eq!(blind.metrics.clicks, 150);
    assert_eq!(blind.cost_share_pct, Some(21.43));
    assert!(!by("Antiga pausada").spends_blind);
    assert!(!by("Antiga removida").spends_blind);
    assert_eq!(p.outside_blind().len(), 1);
    assert!(
        p.findings()
            .iter()
            .any(|l| l.contains("Antiga sem medir (21.43% of the account cost, 150 clicks)")),
        "{:?}",
        p.findings()
    );
}

#[test]
fn a_campaign_outside_the_run_is_read_from_day_rows_too() {
    let csv = "Campaign report\nOct 1, 2026 - Oct 3, 2026\nDay,Campaign status,Campaign,Budget,Cost,Conversions,Impr.,Clicks\n2026-10-01,Enabled,Old,40.00,10.00,0.00,500,60\n2026-10-02,Paused,Old,40.00,10.00,0.00,500,60\n2026-10-01,Enabled,\"Catálogo: uvas\",70.00,50.00,4.00,900,80\n";
    let files = vec![("d.csv".to_string(), read_table(csv.as_bytes()))];
    let p = digest(&files, &account());
    let old = &p.outside[0];
    assert_eq!(old.name, "Old");
    assert_eq!(old.metrics.clicks, 120);
    assert_eq!(old.live_status, Some(LiveStatus::Paused), "latest day wins");
    assert!(!old.spends_blind, "paused now");
}

#[test]
fn without_a_campaigns_report_nothing_is_known_of_the_campaigns_outside() {
    let p = digest_all_without_campaigns();
    assert_eq!(p.ignored_campaigns, Vec::<String>::new());
    assert!(p.outside.is_empty());
}

fn digest_all_without_campaigns() -> Performance {
    let files = vec![("palavras.csv".to_string(), read_table(KEYWORDS.as_bytes()))];
    digest(&files, &account())
}

fn asset_perf(text: &str, label: AssetLabel, impressions: u64) -> AssetPerf {
    AssetPerf {
        text: text.into(),
        kind: "Headline".into(),
        label,
        label_text: String::new(),
        impressions,
        clicks: 0,
        cost: Cents(0),
        conversions: 0.0,
        ctr_pct: None,
        pinned: None,
        status: None,
    }
}

fn ad_perf(strength: AdStrength, impressions: u64) -> AdPerf {
    let mut ad = AdPerf {
        ad_strength: strength,
        ..Default::default()
    };
    ad.metrics.impressions = impressions;
    ad
}

fn group_with(assets: Vec<AssetPerf>, ads: Vec<AdPerf>, conversions: f64) -> AdGroupPerf {
    let mut g = AdGroupPerf {
        assets,
        ads,
        ..Default::default()
    };
    g.metrics = Some(Metrics {
        conversions,
        ..Default::default()
    });
    g
}

#[test]
fn ad_findings_name_low_assets_that_ran() {
    let g = group_with(
        vec![
            asset_perf("fraco", AssetLabel::Low, 500),
            asset_perf("novo", AssetLabel::Low, 10),
            asset_perf("bom", AssetLabel::Best, 900),
        ],
        Vec::new(),
        0.0,
    );
    assert_eq!(
        g.ad_findings(false),
        vec![AdFinding::LowAssets {
            texts: vec!["fraco".into()]
        }],
        "a Low asset with too few impressions is not judged yet"
    );
    let mut spent = asset_perf("caro", AssetLabel::Low, 5);
    spent.cost = Cents(300);
    let g = group_with(vec![spent], Vec::new(), 0.0);
    assert_eq!(
        g.ad_findings(false),
        vec![AdFinding::LowAssets {
            texts: vec!["caro".into()]
        }],
        "spend is enough to judge"
    );
}

#[test]
fn a_converting_group_without_a_best_asset_says_so() {
    let g = group_with(
        vec![asset_perf("a", AssetLabel::Good, 400)],
        vec![ad_perf(AdStrength::Poor, 300)],
        4.0,
    );
    assert_eq!(g.ad_findings(false), vec![AdFinding::NoBestAsset]);
}

/// An ad with the numbers `ad_findings` judges.
fn ad_with(
    id: &str,
    strength: AdStrength,
    impressions: u64,
    clicks: u64,
    conversions: f64,
) -> AdPerf {
    let mut ad = ad_perf(strength, impressions);
    ad.id = id.into();
    ad.metrics.clicks = clicks;
    ad.metrics.conversions = conversions;
    ad
}

fn trailing(g: &AdGroupPerf) -> Vec<AdFinding> {
    g.ad_findings(false)
        .into_iter()
        .filter(|f| matches!(f, AdFinding::TrailingAd { .. }))
        .collect()
}

#[test]
fn an_ad_below_the_click_floor_is_not_judged_whatever_its_strength() {
    let few = AD_JUDGE_CLICKS - 1;
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Poor, 5_000, few, 0.0),
            ad_with("2", AdStrength::Excellent, 1_000, few, 8.0),
        ],
        8.0,
    );
    assert!(trailing(&g).is_empty(), "{:?}", g.ad_findings(false));
}

#[test]
fn conversion_rates_are_not_compared_below_the_conversion_floor() {
    // CTR is equal and CVR is 60% apart, but 2 + 5 conversions are under the floor.
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Average, 2_000, 200, 2.0),
            ad_with("2", AdStrength::Excellent, 2_000, 200, 5.0),
        ],
        7.0,
    );
    assert!(trailing(&g).is_empty(), "7 conversions across the pair");
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Average, 2_000, 200, 1.0),
            ad_with("2", AdStrength::Excellent, 2_000, 200, 8.0),
        ],
        9.0,
    );
    assert!(trailing(&g).is_empty(), "9 conversions across the pair");
}

#[test]
fn close_rates_with_a_large_sample_name_no_ad_even_when_ad_strength_differs() {
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Average, 5_000, 380, 18.0),
            ad_with("2", AdStrength::Excellent, 5_000, 400, 20.0),
        ],
        38.0,
    );
    assert!(trailing(&g).is_empty(), "{:?}", g.ad_findings(false));
}

#[test]
fn an_ad_with_a_ctr_gap_and_enough_clicks_is_named() {
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Excellent, 1_000, 100, 0.0),
            ad_with("2", AdStrength::Excellent, 2_500, 150, 0.0),
            ad_with("3", AdStrength::Good, 2_000, 0, 0.0),
        ],
        0.0,
    );
    assert_eq!(
        trailing(&g),
        vec![AdFinding::TrailingAd {
            ad: "2".into(),
            metric: AdMetric::Ctr,
            rate_pct: 6.0,
            best_pct: 10.0,
        }]
    );
}

#[test]
fn an_ad_with_a_cvr_gap_and_enough_conversions_is_named_by_cvr_before_ctr() {
    // Equal CTR: the gap is only in CVR (10% against 5%, 20 + 10 conversions).
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Poor, 2_000, 200, 10.0),
            ad_with("2", AdStrength::Excellent, 2_000, 200, 20.0),
        ],
        30.0,
    );
    assert_eq!(
        trailing(&g),
        vec![AdFinding::TrailingAd {
            ad: "1".into(),
            metric: AdMetric::Cvr,
            rate_pct: 5.0,
            best_pct: 10.0,
        }]
    );
    // A gap in both: one finding for the ad, and it is the CVR one.
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Good, 4_000, 200, 10.0),
            ad_with("2", AdStrength::Good, 2_000, 200, 20.0),
        ],
        30.0,
    );
    let found = trailing(&g);
    assert_eq!(found.len(), 1);
    assert!(matches!(
        &found[0],
        AdFinding::TrailingAd {
            metric: AdMetric::Cvr,
            ..
        }
    ));
}

#[test]
fn a_paused_ad_is_never_judged_and_a_lone_ad_has_no_finding() {
    let mut paused = ad_with("1", AdStrength::Poor, 5_000, 200, 0.0);
    paused.status = Some(LiveStatus::Paused);
    let g = group_with(
        Vec::new(),
        vec![
            paused,
            ad_with("2", AdStrength::Excellent, 1_000, 200, 20.0),
        ],
        20.0,
    );
    assert!(trailing(&g).is_empty(), "a paused ad is not compared");
    let g = group_with(
        Vec::new(),
        vec![ad_with("2", AdStrength::Poor, 1_000, 200, 20.0)],
        20.0,
    );
    assert!(trailing(&g).is_empty(), "one ad has nothing to trail");
}

#[test]
fn a_thin_campaign_gets_no_ad_finding() {
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Poor, 1_000, 100, 0.0),
            ad_with("2", AdStrength::Excellent, 2_500, 250, 30.0),
        ],
        30.0,
    );
    assert!(!trailing(&g).is_empty());
    assert!(g.ad_findings(true).is_empty());
}

#[test]
fn a_trailing_ad_without_an_id_is_named_by_its_first_headline() {
    let mut weak = ad_with("", AdStrength::Poor, 1_000, 100, 0.0);
    weak.headlines = vec![AdText {
        text: "Acme Tools".into(),
        pin: None,
    }];
    let g = group_with(
        Vec::new(),
        vec![weak, ad_with("2", AdStrength::Good, 1_000, 200, 0.0)],
        0.0,
    );
    let found = trailing(&g);
    assert!(
        matches!(&found[0], AdFinding::TrailingAd { ad, .. } if ad == "Acme Tools"),
        "{found:?}"
    );
}

#[test]
fn ad_findings_say_nothing_without_ratings_or_with_thin_data() {
    let unrated = group_with(
        vec![asset_perf("a", AssetLabel::Unknown, 900)],
        Vec::new(),
        4.0,
    );
    assert!(unrated.ad_findings(false).is_empty());
    let thin = group_with(
        vec![asset_perf("a", AssetLabel::Low, 900)],
        vec![ad_perf(AdStrength::Poor, 900)],
        4.0,
    );
    assert!(thin.ad_findings(true).is_empty(), "thin moves nothing");
}

#[test]
fn performance_findings_list_the_ads_to_replace() {
    let mut p = Performance::default();
    p.campaigns.push(CampaignPerf {
        name: "Camp".into(),
        ad_groups: vec![AdGroupPerf {
            name: "g1".into(),
            ..group_with(vec![asset_perf("fraco", AssetLabel::Low, 500)], vec![], 0.0)
        }],
        ..Default::default()
    });
    let lines = p.findings();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Camp / g1") && l.contains("fraco")),
        "{lines:?}"
    );
}

#[test]
fn a_short_older_asset_object_loads_with_report_text_label() {
    let a: AssetPerf = serde_json::from_str(
        r#"{"text":"Buy now","kind":"Headline","label":"Low","impressions":10}"#,
    )
    .unwrap();
    assert_eq!(a.label, AssetLabel::Low);
    assert_eq!(
        (a.clicks, a.cost, a.pinned, a.status),
        (0, Cents(0), None, None)
    );
    assert_eq!(a.label_text, "");
}

#[test]
fn asset_labels_load_from_report_text_and_snake_case() {
    for (text, want) in [
        ("Best", AssetLabel::Best),
        ("Good", AssetLabel::Good),
        ("Low", AssetLabel::Low),
        ("low", AssetLabel::Low),
        ("Learning", AssetLabel::Learning),
        ("Pending", AssetLabel::Pending),
        ("Not applicable", AssetLabel::Unknown),
        ("not_applicable", AssetLabel::Unknown),
        ("unknown", AssetLabel::Unknown),
    ] {
        let got: AssetLabel = serde_json::from_value(text.into()).unwrap();
        assert_eq!(got, want, "{text}");
    }
    assert_eq!(serde_json::to_value(AssetLabel::Low).unwrap(), "low");
    assert_eq!(
        serde_json::to_value(AssetLabel::Unknown).unwrap(),
        "unknown"
    );
}

#[test]
fn ad_strength_loads_from_report_text_and_saves_snake_case() {
    for (text, want) in [
        ("Average", AdStrength::Average),
        ("Poor", AdStrength::Poor),
        ("average", AdStrength::Average),
    ] {
        let got: AdStrength = serde_json::from_value(text.into()).unwrap();
        assert_eq!(got, want, "{text}");
    }
    assert_eq!(
        serde_json::to_value(AdStrength::Average).unwrap(),
        "average"
    );
}

#[test]
fn an_ad_that_leads_on_cvr_is_not_named_on_ctr() {
    // A leads on CVR (10% against 5%) and trails on CTR (10% against 20%). Both are over the
    // click floor and the pair has 30 conversions: only the CVR trailer is named.
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("A", AdStrength::Good, 2_000, 200, 20.0),
            ad_with("B", AdStrength::Good, 1_000, 200, 10.0),
        ],
        30.0,
    );
    assert_eq!(
        trailing(&g),
        vec![AdFinding::TrailingAd {
            ad: "B".into(),
            metric: AdMetric::Cvr,
            rate_pct: 5.0,
            best_pct: 10.0,
        }]
    );
}

#[test]
fn an_exact_thirty_percent_gap_trails() {
    // 7 against 10 conversions on 100 clicks is exactly 30 percent below.
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Good, 1_000, 100, 7.0),
            ad_with("2", AdStrength::Good, 1_000, 100, 10.0),
        ],
        17.0,
    );
    assert_eq!(
        trailing(&g),
        vec![AdFinding::TrailingAd {
            ad: "1".into(),
            metric: AdMetric::Cvr,
            rate_pct: 7.0,
            best_pct: 10.0,
        }]
    );
    // Just inside the gap is not named.
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Good, 1_000, 100, 8.0),
            ad_with("2", AdStrength::Good, 1_000, 100, 10.0),
        ],
        18.0,
    );
    assert!(trailing(&g).is_empty(), "{:?}", g.ad_findings(false));
}

#[test]
fn the_cvr_best_is_picked_among_ads_over_the_conversion_floor() {
    // CTR is equal. A (2 of 100) has the top CVR but cannot be compared: 2 + 7 is under the
    // floor. B (7 of 400) is the best that can: against C (4 of 400) 11 conversions are enough.
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("A", AdStrength::Good, 1_000, 100, 2.0),
            ad_with("B", AdStrength::Good, 4_000, 400, 7.0),
            ad_with("C", AdStrength::Good, 4_000, 400, 4.0),
        ],
        13.0,
    );
    assert_eq!(
        trailing(&g),
        vec![AdFinding::TrailingAd {
            ad: "C".into(),
            metric: AdMetric::Cvr,
            rate_pct: 1.0,
            best_pct: 1.75,
        }]
    );
}

#[test]
fn an_ad_with_no_id_and_no_headline_gets_no_finding() {
    let mut nameless = ad_with("", AdStrength::Good, 2_500, 150, 0.0);
    nameless.id.clear();
    let g = group_with(
        Vec::new(),
        vec![nameless, ad_with("2", AdStrength::Good, 1_000, 100, 0.0)],
        0.0,
    );
    let found = g.ad_findings(false);
    assert!(
        found.iter().all(|f| !matches!(
            f,
            AdFinding::TrailingAd { ad, .. } if ad.is_empty()
        )),
        "{found:?}"
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn rows_of_the_same_ad_id_are_one_ad() {
    // Two segments of one ad: 100 clicks over 1000 and over 2500 impressions. Taken apart the
    // ad trails itself on CTR. Taken together it is alone and has nothing to trail.
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Good, 1_000, 100, 0.0),
            ad_with("1", AdStrength::Good, 2_500, 100, 0.0),
        ],
        0.0,
    );
    assert!(trailing(&g).is_empty(), "{:?}", g.ad_findings(false));
    // Two rows of 60 clicks add up to one judged ad (120 clicks) that has another to trail.
    let g = group_with(
        Vec::new(),
        vec![
            ad_with("1", AdStrength::Good, 1_000, 60, 0.0),
            ad_with("1", AdStrength::Good, 1_000, 60, 0.0),
            ad_with("2", AdStrength::Good, 1_000, 200, 0.0),
        ],
        0.0,
    );
    assert_eq!(
        trailing(&g),
        vec![AdFinding::TrailingAd {
            ad: "1".into(),
            metric: AdMetric::Ctr,
            rate_pct: 6.0,
            best_pct: 20.0,
        }]
    );
}

#[test]
fn an_ad_without_an_id_is_one_ad_by_its_creative() {
    let text = |t: &str| AdText {
        text: t.into(),
        pin: None,
    };
    let row = |impressions: u64, clicks: u64| {
        let mut a = ad_with("", AdStrength::Good, impressions, clicks, 0.0);
        a.id.clear();
        a.headlines = vec![text("Vinho tinto")];
        a.final_url = "https://x.com".into();
        a
    };
    let g = group_with(Vec::new(), vec![row(1_000, 100), row(2_500, 100)], 0.0);
    assert!(trailing(&g).is_empty(), "{:?}", g.ad_findings(false));
}

#[test]
fn an_ads_row_of_an_outside_campaign_is_kept_apart_and_makes_no_outside_entry() {
    let csv = "Ads report\nOct 3, 2026 - Oct 5, 2026\nAd status,Ad ID,Final URL,Headline 1,Description 1,Campaign,Ad group,Impr.\nEnabled,5,https://x.test/old,Wine,Buy,Rotulos antigo,legacy,\"1,000\"\n";
    let p = digest(&[("a.csv".into(), read_table(csv.as_bytes()))], &account());
    assert!(
        p.outside.is_empty(),
        "no campaign report, no status or budget"
    );
    assert_eq!(p.ignored_campaigns, ["Rotulos antigo"]);
    let c = p.outside_ads_of("ROTULOS antigo").unwrap();
    assert_eq!(c.ad_groups[0].name, "legacy");
    assert_eq!(c.ad_groups[0].ads[0].final_url, "https://x.test/old");
    assert!(p.outside_ads_of("Marca Vinellu").is_none());
    assert!(p.campaigns.iter().all(|c| c.ad_groups.is_empty()));
}

// ---- scope (mads optimize --only-campaign, --only-group) ----

fn scope_of(campaigns: &[&str], groups: &[(&str, &str)]) -> Scope {
    Scope {
        campaigns: campaigns.iter().map(|c| (*c).to_string()).collect(),
        groups: groups
            .iter()
            .map(|(campaign, group)| ScopedGroup {
                campaign: (*campaign).into(),
                group: (*group).into(),
            })
            .collect(),
    }
}

#[test]
fn an_empty_scope_puts_everything_in() {
    let s = Scope::default();
    assert!(s.is_empty());
    assert!(s.in_scope("Any campaign"));
    assert!(s.group_in("Any campaign", "any group"));
    assert!(!s.group_only("Any campaign"));
    assert!(!s.has_campaign("Any campaign"));
    assert!(!s.has_groups());
}

#[test]
fn a_whole_campaign_scope_keeps_every_group_of_it_and_nothing_else() {
    let s = scope_of(&["Shop - Search"], &[]);
    assert!(!s.is_empty());
    assert!(s.has_campaign("Shop - Search") && s.in_scope("Shop - Search"));
    assert!(!s.group_only("Shop - Search"));
    assert!(s.group_in("Shop - Search", "Red wines"));
    assert!(!s.in_scope("Shop - App"));
    assert!(!s.group_in("Shop - App", "Install"));
}

#[test]
fn a_group_only_campaign_keeps_just_its_listed_groups() {
    let s = scope_of(&[], &[("Shop - Discover", "Discover wines")]);
    assert!(s.group_only("Shop - Discover") && s.in_scope("Shop - Discover"));
    assert!(!s.has_campaign("Shop - Discover"));
    assert!(s.has_groups());
    assert!(s.group_in("Shop - Discover", "Discover wines"));
    assert!(!s.group_in("Shop - Discover", "Other group"));
    assert!(!s.group_in("Shop - Search", "Discover wines"));
    assert_eq!(s.groups_of("Shop - Discover").count(), 1);
}

#[test]
fn a_campaign_listed_whole_is_not_group_only_even_with_a_listed_group() {
    let s = scope_of(&["Shop - Search"], &[("Shop - Search", "Red wines")]);
    assert!(!s.group_only("Shop - Search"));
    assert!(s.group_in("Shop - Search", "White wines"));
}

#[test]
fn scope_names_compare_normalized() {
    let s = scope_of(&["CAMPANHA São"], &[("Loja - Descoberta", "VINHOS Tintos")]);
    assert!(s.has_campaign("campanha são"));
    assert!(s.group_only("loja - DESCOBERTA"));
    assert!(s.group_in("loja - descoberta", "vinhos tintos"));
    assert!(!s.group_in("loja - descoberta", "vinhos brancos"));
}

#[test]
fn an_empty_scope_writes_nothing_and_an_old_workspace_loads() {
    let json = serde_json::to_string(&Performance::default()).unwrap();
    assert!(!json.contains("\"scope\""), "{json}");
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(value.get("scope").is_none());
    let loaded: Performance = serde_json::from_value(value.clone()).unwrap();
    assert!(loaded.scope.is_empty());
    let p = Performance {
        scope: scope_of(&["A"], &[("B", "g")]),
        ..Default::default()
    };
    value = serde_json::to_value(&p).unwrap();
    assert_eq!(value["scope"]["campaigns"][0], "A");
    let back: Performance = serde_json::from_value(value).unwrap();
    assert_eq!(back.scope, p.scope);
}

#[test]
fn keep_scope_drops_the_report_groups_outside_a_group_only_campaign() {
    let group = |name: &str| AdGroupPerf {
        name: name.into(),
        ..Default::default()
    };
    let camp = |name: &str| CampaignPerf {
        name: name.into(),
        ad_groups: vec![group("In"), group("Out")],
        ..Default::default()
    };
    let mut p = Performance {
        campaigns: vec![camp("Only groups"), camp("Whole")],
        scope: scope_of(&["Whole"], &[("Only groups", "in")]),
        ..Default::default()
    };
    p.keep_scope();
    assert_eq!(p.campaign("Only groups").unwrap().ad_groups.len(), 1);
    assert_eq!(p.campaign("Only groups").unwrap().ad_groups[0].name, "In");
    assert_eq!(p.campaign("Whole").unwrap().ad_groups.len(), 2);
}

// ---- account detail: every campaign, in the run or not ----

/// Keywords and search terms of "Rotulos antigo", a campaign no run planned.
const OUTSIDE_KEYWORDS: &str = "Relatório de palavras-chave da rede de pesquisa\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da palavra-chave,Palavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Status,Impr.,Custo,Cliques,Conversões\nAtivado,vinho tinto,Correspondência ampla,Rotulos antigo,Tintos,Qualificado,\"1.000\",\"30,00\",40,\"2,00\"\nAtivado,\"\"\"malbec\"\"\",Correspondência de frase,\"Catálogo: uvas\",Uvas tintas,Qualificado,\"2.296\",\"76,94\",65,\"0,00\"\nTotal: Conta,,,,,,\"3.296\",\"106,94\",105,\"2,00\"\n";

const OUTSIDE_TERMS: &str = "Relatório de termos de pesquisa\n3 de outubro de 2026 - 5 de outubro de 2026\nTermo de pesquisa,Tipo de corresp.,Adicionada/excluída,Campanha,Grupo de anúncios,Cliques,Impr.,Custo,Conversões\nvinho tinto suave,Correspondência ampla,Nenhum,Rotulos antigo,Tintos,12,300,\"9,00\",\"1,00\"\nvinho tinto seco,Correspondência ampla,Adicionada,Rotulos antigo,Tintos,3,80,\"2,10\",\"0,00\"\nvinho barato,Correspondência ampla,Excluída,Rotulos antigo,Tintos,1,20,\"0,50\",\"0,00\"\nmalbec,Correspondência exata,Nenhum,\"Catálogo: uvas\",Uvas tintas,4,74,\"4,74\",\"0,00\"\n";

fn detail_of(files: &[(&str, &str)]) -> AccountDetail {
    let files: Vec<ReportInput> = files
        .iter()
        .map(|(name, body)| (name.to_string(), read_table(body.as_bytes())))
        .collect();
    account_detail(&files)
}

#[test]
fn account_detail_reads_keywords_and_terms_of_every_campaign() {
    let d = detail_of(&[
        ("campanha.csv", CAMPAIGNS),
        ("palavras.csv", OUTSIDE_KEYWORDS),
        ("termos.csv", OUTSIDE_TERMS),
    ]);
    assert!(d.missing.is_empty(), "{:?}", d.missing);
    let names: Vec<&str> = d.campaigns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        ["Catálogo: uvas", "Marca Vinellu", "Rotulos antigo"],
        "every campaign the reports name, in the order they first appear"
    );
    let old = d.campaign("rotulos ANTIGO").unwrap();
    assert_eq!(old.live_status, Some(LiveStatus::Paused));
    let g = &old.ad_groups[0];
    assert_eq!(g.name, "Tintos");
    assert_eq!(g.keywords.len(), 1);
    assert_eq!(g.keywords[0].match_type, Some(ReportedMatch::Broad));
    assert_eq!(g.keywords[0].metrics.clicks, 40);
    let states: Vec<(&str, TermState)> = g
        .search_terms
        .iter()
        .map(|t| (t.text.as_str(), t.state))
        .collect();
    assert_eq!(
        states,
        [
            ("vinho tinto suave", TermState::New),
            ("vinho tinto seco", TermState::Keyword),
            ("vinho barato", TermState::Excluded),
        ],
        "with no plan to compare, the state comes from the Added/Excluded column"
    );
    assert_eq!(g.search_terms[0].match_type, "Correspondência ampla");
    assert_eq!(g.search_terms[0].metrics.clicks, 12);
    let uvas = d.campaign("Catálogo: uvas").unwrap();
    assert_eq!(uvas.ad_groups[0].keywords[0].text, "malbec");
    assert_eq!(uvas.ad_groups[0].search_terms.len(), 1);
}

#[test]
fn account_detail_names_the_reports_it_needs_and_lacks() {
    let d = detail_of(&[("campanha.csv", CAMPAIGNS)]);
    assert_eq!(d.missing, [ReportKind::Keywords, ReportKind::SearchTerms]);
    let d = detail_of(&[("palavras.csv", OUTSIDE_KEYWORDS)]);
    assert_eq!(d.missing, [ReportKind::SearchTerms]);
    assert_eq!(
        d.campaigns().len(),
        2,
        "a keywords report alone still names campaigns"
    );
}

#[test]
fn account_detail_skips_files_that_are_not_reports() {
    let files: Vec<ReportInput> = vec![
        ("notas.csv".into(), read_table(b"foo,bar\n1,2\n")),
        (
            "palavras.csv".into(),
            read_table(OUTSIDE_KEYWORDS.as_bytes()),
        ),
        ("termos.csv".into(), read_table(OUTSIDE_TERMS.as_bytes())),
    ];
    let d = account_detail(&files);
    assert_eq!(d.unknown_files.len(), 1);
    assert!(d.unknown_files[0].starts_with("notas.csv: "));
    assert_eq!(d.campaigns().len(), 2);
}

/// A search terms report of one ad group with `n` terms, the cheapest last.
fn many_terms(n: usize) -> String {
    let mut body = String::from(
        "Relatório de termos de pesquisa\n3 de outubro de 2026 - 5 de outubro de 2026\nTermo de pesquisa,Tipo de corresp.,Adicionada/excluída,Campanha,Grupo de anúncios,Cliques,Impr.,Custo,Conversões\n",
    );
    for i in 0..n {
        let cost = n - i;
        body.push_str(&format!(
            "vinho tinto {i},Correspondência ampla,Nenhum,Rotulos antigo,Tintos,1,10,\"{cost},00\",\"0,00\"\n"
        ));
    }
    body
}

#[test]
fn account_detail_keeps_every_search_term_of_a_group() {
    let terms = many_terms(TERMS_PER_GROUP + 15);
    let d = detail_of(&[("palavras.csv", OUTSIDE_KEYWORDS), ("termos.csv", &terms)]);
    let g = &d.campaign("Rotulos antigo").unwrap().ad_groups[0];
    assert_eq!(g.search_terms_total, TERMS_PER_GROUP + 15);
    assert_eq!(
        g.search_terms.len(),
        TERMS_PER_GROUP + 15,
        "mads gaps sums every term per product, the long tail included"
    );
    assert_eq!(
        g.search_terms[0].text, "vinho tinto 0",
        "most expensive first"
    );
    let last = g.search_terms.last().map(|t| t.text.as_str());
    assert_eq!(last, Some("vinho tinto 44"));
    let clicks: u64 = g.search_terms.iter().map(|t| t.metrics.clicks).sum();
    assert_eq!(clicks, 45);
}

#[test]
fn digest_still_cuts_the_terms_account_detail_keeps() {
    let terms = many_terms(TERMS_PER_GROUP + 15);
    let files: Vec<ReportInput> = vec![("termos.csv".into(), read_table(terms.as_bytes()))];
    let account = Account {
        brand_kit: None,
        campaigns: vec![campaign("Rotulos antigo", &[("Tintos", Vec::new())])],
    };
    let p = digest(&files, &account);
    let g = &p.campaigns[0].ad_groups[0];
    assert_eq!(g.search_terms_total, TERMS_PER_GROUP + 15);
    assert_eq!(
        g.search_terms.len(),
        TERMS_PER_GROUP,
        "the agents see the cut list"
    );
    assert_eq!(g.search_terms[0].text, "vinho tinto 0");
}

#[test]
fn account_detail_tells_when_the_reports_cover_different_periods() {
    let d = detail_of(&[
        ("palavras.csv", OUTSIDE_KEYWORDS),
        ("termos.csv", OUTSIDE_TERMS),
    ]);
    let w = d.window.as_ref().unwrap();
    assert_eq!(
        (w.start.as_str(), w.end.as_str(), w.days),
        ("2026-10-03", "2026-10-05", 3)
    );
    assert!(!d.mixed_windows);
    let later = OUTSIDE_TERMS.replace(
        "3 de outubro de 2026 - 5 de outubro de 2026",
        "1 de setembro de 2026 - 30 de setembro de 2026",
    );
    let d = detail_of(&[("palavras.csv", OUTSIDE_KEYWORDS), ("termos.csv", &later)]);
    assert!(
        d.mixed_windows,
        "keywords and search terms of different periods do not add up"
    );
}

#[test]
fn a_group_named_in_two_reports_is_one_group() {
    let terms = OUTSIDE_TERMS.replace(",Rotulos antigo,Tintos,", ",ROTULOS ANTIGO,tintos,");
    let d = detail_of(&[("palavras.csv", OUTSIDE_KEYWORDS), ("termos.csv", &terms)]);
    let c = d.campaign("Rotulos antigo").unwrap();
    assert_eq!(c.ad_groups.len(), 1, "names compare through normalize");
    assert_eq!(c.ad_groups[0].name, "Tintos", "the first spelling stays");
    assert_eq!(c.ad_groups[0].keywords.len(), 1);
    assert_eq!(c.ad_groups[0].search_terms.len(), 3);
}

#[test]
fn a_keyword_whose_plain_status_says_paused_cannot_serve() {
    let pt = "Relatório de palavras-chave da rede de pesquisa\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da palavra-chave,Palavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Status,Impr.,Custo,Cliques,Conversões\nAtivado,vinho tinto,Correspondência ampla,Rotulos antigo,Tintos,Campanha pausada,0,\"0,00\",0,\"0,00\"\nAtivado,malbec,Correspondência ampla,Rotulos antigo,Uvas,Qualificado,10,\"1,00\",1,\"0,00\"\nAtivado,syrah,Correspondência ampla,Rotulos antigo,Velho,Grupo de anúncios removido,0,\"0,00\",0,\"0,00\"\n";
    let en = "Search keyword report\nOctober 3, 2026 - October 5, 2026\nKeyword status,Keyword,Match type,Campaign,Ad group,Status,Impr.,Cost,Clicks,Conversions\nEnabled,red wine,Broad match,Old labels,Reds,Campaign paused,0,0.00,0,0.00\nEnabled,malbec,Broad match,Old labels,Grapes,Eligible,10,1.00,1,0.00\n";
    for (body, expected) in [(pt, vec![true, false, true]), (en, vec![true, false])] {
        let d = detail_of(&[("palavras.csv", body)]);
        let flags: Vec<bool> = d.campaigns()[0]
            .ad_groups
            .iter()
            .map(|g| g.keywords[0].not_serving)
            .collect();
        assert_eq!(flags, expected, "{body}");
    }
}

// ---- E52: a keyword that already serves in a live campaign of an --alongside run ----

/// A live account where "Routes" serves "central station tickets" as phrase.
fn alongside_live(alongside: bool, baseline: Account) -> Live {
    Live {
        baseline,
        performance: Performance {
            alongside,
            live_keywords: vec![LiveKeyword {
                campaign: "Routes".into(),
                text: "central station tickets".into(),
                match_type: MatchType::Phrase,
            }],
            ..Performance::default()
        },
    }
}

#[test]
fn e52_refuses_a_new_keyword_that_serves_in_a_live_campaign() {
    let own_base = || Account {
        brand_kit: None,
        campaigns: vec![campaign(
            "Gaps: Stations",
            &[(
                "Central Station",
                vec![kw("central station tickets", MatchType::Phrase)],
            )],
        )],
    };
    // (keyword, match type, campaign of the plan, mode on, base run, E52 expected)
    let cases = [
        (
            "Central  Station Tickets",
            MatchType::Phrase,
            "Gaps: Stations",
            true,
            Account::default(),
            true,
        ),
        (
            "central station tickets",
            MatchType::Exact,
            "Gaps: Stations",
            true,
            Account::default(),
            false,
        ),
        (
            "central station bus",
            MatchType::Phrase,
            "Gaps: Stations",
            true,
            Account::default(),
            false,
        ),
        (
            "central station tickets",
            MatchType::Phrase,
            "Gaps: Stations",
            false,
            Account::default(),
            false,
        ),
        (
            "central station tickets",
            MatchType::Phrase,
            "Routes",
            true,
            Account::default(),
            false,
        ),
        (
            "central station tickets",
            MatchType::Phrase,
            "Gaps: Stations",
            true,
            own_base(),
            false,
        ),
    ];
    for (text, m, name, on, base, expected) in cases {
        let live = alongside_live(on, base);
        let plan = [campaign(
            name,
            &[(
                "Central Station",
                vec![kw("central station", MatchType::Exact), kw(text, m)],
            )],
        )];
        let issues = live.live_keyword_issues(&plan);
        let codes: Vec<&str> = issues.iter().map(|i| i.code.as_str()).collect();
        if expected {
            assert_eq!(codes, ["E52"], "{text} {m:?} {name}");
            assert_eq!(issues[0].path, "campaigns[0].ad_groups[0].keywords[1]");
            assert!(
                issues[0].message.contains("'Routes'") && issues[0].message.contains("phrase"),
                "{}",
                issues[0].message
            );
        } else {
            assert!(codes.is_empty(), "{text} {m:?} {name} on={on}: {issues:?}");
        }
    }
}

/// Google serves "carménère" and "carmenere" as the same search: E52 folds accents both ways, in
/// exact and phrase, and the message keeps the plan's spelling.
#[test]
fn e52_ignores_accents_in_both_directions() {
    let live = Live {
        baseline: Account::default(),
        performance: Performance {
            alongside: true,
            live_keywords: vec![
                LiveKeyword {
                    campaign: "Vinellu - Vinhos".into(),
                    text: "vinho carménère".into(),
                    match_type: MatchType::Exact,
                },
                LiveKeyword {
                    campaign: "Vinellu - Vinhos".into(),
                    text: "melhor carmenere".into(),
                    match_type: MatchType::Phrase,
                },
            ],
            ..Performance::default()
        },
    };
    // (keyword, match type, E52 expected)
    let cases = [
        ("vinho carmenere", MatchType::Exact, true),
        ("Vinho Carme\u{301}ne\u{300}re", MatchType::Exact, true),
        ("melhor carménère", MatchType::Phrase, true),
        ("MELHOR CARMÉNÈRE", MatchType::Phrase, true),
        ("vinho carmenere", MatchType::Phrase, false),
        ("melhor carménère", MatchType::Exact, false),
        ("vinho malbec", MatchType::Exact, false),
    ];
    for (text, m, expected) in cases {
        let plan = [campaign("Gaps: chile", &[("Chile", vec![kw(text, m)])])];
        let issues = live.live_keyword_issues(&plan);
        let codes: Vec<&str> = issues.iter().map(|i| i.code.as_str()).collect();
        if expected {
            assert_eq!(codes, ["E52"], "{text} {m:?}");
            assert!(
                issues[0].message.contains(&format!("'{text}'"))
                    && issues[0].message.contains("'Vinellu - Vinhos'"),
                "{}",
                issues[0].message
            );
        } else {
            assert!(codes.is_empty(), "{text} {m:?}: {issues:?}");
        }
    }
}
