use ast_grep_core::Pattern;
use ast_grep_language::SupportLang::{self, JavaScript, Python, Rust, Tsx, TypeScript};
use hearth_ids::Slug;
use protocol::commands::commons::LessonTrigger;
pub use protocol::commands::commons::{TriggerScope, Urgency};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

pub(super) const EXTENSION_LANGUAGES: &[(&str, &str, Option<SupportLang>)] = &[
    ("rs", "rust", Some(Rust)),
    ("ts", "typescript", Some(TypeScript)),
    ("tsx", "typescript", Some(Tsx)),
    ("js", "javascript", Some(JavaScript)),
    ("jsx", "javascript", Some(JavaScript)),
    ("py", "python", Some(Python)),
    ("sql", "sql", None),
    ("go", "go", None),
    ("css", "css", None),
    ("scss", "css", None),
    ("html", "html", None),
    ("htm", "html", None),
    ("jinja", "html", None),
    ("j2", "html", None),
    ("gd", "gdscript", None),
    ("glsl", "glsl", None),
    ("md", "markdown", None),
    ("php", "php", None),
    ("lean", "lean", None),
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
        }
    }
}

pub struct CompiledTrigger<'a> {
    pub(super) spec: &'a TriggerSpec,
    pub(super) regexes: Vec<Regex>,
    pub(super) ast: Vec<Vec<(SupportLang, Pattern)>>,
}

impl TriggerSpec {
    pub(crate) fn is_empty(&self) -> bool {
        self.condition.is_empty() && self.ast_condition.is_empty()
    }

    /// Compile once per policy snapshot. Invalid or unreachable conditions are refused.
    pub fn compile(&self) -> Result<CompiledTrigger<'_>, String> {
        validate_patterns(&self.condition)?;
        validate_patterns(&self.ast_condition)?;

        if self.is_empty() {
            return Err("trigger requires a regex or AST condition".into());
        }
        if self.trigger_scope.len() > 32 {
            return Err("expected at most 32 trigger scopes".into());
        }

        if self.language_keys.iter().any(|key| {
            !EXTENSION_LANGUAGES
                .iter()
                .any(|entry| entry.1 == key.as_str())
        }) {
            return Err("trigger language has no known file extension".into());
        }

        let prose_only = !self.trigger_scope.is_empty()
            && self
                .trigger_scope
                .iter()
                .all(|scope| *scope == TriggerScope::Text);

        if prose_only && (!self.ast_condition.is_empty() || !self.language_keys.is_empty()) {
            return Err("AST conditions and language filters require a tool surface".into());
        }

        let regexes = self
            .condition
            .iter()
            .map(|text| Regex::new(text))
            .collect::<Result<_, _>>()
            .map_err(|error| format!("invalid regex condition: {error}"))?;
        let ast = self
            .ast_condition
            .iter()
            .map(|text| self.compile_ast(text))
            .collect::<Result<_, _>>()?;
        Ok(CompiledTrigger {
            spec: self,
            regexes,
            ast,
        })
    }

    pub(super) fn admits_language(&self, language: Option<&str>) -> bool {
        self.language_keys.is_empty()
            || self
                .language_keys
                .iter()
                .any(|key| Some(key.as_str()) == language)
    }

    fn compile_ast(&self, text: &str) -> Result<Vec<(SupportLang, Pattern)>, String> {
        let mut patterns = Vec::new();
        for &(_, slug, grammar) in EXTENSION_LANGUAGES {
            let Some(grammar) = grammar else { continue };

            if !self.admits_language(Some(slug))
                || patterns.iter().any(|(lang, _)| *lang == grammar)
            {
                continue;
            }
            if let Ok(pattern) = Pattern::try_new(text, grammar)
                && !pattern.has_error()
            {
                patterns.push((grammar, pattern));
            }
        }

        if patterns.is_empty() {
            return Err(format!(
                "AST condition does not parse in any admitted grammar: {text}"
            ));
        }
        Ok(patterns)
    }
}

fn validate_patterns(patterns: &[String]) -> Result<(), String> {
    if patterns.len() > 32
        || patterns
            .iter()
            .any(|pattern| pattern.trim().is_empty() || pattern.len() > 16_384)
    {
        return Err("expected at most 32 nonblank patterns of up to 16384 bytes each".into());
    }
    Ok(())
}
