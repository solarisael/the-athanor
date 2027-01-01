use super::spec::{CompiledTrigger, EXTENSION_LANGUAGES, Language, Scope};
use ast_grep_core::tree_sitter::LanguageExt;
use ast_grep_language::SupportLang;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug)]
pub enum Surface<'a> {
    Prose(&'a str),
    Tool {
        name: &'a str,
        path: Option<&'a str>,
        text: &'a str,
    },
}

impl<'s> Surface<'s> {
    fn language(self) -> Option<&'static Language> {
        let Self::Tool { name, path, .. } = self else {
            return None;
        };

        path.and_then(extension_language)
            .or_else(|| tool_language(name))
    }

    fn extension(self) -> Option<&'s str> {
        let Self::Tool {
            path: Some(path), ..
        } = self
        else {
            return None;
        };

        path_extension(path)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match<'a> {
    Surface { pattern: &'a str },
    Regex { pattern: &'a str, start: usize },
    Ast { pattern: &'a str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    Hit(Match<'a>),
    NoMatch,
    AstUnavailable,
}

impl<'a> CompiledTrigger<'a> {
    pub fn evaluate(&self, surface: Surface<'_>) -> Outcome<'a> {
        let Some(scope) = self.matching_scope(surface) else {
            return Outcome::NoMatch;
        };
        let language = surface.language();
        let keys = language.map_or(&[][..], |entry| entry.keys);
        let extension = surface.extension();
        if !self.spec.admits_surface_language(keys, extension) {
            return Outcome::NoMatch;
        }
        if self.spec.is_surface_only() {
            let pattern = self
                .spec
                .matched_language(keys, extension)
                .unwrap_or(scope);
            return Outcome::Hit(Match::Surface { pattern });
        }
        let text = match surface {
            Surface::Prose(text) | Surface::Tool { text, .. } => text,
        };
        // A path-only contact has no proposed text, not even an empty string
        // for an anchored regex to match.
        if text.is_empty() {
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

        self.evaluate_ast(surface, language.and_then(|entry| entry.grammar), text)
    }

    fn matching_scope(&self, surface: Surface<'_>) -> Option<&'a str> {
        if self.scopes.is_empty() {
            return Some("any");
        }
        let mut normalized = None;
        self.scopes.iter().find_map(|scope| match (scope, surface) {
            (Scope::Text, Surface::Prose(_)) => Some("text"),
            (Scope::Tool, Surface::Tool { .. }) => Some("tool"),
            (Scope::Named(tool), Surface::Tool { name, .. }) => (*tool == name).then_some(*tool),
            (
                Scope::Path(tool, glob, matcher),
                Surface::Tool {
                    name,
                    path: Some(path),
                    ..
                },
            ) if *tool == name => {
                let candidate: &str = normalized.get_or_insert_with(|| slash_path(path));
                matcher.is_match(candidate).then_some(*glob)
            }
            _ => None,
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

fn slash_path(path: &str) -> Cow<'_, str> {
    if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

pub fn language_keys(path: &str) -> &'static [&'static str] {
    extension_language(path).map_or(&[], |entry| entry.keys)
}

pub fn language_slug(path: &str) -> Option<&'static str> {
    language_keys(path).first().copied()
}

fn path_extension(path: &str) -> Option<&str> {
    let name = path.trim().rsplit(['/', '\\']).next()?;
    let (_, extension) = name.rsplit_once('.')?;
    (!extension.is_empty()).then_some(extension)
}

fn extension_language(path: &str) -> Option<&'static Language> {
    let extension = path_extension(path)?;
    EXTENSION_LANGUAGES.iter().find(|entry| {
        entry
            .extensions
            .iter()
            .any(|ext| ext.eq_ignore_ascii_case(extension))
    })
}

fn tool_language(tool: &str) -> Option<&'static Language> {
    ["bash", "sh", "zsh"]
        .into_iter()
        .find(|name| name.eq_ignore_ascii_case(tool))?;
    EXTENSION_LANGUAGES
        .iter()
        .find(|entry| entry.extensions.contains(&"sh"))
}
