//! Worker boundaries are decided before a packet can be handed to a harness.
use hearth_ids::NonEmptyText;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    SmolScout,
    SmolExecutor,
    Tester,
    Verifier,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    Exact,
    Gist,
    RetrieveOnly,
}

pub struct Task<'a> {
    pub task: &'a NonEmptyText<16384>,
    pub target: Option<&'a NonEmptyText<4096>>,
    pub acceptance: Option<&'a NonEmptyText<4096>>,
    pub context: &'a [Context],
}

#[derive(Debug, PartialEq, Eq)]
pub struct Route {
    pub agent: &'static str,
    pub model_role: &'static str,
    pub can_edit: bool,
}

impl Lane {
    pub fn route(self, task: &Task<'_>) -> Result<Route, &'static str> {
        let (agent, model_role, can_edit) = match self {
            Self::SmolScout => ("scout", "pi/smol", false),
            Self::SmolExecutor => ("sonic", "pi/smol", true),
            Self::Tester => ("task", "pi/default", true),
            Self::Verifier => ("reviewer", "pi/default", false),
        };

        if self != Self::SmolScout && task.acceptance.is_none() {
            return Err("worker needs acceptance criteria");
        }
        if can_edit && task.target.is_none() {
            return Err("editing requires a named target");
        }
        if self == Self::SmolExecutor && task.context.contains(&Context::Gist) {
            return Err("executor needs exact or retrieve-only context");
        }

        Ok(Route {
            agent,
            model_role,
            can_edit,
        })
    }
}
