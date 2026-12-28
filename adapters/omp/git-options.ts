import type { Word } from "./shell.ts";

export const unreadable = "Athanor blocked this call: the proof gate cannot tell what this git command would commit or push. " +
  "Write a literal `git -C <path> commit …` or `git -C <path> push …` without variables or redirected repositories.";
const partial = "Athanor blocked this call: -a, --only, --include, --patch and path arguments commit something other than the staged tree. " +
  "Stage the exact changes with `git add` in one call, then run a plain `git commit` in the next.";
const everything = "Athanor blocked this call: the proof gate checks HEAD, but this pushes other branches too. Push one checked-out branch at a time.";

export type Reading = {
  /** Skips Git's own hooks. */
  bypass: boolean;
  /** Why the gate cannot check this command. */
  problem?: string;
  /** The refs that a push names. None means the current branch. */
  refs?: string[];
  /** Publishes nothing, so there is nothing to check. */
  empty?: boolean;
};

type Syntax = {
  /** Short options that take a value, in the same word or the next. */
  values: string;
  /** Short options whose value can only follow in the same word. */
  attached: string;
  /** Long options that take the next word as their value. */
  longValues: string[];
  long: string[];
};

const commitSyntax: Syntax = {
  values: "mFCct", attached: "uS",
  longValues: [
    "--message", "--file", "--reuse-message", "--reedit-message", "--fixup", "--squash", "--author", "--date",
    "--cleanup", "--template", "--trailer", "--pathspec-from-file",
  ],
  long: ["--all", "--include", "--only", "--patch", "--interactive", "--no-verify"],
};
const pushSyntax: Syntax = {
  values: "o", attached: "",
  longValues: ["--push-option", "--repo", "--receive-pack", "--exec"],
  long: ["--all", "--branches", "--mirror", "--tags", "--follow-tags", "--delete", "--no-verify"],
};
const selecting = ["-a", "--all", "-i", "--include", "-o", "--only", "-p", "--patch", "--interactive", "--pathspec-from-file"];

export function readCommit(words: Word[]): Reading {
  const { flags, operands } = options(words, commitSyntax);
  const bypass = flags.has("-n") || flags.has("--no-verify");

  if (words.some(({ splits }) => splits)) return { bypass, problem: unreadable };
  if (operands.length || selecting.some(flag => flags.has(flag))) return { bypass, problem: partial };

  return { bypass };
}

export function readPush(words: Word[]): Reading {
  // On push, -n is a dry run.
  const { flags, operands } = options(words, pushSyntax);
  const bypass = flags.has("--no-verify");
  const specs = operands.slice(1);

  if (words.some(({ splits }) => splits) || specs.some(({ dynamic }) => dynamic)) return { bypass, problem: unreadable };
  if (flags.has("-d") || flags.has("--delete")) return { bypass, empty: true };
  if (["--all", "--branches", "--mirror", "--tags", "--follow-tags"].some(flag => flags.has(flag)) || specs.some(({ text }) => /^\+?:$/.test(text))) {
    return { bypass, problem: everything };
  }

  // `:name` has no source. It deletes the remote ref.
  const refs = specs.map(({ text }) => text.replace(/^\+/, "").split(":", 1)[0]).filter(Boolean);

  return { bypass, refs, empty: specs.length > 0 && !refs.length };
}

function options(words: Word[], syntax: Syntax) {
  const flags = new Set<string>();
  const operands: Word[] = [];

  for (let at = 0; at < words.length; at++) {
    const { text } = words[at];

    if (text === "--") {
      operands.push(...words.slice(at + 1));
      break;
    }
    if (text.startsWith("--")) {
      const name = longName(text, syntax);
      flags.add(name);
      if (syntax.longValues.includes(name) && !text.includes("=")) at++;
    } else if (/^-./.test(text)) {
      if (shortFlags(text, syntax, flags)) at++;
    } else operands.push(words[at]);
  }

  return { flags, operands };
}

/** Git accepts any unique prefix of a long option. */
function longName(text: string, { long, longValues }: Syntax): string {
  const [name] = text.split("=", 1);

  return [...long, ...longValues].find(option => option.startsWith(name)) ?? name;
}

/** Splits `-anm`. True when the last option takes the next word. */
function shortFlags(text: string, { values, attached }: Syntax, flags: Set<string>): boolean {
  for (let at = 1; at < text.length; at++) {
    const letter = text[at];
    flags.add(`-${letter}`);

    if (values.includes(letter)) return at === text.length - 1;
    if (attached.includes(letter)) return false;
  }

  return false;
}
