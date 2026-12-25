//! Command-line and environment choices. Refusals never quote a value: it may hold a URL.
use anyhow::{Context, Result, bail};
use hearth_ids::NonEmptyText;
use std::ffi::OsString;

const USAGE: &str = "usage: athanor-import [--idempotent] [--embedding-model MODEL]; set ATHANOR_IMPORT_SOURCE_URL and ATHANOR_IMPORT_TARGET_URL, and optionally ATHANOR_IMPORT_EMBEDDING_MODEL";

/// v0.7 recorded no model. No provider answers to this label, so unnamed vectors stay unused.
const UNNAMED_MODEL: &str = "legacy-v0.7-vector-2048";

pub struct Options {
    pub idempotent: bool,
    pub embedding_model: String,
}

/// The flag wins over the environment.
pub fn parse(
    mut args: impl Iterator<Item = OsString>,
    model_from_env: Option<OsString>,
) -> Result<Options> {
    let mut idempotent = false;
    let mut model = None;

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--idempotent") if !idempotent => idempotent = true,
            Some("--embedding-model") if model.is_none() => {
                model = Some(args.next().context(USAGE)?);
            }
            _ => bail!(USAGE),
        }
    }

    let embedding_model = match model.or(model_from_env) {
        Some(name) => model_name(name).context("invalid embedding model name")?,
        None => UNNAMED_MODEL.to_owned(),
    };

    Ok(Options {
        idempotent,
        embedding_model,
    })
}

// The Host parses its own model with the same type, so both sides store one spelling.
fn model_name(raw: OsString) -> Option<String> {
    let name = NonEmptyText::<512>::parse(raw.into_string().ok()?).ok()?;

    // A leading dash is a forgotten value, not a model.
    (!name.as_str().starts_with('-')).then(|| name.into())
}
