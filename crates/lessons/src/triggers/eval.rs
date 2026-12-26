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

impl<'a> CompiledTrigger<'a> {
    pub fn evaluate(&self, surface: Surface<'_>) -> Outcome<'a> {
        let (text, language) = match surface {
            Surface::Prose(text) => (text, None),
            Surface::Tool { name, path, text } => (text, path.and_then(extension_language).or(tool_language(name))),
        };

        if !self
            .spec
            .admits_language(language.map_or(&[], |entry| entry.keys))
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

        self.evaluate_ast(surface, language.and_then(|entry| entry.grammar), text)
    }

    fn admits_surface(&self, surface: Surface<'_>) -> bool {
        let mut normalized = None;
        self.scopes.is_empty()
            || self.scopes.iter().any(|scope| match (scope, surface) {
                (Scope::Text, Surface::Prose(_)) | (Scope::Tool, Surface::Tool { .. }) => true,
                (Scope::Named(tool), Surface::Tool { name, .. }) => *tool == name,
                (
                    Scope::Path(tool, matcher),
                    Surface::Tool {
                        name,
                        path: Some(path),
                        ..
                    },
                ) if *tool == name => {
                    let candidate: &str = normalized.get_or_insert_with(|| slash_path(path));
                    matcher.is_match(candidate)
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

fn slash_path(path: &str) -> Cow<'_, str> {
    if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

pub fn language_slug(path: &str) -> Option<&'static str> {
    extension_language(path).and_then(|entry| entry.keys.first().copied())
}

fn extension_language(path: &str) -> Option<&'static Language> {
    let name = path.trim().rsplit(['/', '\\']).next()?;
    let (_, extension) = name.rsplit_once('.')?;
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
