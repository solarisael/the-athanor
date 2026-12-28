use super::{MUTATION, Requirement, VERIFIER};
use anyhow::{Context, Result, ensure};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Deserializer, de::Error};
use std::{collections::BTreeSet, num::NonZeroUsize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    #[serde(default)]
    surfaces: Vec<Surface>,
    verifier: Option<Verifier>,
    mutation: Option<Mutation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Surface {
    name: String,
    #[serde(deserialize_with = "globs")]
    paths: GlobSet,
    #[serde(deserialize_with = "filled")]
    require: Vec<String>,
    /// Every kind in `require` must carry these.
    #[serde(default, deserialize_with = "filled")]
    artifact_paths: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verifier {
    min_files: Option<NonZeroUsize>,
    #[serde(default, deserialize_with = "globs")]
    core_paths: GlobSet,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mutation {
    /// Empty only when the key is absent.
    #[serde(default, deserialize_with = "filled")]
    command: Vec<String>,
    required: bool,
}

impl Contract {
    pub fn parse(text: &str) -> Result<Self> {
        let contract: Self = toml::from_str(text).context("invalid proof contract")?;
        let mut names = BTreeSet::new();
        ensure!(
            contract
                .surfaces
                .iter()
                .all(|s| !s.name.trim().is_empty() && names.insert(&s.name)),
            "proof contract surface names must be nonblank and unique"
        );
        ensure!(
            contract
                .verifier
                .iter()
                .all(|v| v.min_files.is_some() || !v.core_paths.is_empty()),
            "proof contract [verifier] needs min_files or core_paths"
        );
        ensure!(
            !contract.wants_mutation() || contract.mutation_command().is_some(),
            "proof contract requires mutation but [mutation] has no command"
        );
        Ok(contract)
    }

    pub fn requirements(&self, paths: &[String]) -> Vec<Requirement> {
        let surfaces = self
            .surfaces
            .iter()
            .filter(|surface| touches(&surface.paths, paths))
            .flat_map(|surface| surface.require.iter().map(move |kind| (kind, surface)))
            .map(|(kind, surface)| Requirement {
                surface: Some(surface.name.clone()),
                artifact_paths: surface.artifact_paths.clone(),
                ..self.global(kind)
            });
        let verifier = self
            .verifier
            .iter()
            .filter(|verifier| verifier.wanted(paths))
            .map(|_| self.global(VERIFIER));
        let mutation = self
            .mutation
            .iter()
            .filter(|mutation| mutation.required && !paths.is_empty())
            .map(|_| self.global(MUTATION));
        surfaces.chain(verifier).chain(mutation).collect()
    }

    fn global(&self, kind: &str) -> Requirement {
        Requirement {
            kind: kind.to_owned(),
            surface: None,
            artifact_paths: Vec::new(),
            command: self
                .mutation_command()
                .filter(|_| kind == MUTATION)
                .map(<[String]>::to_vec),
        }
    }

    fn mutation_command(&self) -> Option<&[String]> {
        let command = self.mutation.as_ref()?.command.as_slice();
        (!command.is_empty()).then_some(command)
    }

    fn wants_mutation(&self) -> bool {
        self.mutation.as_ref().is_some_and(|m| m.required)
            || self
                .surfaces
                .iter()
                .flat_map(|surface| &surface.require)
                .any(|kind| kind == MUTATION)
    }
}

impl Verifier {
    fn wanted(&self, paths: &[String]) -> bool {
        self.min_files.is_some_and(|min| paths.len() >= min.get())
            || touches(&self.core_paths, paths)
    }
}

fn touches(globs: &GlobSet, paths: &[String]) -> bool {
    paths.iter().any(|path| globs.is_match(path))
}

/// An empty list or blank entry would silently disable the rule it belongs to.
fn filled<'de, D: Deserializer<'de>>(source: D) -> Result<Vec<String>, D::Error> {
    let values = Vec::<String>::deserialize(source)?;
    if values.is_empty() || values.iter().any(|value| value.trim().is_empty()) {
        return Err(D::Error::custom(
            "expected a nonempty list of nonblank strings",
        ));
    }
    Ok(values)
}

fn globs<'de, D: Deserializer<'de>>(source: D) -> Result<GlobSet, D::Error> {
    let mut set = GlobSetBuilder::new();
    for glob in filled(source)? {
        // Git paths use `/` on every platform, so `\` always escapes.
        let glob = GlobBuilder::new(&glob).backslash_escape(true).build();
        set.add(glob.map_err(D::Error::custom)?);
    }
    set.build().map_err(D::Error::custom)
}
