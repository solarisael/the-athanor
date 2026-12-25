//! Native trigger admission, separate from the model-visible turn.
use crate::Mode;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Coding,
    Project,
    Design,
    Writing,
    Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope<'a> {
    Text,
    Tool,
    NamedTool(&'a str),
}

pub struct Trigger<'a> {
    pub family: Family,
    pub tags: &'a [&'a str],
    pub scopes: &'a [Scope<'a>],
}

impl<'a> Trigger<'a> {
    /// None disarms the rule. An empty admitted scope list means all surfaces.
    pub fn plan(&self, mode: Mode) -> Result<Option<Vec<Scope<'a>>>, &'static str> {
        if !self.tags.contains(&"ttsr-approved") {
            return Ok(None);
        }

        let engineering = matches!(
            self.family,
            Family::Coding | Family::Project | Family::Design
        );
        let conversational = matches!(mode, Mode::Conversation | Mode::Quiet);
        let admitted = self.mode_match(mode)?.unwrap_or(!conversational);

        if !admitted || (engineering && conversational) {
            return Ok(None);
        }

        let mut scopes = self.scopes.to_vec();

        if mode == Mode::Mixed && engineering {
            scopes.retain(|scope| *scope != Scope::Text);

            if scopes.is_empty() {
                return Ok(None);
            }
        }

        Ok(Some(scopes))
    }

    // Parse all tags even after a match: one malformed tag disarms the whole rule.
    fn mode_match(&self, mode: Mode) -> Result<Option<bool>, &'static str> {
        let mut selected = None;

        for tag in self
            .tags
            .iter()
            .filter_map(|tag| tag.strip_prefix("recall-mode:"))
        {
            let requested = Mode::parse(tag)?;
            selected = Some(selected.unwrap_or(false) || requested == mode);
        }

        Ok(selected)
    }
}
