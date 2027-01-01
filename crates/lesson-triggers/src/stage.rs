use crate::Surface;
use regex::Regex;
use std::sync::LazyLock;

// Recognize commands in command position, not arguments like `echo cargo test`
// or words in a file being edited. These are reminder hints, never blocks.
const PREFIX: &str = r#"(?mx)(?:^|[;&|])\s*(?:ssh\s+(?:-\S+\s+)*\S+\s+['"]?)?
    (?:(?:\w+=\S+|sudo|env|command|time)\s+)*(?:[./\w-]+/)?"#;
const END: &str = r#"(?:$|[\s;&|'"])"#;

fn command(pattern: &str) -> Regex {
    Regex::new(&format!("{PREFIX}(?:{pattern}){END}"))
        .unwrap_or_else(|e| unreachable!("invalid stage pattern: {e}"))
}

const PROVE: &str = concat!(
    r"cargo\s+(?:\+\S+\s+)?(?:test|nextest|check|clippy)|go\s+test|",
    r"(?:bun|npm|pnpm|yarn|deno|make)\s+(?:run\s+)?(?:test|check|verify|lint)(?::[\w-]+)?|",
    r"(?:npx\s+|bunx\s+|pnpm\s+exec\s+|python3?\s+-m\s+)?(?:playwright|vitest|jest|pytest|unittest)",
);
const SHIP: &str = concat!(
    r"git\s+(?:-C\s+\S+\s+)?push|nixos-rebuild|gh\s+release\s+create|",
    r"(?:(?:cargo|bun|npm|pnpm|yarn|make|just)\s+(?:run\s+)?)?(?:deploy|publish|release)(?:\.sh|:[\w-]+)?",
);
const BUILD: &str = r"(?:cargo|bun|npm|pnpm|yarn|go|make)\s+(?:run\s+)?build";

fn shell_stages(text: &str) -> Vec<&'static str> {
    static COMMANDS: LazyLock<[(&str, Regex); 3]> = LazyLock::new(|| {
        [
            ("build", command(BUILD)),
            ("prove", command(PROVE)),
            ("ship", command(SHIP)),
        ]
    });
    COMMANDS
        .iter()
        .filter_map(|(stage, matcher)| matcher.is_match(text).then_some(*stage))
        .collect()
}

fn blender_stages(name: &str) -> &'static [&'static str] {
    let tool = name
        .strip_prefix("mcp__blender_")
        .map(|rest| rest.strip_prefix('_').unwrap_or(rest))
        .unwrap_or("");
    match tool {
        "scene" | "session" => &["start"],
        "look" | "measure" | "render" | "inspect" => &["prove"],
        _ => &["build"],
    }
}

impl Surface<'_> {
    pub fn stage_keys(self) -> std::borrow::Cow<'static, [&'static str]> {
        use std::borrow::Cow::{Borrowed, Owned};
        let Self::Tool { name, text, .. } = self else {
            return Borrowed(&[]);
        };
        match name {
            "bash" | "sh" | "zsh" | "shell" | "exec" | "exec_command" => Owned(shell_stages(text)),
            "eval" if text.contains("browser.") => Borrowed(&["prove"]),
            _ if ["browser", "playwright", "mcp__playwright__"]
                .iter()
                .any(|p| name.starts_with(p)) =>
            {
                Borrowed(&["prove"])
            }
            _ if name.starts_with("mcp__blender_") => Borrowed(blender_stages(name)),
            "start" | "prepare_context" => Borrowed(&["start"]),
            "plan" | "update_plan" => Borrowed(&["plan"]),
            "build" | "read" | "write" | "edit" | "apply_patch" => Borrowed(&["build"]),
            "test" | "verify" => Borrowed(&["prove"]),
            "deploy" | "publish" | "release" => Borrowed(&["ship"]),
            _ => Borrowed(&[]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blender_mcp_tools_map_to_expected_stages() {
        let cases = [
            ("mcp__blender_scene", &["start"][..]),
            ("mcp__blender_session", &["start"][..]),
            ("mcp__blender_nodes", &["build"][..]),
            ("mcp__blender_material", &["build"][..]),
            ("mcp__blender__exec", &["build"][..]),
            ("mcp__blender_render", &["prove"][..]),
            ("mcp__blender_look", &["prove"][..]),
            ("mcp__blender_measure", &["prove"][..]),
        ];
        for (name, expected) in cases {
            let surface = Surface::Tool {
                name,
                path: None,
                text: "",
            };
            assert_eq!(surface.stage_keys().as_ref(), expected, "tool {name}");
        }
    }
}
