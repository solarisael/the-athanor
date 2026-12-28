import { homedir } from "node:os";
import { unreadable } from "./git-options.ts";
import { absolutePath } from "./project.ts";
import type { Word } from "./shell.ts";

/** Where a command runs. */
export type Place = {
  host?: string;
  /** Unknown after a directory change that only a shell can follow. */
  directory?: string;
  /** Why the gate cannot check a commit or push from here. */
  problem?: string;
};

const unreachable = "Athanor blocked this call: the proof gate cannot check this remote commit or push. " +
  "Write it as `ssh <host> 'cd <absolute path> && git commit …'` with a literal host name from your SSH config and no connection options.";

// The preflight runs before any approval, so it must not accept options that start programs or change the target.
const hostName = /^(?:[\w.-]+@)?\w[\w.-]*$/;
const harmlessFlag = /^-[46aAknqtTvxX]+$/;
const harmlessSetting = /^(?:BatchMode|ConnectTimeout|LogLevel|ServerAlive\w+)=/i;

/** Splits `ssh host command…` into the place and the script that runs there. */
export function sshCommand(args: Word[], from: Place): { place: Place; script: string } {
  let at = 0;

  for (; at < args.length; at++) {
    const setting = args[at].text === "-o" && harmlessSetting.test(args[at + 1]?.text ?? "");

    if (setting) at++;
    else if (!harmlessFlag.test(args[at].text)) break;
  }

  // From a remote shell, only that machine knows how to reach the next one.
  const known = !from.host && args[at] && !args[at].dynamic && hostName.test(args[at].text);
  const place = known ? { host: args[at].text, directory: "~" } : { problem: unreachable };

  return { place, script: args.slice(known ? at + 1 : 0).map(({ text }) => text).join(" ") };
}

/** Follows `cd`, `pushd` or `popd`. */
export function moved(place: Place, [program, ...args]: Word[]): Place {
  const target = args.find(({ text }) => text === "-" || !text.startsWith("-"));

  if (!target && program.text === "cd") return { ...place, directory: place.host ? "~" : homedir() };
  if (!target || target.dynamic || target.text === "-" || program.text === "popd") return { ...place, directory: undefined };

  return into(place, target.text);
}

export function into(place: Place, path: string): Place {
  const url = /^ssh:\/\/([^/]+)(\/.*)?$/i.exec(path);

  // OMP runs a command in another host's directory after `cd ssh://…`.
  if (url) return hostName.test(url[1]) ? { host: url[1], directory: url[2] ?? "~" } : { problem: unreachable };

  const absolute = /^(?:[\\/~]|[a-z]:[\\/])/i.test(path);

  if (place.host) {
    return { ...place, directory: absolute ? path : place.directory && `${place.directory}/${path}` };
  }

  // A relative path from an unknown directory stays unknown.
  const base = place.directory ?? (absolute ? "/" : undefined);

  return { ...place, directory: base && absolutePath(path, base) };
}

/** `GIT_DIR=…` and similar point Git at another repository or index. */
export function redirected(place: Place, words: Word[]): Place {
  const redirects = words.some(({ text }) => /^GIT_(?:DIR|WORK_TREE|INDEX_FILE|COMMON_DIR|CONFIG\w*)=/.test(text));

  return redirects ? { ...place, problem: unreadable } : place;
}

/** Reads the options between `git` and its subcommand. */
export function gitOptions(args: Word[], place: Place) {
  let hooks = false;
  // An alias can turn any name into a commit.
  let alias = false;
  let at = 0;

  for (; args[at]?.text.startsWith("-"); at++) {
    const { text } = args[at];

    if (text === "-C") {
      const path = args[++at];
      place = !path || path.dynamic ? { ...place, directory: undefined } : into(place, path.text);
    } else if (text === "-c") {
      const setting = args[++at]?.text ?? "";
      hooks ||= /^core\.hookspath\b/i.test(setting);
      if (/^(?:remote\..*\.(?:push|mirror)|push\.(?:default|followtags))\b/i.test(setting)) {
        place = { ...place, problem: unreadable };
      }
      alias ||= /^alias\./i.test(setting);
    } else if (/^--(?:git-dir|work-tree|namespace|bare|config-env)\b/.test(text)) {
      place = { ...place, problem: unreadable };
      if (!text.includes("=") && text !== "--bare") at++;
    }
  }

  return { words: args.slice(at), place, hooks, alias };
}
