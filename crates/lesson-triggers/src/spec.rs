use ast_grep_core::Pattern;
use ast_grep_language::SupportLang::{self, JavaScript, Python, Rust, Tsx, TypeScript};
use globset::{GlobBuilder, GlobMatcher};
use hearth_ids::Slug;
use protocol::commands::commons::LessonTrigger;
pub use protocol::commands::commons::{TriggerScope, Urgency};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

/// One grammar per row. The first key is canonical; other keys also admit
/// these extensions, but do not widen the reverse mapping.
pub(super) struct Language {
    pub extensions: &'static [&'static str],
    pub keys: &'static [&'static str],
    pub grammar: Option<SupportLang>,
}

const fn language(
    extensions: &'static [&'static str],
    keys: &'static [&'static str],
    grammar: Option<SupportLang>,
) -> Language {
    Language {
        extensions,
        keys,
        grammar,
    }
}

pub(super) const EXTENSION_LANGUAGES: &[Language] = &[
    language(&["rs"], &["rust"], Some(Rust)),
    language(&["ts", "mts", "cts"], &["typescript"], Some(TypeScript)),
    language(&["tsx"], &["tsx", "typescript"], Some(Tsx)),
    language(
        &["js", "jsx", "mjs", "cjs"],
        &["javascript"],
        Some(JavaScript),
    ),
    language(&["py"], &["python"], Some(Python)),
    language(&["sql"], &["sql"], None),
    language(&["astro"], &["astro"], None),
    language(&["svelte"], &["svelte"], None),
    language(&["toml"], &["toml"], None),
    language(&["yaml", "yml"], &["yaml"], None),
    language(&["kdl"], &["kdl"], None),
    language(&["jsonc"], &["jsonc"], None),
    language(&["prisma"], &["prisma"], None),
    language(&["go"], &["go"], None),
    language(&["css", "scss"], &["css"], None),
    language(&["html", "htm", "jinja", "j2"], &["html"], None),
    language(&["gd"], &["gdscript"], None),
    language(&["glsl"], &["glsl"], None),
    language(&["wgsl"], &["wgsl"], None),
    language(&["md"], &["markdown"], None),
    language(&["php"], &["php"], None),
    language(&["lean"], &["lean"], None),
    language(&["bash"], &["bash"], None),
    language(&["sh"], &["shell", "bash"], None),
    language(&["zsh", "fish"], &["shell"], None),
    language(&["ps1", "psm1", "psd1"], &["powershell"], None),
    language(&["bend"], &["bend"], None),
    language(&["nix"], &["nix"], None),
    language(&["c", "h"], &["c"], None),
    language(&["cpp", "cc", "cxx", "hpp"], &["cpp"], None),
    language(&["cs"], &["csharp"], None),
    language(&["java"], &["java"], None),
    language(&["lua"], &["lua"], None),
    language(&["rb"], &["ruby"], None),
    language(&["zig"], &["zig"], None),
];

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TriggerSpec {
    pub condition: Vec<String>,
    pub ast_condition: Vec<String>,
    pub trigger_scope: Vec<TriggerScope>,
    pub language_keys: Vec<Slug>,
    pub urgency: Urgency,
    pub repeat_cooldown_secs: Option<NonZeroU32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat_cooldown_turns: Option<NonZeroU32>,
}

impl From<LessonTrigger> for TriggerSpec {
    fn from(wire: LessonTrigger) -> Self {
        Self {
            condition: wire.condition,
            ast_condition: wire.ast_condition,
            trigger_scope: wire.trigger_scope,
            language_keys: wire.language_keys,
            urgency: wire.urgency,
            repeat_cooldown_secs: wire.repeat_cooldown_secs,
            repeat_cooldown_turns: wire.repeat_cooldown_turns,
        }
    }
}

impl From<TriggerSpec> for LessonTrigger {
    fn from(spec: TriggerSpec) -> Self {
        Self {
            condition: spec.condition,
            ast_condition: spec.ast_condition,
            trigger_scope: spec.trigger_scope,
            language_keys: spec.language_keys,
            urgency: spec.urgency,
            repeat_cooldown_secs: spec.repeat_cooldown_secs,
            repeat_cooldown_turns: spec.repeat_cooldown_turns,
        }
    }
}

pub(super) enum Scope<'a> {
    Text,
    Tool,
    Named(&'a str),
    Path(&'a str, &'a str, GlobMatcher),
}

impl<'a> Scope<'a> {
    fn compile(scope: &'a TriggerScope) -> Result<Self, &'static str> {
        use TriggerScope::*;
        Ok(match scope {
            Text => Self::Text,
            Tool => Self::Tool,
            NamedTool(tool) => Self::Named(tool.as_str()),
            NamedToolPath { tool, glob } => Self::Path(
                tool.as_str(),
                glob.as_str(),
                // Candidate paths use `/` on every platform, so `\` always escapes.
                GlobBuilder::new(glob.as_str())
                    .backslash_escape(true)
                    .build()
                    .map_err(|_| "invalid trigger path glob")?
                    .compile_matcher(),
            ),
        })
    }
}

pub struct CompiledTrigger<'a> {
    pub(super) spec: &'a TriggerSpec,
    pub(super) scopes: Vec<Scope<'a>>,
    pub(super) regexes: Vec<Regex>,
    pub(super) ast: Vec<Vec<(SupportLang, Pattern)>>,
}

impl TriggerSpec {
    pub fn is_surface_only(&self) -> bool {
        self.condition.is_empty() && self.ast_condition.is_empty()
    }

    fn validate_surface_only(&self) -> Result<(), &'static str> {
        if self.urgency != Urgency::Remind {
            return Err("a block requires a regex or AST condition");
        }
        let named = !self.trigger_scope.is_empty()
            && self.trigger_scope.iter().all(|scope| {
                matches!(
                    scope,
                    TriggerScope::NamedTool(_) | TriggerScope::NamedToolPath { .. }
                )
            });
        if self.language_keys.is_empty() && !named {
            return Err("a surface reminder requires a language or named tool scope");
        }
        Ok(())
    }

    /// Compile once per policy snapshot. Invalid or unreachable conditions are refused.
    pub fn compile(&self) -> Result<CompiledTrigger<'_>, &'static str> {
        validate_patterns(&self.condition)?;
        validate_patterns(&self.ast_condition)?;

        if self.is_surface_only() {
            self.validate_surface_only()?;
        }
        if self.trigger_scope.len() > 32 {
            return Err("expected at most 32 trigger scopes");
        }

        // Regex and surface triggers match any valid file extension directly in addition to
        // canonical language aliases; AST triggers still require a supported grammar below.

        let prose_only = !self.trigger_scope.is_empty()
            && self
                .trigger_scope
                .iter()
                .all(|scope| *scope == TriggerScope::Text);

        if prose_only && (!self.ast_condition.is_empty() || !self.language_keys.is_empty()) {
            return Err("AST conditions and language filters require a tool surface");
        }

        let scopes = self
            .trigger_scope
            .iter()
            .map(Scope::compile)
            .collect::<Result<_, _>>()?;
        let regexes = self
            .condition
            .iter()
            .map(|text| Regex::new(text))
            .collect::<Result<_, _>>()
            .map_err(|_| "a regex condition is invalid or too large")?;
        let ast = self
            .ast_condition
            .iter()
            .map(|text| self.compile_ast(text))
            .collect::<Result<_, _>>()?;
        Ok(CompiledTrigger {
            spec: self,
            scopes,
            regexes,
            ast,
        })
    }

    pub(super) fn matched_language<'a>(
        &'a self,
        keys: &[&str],
        extension: Option<&str>,
    ) -> Option<&'a str> {
        self.language_keys.iter().map(Slug::as_str).find(|key| {
            keys.contains(key) || extension.is_some_and(|ext| ext.eq_ignore_ascii_case(key))
        })
    }

    pub(super) fn admits_surface_language(&self, keys: &[&str], extension: Option<&str>) -> bool {
        self.language_keys.is_empty() || self.matched_language(keys, extension).is_some()
    }

    fn admits_grammar_language(&self, language: &Language) -> bool {
        self.language_keys.is_empty()
            || self.language_keys.iter().any(|key| {
                language.keys.contains(&key.as_str())
                    || language
                        .extensions
                        .iter()
                        .any(|ext| ext.eq_ignore_ascii_case(key.as_str()))
            })
    }

    fn compile_ast(&self, text: &str) -> Result<Vec<(SupportLang, Pattern)>, &'static str> {
        let mut patterns = Vec::new();
        for language in EXTENSION_LANGUAGES {
            let Some(grammar) = language.grammar else {
                continue;
            };

            if !self.admits_grammar_language(language) {
                continue;
            }
            if let Ok(pattern) = Pattern::try_new(text, grammar)
                && !pattern.has_error()
            {
                patterns.push((grammar, pattern));
            }
        }

        if patterns.is_empty() {
            return Err("an AST condition does not parse in any admitted grammar");
        }
        Ok(patterns)
    }
}

fn validate_patterns(patterns: &[String]) -> Result<(), &'static str> {
    if patterns.len() > 32
        || patterns
            .iter()
            .any(|pattern| pattern.trim().is_empty() || pattern.len() > 16_384)
    {
        return Err("expected at most 32 nonblank patterns of up to 16384 bytes each");
    }
    Ok(())
}
