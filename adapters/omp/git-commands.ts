import { posix } from "node:path";
import type { Site } from "../core/src/gate.ts";
import { readCommit, readPush, unreadable } from "./git-options.ts";
import { gitOptions, moved, redirected, sshCommand, type Place } from "./place.ts";
import { parseShell, type Command, type Word } from "./shell.ts";

/** The command must not run. The message tells the agent why. */
export class Refusal extends Error {}

/** A commit, or a push with the refs it names. No names means the current branch. */
export type Check = Site & { refs?: string[] };

export const selfBypass = "Athanor blocked this call: only the operator can bypass the proof gate. " +
  "Remove ATHANOR_GATE_BYPASS, --no-verify (-n on commit) or the core.hooksPath override and fix what the gate reports.";
const separate = "Athanor blocked this call: an earlier git command in it can change what is committed or pushed after the proof gate looks. " +
  "Run that command first, then run this commit or push in its own call.";

const keywords = new Set(["if", "then", "elif", "else", "while", "until", "do", "!", "{", "time"]);
const launchers = new Set(["git", "ssh", "eval", "bash", "sh", "zsh", "dash", "ksh", "fish"]);
// These only read or print their arguments, so `echo git push` is not a push.
const quoting = new Set([
  "echo", "printf", "cat", "grep", "egrep", "fgrep", "rg", "sed", "awk", "ls", "head", "tail", "less", "wc", "jq",
  "man", "which", "type", "test", "[", "[[", "printenv", "unset",
]);
const declaring = new Set(["export", "declare", "typeset", "local", "readonly", "read", "for"]);
const fileCommands = new Set(["touch", "rm", "mv", "cp", "tee", "truncate", "install"]);
const reading = new Set([
  "status", "diff", "log", "show", "rev-parse", "rev-list", "ls-files", "ls-remote", "ls-tree", "fetch", "remote",
  "describe", "blame", "grep", "cat-file", "merge-base", "shortlog", "version", "help",
  "for-each-ref", "check-ignore", "show-ref",
]);

/**
 * Finds the commits and pushes in a script that need the gate, and the directories it works in.
 * Throws a Refusal for a commit or push that the gate cannot check.
 */
export function readScript(script: string, cwd: string): { checks: Check[]; sites: Site[] } {
  const walk = new Walk();
  walk.script(script, { directory: cwd });

  return walk;
}

class Walk {
  readonly checks: Check[] = [];
  readonly sites: Site[] = [];
  /** Machines where the index or HEAD may differ from what the gate would see now. */
  readonly #changed = new Set<string | undefined>();

  script(source: string, place: Place) {
    // The other machine expands its own HOME.
    const { commands, broken } = parseShell(source, place.host || place.problem ? "~" : undefined);

    if (broken && /\bgit\b[^]*\b(?:commit|push)\b/.test(source)) throw new Refusal(unreadable);
    this.#list(commands, place);
  }

  #list(commands: Command[], start: Place) {
    let place = start;

    for (const [index, command] of commands.entries()) {
      if (command.group) {
        this.#list(command.group, place);
        continue;
      }

      const words = programWords(command.words);
      const name = words.length ? programName(words[0]) : "";
      refuseBypass(command.words, words, name);
      if (fileCommands.has(name)) this.#files(place, words.slice(1));

      if (/^(?:cd|pushd|popd)$/.test(name)) {
        // Only the shell knows if a guarded or piped `cd` moves the commands after it.
        const guarded = /^\|/.test(command.op) || /^[|&]$/.test(commands[index + 1]?.op);
        place = guarded ? { ...place, directory: undefined } : moved(place, words);
      } else if (!quoting.has(name)) this.#run(command, words, place);
      if (command.output || (name === "sed" && words.some(word => word.text.startsWith("-i")))) this.#visit(place);
    }
  }

  #files(place: Place, operands: Word[]) {
    for (const word of operands) {
      if (!word.dynamic && posix.isAbsolute(word.text)) {
        this.#visit({ ...place, directory: posix.dirname(word.text) });
      }
    }
  }

  #visit({ host, directory, problem }: Place) {
    if (directory && !problem) this.sites.push({ host, directory });
  }

  /** Looks past wrappers such as `timeout 60 git …` or `sudo bash -c …`. */
  #run(command: Command, words: Word[], place: Place) {
    const at = words.findIndex((word, index) => launchers.has(programName(word)) ||
      (word.dynamic && /^(?:commit|push)$/.test(words[index + 1]?.text)));

    if (at < 0) {
      if (words.length && !["pwd", "true", "false", "stat", "du", "df", "which", "whoami", "hostname", "uname", "tree", "fd"].includes(programName(words[0]))) this.#visit(place);
      return;
    }

    const rest = words.slice(at + 1);

    switch (words[at].dynamic ? "git" : programName(words[at])) {
      case "git": return this.#git(rest, redirected(place, command.words));
      case "eval": return this.script(rest.map(({ text }) => text).join(" "), place);
      case "ssh": {
        const remote = sshCommand(rest, place);
        // `ssh host bash -s` reads its script from the input.
        return this.script([remote.script, command.input].join("\n"), remote.place);
      }
    }

    const option = rest.findIndex(({ text }) => /^-[a-z]*c$/i.test(text));
    const source = option < 0 ? command.input : rest[option + 1]?.text;

    if (source) this.script(source, place);
  }

  #git(args: Word[], from: Place) {
    const { words: [subcommand, ...rest], place, hooks, alias } = gitOptions(args, from);

    if (!subcommand) return;
    // Nothing here says whether this is a commit.
    if (subcommand.dynamic || alias) throw new Refusal(unreadable);

    if (reading.has(subcommand.text)) return;
    if (!["branch", "tag", "config", "worktree", "clone"].includes(subcommand.text)) this.#visit(place);

    switch (subcommand.text) {
      case "commit":
      case "push": return this.#publish(subcommand.text, rest, place, hooks);
    }

    if (rest.some(({ text }) => text.startsWith("--no-veri"))) throw new Refusal(selfBypass);
    this.#changed.add(place.host);
  }

  #publish(name: "commit" | "push", rest: Word[], { host, directory, problem }: Place, hooks: boolean) {
    const read = name === "commit" ? readCommit(rest) : readPush(rest);

    if (hooks || read.bypass) throw new Refusal(selfBypass);
    if (read.problem || problem) throw new Refusal(read.problem ?? problem);
    if (read.empty) return;
    if (!directory) throw new Refusal(unreadable);
    if (this.#changed.has(host)) throw new Refusal(separate);

    this.checks.push({ host, directory, refs: read.refs });
    if (name === "commit") this.#changed.add(host);
  }
}

function programName(word: Word): string {
  return word.text.replace(/^.*[\\/]/, "").replace(/\.exe$/i, "");
}

/** Drops shell keywords and `NAME=value` before the program. */
function programWords(words: Word[]): Word[] {
  const start = words.findIndex(({ text }) => !keywords.has(text) && !/^\w+\+?=/.test(text));

  return start < 0 ? [] : words.slice(start);
}

function refuseBypass(all: Word[], words: Word[], program: string) {
  // The assignments before a harmless program still count.
  const read = quoting.has(program) ? all.slice(0, all.length - words.length) : all;
  const pattern = declaring.has(program) ? /^ATHANOR_GATE_BYPASS(?:\+?=|$)/ : /^ATHANOR_GATE_BYPASS\+?=/;

  if (read.some(({ text }) => pattern.test(text))) throw new Refusal(selfBypass);
}
