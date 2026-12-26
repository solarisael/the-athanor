use clap::Parser;
use jev_config::JevArgs;

#[derive(Parser)]
struct Harness {
    #[command(flatten)]
    jev: JevArgs,
}

fn parse(args: &[&str]) -> Harness {
    Harness::try_parse_from(args).expect("clap parse")
}

#[test]
fn disabled_returns_none_even_with_missing_key() {
    let h = parse(&["test"]);
    assert!(h.jev.client().expect("disabled ok").is_none());
}

#[test]
fn enabled_without_key_refuses() {
    let h = parse(&["test", "--jev-enabled"]);
    let err = h.jev.client().err().expect("missing key must fail");
    assert!(err.to_string().contains("TYPESAFE_API_KEY"));
}

#[test]
fn plaintext_remote_url_refused_without_echoing_secret() {
    let secret = "sk-super-secret-token-never-echo";
    let h = parse(&[
        "test",
        "--jev-enabled",
        "--jev-api-key",
        secret,
        "--jev-url",
        "http://evil.example.com/v1/systemone",
    ]);
    let err = h.jev.client().err().expect("plaintext remote must fail");
    let text = format!("{err:#}");
    assert!(!text.contains(secret));
    assert!(text.contains("HTTPS"));
}

#[test]
fn url_with_credentials_or_query_refused() {
    for bad in [
        "https://user:pass@api.typesafe.ai/v1/systemone",
        "https://api.typesafe.ai/v1/systemone?foo=bar",
        "https://api.typesafe.ai/v1/systemone#frag",
    ] {
        let h = parse(&[
            "test",
            "--jev-enabled",
            "--jev-api-key",
            "sk-valid-key-1234",
            "--jev-url",
            bad,
        ]);
        assert!(h.jev.client().is_err(), "expected refusal for {bad}");
    }
}

#[test]
fn timeout_bounds_enforced() {
    for flag in [
        ("--jev-turn-timeout-ms", "50"),
        ("--jev-turn-timeout-ms", "9999"),
        ("--jev-giga-timeout-ms", "100"),
        ("--jev-giga-timeout-ms", "99999"),
    ] {
        let h = parse(&[
            "test",
            "--jev-enabled",
            "--jev-api-key",
            "sk-valid-key-1234",
            flag.0,
            flag.1,
        ]);
        assert!(h.jev.client().is_err(), "expected refusal for {flag:?}");
    }
}

#[test]
fn valid_https_and_loopback_accepted() {
    for url in [
        "https://api.typesafe.ai/v1/systemone",
        "http://127.0.0.1:18080/v1/systemone",
    ] {
        let h = parse(&[
            "test",
            "--jev-enabled",
            "--jev-api-key",
            "sk-valid-key-1234",
            "--jev-url",
            url,
            "--jev-turn-timeout-ms",
            "1200",
            "--jev-giga-timeout-ms",
            "8000",
        ]);
        let client = h.jev.client().expect("valid config").expect("enabled");
        assert_eq!(client.model(), "jev-latest");
    }
}
