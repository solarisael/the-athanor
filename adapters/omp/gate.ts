import { posix } from "node:path";
import type { ExtensionAPI, ToolCallEvent } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { gate, GateUnavailable, git, repositoryRoot, siteName, unverifiedEdits, type Site } from "../core/src/gate.ts";
import { plannedActions } from "./actions.ts";
import { EvalGate } from "./eval-gate.ts";
import { readScript, Refusal, type Check } from "./git-commands.ts";
import { into } from "./place.ts";
import { reminderMessage } from "./reminder.ts";

type Call = Pick<ToolCallEvent, "toolName" | "input">;

const fileTools = new Set(["edit", "write", "ast_edit"]);

class Session {
  readonly drafts = new EvalGate();
  readonly worked = new Map<string, Site>();

  record(sites: Site[]) {
    for (const site of sites) {
      this.worked.set(siteName(site), site);
      this.drafts.remember(site);
    }
  }
}

function sessionLookup() {
  const sessions = new Map<string, Session>();

  return (id: string) => {
    const known = sessions.get(id);
    if (known) return known;

    const state = new Session();
    sessions.set(id, state);
    return state;
  };
}

/** Blocks unproved commits and pushes. Works without a House session, because the CLI is the authority. */
export function registerGate(pi: ExtensionAPI) {
  const session = sessionLookup();
  const pending = new Map<string, string>();
  let problem = "";

  pi.on("tool_call", async (event, ctx) => {
    const drafts = event.toolName === "eval" ? session(ctx.sessionManager.getSessionId()).drafts : undefined;
    const reason = await refusal(event, ctx.cwd, drafts);

    return reason ? { block: true, reason } : undefined;
  });

  pi.on("tool_result", (event, ctx) => {
    if (event.isError) return;

    session(ctx.sessionManager.getSessionId()).record(workedSites(event, ctx.cwd));
  });

  pi.on("agent_end", async (event, ctx) => {
    if (event.willContinue) return;

    // OMP can switch sessions during the check.
    const id = ctx.sessionManager.getSessionId();
    const { worked } = session(id);

    const sites = [...worked.values()];
    worked.clear();

    const { unverified, problems } = await unverifiedEdits(sites);
    const text = unverified.map(({ warning }) => warning).join("\n\n");

    if (text) {
      ctx.ui.notify(text, "warning");
      pending.set(id, text);
    }

    const failed = problems.join("\n");

    // Commits and pushes stay blocked on their own, so say this once.
    if (failed && failed !== problem) ctx.ui.notify(`${failed}\nUnverified edits there are not reported.`, "warning");
    problem = failed;
  });

  pi.on("context", ({ messages }, ctx) => {
    const id = ctx.sessionManager.getSessionId();
    const text = pending.get(id);

    if (!text) return;

    pending.delete(id);
    return { messages: [...messages, reminderMessage(text)] };
  });
}

/** Only successful work in this turn creates a watch. */
function workedSites(event: Call, cwd: string): Site[] {
  const { command } = event.input as Record<string, unknown>;

  if (event.toolName === "bash" && typeof command === "string") return readScript(command, cwd).sites;
  if (!fileTools.has(event.toolName)) return [];

  return plannedActions(event, cwd).flatMap(action => {
    if (!action.named) return [];
    if (action.directory) return [{ directory: action.directory }];

    const { host, directory } = into({}, action.path);

    return host && directory ? [{ host, directory: posix.dirname(directory) }] : [];
  });
}

/** Why the call must not run, or nothing. */
export async function refusal(event: Call, cwd: string, drafts?: EvalGate): Promise<string | undefined> {
  const { command, code } = event.input as Record<string, unknown>;

  try {
    if (event.toolName === "eval" && typeof code === "string") return await (drafts ?? new EvalGate()).check(code, cwd);
    if (event.toolName !== "bash" || typeof command !== "string") return;

    const cards = await Promise.all(readScript(command, cwd).checks.map(failure));

    return cards.find(Boolean);
  } catch (error) {
    if (error instanceof Refusal || error instanceof GateUnavailable) return error.message;
    throw error;
  }
}

async function failure({ refs, ...site }: Check): Promise<string | undefined> {
  const root = await repositoryRoot(site);

  // Git itself refuses to commit or push here.
  if (!root) return;

  if (refs) {
    const reason = await customPush(root, refs.length === 0);
    if (reason) return reason;
  }

  const heads = await Promise.all((refs ?? []).map(ref => isHead(ref, root)));
  const other = heads.indexOf(false);

  if (refs && other >= 0) {
    return `Athanor blocked this call: the proof gate checks HEAD, and ${refs[other]} is not the checked-out commit. Check it out, then push it.`;
  }

  const { passed, card } = await gate(["check", ...(refs ? ["--tree", "HEAD"] : ["--staged"])], root);

  return passed ? undefined : card;
}

async function customPush(site: Site, implicit: boolean): Promise<string | undefined> {
  const pattern = "^(remote\\..*\\.(push|mirror)|push\\.(default|followtags))$";
  const { code, stdout } = await git(["config", "--get-regexp", pattern], site);

  if (code === 1) return; // No configured overrides.
  if (code) throw new GateUnavailable("Athanor gate unavailable: cannot read push settings.");

  const extra = /^(?:remote\..*\.mirror|push\.followtags)(?:\s|$)/i;

  if (stdout.split("\n").some(line => extra.test(line) && !/ (?:false|no|off|0)?$/i.test(line))) {
    return "Athanor blocked this call: mirror or follow-tags settings can publish refs other than HEAD.";
  }

  if (implicit && /^(remote\..*\.push |push\.default matching$)/im.test(stdout)) {
    return "Athanor blocked this call: custom push defaults can publish other refs. Push an explicit HEAD refspec.";
  }
}

async function isHead(ref: string, root: Site): Promise<boolean> {
  if (ref === "HEAD" || ref === "@") return true;

  const { code, stdout } = await git(["rev-parse", "--revs-only", `${ref}^{commit}`, "HEAD^{commit}"], root);
  const [named, head] = stdout.split("\n");

  return code === 0 && !!head && named === head;
}
