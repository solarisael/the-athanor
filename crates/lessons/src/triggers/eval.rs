use super::spec::{CompiledTrigger, EXTENSION_LANGUAGES, TriggerScope};
use ast_grep_core::tree_sitter::LanguageExt;
use ast_grep_language::SupportLang;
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
