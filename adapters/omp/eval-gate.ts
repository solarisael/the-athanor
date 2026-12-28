import { existsSync, statSync } from "node:fs";
import { dirname } from "node:path";
import { siteName, type Site } from "../core/src/gate.ts";
import { missingHook } from "./eval-hook.ts";
import { Refusal, selfBypass } from "./git-commands.ts";
import { into } from "./place.ts";

const option = /\b(?:no_verify|noVerify)\b["'`]?\s*(?:=(?!=)|:)/g;
const disabled = /^\s*(?:False|false|None|null|0|undefined)\s*(?=[,)};]|$)/;
const bypass = /ATHANOR_GATE_BYPASS["'`]?\s*\]?\s*(?:=(?!=)|[:,])|\bcore\.hooksPath\b/i;

function refuseEvalBypass(code: string) {
  if (bypass.test(code)) throw new Refusal(selfBypass);

  for (const match of code.matchAll(option)) {
    if (!disabled.test(code.slice(match.index + match[0].length))) {
      throw new Refusal(`${selfBypass} Remove no_verify/noVerify from the commit options.`);
    }
  }
}

/** Shell strings and literal argument arrays can both span lines. */
function committing(code: string): boolean {
  refuseEvalBypass(code);
  const words = code.replace(/["'`]?\s*,\s*["'`]?/g, " ").replace(/\\\r?\n/g, " ");
  const commands = /\bgit(?:\.exe)?["'`]?\s+(?:(?:-[Cc]\s+(?:"[^"]+"|'[^']+'|\S+)|-(?![Cc]\s)\S+)\s+)*(commit|push)\b/g;

  let commit = /\.\s*commit\s*\(/.test(code);

  for (const command of words.matchAll(commands)) {
    const args = words.slice(command.index + command[0].length);
    const push = command[1] === "push";

    if (/--no-veri/.test(args) || (!push && /(?:^|[\s"'`])-[aqv]*n/.test(args))) throw new Refusal(selfBypass);
    if (push) throw new Refusal("Athanor blocked git push in eval. Use the bash tool so the gate checks HEAD and refspecs.");

    if (/\bssh\b/i.test(code)) {
      throw new Refusal("Athanor blocked a remote git commit in eval. Use the bash tool so the proof gate checks the remote host.");
    }

    commit = true;
  }
  return commit;
}

function* paths(code: string) {
  const literals = /(["'`])((?:\\.|(?!\1)[^\r\n\\])+)\1/g;

  for (const [, , value] of code.matchAll(literals)) {
    const path = value.replaceAll("\\\\", "\\");
    yield path;

    const target = /\bgit\s+(?:(?:-c\s+\S+|-(?![Cc]\s)\S+)\s+)*-C\s+(?:"([^"]+)"|'([^']+)'|(\S+))/.exec(path);
    if (target) yield target[1] ?? target[2] ?? target[3];
  }
}

/** A repo variable can be bound before the draft, even in a different cell. */
function* directories(code: string, cwd: string): Generator<Site> {
  for (const path of paths(code)) {
    const { host, directory } = into({ directory: cwd }, path);

    if (host || !directory || path.includes("\0")) continue;

    if (!existsSync(directory)) continue;
    const stat = statSync(directory, { throwIfNoEntry: false });

    if (stat) yield { directory: stat.isDirectory() ? directory : dirname(directory) };
  }
}

/** Drafts outlive agent_end. Inspection never creates a worked-tree warning. */
export class EvalGate {
  readonly #sites = new Map<string, Site>();

  remember(site: Site) {
    if (site.host) return;
    this.#sites.set(siteName(site), site);
  }

  async check(code: string, cwd: string) {
    const commit = committing(code);
    this.remember({ directory: cwd });
    for (const site of directories(code, cwd)) this.remember(site);

    if (!commit) return;
    return missingHook(this.#sites.values());
  }
}
