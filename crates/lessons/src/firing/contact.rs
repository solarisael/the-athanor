use crate::store::Metadata;
use crate::triggers::Surface;

pub fn stages(surfaces: &[Surface<'_>]) -> Vec<String> {
    let mut result = Vec::new();
    for surface in surfaces {
        for &stage in surface.stage_keys().iter() {
            if !result.iter().any(|seen| seen == stage) {
                result.push(stage.to_owned());
            }
        }
    }
    result
}

pub(super) struct Contact<'a> {
    pub surface: Surface<'a>,
    languages: &'static [&'static str],
    stages: std::borrow::Cow<'static, [&'static str]>,
}

impl<'a> Contact<'a> {
    pub fn new(surface: Surface<'a>) -> Self {
        let languages = match surface {
            Surface::Tool {
                path: Some(path), ..
            } => crate::triggers::language_keys(path),
            _ => &[],
        };
        Self {
            surface,
            languages,
            stages: surface.stage_keys(),
        }
    }

    pub fn activation<'m>(
        &self,
        metadata: &'m Metadata,
        project: Option<&'m str>,
    ) -> Option<&'m str> {
        let Surface::Tool { .. } = self.surface else {
            return None;
        };
        let tags = metadata.tags.iter().map(|tag| tag.as_str());
        let stage = metadata.stage.as_ref().map(|s| s.as_str());
        if project.is_some()
            && (stage == Some("start")
                || tags
                    .clone()
                    .any(|t| matches!(t, "type-project-map" | "stage-start")))
        {
            return project;
        }
        tags.clone().find(|tag| self.domain(tag)).or_else(|| {
            stage
                .into_iter()
                .chain(tags.filter_map(|t| t.strip_prefix("stage-")))
                .find(|key| self.stages.contains(key) && (*key != "build" || build_only(metadata)))
        })
    }

    fn domain(&self, tag: &str) -> bool {
        self.languages
            .contains(&tag.strip_prefix("domain-").unwrap_or(tag))
            || (tag == "unsloppify"
                && matches!(
                    self.languages.first().copied(),
                    Some("astro" | "css" | "tsx")
                ))
    }
}

// A build tag on a targeted workflow is not an instruction to show that
// workflow on every unrelated file. A card with only stage/type/role is.
fn build_only(metadata: &Metadata) -> bool {
    metadata
        .stage
        .as_ref()
        .is_none_or(|s| s.as_str() == "build")
        && metadata.tags.iter().all(|tag| {
            let key = tag.as_str();
            key == "stage-build" || key.starts_with("type-") || key.starts_with("familiar-role:")
        })
}
