use clap::Parser;
use embedding_config::EmbeddingArgs;

#[derive(Parser)]
struct Cli {
    #[command(flatten)]
    embedding: EmbeddingArgs,
}

/// `None` is a refusal, `Some(false)` is disabled, and `Some(true)` is a client.
fn configured(args: &[&str]) -> Option<bool> {
    let cli = Cli::try_parse_from([&["host"][..], args].concat()).unwrap();
    cli.embedding.client().ok().map(|client| client.is_some())
}

#[test]
fn memory_text_only_goes_to_loopback_or_https() {
    let with_url =
        |url: &str| configured(&["--embed-url", url, "--embed-model", "nemotron:latest"]);

    for url in [
        "http://127.0.0.1:11434/api/embed",
        "http://[::1]:11434",
        "http://localhost:11434",
        "https://embed.example/api/embed",
    ] {
        assert_eq!(with_url(url), Some(true), "{url}");
    }

    for url in [
        "",
        "127.0.0.1:11434",
        "http://embed.example/api/embed",
        "http://192.168.0.2:11434",
        "http://127.0.0.1.example",
        "http://localhost.example",
        "http://localhost@embed.example",
        "ftp://localhost",
        "https://reader@embed.example",
        "https://:secret@embed.example",
        "https://embed.example/api/embed?key=secret",
    ] {
        assert_eq!(with_url(url), None, "{url}");
    }
}

#[test]
fn half_a_provider_or_a_zero_bound_is_refused() {
    let url = ["--embed-url", "http://localhost:11434"];
    let model = ["--embed-model", "nemotron:latest"];
    let pair = [url, model].concat();

    assert_eq!(configured(&[]), Some(false));
    assert_eq!(configured(&url), None);
    assert_eq!(configured(&model), None);
    assert_eq!(
        configured(&[
            "--embed-url",
            "http://localhost:11434",
            "--embed-model",
            " "
        ]),
        None
    );

    for bound in ["--embed-dimensions", "--embed-timeout-secs"] {
        for (value, expected) in [("0", None), ("ten", None), ("", None), ("3", Some(true))] {
            let args = [&pair[..], &[bound, value]].concat();
            assert_eq!(configured(&args), expected, "{bound}={value}");
        }
    }
}

#[test]
fn a_refused_url_is_not_repeated_in_the_error() {
    for url in ["https://reader:hunter2@embed.example", "hunter2"] {
        let cli = Cli::parse_from(["host", "--embed-model", "m", "--embed-url", url]);
        let error = cli.embedding.client().err().unwrap();
        assert!(!format!("{error:?}").contains("hunter2"));
    }
}
