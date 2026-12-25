//! Compile lesson conditions and match them against supplied text, without I/O.

use ast_grep_core::Pattern;
use ast_grep_core::tree_sitter::LanguageExt;
use ast_grep_language::SupportLang::{self, JavaScript, Python, Rust, Tsx, TypeScript};
use hearth_ids::Slug;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

const EXTENSION_LANGUAGES: &[(&str, &str, Option<SupportLang>)] = &[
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

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TriggerScope {
    Text,
    Tool,
    NamedTool(Slug),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    #[default]
    Block,
    Remind,
}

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

#[derive(Clone, Copy, Debug)]
pub enum Surface<'a> {
    Prose(&'a str),
    Tool {
        name: &'a str,
        path: Option<&'a str>,
        text: &'a str,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match<'a> {
    Regex { pattern: &'a str, start: usize },
    Ast { pattern: &'a str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    Hit(Match<'a>),
    NoMatch,
    AstUnavailable,
}

pub struct CompiledTrigger<'a> {
    spec: &'a TriggerSpec,
    regexes: Vec<Regex>,
    ast: Vec<Vec<(SupportLang, Pattern)>>,
}

impl TriggerSpec {
    /// Compile once per policy snapshot. Invalid or unreachable conditions are refused.
    pub fn compile(&self) -> Result<CompiledTrigger<'_>, String> {
        validate_patterns(&self.condition)?;
        validate_patterns(&self.ast_condition)?;

        if self.condition.is_empty() && self.ast_condition.is_empty() {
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

    /// The caller supplies elapsed seconds from its own session-scoped firing record.
    pub fn allows_repeat(&self, age_secs: Option<i64>) -> bool {
        match (age_secs, self.repeat_cooldown_secs) {
            (None, _) => true,
            (Some(age), Some(cooldown)) => age >= i64::from(cooldown.get()),
            (Some(_), None) => false,
        }
    }

    fn admits_language(&self, language: Option<&str>) -> bool {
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

impl<'a> CompiledTrigger<'a> {
    pub fn evaluate(&self, surface: Surface<'_>) -> Outcome<'a> {
        let (text, language) = match surface {
            Surface::Prose(text) => (text, None),
            Surface::Tool { path, text, .. } => (text, path.and_then(extension_language)),
        };

        if !self.spec.admits_language(language.map(|entry| entry.1))
            || !self.admits_surface(surface)
        {
            return Outcome::NoMatch;
        }
        for (pattern, regex) in self.spec.condition.iter().zip(&self.regexes) {
            if let Some(hit) = regex.find(text) {
                return Outcome::Hit(Match::Regex {
                    pattern,
                    start: hit.start(),
                });
            }
        }

        self.evaluate_ast(surface, language.and_then(|entry| entry.2), text)
    }

    fn admits_surface(&self, surface: Surface<'_>) -> bool {
        self.spec.trigger_scope.is_empty()
            || self
                .spec
                .trigger_scope
                .iter()
                .any(|scope| match (scope, surface) {
                    (TriggerScope::Text, Surface::Prose(_))
                    | (TriggerScope::Tool, Surface::Tool { .. }) => true,
                    (TriggerScope::NamedTool(tool), Surface::Tool { name, .. }) => {
                        tool.as_str() == name
                    }
                    _ => false,
                })
    }

    fn evaluate_ast(
        &self,
        surface: Surface<'_>,
        grammar: Option<SupportLang>,
        text: &str,
    ) -> Outcome<'a> {
        if self.ast.is_empty() || matches!(surface, Surface::Prose(_)) {
            return Outcome::NoMatch;
        }
        let Some(grammar) = grammar else {
            return Outcome::AstUnavailable;
        };
        let mut tree = None;
        for (text_pattern, patterns) in self.spec.ast_condition.iter().zip(&self.ast) {
            let Some((_, pattern)) = patterns.iter().find(|(lang, _)| *lang == grammar) else {
                continue;
            };
            let root = tree.get_or_insert_with(|| grammar.ast_grep(text));

            if root.root().find(pattern).is_some() {
                return Outcome::Hit(Match::Ast {
                    pattern: text_pattern,
                });
            }
        }

        if tree.is_none() {
            Outcome::AstUnavailable
        } else {
            Outcome::NoMatch
        }
    }
}

pub fn language_slug(path: &str) -> Option<&'static str> {
    extension_language(path).map(|entry| entry.1)
}

fn extension_language(
    path: &str,
) -> Option<&'static (&'static str, &'static str, Option<SupportLang>)> {
    let name = path.trim().rsplit(['/', '\\']).next()?;
    let (_, extension) = name.rsplit_once('.')?;
    EXTENSION_LANGUAGES
        .iter()
        .find(|entry| entry.0.eq_ignore_ascii_case(extension))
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
