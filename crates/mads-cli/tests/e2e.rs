#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::{Path, PathBuf},
};

use assert_cmd::Command;
use serde_json::{Value, json};

const SITE: &str = "https://vinellu.com";

fn texts(prefix: &str, n: usize) -> Vec<String> {
    (1..=n).map(|i| format!("{prefix} numero {i}")).collect()
}

fn resp(calls: Vec<(&str, Value)>) -> Value {
    let tool_calls: Vec<Value> = calls
        .into_iter()
        .enumerate()
        .map(|(i, (n, a))| json!({"id": format!("c{i}"), "name": n, "arguments": a}))
        .collect();
    json!({"text": null, "tool_calls": tool_calls, "usage": {"input_tokens": 100, "output_tokens": 20, "cost_usd": null}})
}

/// `mission` with the detail call a live group needs first (`LIVE_DETAIL`) in front of its tools.
fn with_detail(mut mission: Value, group: &str) -> Value {
    let call = json!({"id": "detail", "name": "get_ad_group_performance", "arguments": {"ad_group": group}});
    mission["tool_calls"]
        .as_array_mut()
        .expect("a mission has tool calls")
        .insert(0, call);
    mission
}

/// A kit of distinct ideas, three of them short, as `set_brand_kit` and the ad rules expect.
fn brand_kit() -> Value {
    json!({"headlines": ["Reviews reais de vinhos", "Notas de quem provou", "Baixe grátis", "Safras comentadas",
                         "Comunidade de enófilos", "Harmonize seu jantar", "Avalie seus rótulos", "Descubra rótulos novos",
                         "Guarde sua adega", "Vinellu no celular"],
           "descriptions": ["Leia reviews de quem provou e escolha melhor. Baixe o app.",
                            "Safras, notas e harmonizações num lugar só. Cadastre-se grátis.",
                            "Monte sua adega virtual e siga amigos. Comece agora."],
           "differentiators": ["Reviews de quem provou o vinho", "Safras comentadas pela comunidade"]})
}

/// The variants as headlines, the main one first, then the first variant with its modifier.
fn ad_group(name: &str, variants: &[&str]) -> Value {
    let mut headlines: Vec<String> = variants.iter().map(|v| v.to_string()).collect();
    headlines.push(format!("{} review", variants[0]));
    let fillers = [
        format!("Opinião sobre {name}"),
        "Compare antes de abrir".into(),
        "Vale a pena provar".into(),
    ];
    headlines.extend(fillers.into_iter().take(5 - headlines.len()));
    json!({"name": name, "default_cpc": 1.5, "cpc_rationale": "estimativa",
           "keywords": {"variants": variants, "modifiers": ["review"], "exact_heads": true},
           "negatives": [{"text": "emprego", "match": "phrase"}],
           "rsa": {"headlines": headlines, "descriptions": ["Descricao do grupo para teste"], "path1": "vinhos", "path2": ""}})
}

fn assets(site: &str) -> Value {
    let sitelinks: Vec<Value> = ["app", "sobre", "blog", "ajuda"]
        .iter()
        .map(|p| json!({"text": format!("Link {p}"), "url": format!("{site}/{p}")}))
        .collect();
    json!({"sitelinks": sitelinks, "callouts": texts("Callout", 4), "snippets": [{"header": "types", "values": texts("Tipo", 3)}]})
}

fn plan(site: &str) -> Value {
    let _ = site;
    let kit = brand_kit();
    let plan = json!({"campaigns": [
        {"name": "Vinellu - Catalogo", "intent": "catalog", "daily_budget": 30.0, "bid_strategy": {"type": "manual_cpc"}, "rationale": "intencao alta",
         "ad_groups": [{"name": "alamos", "theme": "alamos", "entity_ids": ["alamos-malbec"]}, {"name": "luigi", "theme": "luigi", "entity_ids": ["luigi-bosca"]}]},
        {"name": "Vinellu - Marca", "intent": "brand", "daily_budget": 20.0, "bid_strategy": {"type": "manual_cpc"}, "rationale": "protege marca",
         "ad_groups": [{"name": "marca", "theme": "vinellu", "entity_ids": []}]}
    ]});
    resp(vec![
        ("set_brand_kit", kit),
        ("set_account_plan", plan),
        ("finish", json!({})),
    ])
}

fn catalog_campaign(site: &str) -> Value {
    resp(vec![
        (
            "upsert_ad_group",
            ad_group("alamos", &["alamos malbec", "alamos"]),
        ),
        ("upsert_ad_group", ad_group("luigi", &["luigi bosca"])),
        ("set_assets", assets(site)),
        ("finish", json!({})),
    ])
}

fn brand_campaign(site: &str) -> Value {
    resp(vec![
        (
            "upsert_ad_group",
            ad_group("marca", &["vinellu", "vinellu app"]),
        ),
        ("set_assets", assets(site)),
        ("finish", json!({})),
    ])
}

struct Project {
    dir: tempfile::TempDir,
    site: String,
}

impl Project {
    fn new(site: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            r#"[business]
name = "Vinellu"
url = "{site}"
language = "pt-BR"
locations = ["Brazil"]
goal = "cadastros no app"
description = "App social de vinhos com reviews, safras e harmonização."
competitors = ["Vivino"]
avoid = ["melhor do mundo"]

[[business.pages]]
name = "app"
url = "{site}/app"
[[business.pages]]
name = "sobre"
url = "{site}/sobre"
[[business.pages]]
name = "blog"
url = "{site}/blog"
[[business.pages]]
name = "ajuda"
url = "{site}/ajuda"

[budget]
daily = 50
currency = "BRL"
max_cpc = 3.0

[catalog]
file = "catalog.csv"
"#
        );
        fs::write(dir.path().join("business.toml"), toml).unwrap();
        let csv = format!(
            "name,url,category,aliases,third_party\nAlamos Malbec,{site}/w/alamos,malbec,alamos,true\nLuigi Bosca,{site}/w/luigi,malbec,,true\n"
        );
        fs::write(dir.path().join("catalog.csv"), csv).unwrap();
        Self {
            dir,
            site: site.into(),
        }
    }

    fn script(&self, name: &str, missions: Value) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::write(&path, json!({"missions": missions}).to_string()).unwrap();
        path
    }

    fn full_script(&self) -> PathBuf {
        self.script("script.json", json!({"plan": [plan(&self.site)], "campaign:vinellu-catalogo": [catalog_campaign(&self.site)], "campaign:vinellu-marca": [brand_campaign(&self.site)]}))
    }

    fn mads(&self) -> Command {
        let mut c = Command::cargo_bin("mads").unwrap();
        c.current_dir(self.dir.path())
            .env_remove("GITHUB_ACTIONS")
            .env_remove("MADS_PROVIDER")
            .env_remove("MADS_FORMAT")
            .env_remove("MADS_IMAGE_PROVIDER")
            .env_remove("MADS_IMAGE_MODEL")
            .env_remove("GEMINI_API_KEY")
            .env_remove("OPENAI_API_KEY");
        c
    }

    fn generate(&self, script: &Path, extra: &[&str]) -> assert_cmd::assert::Assert {
        self.mads()
            .args([
                "generate",
                "business.toml",
                "--provider",
                "replay",
                "--script",
            ])
            .arg(script)
            .args(["--out", "out", "--mission-retries", "0"])
            .args(extra)
            .assert()
    }

    fn run_dir(&self) -> PathBuf {
        let mut dirs: Vec<PathBuf> = fs::read_dir(self.dir.path().join("out"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        dirs.sort();
        dirs.pop().expect("a run directory")
    }
}

#[test]
fn help_lists_the_commands() {
    let out = Command::cargo_bin("mads")
        .unwrap()
        .arg("--help")
        .assert()
        .success();
    let text = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    for cmd in ["init", "generate", "optimize", "export", "providers"] {
        assert!(text.contains(cmd), "{cmd} missing in help");
    }
}

#[test]
fn providers_lists_the_documented_names() {
    let out = Command::cargo_bin("mads")
        .unwrap()
        .arg("providers")
        .assert()
        .success();
    let text = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    for name in [
        "anthropic",
        "openai",
        "claude-cli",
        "codex-cli",
        "gemini-cli",
        "ollama",
    ] {
        assert!(text.contains(name), "{name} missing:\n{text}");
    }
    assert!(!text.contains("replay"), "replay is hidden");
}

#[test]
fn generate_with_json_format_streams_valid_events_and_writes_the_run_dir() {
    let p = Project::new(SITE);
    let out = p
        .generate(&p.full_script(), &["--format", "json", "--skip-url-check"])
        .success();
    let stdout = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    let events: Vec<Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect();
    assert_eq!(events.first().unwrap()["event"]["type"], "run_started");
    let last = &events.last().unwrap()["event"];
    assert_eq!(
        (last["type"].as_str(), last["exit_code"].as_i64()),
        (Some("run_finished"), Some(0))
    );
    let run = p.run_dir();
    for f in [
        "1-campaign.csv",
        "2-ad-groups.csv",
        "3-keywords.csv",
        "4-negative-keywords.csv",
        "5-responsive-search-ads.csv",
    ] {
        assert!(run.join("google-ads/bulk").join(f).exists(), "{f}");
        assert!(
            !run.join("google-ads").join(f).exists(),
            "{f} must not also sit in the google-ads root"
        );
    }
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(
        report.starts_with("> Import only `google-ads/editor/account.csv` into Google Ads Editor."),
        "{report}"
    );
    for f in [
        "report.md",
        "workspace.json",
        "run.json",
        "events.ndjson",
        "input/business.toml",
        "input/catalog.csv",
    ] {
        assert!(run.join(f).exists(), "{f}");
    }
    let ndjson = fs::read_to_string(run.join("events.ndjson")).unwrap();
    assert_eq!(
        ndjson.lines().count(),
        events.len(),
        "events.ndjson has every event"
    );
}

#[test]
fn generate_in_plain_format_prints_mission_lines() {
    let p = Project::new(SITE);
    let out = p
        .generate(&p.full_script(), &["--format", "plain", "--skip-url-check"])
        .success();
    let text = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    assert!(
        text.contains("[plan] > set_brand_kit")
            && text.contains("[campaign:vinellu-marca]")
            && text.contains("[run] done (exit 0)"),
        "{text}"
    );
}

#[test]
fn github_actions_env_selects_the_github_format() {
    let p = Project::new(SITE);
    let summary = p.dir.path().join("summary.md");
    let out = p
        .mads()
        .env("GITHUB_ACTIONS", "true")
        .env("GITHUB_STEP_SUMMARY", &summary)
        .args([
            "generate",
            "business.toml",
            "--provider",
            "replay",
            "--script",
        ])
        .arg(p.full_script())
        .args(["--out", "out", "--skip-url-check"])
        .assert()
        .success();
    assert!(String::from_utf8_lossy(&out.get_output().stdout).contains("[run] done"));
    let md = fs::read_to_string(summary).unwrap();
    assert!(
        md.contains("# mads report: Vinellu"),
        "report goes to the step summary"
    );
}

#[test]
fn a_missing_business_file_exits_2() {
    let p = Project::new(SITE);
    fs::remove_file(p.dir.path().join("business.toml")).unwrap();
    p.generate(&p.full_script(), &[])
        .code(2)
        .stderr(predicates::str::contains("business.toml"));
}

#[test]
fn an_invalid_business_file_exits_2_and_names_the_key() {
    let p = Project::new(SITE);
    let toml = fs::read_to_string(p.dir.path().join("business.toml"))
        .unwrap()
        .replace("daily = 50", "daily = 50.123");
    fs::write(p.dir.path().join("business.toml"), toml).unwrap();
    p.generate(&p.full_script(), &[])
        .code(2)
        .stderr(predicates::str::contains("budget.daily"));
}

#[test]
fn missing_and_unknown_providers_exit_2() {
    let p = Project::new(SITE);
    p.mads()
        .args(["generate", "business.toml"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("--provider"));
    p.mads()
        .args(["generate", "business.toml", "--provider", "gpt-9000"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("mads providers"));
    assert!(
        !p.dir.path().join("out").exists(),
        "a failed start must not leave a run directory behind"
    );
}

#[test]
fn unreachable_urls_exit_3_and_export_can_skip_the_check() {
    let p = Project::new("http://127.0.0.1:1");
    p.generate(&p.full_script(), &["--format", "plain"]).code(3);
    let run = p.run_dir();
    assert!(!run.join("google-ads/bulk/1-campaign.csv").exists());
    assert!(
        fs::read_to_string(run.join("report.md"))
            .unwrap()
            .contains("E15")
    );
    p.mads()
        .arg("export")
        .arg(&run)
        .arg("--skip-url-check")
        .assert()
        .success();
    assert!(run.join("google-ads/bulk/1-campaign.csv").exists());
}

#[test]
fn a_failed_mission_exits_1_and_resume_finishes_the_run() {
    let p = Project::new(SITE);
    let partial = p.script(
        "partial.json",
        json!({"plan": [plan(SITE)], "campaign:vinellu-catalogo": [catalog_campaign(SITE)]}),
    );
    p.generate(&partial, &["--skip-url-check"]).code(1);
    let run = p.run_dir();
    let rest = p.script(
        "rest.json",
        json!({"campaign:vinellu-marca": [brand_campaign(SITE)]}),
    );
    p.mads()
        .args(["generate", "--resume"])
        .arg(&run)
        .args(["--provider", "replay", "--script"])
        .arg(rest)
        .arg("--skip-url-check")
        .assert()
        .success();
    assert!(run.join("google-ads/bulk/1-campaign.csv").exists());
}

#[test]
fn export_on_a_missing_run_dir_fails_with_code_1() {
    Command::cargo_bin("mads")
        .unwrap()
        .args(["export", "/nonexistent/run"])
        .assert()
        .code(1);
}

// ---- mads init ----

/// A tiny HTTP server: home page, sitemap and 404 for everything else.
fn serve_site() -> String {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let site = base.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (status, ctype, body) = match path.as_str() {
                "/" => (
                    "200 OK",
                    "text/html",
                    format!(
                        "<html><head><title>Vinellu</title><meta name=\"description\" content=\"App de vinhos\"></head><body><a href=\"{site}/app\">App</a><p>App social de vinhos</p></body></html>"
                    ),
                ),
                "/sitemap.xml" => (
                    "200 OK",
                    "application/xml",
                    format!(
                        "<urlset><url><loc>{site}/w/alamos</loc></url><url><loc>{site}/w/luigi</loc></url></urlset>"
                    ),
                ),
                _ => ("404 Not Found", "text/plain", "not found".to_string()),
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    base
}

fn init_script(site: &str) -> Value {
    let calls = vec![
        ("fetch_page", json!({"url": site})),
        ("fetch_sitemap", json!({})),
        ("search_site", json!({"names": ["Álamos", "Luigi Bosca"]})),
        (
            "write_business",
            json!({"name": "Vinellu", "url": site, "language": "pt-BR", "locations": ["Brazil"], "goal": "cadastros no app",
            "description": "App social de vinhos com reviews, safras e harmonização.", "pages": [{"name": "app", "url": format!("{site}/app")}], "restricted": ["alcohol"]}),
        ),
        (
            "add_catalog_items",
            json!({"items": [
            {"name": "Alamos Malbec", "url": format!("{site}/w/alamos"), "category": "malbec", "aliases": ["alamos"], "third_party": true},
            {"name": "Luigi Bosca", "url": format!("{site}/w/luigi"), "category": "malbec", "third_party": true}]}),
        ),
        (
            "write_research",
            json!({"summary": "A social app for wine lovers. People rate labels and follow friends.",
            "opportunities": [{"name": "Labels by name", "intent": "catalog", "searches": ["alamos malbec"],
            "demand": "high", "competition": "low", "evidence": "Bestsellers get searched by name."}]}),
        ),
        ("finish", json!({})),
    ];
    resp(calls)
}

fn init_cmd(p: &Project, site: &str, script: &Path, extra: &[&str]) -> assert_cmd::assert::Assert {
    p.mads()
        .env("MADS_ALLOW_PRIVATE_HOSTS", "1")
        .args([
            "init",
            "--from-url",
            site,
            "--daily-budget",
            "50",
            "--currency",
            "BRL",
            "--provider",
            "replay",
            "--script",
        ])
        .arg(script)
        .args(["--out-dir", "site", "--mission-retries", "0"])
        .args(extra)
        .assert()
}

#[test]
fn init_with_a_strategy_writes_it_and_lowers_purchase_for_alcohol() {
    let site = serve_site();
    let p = Project::new(SITE);
    let script = p.script("init.json", json!({"init": [init_script(&site)]}));
    let product = format!("{site}/w/alamos");
    let out = init_cmd(
        &p,
        &site,
        &script,
        &["--strategy", "need", "--product", &product],
    )
    .success();
    let toml = fs::read_to_string(p.dir.path().join("site/business.toml")).unwrap();
    assert!(
        toml.contains("[strategy]") && toml.contains("intent = \"consideration\""),
        "{toml}"
    );
    let md = fs::read_to_string(p.dir.path().join("site/STRATEGY.md")).unwrap();
    assert!(
        md.starts_with("Intent lowered from purchase to consideration"),
        "{md}"
    );
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("Intent lowered"), "{stderr}");
}

#[test]
fn bad_strategy_flags_exit_2_before_any_model_call() {
    let site = serve_site();
    let p = Project::new(SITE);
    let script = p.script("init.json", json!({"init": []}));
    for (extra, needle) in [
        (
            vec!["--strategy", "nope"],
            "visibility, profitability, need",
        ),
        (vec!["--strategy", "need"], "strategy.products"),
        (
            vec!["--strategy", "need", "--product", "https://other.example/a"],
            "strategy.products",
        ),
        (vec!["--strategy", "./missing.md"], "missing.md"),
    ] {
        let out = init_cmd(&p, &site, &script, &extra).code(2);
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(stderr.contains(needle), "{extra:?}: {stderr}");
    }
}

#[test]
fn need_with_focus_and_no_product_is_not_refused_at_resolve() {
    let site = serve_site();
    let p = Project::new(SITE);
    let script = p.script("init.json", json!({"init": []}));
    let out = init_cmd(&p, &site, &script, &["--focus", "--strategy", "need"]);
    let code = out.get_output().status.code();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        !stderr.contains("strategy.products") && code != Some(2),
        "{code:?}: {stderr}"
    );
}

#[test]
fn a_strategy_file_extending_a_shipped_one_is_read() {
    let site = serve_site();
    let p = Project::new(SITE);
    let script = p.script("init.json", json!({"init": [init_script(&site)]}));
    let file = p.dir.path().join("mine.md");
    fs::write(
        &file,
        "+++\nextends = \"need\"\nmin_share = 90\n+++\nOnly buyers.\n",
    )
    .unwrap();
    let file = file.to_string_lossy().to_string();
    let product = format!("{site}/w/alamos");
    init_cmd(
        &p,
        &site,
        &script,
        &["--strategy", &file, "--product", &product],
    )
    .success();
    let toml = fs::read_to_string(p.dir.path().join("site/business.toml")).unwrap();
    assert!(
        toml.contains("min_share = 90") && toml.contains("name = \"mine\""),
        "{toml}"
    );
    let md = fs::read_to_string(p.dir.path().join("site/STRATEGY.md")).unwrap();
    assert!(md.contains("Only buyers."), "{md}");
}

#[test]
fn init_drafts_business_and_catalog_from_a_site() {
    let site = serve_site();
    let p = Project::new(SITE);
    let script = p.script("init.json", json!({"init": [init_script(&site)]}));
    let out = init_cmd(&p, &site, &script, &["--format", "plain"]).success();
    let text = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    assert!(
        text.contains("[init] > fetch_page") && text.contains("[run] done (exit 0)"),
        "{text}"
    );
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("research.md"),
        "the operator is told to read it: {stderr}"
    );
    let toml = fs::read_to_string(p.dir.path().join("site/business.toml")).unwrap();
    assert!(
        toml.contains("name = \"Vinellu\"")
            && toml.contains("daily = 50.0")
            && toml.contains("currency = \"BRL\""),
        "{toml}"
    );
    assert!(toml.contains("file = \"catalog.csv\""));
    assert!(toml.contains("file = \"research.md\""), "{toml}");
    let research = fs::read_to_string(p.dir.path().join("site/research.md")).unwrap();
    assert!(research.contains("### 1. Labels by name"), "{research}");
    let csv = fs::read_to_string(p.dir.path().join("site/catalog.csv")).unwrap();
    assert!(csv.contains("Alamos Malbec") && csv.contains("Luigi Bosca"));
    assert!(
        !p.dir.path().join("site/events.ndjson").exists(),
        "init writes only its three files"
    );
}

#[test]
fn init_refuses_to_overwrite_without_force() {
    let site = serve_site();
    let p = Project::new(SITE);
    let script = p.script(
        "init.json",
        json!({"init": [init_script(&site), init_script(&site)]}),
    );
    init_cmd(&p, &site, &script, &[]).success();
    init_cmd(&p, &site, &script, &[])
        .code(2)
        .stderr(predicates::str::contains("--force"));
    init_cmd(&p, &site, &script, &["--force"]).success();
}

#[test]
fn a_failed_init_points_at_its_transcript() {
    let site = serve_site();
    let p = Project::new(SITE);
    let idle = json!({"text": "hmm", "tool_calls": [], "usage": {"input_tokens": 1, "output_tokens": 1, "cost_usd": null}});
    let script = p.script(
        "init.json",
        json!({"init": [idle.clone(), idle.clone(), idle]}),
    );
    init_cmd(&p, &site, &script, &[])
        .code(1)
        .stderr(predicates::str::contains(".mads/transcripts"));
    assert!(
        p.dir
            .path()
            .join("site/.mads/transcripts/init.jsonl")
            .exists()
    );
}

#[test]
fn init_runs_without_web_search_when_asked() {
    let site = serve_site();
    let p = Project::new(SITE);
    let script = p.script("init.json", json!({"init": [init_script(&site)]}));
    init_cmd(&p, &site, &script, &["--no-web-search"]).success();
    assert!(p.dir.path().join("site/research.md").exists());
}

#[test]
fn init_rejects_bad_arguments_with_exit_2() {
    let p = Project::new(SITE);
    let script = p.script("s.json", json!({"init": []}));
    let run = |args: &[&str]| {
        p.mads()
            .env("MADS_ALLOW_PRIVATE_HOSTS", "1")
            .arg("init")
            .args(args)
            .args(["--provider", "replay", "--script"])
            .arg(&script)
            .assert()
    };
    run(&[
        "--from-url",
        "not a url",
        "--daily-budget",
        "50",
        "--currency",
        "BRL",
    ])
    .code(2)
    .stderr(predicates::str::contains("--from-url"));
    run(&[
        "--from-url",
        "https://x.com",
        "--daily-budget",
        "0",
        "--currency",
        "BRL",
    ])
    .code(2)
    .stderr(predicates::str::contains("--daily-budget"));
    run(&[
        "--from-url",
        "https://x.com",
        "--daily-budget",
        "50.123",
        "--currency",
        "BRL",
    ])
    .code(2)
    .stderr(predicates::str::contains("--daily-budget"));
    run(&[
        "--from-url",
        "https://x.com",
        "--daily-budget",
        "50",
        "--currency",
        "brl",
    ])
    .code(2)
    .stderr(predicates::str::contains("--currency"));
    run(&[
        "--from-url",
        "ftp://x.com",
        "--daily-budget",
        "50",
        "--currency",
        "BRL",
    ])
    .code(2);
}

#[test]
fn init_without_a_provider_exits_2() {
    let p = Project::new(SITE);
    p.mads()
        .args([
            "init",
            "--from-url",
            "https://x.com",
            "--daily-budget",
            "50",
            "--currency",
            "BRL",
        ])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("--provider"));
}

#[test]
fn a_failed_init_exits_1_and_writes_nothing() {
    let site = serve_site();
    let p = Project::new(SITE);
    let script = p.script("empty.json", json!({}));
    init_cmd(&p, &site, &script, &[]).code(1);
    assert!(!p.dir.path().join("site/business.toml").exists());
}

#[test]
fn init_by_default_blocks_loopback_sites() {
    let site = serve_site();
    let p = Project::new(SITE);
    let script = p.script("init.json", json!({"init": [init_script(&site)]}));
    p.mads()
        .args([
            "init",
            "--from-url",
            &site,
            "--daily-budget",
            "50",
            "--currency",
            "BRL",
            "--provider",
            "replay",
            "--script",
        ])
        .arg(&script)
        .args(["--out-dir", "site", "--mission-retries", "0"])
        .assert()
        .code(1);
    assert!(!p.dir.path().join("site/business.toml").exists());
}

fn image_plan() -> Value {
    let kit = brand_kit();
    let plan = json!({"campaigns": [
        {"name": "Vinellu - Marca", "intent": "brand", "daily_budget": 20.0, "bid_strategy": {"type": "manual_cpc"}, "rationale": "protege marca",
         "ad_groups": [{"name": "marca", "theme": "vinellu", "entity_ids": []}]},
        {"name": "Vinellu - Feed", "kind": "demand_gen", "intent": "generic", "daily_budget": 30.0, "bid_strategy": {"type": "maximize_clicks"}, "rationale": "criar demanda",
         "ad_groups": [{"name": "tintos", "theme": "vinhos tintos", "entity_ids": []}]}
    ]});
    resp(vec![
        ("set_brand_kit", kit),
        ("set_account_plan", plan),
        ("finish", json!({})),
    ])
}

fn feed_campaign() -> Value {
    let prompt = "Photo of friends sharing red wine at a dinner table, warm evening light";
    let group = json!({"name": "tintos", "business_name": "Vinellu", "headlines": texts("Titulo", 3), "descriptions": ["Reviews reais de vinhos no app"]});
    let briefs = json!({"asset_group": "tintos", "images": [
        {"id": "jantar", "ratio": "landscape", "prompt": prompt},
        {"id": "taca", "ratio": "square", "prompt": prompt},
        {"id": "story", "ratio": "vertical", "prompt": prompt}
    ]});
    resp(vec![
        ("upsert_asset_group", group),
        ("set_image_briefs", briefs),
        ("finish", json!({})),
    ])
}

impl Project {
    fn with_logo(self) -> Self {
        let square =
            mads_core::images::solid_png(mads_core::google::AspectRatio::Square, [1, 2, 3]);
        let logo = mads_core::images::prepare_logo(&square).unwrap();
        fs::create_dir_all(self.dir.path().join("brand")).unwrap();
        fs::write(self.dir.path().join("brand/logo.png"), logo).unwrap();
        let toml = self.dir.path().join("business.toml");
        let text = fs::read_to_string(&toml).unwrap();
        fs::write(
            &toml,
            format!("{text}\n[brand]\nlogo = \"brand/logo.png\"\n"),
        )
        .unwrap();
        self
    }

    fn image_script(&self) -> PathBuf {
        self.script(
            "images.json",
            json!({"plan": [image_plan()], "campaign:vinellu-marca": [brand_campaign(&self.site)], "campaign:vinellu-feed": [feed_campaign()]}),
        )
    }
}

#[test]
fn generate_with_images_writes_the_editor_csv_and_the_pictures() {
    let p = Project::new(SITE).with_logo();
    p.generate(
        &p.image_script(),
        &["--skip-url-check", "--image-provider", "solid"],
    )
    .code(0);
    let run = p.run_dir();
    let editor = run.join("google-ads/editor");
    for f in [
        "account.csv",
        "images/logo.png",
        "images/vinellu-feed/tintos-jantar.jpg",
        "images/vinellu-feed/tintos-taca.jpg",
        "images/vinellu-feed/tintos-story.jpg",
    ] {
        assert!(editor.join(f).is_file(), "missing {f}");
    }
    assert!(
        run.join("input/logo.png").is_file(),
        "the logo is part of the run"
    );
    let stored = saved_input(&run).logo.expect("a logo");
    assert!(
        Path::new(&stored).is_absolute(),
        "a relative --out still stores an absolute logo: {stored}"
    );
    assert_eq!(Path::new(&stored), run.join("input/logo.png"));
    assert!(
        run.join("google-ads/bulk/1-campaign.csv").is_file(),
        "search campaigns keep files 1 to 5"
    );
    let campaigns = fs::read_to_string(run.join("google-ads/bulk/1-campaign.csv")).unwrap();
    assert!(
        !campaigns.contains("Feed"),
        "image campaigns stay out of the bulk files"
    );
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(report.contains("Model solid: 3 generated"), "{report}");
    let rows = mads_core::google::read_editor(&fs::read(editor.join("account.csv")).unwrap())
        .expect("a UTF-16 Editor file");
    let types: Vec<&str> = rows
        .iter()
        .filter_map(|r| r.get("Campaign Type").map(String::as_str))
        .collect();
    assert_eq!(
        types,
        ["Search", "Demand Gen"],
        "one file for the whole account"
    );
    assert!(report.contains("Pick one way"), "{report}");

    p.mads()
        .args(["export"])
        .arg(&run)
        .arg("--skip-url-check")
        .assert()
        .code(0);
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(
        report.contains("0 generated in this run, 3 reused"),
        "{report}"
    );
}

#[test]
fn without_an_image_model_the_plan_cannot_pick_an_image_campaign() {
    let p = Project::new(SITE).with_logo();
    p.generate(
        &p.image_script(),
        &["--skip-url-check", "--image-provider", "none"],
    )
    .code(1);
    let transcript = fs::read_to_string(p.run_dir().join("transcripts/plan.jsonl")).unwrap();
    assert!(
        transcript.contains("no image model in this run"),
        "{transcript}"
    );
}

#[test]
fn an_unknown_image_provider_is_a_usage_error() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--image-provider", "dalle"])
        .code(2)
        .stderr(predicates::str::contains("unknown image provider"));
}

#[test]
fn providers_lists_the_image_providers() {
    let out = Command::cargo_bin("mads")
        .unwrap()
        .arg("providers")
        .env_remove("GEMINI_API_KEY")
        .assert()
        .success();
    let text = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    assert!(
        text.contains("IMAGE PROVIDER") && text.contains("missing GEMINI_API_KEY"),
        "{text}"
    );
}

#[test]
fn a_required_image_format_without_an_image_model_is_a_usage_error() {
    let p = Project::new(SITE).with_logo();
    let toml = p.dir.path().join("business.toml");
    let text = fs::read_to_string(&toml).unwrap();
    fs::write(
        &toml,
        format!("{text}\n[campaigns]\nformats = [\"search\", \"demand_gen\"]\n"),
    )
    .unwrap();
    p.generate(&p.image_script(), &["--image-provider", "none"])
        .code(2)
        .stderr(predicates::str::contains(
            "campaigns.formats asks for Demand Gen",
        ));
    p.generate(
        &p.image_script(),
        &["--skip-url-check", "--image-provider", "solid"],
    )
    .code(0);
}

// ---- optimize ----

const CAMPAIGN_REPORT: &str = "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Status,Motivos do status,Custo,Conversões,Impr.,Cliques\nAtivada,Vinellu - Catalogo,\"30,00\",Qualificado,,\"40,00\",\"0,00\",\"1.200\",35\nPausada,Vinellu - Marca,\"20,00\",Pausado,,\"0,00\",\"0,00\",0,0\nAtivada,Campanha antiga,\"10,00\",Qualificado,,\"5,00\",\"0,00\",50,3\nTotal: Conta,,,,,\"45,00\",\"0,00\",\"1.250\",38\n";

const KEYWORD_REPORT: &str = "Relatório de palavras-chave da rede de pesquisa\n3 de outubro de 2026 - 5 de outubro de 2026\nPalavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Motivos do status,CPC máx.,Impr.,Custo,Cliques,Conversões\n\"\"\"alamos review\"\"\",Correspondência de frase,Vinellu - Catalogo,alamos,,\"1,50\",0,\"0,00\",0,\"0,00\"\n\"\"\"vinellu\"\"\",Correspondência de frase,Vinellu - Marca,marca,abaixo do lance de primeira página,\"1,50\",0,\"0,00\",0,\"0,00\"\n";

fn optimize_plan() -> Value {
    let kit = brand_kit();
    let plan = json!({"campaigns": [
        {"name": "Vinellu - Catalogo", "intent": "catalog", "daily_budget": 35.0, "bid_strategy": {"type": "manual_cpc"}, "rationale": "3 dias, 35 cliques: so estrutura",
         "ad_groups": [{"name": "alamos", "theme": "alamos", "entity_ids": ["alamos-malbec"]}]},
        {"name": "Vinellu - Marca", "intent": "brand", "daily_budget": 15.0, "bid_strategy": {"type": "manual_cpc"}, "rationale": "abaixo da primeira pagina",
         "ad_groups": [{"name": "marca", "theme": "vinellu", "entity_ids": []}]}
    ]});
    resp(vec![
        ("get_business", json!({})),
        ("set_brand_kit", kit),
        ("set_account_plan", plan),
        ("finish", json!({})),
    ])
}

fn run_dirs(p: &Project) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(p.dir.path().join("out"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    dirs.sort();
    dirs
}

fn reports_dir(p: &Project) -> PathBuf {
    let dir = p.dir.path().join("perf");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("campanha.csv"), CAMPAIGN_REPORT).unwrap();
    fs::write(dir.join("palavras.csv"), KEYWORD_REPORT).unwrap();
    fs::write(dir.join("leia.txt"), "not a report").unwrap();
    dir
}

fn optimize_script(p: &Project) -> PathBuf {
    let mut marca = ad_group("marca", &["vinellu", "vinellu app"]);
    marca["default_cpc"] = json!(2.5);
    p.script(
        "optimize.json",
        json!({
            "plan": [optimize_plan()],
            "campaign:vinellu-catalogo": [resp(vec![
                ("get_brief", json!({})),
                ("get_ad_group_performance", json!({"ad_group": "alamos"})),
                ("upsert_ad_group", ad_group("alamos", &["alamos malbec"])),
                ("set_assets", assets(&p.site)),
                ("finish", json!({})),
            ])],
            "campaign:vinellu-marca": [resp(vec![
                ("get_ad_group_performance", json!({"ad_group": "marca"})),
                ("upsert_ad_group", marca),
                ("set_assets", assets(&p.site)),
                ("finish", json!({})),
            ])],
        }),
    )
}

/// `mads optimize <base> --reports perf` with the replay script above, plus `extra` flags.
fn optimize(p: &Project, base: &Path, extra: &[&str]) -> assert_cmd::assert::Assert {
    p.mads()
        .arg("optimize")
        .arg(base)
        .arg("--reports")
        .arg(reports_dir(p))
        .args(["--provider", "replay", "--script"])
        .arg(optimize_script(p))
        .args([
            "--out",
            "out",
            "--mission-retries",
            "0",
            "--skip-url-check",
            "--format",
            "plain",
        ])
        .args(extra)
        .assert()
}

#[test]
fn optimize_writes_a_new_run_that_pauses_what_it_dropped() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let base_ws = fs::read_to_string(base.join("workspace.json")).unwrap();

    let out = optimize(&p, &base, &[]).success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("reports: 2 read (2026-10-03 to 2026-10-05, 3 days)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("not in this run: Campanha antiga"),
        "{stderr}"
    );

    let dirs = run_dirs(&p);
    assert_eq!(dirs.len(), 2);
    let new = dirs.into_iter().find(|d| *d != base).unwrap();
    assert_eq!(
        fs::read_to_string(base.join("workspace.json")).unwrap(),
        base_ws,
        "the base run is not touched"
    );

    let editor = fs::read(new.join("google-ads/editor/account.csv")).unwrap();
    let rows = mads_core::google::read_editor(&editor).unwrap();
    let get = |r: &std::collections::BTreeMap<String, String>, k: &str| {
        r.get(k).cloned().unwrap_or_default()
    };
    let luigi = rows
        .iter()
        .find(|r| get(r, "Ad Group") == "luigi")
        .expect("luigi is paused");
    assert_eq!(get(luigi, "Ad Group Status"), "Paused");
    let dropped_kw = rows
        .iter()
        .find(|r| get(r, "Ad Group") == "alamos" && get(r, "Keyword") == "alamos review")
        .expect("dropped keyword row");
    assert_eq!(get(dropped_kw, "Status"), "Paused");
    let status = |c: &str| {
        rows.iter()
            .find(|r| get(r, "Campaign") == c && !get(r, "Campaign Type").is_empty())
            .map(|r| get(r, "Campaign Status"))
            .unwrap()
    };
    assert_eq!(status("Vinellu - Catalogo"), "Enabled");
    assert_eq!(
        status("Vinellu - Marca"),
        "Enabled",
        "the plan keeps it, so it comes enabled even though it is paused in the account"
    );

    let report = fs::read_to_string(new.join("report.md")).unwrap();
    for needle in [
        "## Performance data",
        "## Changes",
        "Campanha antiga",
        "daily budget 30,00 to 35,00",
        "marca: CPC 1,50 to 2,50",
        "Google Ads Editor only",
    ] {
        assert!(report.contains(needle), "report misses {needle}");
    }
    let ws: Value =
        serde_json::from_str(&fs::read_to_string(new.join("workspace.json")).unwrap()).unwrap();
    assert_eq!(
        ws["live"]["performance"]["campaigns"][0]["metrics"]["clicks"],
        35
    );
}

#[test]
fn optimize_refuses_bad_inputs_before_creating_a_run() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let empty = p.dir.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    let out = p
        .mads()
        .arg("optimize")
        .arg(&base)
        .arg("--reports")
        .arg(&empty)
        .args(["--provider", "replay", "--script"])
        .arg(p.full_script())
        .args(["--out", "out"])
        .assert()
        .code(1);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("no Google Ads report"), "{stderr}");
    assert_eq!(run_dirs(&p).len(), 1, "no run directory is created");

    p.mads()
        .args(["optimize", "out/nope", "--reports"])
        .arg(&empty)
        .args(["--provider", "replay", "--script"])
        .arg(p.full_script())
        .assert()
        .code(1);
}

/// A TOML file with a `[guardrails]` table, next to the project.
fn guardrails_file(p: &Project, body: &str) -> String {
    let file = p.dir.path().join("guardrails.toml");
    fs::write(&file, format!("[guardrails]\n{body}")).unwrap();
    file.display().to_string()
}

#[test]
fn optimize_guardrails_stop_a_cap_the_plan_cannot_meet_before_creating_a_run() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    // The run spends 50 and the enabled campaign outside it 10: 59.99 leaves a cent over.
    let tight = guardrails_file(&p, "max_account_daily = 59.99\n");
    let out = optimize(&p, &base, &["--guardrails", &tight]).code(1);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("guardrails.max_account_daily is 59.99"),
        "{stderr}"
    );
    assert!(stderr.contains("--daily-budget 49.99"), "{stderr}");
    assert_eq!(run_dirs(&p).len(), 1, "no run directory is created");

    let low = guardrails_file(&p, "max_account_daily = 10\n");
    let out = optimize(&p, &base, &["--guardrails", &low]).code(2);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("guardrails.max_account_daily"), "{stderr}");
    optimize(&p, &base, &["--guardrails", "nope.toml"]).code(2);
    assert_eq!(run_dirs(&p).len(), 1, "a bad file creates nothing");
}

#[test]
fn optimize_outside_budget_counts_at_the_cap_and_changes_only_the_budget() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    // The run spends 50 and Campanha antiga 10: 59.99 fails until the flag lowers it to 5.
    let tight = guardrails_file(&p, "max_account_daily = 59.99\n");
    optimize(&p, &base, &["--guardrails", &tight]).code(1);
    assert_eq!(run_dirs(&p).len(), 1);
    optimize(
        &p,
        &base,
        &[
            "--guardrails",
            &tight,
            "--outside-budget",
            "Campanha antiga=5",
        ],
    )
    .code(0);
    let run = new_run(&p, &base);

    let rows = editor_rows(&run);
    let found: Vec<_> = rows
        .iter()
        .filter(|r| cell(r, "Campaign") == "Campanha antiga")
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    let row = found[0];
    assert_eq!(cell(row, "Budget"), "5.00");
    assert_eq!(cell(row, "Budget type"), "Daily");
    assert_eq!(cell(row, "Campaign Status"), "");
    assert_eq!(cell(row, "Campaign Type"), "");

    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(
        report.contains("**Campanha antiga**: outside this run, daily budget 10,00 to 5,00"),
        "{report}"
    );
    let json: Value =
        serde_json::from_str(&fs::read_to_string(run.join("workspace.json")).unwrap()).unwrap();
    assert_eq!(
        json["live"]["performance"]["outside_budget"][0]["daily"], 500,
        "{json}"
    );
}

#[test]
fn optimize_outside_budget_refuses_bad_flags_before_creating_a_run() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let out = optimize(&p, &base, &["--outside-budget", "Nope=5"]).code(1);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("--outside-budget Nope"), "{stderr}");
    for bad in [
        "Campanha antiga=1.234",
        "Campanha antiga=0",
        "Campanha antiga",
    ] {
        optimize(&p, &base, &["--outside-budget", bad]).code(2);
    }
    assert_eq!(run_dirs(&p).len(), 1, "no run directory is created");
}

#[test]
fn optimize_outside_budget_is_refused_for_a_locked_campaign_before_creating_a_run() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let locked = guardrails_file(&p, "lock_budget = [\"Campanha antiga\"]\n");
    let args = [
        "--guardrails",
        &locked,
        "--outside-budget",
        "Campanha antiga=5",
    ];
    let out = optimize(&p, &base, &args).code(1);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("Campanha antiga"), "{stderr}");
    assert!(stderr.contains("guardrails.lock_budget"), "{stderr}");
    assert_eq!(run_dirs(&p).len(), 1, "no run directory is created");

    let table = guardrails_file(&p, "lock_budget = { \"campanha antiga\" = 10 }\n");
    let args = [
        "--guardrails",
        &table,
        "--outside-budget",
        "Campanha antiga=5",
    ];
    optimize(&p, &base, &args).code(1);
    assert_eq!(run_dirs(&p).len(), 1, "no run directory is created");
}

#[test]
fn optimize_guardrails_at_the_cap_run_and_reach_the_new_run() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let at = guardrails_file(&p, "max_account_daily = 60\nlock_networks = true\n");
    optimize(&p, &base, &["--guardrails", &at]).code(0);
    let run = new_run(&p, &base);
    let json: Value =
        serde_json::from_str(&fs::read_to_string(run.join("workspace.json")).unwrap()).unwrap();
    assert_eq!(
        json["input"]["guardrails"]["max_account_daily"], 6000,
        "{json}"
    );
    assert_eq!(json["input"]["guardrails"]["lock_networks"], true);
}

#[test]
fn optimize_no_new_campaigns_reaches_the_run_and_the_report() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    optimize(&p, &base, &["--no-new-campaigns"]).code(0);
    let run = new_run(&p, &base);
    let json: Value =
        serde_json::from_str(&fs::read_to_string(run.join("workspace.json")).unwrap()).unwrap();
    assert_eq!(
        json["live"]["performance"]["no_new_campaigns"], true,
        "{json}"
    );
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(report.contains("`--no-new-campaigns`"), "{report}");
}

#[test]
fn optimize_only_group_with_an_unknown_name_or_drive_folders_exits_2_and_creates_no_run() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let before = run_dirs(&p).len();
    let out = optimize(&p, &base, &["--only-group", "No such group"]).code(2);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("--only-group 'No such group'"), "{stderr}");
    optimize(&p, &base, &["--only-campaign", "No such campaign"]).code(2);
    let args = ["--only-group", "Whatever", "--layout", "drive-folders"];
    let out = optimize(&p, &base, &args).code(2);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("drive-folders"), "{stderr}");
    assert_eq!(run_dirs(&p).len(), before, "no run directory is created");
}

/// A finished optimize run whose saved scope is `scope`, as if it had been made with --only-*.
fn scoped_mid_run(p: &Project, base: &Path, scope: Value) -> PathBuf {
    optimize(p, base, &[]).code(0);
    let mid = new_run(p, base);
    let path = mid.join("workspace.json");
    let mut json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    json["live"]["performance"]["scope"] = scope;
    fs::write(&path, serde_json::to_string(&json).unwrap()).unwrap();
    mid
}

fn group_scope() -> Value {
    json!({"campaigns": [], "groups": [{"campaign": "Vinellu - Catalogo", "group": "alamos"}]})
}

fn assert_refused_before_a_run(p: &Project, mid: &Path, args: &[&str]) {
    let before = run_dirs(p).len();
    let out = optimize(p, mid, args).code(2);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("drive-folders"), "{stderr}");
    assert!(stderr.contains("base run"), "{stderr}");
    assert_eq!(run_dirs(p).len(), before, "no run directory is created");
}

#[test]
fn optimize_refuses_an_inherited_group_scope_with_drive_folders_before_any_run() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let mid = scoped_mid_run(&p, &base, group_scope());
    assert_refused_before_a_run(&p, &mid, &["--layout", "drive-folders"]);

    // The layout saved in the run counts the same as the flag.
    let path = mid.join("run.json");
    let mut json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    json["layout"] = json!("drive-folders");
    fs::write(&path, serde_json::to_string(&json).unwrap()).unwrap();
    assert_refused_before_a_run(&p, &mid, &[]);
}

#[test]
fn optimize_does_not_refuse_an_inherited_whole_campaign_scope_with_drive_folders() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let scope = json!({"campaigns": ["Vinellu - Catalogo"], "groups": []});
    let mid = scoped_mid_run(&p, &base, scope);
    let before = run_dirs(&p).len();
    // The replay plan may fail later for another reason: only the refusal is under test.
    let out = optimize(&p, &mid, &["--layout", "drive-folders"])
        .get_output()
        .clone();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!stderr.contains("cannot change one group"), "{stderr}");
    assert_eq!(run_dirs(&p).len(), before + 1, "prepare ran: {stderr}");
}

#[test]
fn optimize_guardrails_lock_a_budget_at_a_value() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    // The plan of the script moves Marca from 20 to 15.
    let at = guardrails_file(&p, "lock_budget = { \"Vinellu - Marca\" = 15 }\n");
    optimize(&p, &base, &["--guardrails", &at]).code(0);
    let run = new_run(&p, &base);
    let json: Value =
        serde_json::from_str(&fs::read_to_string(run.join("workspace.json")).unwrap()).unwrap();
    let g = &json["input"]["guardrails"];
    assert_eq!(g["lock_budget_at"]["Vinellu - Marca"], 1500, "{g}");
    assert!(g.get("lock_budget").is_none(), "{g}");

    let zero = guardrails_file(&p, "lock_budget = { \"Vinellu - Marca\" = 0 }\n");
    let out = optimize(&p, &base, &["--guardrails", &zero]).code(2);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("guardrails.lock_budget.Vinellu - Marca"),
        "{stderr}"
    );
    assert_eq!(run_dirs(&p).len(), 2, "a bad value creates nothing");
}

#[test]
fn optimize_guardrails_need_the_table() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let file = p.dir.path().join("raw-guardrails.toml");
    let path = file.display().to_string();
    for text in [
        "",
        "[unrelated]\nx = 1\n",
        "[guardrail]\nmax_account_daily = 90\n",
    ] {
        fs::write(&file, text).unwrap();
        let out = optimize(&p, &base, &["--guardrails", &path]).code(2);
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(stderr.contains("no [guardrails] table"), "{stderr}");
        assert!(stderr.contains(&path), "{stderr}");
        assert_eq!(run_dirs(&p).len(), 1, "{text:?} creates nothing");
    }

    fs::write(&file, "[guardrails]\n").unwrap();
    optimize(&p, &base, &["--guardrails", &path]).code(0);
    let run = new_run(&p, &base);
    let json: Value =
        serde_json::from_str(&fs::read_to_string(run.join("workspace.json")).unwrap()).unwrap();
    let g = &json["input"]["guardrails"];
    assert!(
        g.is_null() || g.as_object().is_some_and(|o| o.is_empty()),
        "{g}"
    );
}

fn new_run(p: &Project, base: &Path) -> PathBuf {
    run_dirs(p)
        .into_iter()
        .find(|d| d != base)
        .expect("optimize created a run")
}

const PACKAGE: &str = "google-ads/automation/Vinellu Ads Automation";

fn assert_drive_run(run: &Path) {
    let feed = run.join(PACKAGE).join("0. Feed.xlsx");
    assert!(feed.is_file(), "{}", feed.display());
    assert!(!run.join("google-ads/bulk/1-campaign.csv").exists());
    let json: Value =
        serde_json::from_str(&fs::read_to_string(run.join("run.json")).unwrap()).unwrap();
    assert_eq!(json["layout"], "drive-folders", "{json}");
}

/// Data rows (Excel row 5 onward) of `tab` in the workbook at `path`, as text.
fn xlsx_rows(path: &Path, tab: &str) -> Vec<Vec<String>> {
    use calamine::{Reader, Xlsx, open_workbook};
    let mut book: Xlsx<_> = open_workbook(path).expect("xlsx opens");
    let range = book.worksheet_range(tab).expect("tab");
    range
        .rows()
        .skip(4)
        .map(|r| r.iter().map(ToString::to_string).collect())
        .collect()
}

#[test]
fn optimize_writes_drive_folders_that_edit_the_live_account() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    optimize(&p, &base, &["--layout", "drive-folders"]).code(0);
    let new = new_run(&p, &base);
    assert_drive_run(&new);
    let campaigns = xlsx_rows(&new.join(PACKAGE).join("0. Feed.xlsx"), "Campaigns");
    assert!(
        campaigns
            .iter()
            .any(|r| r.last().map(String::as_str) == Some("Edit")),
        "a campaign live in the reports is edited: {campaigns:?}"
    );
}

#[test]
fn optimize_keeps_the_base_runs_layout_without_the_flag() {
    let p = Project::new(SITE);
    p.generate(
        &p.full_script(),
        &["--skip-url-check", "--layout", "drive-folders"],
    )
    .success();
    let base = p.run_dir();
    optimize(&p, &base, &[]).code(0);
    assert_drive_run(&new_run(&p, &base));
}

#[test]
fn generate_with_drive_folders_writes_the_automation_package_locally() {
    let p = Project::new(SITE);
    p.generate(
        &p.full_script(),
        &["--skip-url-check", "--layout", "drive-folders"],
    )
    .success();
    let run = p.run_dir();
    let dir = run.join(PACKAGE);
    for name in [
        "0. Feed.xlsx",
        "README.xlsx",
        "daily-sync.js",
        "Daily/D1. New Ad Groups.xlsx",
        "Daily/D7. Ad Group Negatives.xlsx",
        "Structure/S1. New Campaigns.xlsx",
        "Structure/S7. Negatives.xlsx",
    ] {
        assert!(dir.join(name).is_file(), "{name}");
    }
    assert!(
        !dir.join("Structure/S8. App Extension.xlsx").exists(),
        "no app id, no S8"
    );
    assert!(!run.join("google-ads/bulk/1-campaign.csv").exists());
    let feed = dir.join("0. Feed.xlsx");
    let campaigns = xlsx_rows(&feed, "Campaigns");
    assert!(
        campaigns
            .iter()
            .any(|r| r.last().map(String::as_str) == Some("Add")),
        "{campaigns:?}"
    );
    let settings = xlsx_rows(&feed, "Settings");
    assert!(
        settings.iter().flatten().all(|c| c != "000-000-0000"),
        "{settings:?}"
    );
    let fixed = xlsx_rows(&feed, "Fixed Keywords");
    assert!(
        fixed
            .iter()
            .any(|r| r.first().map(String::as_str) == Some("Add")),
        "the brand campaign is fixed: {fixed:?}"
    );
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(report.contains("W11"), "{report}");
    assert!(report.contains(PACKAGE), "{report}");
    assert!(!report.contains("Upload files 1 to 5"), "{report}");

    p.mads()
        .arg("export")
        .arg(&run)
        .arg("--skip-url-check")
        .assert()
        .success();
    assert!(
        feed.is_file(),
        "export without --layout keeps the run's layout"
    );
    assert!(!run.join("google-ads/bulk/1-campaign.csv").exists());

    p.mads()
        .arg("export")
        .arg(&run)
        .args(["--skip-url-check", "--layout", "bulk"])
        .assert()
        .success();
    assert!(run.join("google-ads/bulk/1-campaign.csv").is_file());
    assert!(run.join("google-ads/editor/account.csv").is_file());
    assert!(!run.join("google-ads/automation").exists());
    let bulk = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(bulk.contains("Upload files 1 to 5"), "{bulk}");

    p.mads()
        .arg("export")
        .arg(&run)
        .args(["--skip-url-check", "--layout", "drive-folders"])
        .assert()
        .success();
    assert!(feed.is_file());
    assert!(!run.join("google-ads/bulk/1-campaign.csv").exists());
    assert!(
        !run.join("google-ads/editor").exists(),
        "a bulk run re-exported as drive-folders drops the empty editor directory"
    );
}

#[test]
fn drive_folders_still_honors_the_ad_group_limit() {
    let p = Project::new(SITE);
    p.generate(
        &p.full_script(),
        &["--skip-url-check", "--layout", "drive-folders"],
    )
    .success();
    let run = p.run_dir();
    assert!(run.join(PACKAGE).join("0. Feed.xlsx").is_file());
    p.mads()
        .arg("export")
        .arg(&run)
        .args([
            "--skip-url-check",
            "--layout",
            "drive-folders",
            "--max-ad-groups",
            "1",
        ])
        .assert()
        .code(3);
    assert!(
        !run.join("google-ads/automation").exists(),
        "a failed export removes the package"
    );
    assert!(!run.join("google-ads/bulk/1-campaign.csv").exists());
}

#[test]
fn drive_folders_with_images_puts_the_image_campaign_and_its_pictures_in_the_package() {
    let p = Project::new(SITE).with_logo();
    p.generate(
        &p.image_script(),
        &[
            "--skip-url-check",
            "--image-provider",
            "solid",
            "--layout",
            "drive-folders",
        ],
    )
    .code(0);
    let run = p.run_dir();
    let dir = run.join(PACKAGE);
    for f in [
        "logo.png",
        "vinellu-feed/tintos-jantar.jpg",
        "vinellu-feed/tintos-taca.jpg",
        "vinellu-feed/tintos-story.jpg",
    ] {
        assert!(dir.join("Images").join(f).is_file(), "missing Images/{f}");
    }
    assert!(
        run.join("google-ads/editor/images/vinellu-feed/tintos-story.jpg")
            .is_file(),
        "the pictures stay in editor/images"
    );
    let feed = dir.join("0. Feed.xlsx");
    let campaigns = xlsx_rows(&feed, "Image Campaigns");
    assert_eq!(campaigns.len(), 1, "{campaigns:?}");
    assert_eq!(campaigns[0][2], "Demand Gen", "{campaigns:?}");
    assert_eq!(campaigns[0].last().map(String::as_str), Some("Add"));
    let assets = xlsx_rows(&feed, "Image Assets");
    assert!(
        assets.iter().any(|r| r[2] == "LOGO" && r[4] == "logo.png"),
        "{assets:?}"
    );
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(!report.contains("W12"), "{report}");
}

// ---- optimize at the ad level ----

type EditorRow = std::collections::BTreeMap<String, String>;

fn cell(r: &EditorRow, k: &str) -> String {
    r.get(k).cloned().unwrap_or_default()
}

/// The Ads and Assets reports of a Search ad group, in the Portuguese interface. The column
/// names for the pins and the asset ratings are our best knowledge, not read from a real export.
const ADS_REPORT: &str = "Relatório de anúncios\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus do anúncio,Código do anúncio,URL final,Título 1,Posição do título 1,Título 2,Descrição 1,Posição da descrição 1,Campanha,Grupo de anúncios,Qualidade do anúncio,Tipo de anúncio,Impr.,Cliques,Custo,Conversões\nAtivado,111,https://vinellu.com/w/alamos,alamos malbec,Posição 1,alamos,Descricao do grupo para teste,--,Vinellu - Catalogo,alamos,Média,Anúncio responsivo de pesquisa,\"1.200\",35,\"40,00\",\"0,00\"\n";

/// The same group with two more enabled ads at the same rates, so nothing trails: three serve.
const ADS_REPORT_THREE: &str = "Relatório de anúncios\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus do anúncio,Código do anúncio,URL final,Título 1,Posição do título 1,Título 2,Descrição 1,Posição da descrição 1,Campanha,Grupo de anúncios,Qualidade do anúncio,Tipo de anúncio,Impr.,Cliques,Custo,Conversões\nAtivado,111,https://vinellu.com/w/alamos,alamos malbec,Posição 1,alamos,Descricao do grupo para teste,--,Vinellu - Catalogo,alamos,Média,Anúncio responsivo de pesquisa,\"1.200\",35,\"40,00\",\"0,00\"\nAtivado,112,https://vinellu.com/w/alamos,malbec argentino,--,vinho alamos,Outra descricao do grupo,--,Vinellu - Catalogo,alamos,Média,Anúncio responsivo de pesquisa,\"1.200\",35,\"40,00\",\"0,00\"\nAtivado,113,https://vinellu.com/w/alamos,compre malbec,--,malbec com frete,Mais uma descricao do grupo,--,Vinellu - Catalogo,alamos,Média,Anúncio responsivo de pesquisa,\"1.200\",35,\"40,00\",\"0,00\"\n";

const ASSETS_REPORT: &str = "Relatório de recursos\n3 de outubro de 2026 - 5 de outubro de 2026\nRecurso,Tipo de recurso,Campanha,Grupo de anúncios,Classificação de desempenho,Impr.\nalamos,Título,Vinellu - Catalogo,alamos,Baixo,40\n";

/// The base run plus the reports folder with the extra files, for an ad-level optimize.
fn ad_reports(p: &Project, extra: &[(&str, &str)]) -> PathBuf {
    let dir = reports_dir(p);
    for (name, body) in extra {
        fs::write(dir.join(name), body).unwrap();
    }
    dir
}

fn editor_rows(run: &Path) -> Vec<EditorRow> {
    let bytes = fs::read(run.join("google-ads/editor/account.csv")).unwrap();
    mads_core::google::read_editor(&bytes).unwrap()
}

/// The rows of `editor/pause-old-ads.csv`, empty when the run has no such file.
fn pause_rows(run: &Path) -> Vec<EditorRow> {
    fs::read(run.join("google-ads/editor/pause-old-ads.csv"))
        .map(|b| mads_core::google::read_editor(&b).unwrap())
        .unwrap_or_default()
}

/// The ad of `group` in the Editor file and in the pause file, as `(account.csv, pause file)`.
fn ad_rows_split(run: &Path, group: &str, ad_type: &str) -> (Vec<EditorRow>, Vec<EditorRow>) {
    let of = |rows: Vec<EditorRow>| -> Vec<EditorRow> {
        rows.into_iter()
            .filter(|r| cell(r, "Ad Group") == group && cell(r, "Ad type") == ad_type)
            .collect()
    };
    (of(editor_rows(run)), of(pause_rows(run)))
}

/// What the report says of a replaced App or Demand Gen ad: the warning and the last import step.
fn assert_deferred_pause_in_report(run: &Path) {
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(report.contains("**Pictures first.**"), "{report}");
    assert!(
        report.contains("takes no pictures and no logo from a CSV"),
        "{report}"
    );
    let changes = report.split("## Changes").nth(1).unwrap();
    assert!(
        changes
            .lines()
            .take(4)
            .any(|l| l.contains("Pictures first")),
        "{report}"
    );
    assert!(
        report.contains("`google-ads/editor/pause-old-ads.csv`"),
        "{report}"
    );
    assert!(
        report.contains("Only then get the recent changes"),
        "{report}"
    );
}

/// The base run, then an optimize that rewrites the ad of "alamos" (pins a winner) with the Ads
/// report given and `extra` flags. Returns the base run and the new one.
fn optimize_alamos_ad(p: &Project, ads_report: &str, extra: &[&str]) -> (PathBuf, PathBuf) {
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let mut alamos = ad_group("alamos", &["alamos malbec"]);
    // The Ads report shows this headline pinned to 1: a pin the live ad has needs no numbers
    // (E48), and it holds the main keyword, so position 1 is allowed (E36).
    alamos["rsa"]["headline_pins"] = json!([{"text": "alamos malbec", "position": 1}]);
    let script = p.script(
        "ads.json",
        json!({
            "plan": [optimize_plan()],
            "campaign:vinellu-catalogo": [resp(vec![
                ("get_brief", json!({})),
                ("get_ad_group_performance", json!({"ad_group": "alamos"})),
                ("upsert_ad_group", alamos),
                ("set_assets", assets(&p.site)),
                ("finish", json!({})),
            ])],
            "campaign:vinellu-marca": [resp(vec![
                ("get_ad_group_performance", json!({"ad_group": "marca"})),
                ("upsert_ad_group", ad_group("marca", &["vinellu", "vinellu app"])),
                ("set_assets", assets(&p.site)),
                ("finish", json!({})),
            ])],
        }),
    );
    let reports = ad_reports(
        p,
        &[
            ("anuncios.csv", ads_report),
            ("recursos.csv", ASSETS_REPORT),
        ],
    );
    let out = p
        .mads()
        .arg("optimize")
        .arg(&base)
        .arg("--reports")
        .arg(&reports)
        .args(["--provider", "replay", "--script"])
        .arg(&script)
        .args(["--out", "out", "--mission-retries", "0", "--skip-url-check"])
        .args(["--format", "plain"])
        .args(extra)
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("reports: 4 read"), "{stderr}");
    assert!(!stderr.contains("skipped: anuncios.csv"), "{stderr}");
    let new = new_run(p, &base);
    (base, new)
}

#[test]
fn optimize_replaces_a_search_ad_pins_a_winner_and_tests_it_next_to_the_old_ad() {
    let p = Project::new(SITE);
    let (_, new) = optimize_alamos_ad(&p, ADS_REPORT, &[]);
    let ads: Vec<EditorRow> = editor_rows(&new)
        .into_iter()
        .filter(|r| cell(r, "Ad Group") == "alamos" && cell(r, "Ad type") == "Responsive search ad")
        .collect();
    // The only Low text ran 40 impressions, under the floor: nothing judged the old ad bad, so
    // the new one runs as a test and no row pauses the old one.
    assert_eq!(ads.len(), 1, "only the new ad, enabled: {ads:?}");
    let new_ad = &ads[0];
    assert_eq!(cell(new_ad, "Status"), "Enabled");
    assert_eq!(cell(new_ad, "Headline 1"), "alamos malbec");
    assert_eq!(cell(new_ad, "Headline 1 position"), "1");
    assert_eq!(
        cell(new_ad, "Description 1 position"),
        "",
        "the description floats: no pin without the numbers (E48)"
    );

    let bulk = fs::read_to_string(new.join("google-ads/bulk/5-responsive-search-ads.csv")).unwrap();
    assert!(
        bulk.contains("Headline 1 position"),
        "pins reach the bulk file"
    );
    assert!(
        !bulk.contains("Paused"),
        "the old ad keeps serving next to the new one: {bulk}"
    );
    let report = fs::read_to_string(new.join("report.md")).unwrap();
    assert!(
        report.contains("alamos: the new ad runs next to the old one for 28 days, both enabled"),
        "{report}"
    );
    assert!(!report.contains("old ad is paused"), "{report}");
}

#[test]
fn optimize_skips_a_search_rewrite_in_a_group_already_serving_three_ads() {
    let p = Project::new(SITE);
    let (_, new) = optimize_alamos_ad(&p, ADS_REPORT_THREE, &[]);
    let ads: Vec<EditorRow> = editor_rows(&new)
        .into_iter()
        .filter(|r| cell(r, "Ad Group") == "alamos" && cell(r, "Ad type") == "Responsive search ad")
        .collect();
    assert!(ads.is_empty(), "no new ad and no pause row: {ads:?}");
    let bulk = fs::read_to_string(new.join("google-ads/bulk/5-responsive-search-ads.csv")).unwrap();
    assert!(!bulk.contains("alamos"), "no ad row for the group: {bulk}");
    assert!(!bulk.contains("Paused"), "{bulk}");
    let report = fs::read_to_string(new.join("report.md")).unwrap();
    assert!(
        report.contains("alamos: the new ad is left out of the files because the group already serves 3 ads and the ad this run exported has no finding"),
        "{report}"
    );
    assert!(!report.contains("old ad is paused"), "{report}");
    assert!(!report.contains("the live ad"), "{report}");
    assert!(!report.contains("runs next to the old one"), "{report}");
}

#[test]
fn optimize_holds_a_search_rewrite_with_no_finding_under_rewrite_only_on_findings() {
    let p = Project::new(SITE);
    let file = guardrails_file(&p, "rewrite_only_on_findings = true\n");
    // The same reports as the test above: the Low text ran 40 impressions, so nothing is a finding.
    let (_, new) = optimize_alamos_ad(&p, ADS_REPORT, &["--guardrails", &file]);
    let ads: Vec<EditorRow> = editor_rows(&new)
        .into_iter()
        .filter(|r| cell(r, "Ad Group") == "alamos" && cell(r, "Ad type") == "Responsive search ad")
        .collect();
    assert!(ads.is_empty(), "no new ad and no pause row: {ads:?}");
    let bulk = fs::read_to_string(new.join("google-ads/bulk/5-responsive-search-ads.csv")).unwrap();
    assert!(!bulk.contains("alamos"), "no ad row for the group: {bulk}");
    assert!(!bulk.contains("Paused"), "{bulk}");
    let report = fs::read_to_string(new.join("report.md")).unwrap();
    assert!(
        report.contains("alamos: the new ad is left out of the files because guardrails.rewrite_only_on_findings is on and the ad this run exported has no finding"),
        "{report}"
    );
    assert!(!report.contains("runs next to the old one"), "{report}");
    assert!(!report.contains("already serves"), "{report}");
    let json: Value =
        serde_json::from_str(&fs::read_to_string(new.join("workspace.json")).unwrap()).unwrap();
    assert_eq!(
        json["input"]["guardrails"]["rewrite_only_on_findings"],
        true
    );
}

#[test]
fn optimize_replaces_a_demand_gen_ad_and_pauses_the_old_one() {
    let p = Project::new(SITE).with_logo();
    p.generate(
        &p.image_script(),
        &["--skip-url-check", "--image-provider", "solid"],
    )
    .success();
    let base = p.run_dir();
    let mut group = json!({"name": "tintos", "business_name": "Vinellu", "headlines": texts("Novo", 3), "descriptions": ["Reviews reais de vinhos no app"]});
    group["long_headlines"] = json!([]);
    let mut feed = feed_campaign();
    feed["tool_calls"][0]["arguments"] = group;
    let script = p.script(
        "dg.json",
        json!({
            "plan": [image_plan()],
            "campaign:vinellu-marca": [with_detail(brand_campaign(&p.site), "marca")],
            "campaign:vinellu-feed": [with_detail(feed, "tintos")],
        }),
    );
    let dir = p.dir.path().join("perf-dg");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("campanha.csv"),
        "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Status,Motivos do status,Custo,Conversões,Impr.,Cliques\nAtivada,Vinellu - Feed,\"30,00\",Qualificado,,\"40,00\",\"0,00\",\"1.200\",35\nAtivada,Vinellu - Marca,\"20,00\",Qualificado,,\"5,00\",\"0,00\",50,3\n",
    )
    .unwrap();
    fs::write(
        dir.join("recursos.csv"),
        "Relatório de recursos\n3 de outubro de 2026 - 5 de outubro de 2026\nRecurso,Tipo de campo,Campanha,Grupo de anúncios,Desempenho,Impr.\nTitulo numero 1,Título,Vinellu - Feed,tintos,Baixo,40\n",
    )
    .unwrap();
    p.mads()
        .arg("optimize")
        .arg(&base)
        .arg("--reports")
        .arg(&dir)
        .args(["--provider", "replay", "--script"])
        .arg(&script)
        .args(["--out", "out", "--mission-retries", "0", "--skip-url-check"])
        .args(["--image-provider", "solid", "--format", "plain"])
        .assert()
        .success();
    let run = new_run(&p, &base);
    let (account, later) = ad_rows_split(&run, "tintos", "Demand Gen image ad");
    assert_eq!(account.len(), 1, "{account:?}");
    assert_eq!(cell(&account[0], "Status"), "Enabled");
    assert_eq!(cell(&account[0], "Headline 1"), "Novo numero 1");
    assert_eq!(later.len(), 1, "{later:?}");
    assert_eq!(cell(&later[0], "Status"), "Paused");
    assert_eq!(cell(&later[0], "Headline 1"), "Titulo numero 1");
    assert_deferred_pause_in_report(&run);
}

#[test]
fn optimize_reuses_demand_gen_pictures_without_an_image_model() {
    let p = Project::new(SITE).with_logo();
    let toml = p.dir.path().join("business.toml");
    let text = fs::read_to_string(&toml).unwrap();
    fs::write(
        &toml,
        format!("{text}\n[campaigns]\nformats = [\"search\", \"demand_gen\"]\n"),
    )
    .unwrap();
    p.generate(
        &p.image_script(),
        &["--skip-url-check", "--image-provider", "solid"],
    )
    .success();
    let base = p.run_dir();
    let script = p.script(
        "dg-none.json",
        json!({
            "plan": [image_plan()],
            "campaign:vinellu-marca": [with_detail(brand_campaign(&p.site), "marca")],
            "campaign:vinellu-feed": [with_detail(feed_campaign(), "tintos")],
        }),
    );
    let dir = p.dir.path().join("perf-dg-none");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("campanha.csv"),
        "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Status,Motivos do status,Custo,Conversões,Impr.,Cliques\nAtivada,Vinellu - Feed,\"30,00\",Qualificado,,\"40,00\",\"0,00\",\"1.200\",35\nAtivada,Vinellu - Marca,\"20,00\",Qualificado,,\"5,00\",\"0,00\",50,3\n",
    )
    .unwrap();
    p.mads()
        .arg("optimize")
        .arg(&base)
        .arg("--reports")
        .arg(&dir)
        .args(["--provider", "replay", "--script"])
        .arg(&script)
        .args(["--out", "out", "--mission-retries", "0", "--skip-url-check"])
        .args(["--image-provider", "none", "--format", "plain"])
        .assert()
        .success();
    let run = new_run(&p, &base);
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(
        report.contains("0 generated in this run, 3 reused"),
        "{report}"
    );
    assert!(!report.contains("E20"), "{report}");
    let rows = mads_core::google::read_editor(
        &fs::read(run.join("google-ads/editor/account.csv")).unwrap(),
    )
    .expect("a UTF-16 Editor file");
    assert!(
        rows.iter()
            .any(|r| r.get("Campaign Type").is_some_and(|t| t == "Demand Gen")),
        "{rows:?}"
    );
    assert_eq!(
        fs::read_dir(run.join("google-ads/editor/images/vinellu-feed"))
            .unwrap()
            .count(),
        3
    );
}

fn app_project() -> Project {
    let p = Project::new(SITE).with_logo();
    let toml = p.dir.path().join("business.toml");
    let text = fs::read_to_string(&toml).unwrap();
    fs::write(
        &toml,
        format!("{text}\n[[app]]\nstore = \"google_play\"\nid = \"com.vinellu.app\"\n"),
    )
    .unwrap();
    p
}

fn app_plan() -> Value {
    let plan = json!({"campaigns": [
        {"name": "Vinellu - Marca", "intent": "brand", "daily_budget": 20.0, "bid_strategy": {"type": "manual_cpc"}, "rationale": "protege marca",
         "ad_groups": [{"name": "marca", "theme": "vinellu", "entity_ids": []}]},
        {"name": "Vinellu - App", "kind": "app_installs", "intent": "generic", "daily_budget": 30.0, "bid_strategy": {"type": "maximize_conversions"}, "rationale": "instalacoes",
         "ad_groups": [{"name": "app", "theme": "app de vinhos", "entity_ids": []}]}
    ]});
    resp(vec![
        ("set_brand_kit", brand_kit()),
        ("set_account_plan", plan),
        ("finish", json!({})),
    ])
}

fn app_campaign(headline_prefix: &str) -> Value {
    let prompt = "Photo of friends at dinner looking at a phone, warm light";
    resp(vec![
        (
            "upsert_asset_group",
            json!({"name": "app", "headlines": texts(headline_prefix, 3), "descriptions": ["Descubra vinhos no app"]}),
        ),
        (
            "set_image_briefs",
            json!({"asset_group": "app", "images": [
                {"id": "jantar", "ratio": "landscape", "prompt": prompt},
                {"id": "amigos", "ratio": "portrait", "prompt": prompt}]}),
        ),
        ("finish", json!({})),
    ])
}

#[test]
fn optimize_replaces_an_app_ad_and_pauses_the_old_one() {
    let p = app_project();
    let first = p.script(
        "app.json",
        json!({"plan": [app_plan()], "campaign:vinellu-marca": [brand_campaign(&p.site)], "campaign:vinellu-app": [app_campaign("Titulo")]}),
    );
    p.generate(&first, &["--skip-url-check", "--image-provider", "solid"])
        .success();
    let base = p.run_dir();
    let second = p.script(
        "app2.json",
        json!({"plan": [app_plan()], "campaign:vinellu-marca": [with_detail(brand_campaign(&p.site), "marca")], "campaign:vinellu-app": [with_detail(app_campaign("Novo"), "app")]}),
    );
    let dir = p.dir.path().join("perf-app");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("campanha.csv"),
        "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Status,Motivos do status,Custo,Conversões,Impr.,Cliques\nAtivada,Vinellu - App,\"30,00\",Qualificado,,\"40,00\",\"0,00\",\"1.200\",35\nAtivada,Vinellu - Marca,\"20,00\",Qualificado,,\"5,00\",\"0,00\",50,3\n",
    )
    .unwrap();
    fs::write(
        dir.join("recursos.csv"),
        "Relatório de recursos\n3 de outubro de 2026 - 5 de outubro de 2026\nRecurso,Tipo de campo,Campanha,Grupo de anúncios,Desempenho,Impr.\nTitulo numero 1,Título,Vinellu - App,app,Baixo,40\n",
    )
    .unwrap();
    p.mads()
        .arg("optimize")
        .arg(&base)
        .arg("--reports")
        .arg(&dir)
        .args(["--provider", "replay", "--script"])
        .arg(&second)
        .args(["--out", "out", "--mission-retries", "0", "--skip-url-check"])
        .args(["--image-provider", "solid", "--format", "plain"])
        .assert()
        .success();
    let run = new_run(&p, &base);
    let (account, later) = ad_rows_split(&run, "app", "App ad for installs");
    assert_eq!(account.len(), 1, "{account:?}");
    assert_eq!(cell(&account[0], "Status"), "Enabled");
    assert_eq!(cell(&account[0], "Headline 1"), "Novo numero 1");
    assert_eq!(later.len(), 1, "{later:?}");
    assert_eq!(cell(&later[0], "Status"), "Paused");
    assert_eq!(cell(&later[0], "Headline 1"), "Titulo numero 1");
    assert_deferred_pause_in_report(&run);
}

#[test]
fn optimize_keeps_a_converting_app_ad_with_low_texts() {
    let p = app_project();
    let first = p.script(
        "app.json",
        json!({"plan": [app_plan()], "campaign:vinellu-marca": [brand_campaign(&p.site)], "campaign:vinellu-app": [app_campaign("Titulo")]}),
    );
    p.generate(&first, &["--skip-url-check", "--image-provider", "solid"])
        .success();
    let base = p.run_dir();
    let second = p.script(
        "app2.json",
        json!({"plan": [app_plan()], "campaign:vinellu-marca": [with_detail(brand_campaign(&p.site), "marca")], "campaign:vinellu-app": [with_detail(app_campaign("Novo"), "app")]}),
    );
    let dir = p.dir.path().join("perf-app-converts");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("campanha.csv"),
        "Relatório de campanha\n3 de outubro de 2026 - 5 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Status,Motivos do status,Custo,Conversões,Impr.,Cliques\nAtivada,Vinellu - App,\"30,00\",Qualificado,,\"40,00\",\"120,00\",\"1.200\",35\nAtivada,Vinellu - Marca,\"20,00\",Qualificado,,\"5,00\",\"0,00\",50,3\n",
    )
    .unwrap();
    fs::write(
        dir.join("grupos.csv"),
        "Relatório de grupos\n3 de outubro de 2026 - 5 de outubro de 2026\nGrupo de anúncios,Campanha,Custo,Conversões,Impr.,Cliques\napp,Vinellu - App,\"40,00\",\"120,00\",\"1.200\",35\n",
    )
    .unwrap();
    fs::write(
        dir.join("recursos.csv"),
        "Relatório de recursos\n3 de outubro de 2026 - 5 de outubro de 2026\nRecurso,Tipo de campo,Campanha,Grupo de anúncios,Desempenho,Impr.\nTitulo numero 1,Título,Vinellu - App,app,Baixo,200\n",
    )
    .unwrap();
    p.mads()
        .arg("optimize")
        .arg(&base)
        .arg("--reports")
        .arg(&dir)
        .args(["--provider", "replay", "--script"])
        .arg(&second)
        .args(["--out", "out", "--mission-retries", "0", "--skip-url-check"])
        .args(["--image-provider", "solid", "--format", "plain"])
        .assert()
        .success();
    let run = new_run(&p, &base);
    let ads: Vec<EditorRow> = editor_rows(&run)
        .into_iter()
        .filter(|r| cell(r, "Ad Group") == "app" && cell(r, "Ad type") == "App ad for installs")
        .collect();
    assert!(ads.is_empty(), "no new ad, no paused one: {ads:?}");
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    for needle in [
        "app: the ad converts, so the import keeps it",
        "Swap the texts rated Low by hand in Google Ads: `Titulo numero 1`",
    ] {
        assert!(report.contains(needle), "missing {needle} in\n{report}");
    }
    assert!(!report.contains("app: the old ad is paused"), "{report}");
}

// ---- optimize --business ----

/// A newer business.toml next to a copy of the catalog: the project's own file with `change` applied.
fn newer_business(p: &Project, change: impl FnOnce(String) -> String) -> PathBuf {
    let dir = p.dir.path().join("newer");
    fs::create_dir_all(&dir).unwrap();
    fs::copy(p.dir.path().join("catalog.csv"), dir.join("catalog.csv")).unwrap();
    let text = fs::read_to_string(p.dir.path().join("business.toml")).unwrap();
    fs::write(dir.join("business.toml"), change(text)).unwrap();
    dir.join("business.toml")
}

fn saved_input(run: &Path) -> mads_core::input::Input {
    mads_core::workspace::Workspace::load(&run.join("workspace.json"))
        .unwrap()
        .input
}

#[test]
fn optimize_with_business_uses_the_newer_file_as_the_input() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let base_ws = fs::read_to_string(base.join("workspace.json")).unwrap();
    let file = newer_business(&p, |t| {
        t.replace("cadastros no app", "vendas no site")
            .replace("max_cpc = 3.0", "max_cpc = 3.0\ntarget_cpa = 40")
    });

    let file_arg = file.display().to_string();
    optimize(&p, &base, &["--business", &file_arg]).success();
    let new = new_run(&p, &base);
    let input = saved_input(&new);
    assert_eq!(input.business.goal, "vendas no site");
    assert_eq!(
        input.budget.target_cpa,
        Some(mads_core::google::Cents(4000))
    );
    assert_eq!(input.catalog.len(), 2);
    assert_eq!(
        fs::read_to_string(new.join("input/business.toml")).unwrap(),
        fs::read_to_string(&file).unwrap(),
        "the run keeps the file it was made from"
    );
    assert_eq!(
        fs::read_to_string(base.join("workspace.json")).unwrap(),
        base_ws,
        "the base run is not touched"
    );
    let report = fs::read_to_string(new.join("report.md")).unwrap();
    for needle in [
        "## Business file",
        &format!("came from `{file_arg}`"),
        "goal: \"cadastros no app\" became \"vendas no site\"",
        "budget: target_cpa none to 40",
    ] {
        assert!(report.contains(needle), "missing {needle} in\n{report}");
    }
}

#[test]
fn optimize_business_loses_to_a_flag_and_no_flag_keeps_the_base_input() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let file = newer_business(&p, |t| {
        t.replace("max_cpc = 3.0", "max_cpc = 3.0\ntarget_cpa = 40")
    });
    let file_arg = file.display().to_string();

    optimize(
        &p,
        &base,
        &["--business", &file_arg, "--target-cpa", "12.5"],
    )
    .success();
    let flagged = new_run(&p, &base);
    assert_eq!(
        saved_input(&flagged).budget.target_cpa,
        Some(mads_core::google::Cents(1250)),
        "the flag wins over the file"
    );

    optimize(&p, &base, &[]).success();
    let kept = run_dirs(&p)
        .into_iter()
        .find(|d| *d != base && *d != flagged)
        .expect("a third run");
    assert_eq!(
        saved_input(&kept),
        saved_input(&base),
        "no flag, same input"
    );
    let report = fs::read_to_string(kept.join("report.md")).unwrap();
    assert!(!report.contains("Business file"), "{report}");
}

#[test]
fn optimize_with_a_bad_business_file_exits_2_before_a_run_directory_exists() {
    let p = Project::new(SITE);
    p.generate(&p.full_script(), &["--skip-url-check"])
        .success();
    let base = p.run_dir();
    let bad = newer_business(&p, |t| t.replace("[budget]", "[budget"));
    let missing = p.dir.path().join("newer/none.toml");
    for file in [bad, missing] {
        let file_arg = file.display().to_string();
        optimize(&p, &base, &["--business", &file_arg])
            .code(2)
            .stderr(predicates::str::contains("--business"))
            .stderr(predicates::str::contains(file_arg.as_str()));
        assert_eq!(run_dirs(&p), vec![base.clone()], "no new run directory");
    }
}

/// Keywords and search terms of a live account the catalog's Alamos Malbec reaches only through
/// the brand campaign's broad keyword.
fn gap_reports(dir: &Path, with_terms: bool) {
    let reports = dir.join("reports");
    fs::create_dir_all(&reports).unwrap();
    fs::write(
        reports.join("palavras.csv"),
        "Relatório de palavras-chave da rede de pesquisa\n3 de outubro de 2026 - 30 de outubro de 2026\n\
         Status da palavra-chave,Palavra-chave,Tipo de corresp.,Campanha,Grupo de anúncios,Status,Impr.,Custo,Cliques,Conversões\n\
         Ativado,vinellu,Correspondência ampla,Marca,Marca,Qualificado,\"1.000\",\"20,00\",60,\"6,00\"\n\
         Ativado,\"\"\"luigi bosca\"\"\",Correspondência de frase,Vinhos,Luigi,Qualificado,300,\"9,00\",25,\"2,00\"\n",
    )
    .unwrap();
    if with_terms {
        fs::write(
            reports.join("termos.csv"),
            "Relatório de termos de pesquisa\n3 de outubro de 2026 - 30 de outubro de 2026\n\
             Termo de pesquisa,Tipo de corresp.,Adicionada/excluída,Campanha,Grupo de anúncios,Cliques,Impr.,Custo,Conversões\n\
             alamos malbec preço,Correspondência ampla,Nenhum,Marca,Marca,40,900,\"18,00\",\"1,00\"\n\
             luigi bosca malbec,Correspondência de frase,Nenhum,Vinhos,Luigi,25,300,\"9,00\",\"2,00\"\n",
        )
        .unwrap();
    }
}

fn gaps_cmd(p: &Project, extra: &[&str]) -> assert_cmd::assert::Assert {
    p.mads()
        .args([
            "gaps",
            "business.toml",
            "--reports",
            "reports",
            "--out",
            "out",
        ])
        .args(extra)
        .assert()
}

fn gaps_dir(p: &Project, out: &assert_cmd::assert::Assert) -> PathBuf {
    let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    let last = stdout.lines().last().unwrap_or_default();
    p.dir.path().join(last.trim())
}

#[test]
fn gaps_writes_its_two_files_and_suggests_one_product() {
    let p = Project::new("https://vinellu.example");
    gap_reports(p.dir.path(), true);
    let out = gaps_cmd(&p, &["--skip-intent"]).success();
    let dir = gaps_dir(&p, &out);
    let toml = fs::read_to_string(dir.join("gaps.toml")).unwrap();
    assert!(toml.contains("name = \"Gaps: malbec\""), "{toml}");
    assert!(toml.contains("approved = false"), "{toml}");
    assert!(toml.contains("\"alamos malbec preço\""), "{toml}");
    let md = fs::read_to_string(dir.join("gaps.md")).unwrap();
    assert!(md.contains("| Alamos Malbec | 40 |"), "{md}");
    assert!(
        md.contains("- Not judged, counted as commercial: 3 searches and keywords."),
        "{md}"
    );
    let stderr = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("Products: 2. With open demand: 1. To watch: 0. Covered: 1. To approve in gaps.toml: 1 (suggested campaigns: 1)."),
        "{stderr}"
    );
    assert!(
        !p.dir.path().join("out/gaps-intent.json").exists(),
        "no model, no book"
    );
}

/// The model judges the three texts tied to products. The price search is commercial, the Luigi
/// Bosca keyword is navigational, so it covers nothing.
fn intent_script(p: &Project) -> PathBuf {
    let labels = json!({"labels": [
        {"text": "alamos malbec preço", "intent": "commercial"},
        {"text": "luigi bosca", "intent": "navigational"},
        {"text": "luigi bosca malbec", "intent": "commercial"},
    ]});
    p.script(
        "intent.json",
        json!({"gaps:intent-1": [resp(vec![("label_intents", labels), ("finish", json!({}))])]}),
    )
}

#[test]
fn gaps_judges_intent_once_and_reuses_the_book() {
    let p = Project::new("https://vinellu.example");
    gap_reports(p.dir.path(), true);
    let script = intent_script(&p);
    let out = gaps_cmd(
        &p,
        &["--provider", "replay", "--script", script.to_str().unwrap()],
    )
    .success();
    let stderr = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("Judging the intent of 3 searches and keywords with replay: about "),
        "{stderr}"
    );
    let book = fs::read_to_string(p.dir.path().join("out/gaps-intent.json")).unwrap();
    assert!(book.contains("\"luigi bosca\": \"navigational\""), "{book}");
    let dir = gaps_dir(&p, &out);
    assert!(dir.join("transcripts/gaps-intent-1.jsonl").is_file());
    let toml = fs::read_to_string(dir.join("gaps.toml")).unwrap();
    assert!(
        toml.contains("id = \"luigi-bosca\""),
        "its keyword no longer covers it: {toml}"
    );
    let again = gaps_cmd(&p, &[]).success();
    let stderr = String::from_utf8(again.get_output().stderr.clone()).unwrap();
    assert!(
        !stderr.contains("Judging"),
        "every text is in the book: {stderr}"
    );
}

#[test]
fn gaps_without_a_provider_exits_2_before_writing() {
    let p = Project::new("https://vinellu.example");
    gap_reports(p.dir.path(), true);
    gaps_cmd(&p, &[])
        .code(2)
        .stderr(predicates::str::contains("no provider"));
    assert!(!p.dir.path().join("out").exists());
}

#[test]
fn gaps_exits_1_when_no_batch_was_judged() {
    let p = Project::new("https://vinellu.example");
    gap_reports(p.dir.path(), true);
    let script = p.script("empty.json", json!({}));
    gaps_cmd(
        &p,
        &["--provider", "replay", "--script", script.to_str().unwrap()],
    )
    .code(1)
    .stderr(predicates::str::contains("no search was judged"));
    assert!(!p.dir.path().join("out/gaps-intent.json").exists());
}

#[test]
fn gaps_without_the_search_terms_report_exits_2_and_writes_nothing() {
    let p = Project::new("https://vinellu.example");
    gap_reports(p.dir.path(), false);
    p.mads()
        .args([
            "gaps",
            "business.toml",
            "--reports",
            "reports",
            "--out",
            "out",
        ])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("missing: SearchTerms"));
    assert!(!p.dir.path().join("out").exists());
}

// ---- generate --alongside ----

/// Approves both malbec wines in one new campaign. The live account has "Marca" and "Vinhos".
const ALONGSIDE_GAPS: &str = r#"[[campaign]]
name = "Gaps: malbec"
category = "malbec"

[[campaign.product]]
id = "alamos-malbec"
name = "Alamos Malbec"
url = "https://vinellu.example/w/alamos"
approved = true
priority = "high"
keywords = ["alamos malbec preço"]

[[campaign.product]]
id = "luigi-bosca"
name = "Luigi Bosca"
url = "https://vinellu.example/w/luigi"
approved = true
priority = "normal"
keywords = []

[[campaign.live_negative]]
campaign = "Marca"
keywords = ["alamos malbec preço"]
"#;

fn alongside_project(campaign_name: &str) -> Project {
    let p = Project::new("https://vinellu.example");
    gap_reports(p.dir.path(), true);
    fs::write(
        p.dir.path().join("reports/campanhas.csv"),
        "Relatório de campanha\n3 de outubro de 2026 - 30 de outubro de 2026\nStatus da campanha,Campanha,Orçamento,Status,Motivos do status,Custo,Conversões,Impr.,Cliques\nAtivada,Marca,\"20,00\",Qualificado,,\"20,00\",\"6,00\",\"1.000\",60\nAtivada,Vinhos,\"30,00\",Qualificado,,\"9,00\",\"2,00\",300,25\n",
    )
    .unwrap();
    fs::write(
        p.dir.path().join("gaps.toml"),
        ALONGSIDE_GAPS.replace("Gaps: malbec", campaign_name),
    )
    .unwrap();
    p
}

fn alongside_cmd(p: &Project, script: &Path) -> assert_cmd::assert::Assert {
    p.mads()
        .args([
            "generate",
            "business.toml",
            "--alongside",
            "reports",
            "--gaps",
            "gaps.toml",
            "--daily-budget",
            "30",
            "--provider",
            "replay",
            "--script",
        ])
        .arg(script)
        .args(["--out", "out", "--mission-retries", "0", "--skip-url-check"])
        .assert()
}

fn alongside_script(p: &Project) -> PathBuf {
    let site = p.site.clone();
    p.script(
        "alongside.json",
        json!({
            "plan": [resp(vec![("set_brand_kit", brand_kit()), ("finish", json!({}))])],
            "campaign:gaps-malbec": [resp(vec![
                ("upsert_ad_group", ad_group("Alamos Malbec", &["alamos malbec", "alamos"])),
                // "luigi bosca" serves as phrase in the live "Vinhos": E52.
                ("upsert_ad_group", ad_group("Luigi Bosca", &["luigi bosca malbec"])),
                ("set_assets", assets(&site)),
                ("finish", json!({})),
            ])],
        }),
    )
}

#[test]
fn alongside_warns_when_e52_cannot_check_the_live_keywords() {
    let p = alongside_project("Gaps: malbec");
    fs::remove_file(p.dir.path().join("reports/palavras.csv")).unwrap();
    let script = alongside_script(&p);
    alongside_cmd(&p, &script)
        .code(0)
        .stderr(predicates::str::contains(
            "warning: no keywords report: E52 could not check the keywords of the live campaigns",
        ));
    let report = fs::read_to_string(p.run_dir().join("report.md")).unwrap();
    assert!(
        report.contains("No keywords report: E52 could not check"),
        "{report}"
    );
    let next = p
        .mads()
        .args(["optimize"])
        .arg(p.run_dir())
        .args([
            "--reports",
            "reports",
            "--out",
            "out2",
            "--provider",
            "replay",
            "--script",
        ])
        .arg(&script)
        .args(["--mission-retries", "0", "--skip-url-check"])
        .assert();
    let stderr = String::from_utf8(next.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("warning: no keywords report: E52 could not check"),
        "{stderr}"
    );
}

#[test]
fn alongside_refuses_a_keyword_the_live_account_serves_e52() {
    let p = alongside_project("Gaps: malbec");
    let site = p.site.clone();
    let script = p.script(
        "e52.json",
        json!({
            "plan": [resp(vec![("set_brand_kit", brand_kit()), ("finish", json!({}))])],
            "campaign:gaps-malbec": [resp(vec![
                ("upsert_ad_group", ad_group("Alamos Malbec", &["alamos malbec", "alamos"])),
                ("upsert_ad_group", ad_group("Luigi Bosca", &["luigi bosca"])),
                ("set_assets", assets(&site)),
                ("finish", json!({})),
            ])],
        }),
    );
    alongside_cmd(&p, &script).code(1);
    let transcript =
        fs::read_to_string(p.run_dir().join("transcripts/campaign-gaps-malbec.jsonl")).unwrap();
    assert!(
        transcript.contains("E52")
            && transcript.contains("already serves in the live campaign 'Vinhos'"),
        "{transcript}"
    );
}

#[test]
fn alongside_builds_only_the_approved_products_in_a_new_paused_campaign() {
    let p = alongside_project("Gaps: malbec");
    let script = alongside_script(&p);
    alongside_cmd(&p, &script).code(0);
    let run = p.run_dir();
    let rows = mads_core::google::read_editor(
        &fs::read(run.join("google-ads/editor/account.csv")).unwrap(),
    )
    .expect("a UTF-16 Editor file");
    let campaigns: std::collections::BTreeSet<&str> = rows
        .iter()
        .filter_map(|r| r.get("Campaign").map(String::as_str))
        .collect();
    assert_eq!(
        campaigns.into_iter().collect::<Vec<_>>(),
        ["Gaps: malbec"],
        "no row for the live campaigns"
    );
    let status: Vec<&str> = rows
        .iter()
        .filter(|r| r.get("Campaign Type").is_some_and(|t| t == "Search"))
        .filter_map(|r| r.get("Campaign Status").map(String::as_str))
        .collect();
    assert_eq!(status, ["Paused"], "{rows:?}");
    let ws: Value =
        serde_json::from_str(&fs::read_to_string(run.join("workspace.json")).unwrap()).unwrap();
    assert_eq!(ws["live"]["performance"]["alongside"], true);
    let groups: Vec<&str> = ws["account"]["campaigns"][0]["ad_groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["name"].as_str().unwrap())
        .collect();
    assert_eq!(groups, ["Alamos Malbec", "Luigi Bosca"]);
    let seed = rows
        .iter()
        .find(|r| cell(r, "Keyword") == "alamos malbec preço")
        .expect("the seed of gaps.toml is a keyword though the agent did not write it");
    assert_eq!(cell(seed, "Criterion Type"), "Phrase");
    assert_eq!(cell(seed, "Ad Group"), "Alamos Malbec");
    let twin = rows
        .iter()
        .find(|r| {
            cell(r, "Keyword") == "alamos malbec preço" && cell(r, "Criterion Type") == "Exact"
        })
        .expect("the seed with the most clicks is an exact keyword too");
    assert_eq!(cell(twin, "Ad Group"), "Alamos Malbec");
    // Maximize clicks has no verified bulk template (W18): the Editor file is the only one.
    assert!(!run.join("google-ads/bulk").exists());
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    for said in [
        "adds them next to the live account",
        "Import them with Google Ads Editor: `google-ads/bulk/` has no file for them",
        "Campaigns arrive paused",
        "## Searches of the new products before this run",
        "| Alamos Malbec | 40 | 900 |",
        "## Before enabling the new campaigns",
        "AI Max",
        "## Negatives suggested for the live campaigns",
        "- **Marca**\n  - [alamos malbec preço]\n",
    ] {
        assert!(report.contains(said), "{said}: {report}");
    }
    assert!(!report.contains("### Google Ads on the web"), "{report}");

    // A later optimize of this run keeps E51, and its plan is no longer fixed.
    let next = mads_core::optimize::prepare(
        &run,
        &p.dir.path().join("reports"),
        &p.dir.path().join("out2"),
        &mads_core::optimize::Overrides::default(),
    )
    .expect("an alongside run is a base for optimize");
    assert!(next.performance.alongside && !next.performance.plan_fixed);
    let now = next
        .performance
        .demand_now
        .as_ref()
        .expect("the baseline is measured again");
    assert_eq!(now.product("alamos-malbec").unwrap().all.clicks, 40);
    assert!(next.performance.demand_before.is_some());
}

#[test]
fn alongside_refuses_a_live_campaign_name_before_writing() {
    let p = alongside_project("Vinhos");
    let script = alongside_script(&p);
    alongside_cmd(&p, &script)
        .code(2)
        .stderr(predicates::str::contains("E51: 'Vinhos'"));
    assert!(!p.dir.path().join("out").exists());
}

#[test]
fn alongside_needs_gaps_and_a_daily_budget() {
    let p = alongside_project("Gaps: malbec");
    p.mads()
        .args(["generate", "business.toml", "--alongside", "reports"])
        .assert()
        .code(2);
    p.mads()
        .args(["generate", "business.toml", "--gaps", "gaps.toml"])
        .assert()
        .code(2);
}

#[test]
fn alongside_with_status_enabled_writes_the_new_campaign_enabled() {
    let p = alongside_project("Gaps: malbec");
    let script = alongside_script(&p);
    p.mads()
        .args([
            "generate",
            "business.toml",
            "--alongside",
            "reports",
            "--gaps",
            "gaps.toml",
            "--daily-budget",
            "30",
            "--status",
            "enabled",
            "--provider",
            "replay",
            "--script",
        ])
        .arg(&script)
        .args(["--out", "out", "--mission-retries", "0", "--skip-url-check"])
        .assert()
        .code(0);
    let rows = editor_rows(&p.run_dir());
    let campaign = rows
        .iter()
        .find(|r| !cell(r, "Campaign Type").is_empty())
        .expect("a campaign row");
    assert_eq!(cell(campaign, "Campaign"), "Gaps: malbec");
    assert_eq!(cell(campaign, "Campaign Status"), "Enabled");
    let report = fs::read_to_string(p.run_dir().join("report.md")).unwrap();
    assert!(report.contains("Campaigns arrive enabled"), "{report}");
}

#[test]
fn alongside_resumes_a_failed_campaign_mission_from_workspace_json() {
    let p = alongside_project("Gaps: malbec");
    let plan_only = p.script(
        "plan-only.json",
        json!({"plan": [resp(vec![("set_brand_kit", brand_kit()), ("finish", json!({}))])]}),
    );
    alongside_cmd(&p, &plan_only).code(1);
    let run = p.run_dir();
    // gaps.toml is gone: --resume reads workspace.json, seeds included.
    fs::remove_file(p.dir.path().join("gaps.toml")).unwrap();
    p.mads()
        .args(["generate", "--resume"])
        .arg(&run)
        .args(["--provider", "replay", "--script"])
        .arg(alongside_script(&p))
        .args(["--mission-retries", "0", "--skip-url-check"])
        .assert()
        .code(0);
    let rows = editor_rows(&run);
    assert!(
        rows.iter().all(|r| cell(r, "Campaign") == "Gaps: malbec"),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .any(|r| cell(r, "Keyword") == "alamos malbec preço"),
        "the seed survives --resume"
    );
    let report = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(
        report.contains("adds them next to the live account"),
        "{report}"
    );
}

#[test]
fn alongside_refuses_a_url_unlike_the_catalog_before_writing() {
    let p = alongside_project("Gaps: malbec");
    let moved = fs::read_to_string(p.dir.path().join("gaps.toml"))
        .unwrap()
        .replace(
            "https://vinellu.example/w/luigi",
            "https://vinellu.example/w/old-luigi",
        );
    fs::write(p.dir.path().join("gaps.toml"), moved).unwrap();
    let script = alongside_script(&p);
    alongside_cmd(&p, &script)
        .code(2)
        .stderr(predicates::str::contains("the catalog wins"))
        .stderr(predicates::str::contains("rerun mads gaps"));
    assert!(!p.dir.path().join("out").exists());
}

#[test]
fn optimize_of_an_alongside_run_refuses_flags_that_touch_live_campaigns() {
    let p = alongside_project("Gaps: malbec");
    let script = alongside_script(&p);
    alongside_cmd(&p, &script).code(0);
    let run = p.run_dir();
    for flag in [
        vec!["--pause-outside-run"],
        vec!["--outside-budget", "Marca=10"],
    ] {
        p.mads()
            .arg("optimize")
            .arg(&run)
            .args(["--reports", "reports", "--provider", "replay", "--script"])
            .arg(&script)
            .args(["--out", "out2"])
            .args(&flag)
            .assert()
            .code(2)
            .stderr(predicates::str::contains(flag[0]))
            .stderr(predicates::str::contains("--alongside"));
        assert!(!p.dir.path().join("out2").exists(), "{flag:?}");
    }
}

#[test]
fn alongside_refuses_the_drive_folders_layout_before_writing() {
    let p = alongside_project("Gaps: malbec");
    let script = alongside_script(&p);
    p.mads()
        .args([
            "generate",
            "business.toml",
            "--alongside",
            "reports",
            "--gaps",
            "gaps.toml",
            "--daily-budget",
            "30",
            "--layout",
            "drive-folders",
            "--provider",
            "replay",
            "--script",
        ])
        .arg(&script)
        .args(["--out", "out", "--skip-url-check"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains(
            "--alongside does not work with --layout drive-folders",
        ));
    assert!(!p.dir.path().join("out").exists());
}
