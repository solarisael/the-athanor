import { homedir } from "node:os";

export type Word = {
  text: string;
  /** Only a shell knows the final text. */
  dynamic: boolean;
  /** An unquoted expansion can become several words. */
  splits: boolean;
};

export type Command = {
  /** What stands before the command: `;`, `&&`, `||`, `|` or `&`. */
  op: string;
  words: Word[];
  /** A here-document or here-string. */
  input?: string;
  output?: boolean;
  /** A subshell or substitution. Its directory changes end with it. */
  group?: Command[];
};

type HereDocument = { command: Command; tag: string; tabs: boolean };

/** Splits a script into the commands it can run. Does not expand anything except HOME. */
export function parseShell(source: string, home = homedir()): { commands: Command[]; broken: boolean } {
  const reader = new Reader(source, home);
  const commands = reader.list();

  return { commands, broken: reader.broken };
}

class Reader {
  /** A quote or group has no end, so the commands may be wrong. */
  broken = false;
  #at = 0;
  #documents: HereDocument[] = [];

  constructor(private readonly source: string, private readonly home: string) {}

  /** Consumes the pattern here, or nothing. Patterns must be sticky. */
  #take(pattern: RegExp): string | undefined {
    pattern.lastIndex = this.#at;
    const found = pattern.exec(this.source)?.[0];
    this.#at += found?.length ?? 0;

    return found;
  }

  list(nested = false): Command[] {
    const commands: Command[] = [];
    let command: Command = { op: ";", words: [] };

    const finish = (op: string) => {
      const empty = !command.words.length && !command.group && command.input === undefined;

      if (!empty) commands.push(command);
      // A line break after `&&` or `|` does not end the list.
      if (!empty || op !== "\n") command = { op: op === "\n" ? ";" : op, words: [] };
    };

    while (this.#at < this.source.length) {
      // In arithmetic, `<<` shifts bits. It must not start a here-document that hides later lines.
      if (this.#take(/(?:[ \t\r]|\\\r?\n)+|#[^\n]*|\(\((?:[^()]|\([^()]*\))*\)\)/y)) continue;
      if (this.#take(/\)/y)) {
        finish(";");
        if (nested) return commands;
        continue;
      }
      if (this.#take(/\(/y)) {
        finish(command.op);
        command.group = this.list(true);
        continue;
      }
      if (this.#redirect(command, commands)) continue;

      const op = this.#take(/&&|\|\||\|&?|;+&?|&|\n/y);

      if (op === "\n") this.#readDocuments();
      if (op) finish(op === "|&" ? "|" : op);
      else command.words.push(this.#word(commands));
    }

    finish(";");
    this.broken ||= nested;

    return commands;
  }

  #redirect(command: Command, commands: Command[]): boolean {
    const operator = this.#take(/(?:\d+|&)?(?:<<<|<<-?|<>|>>|>\||[<>]&|[<>](?!\())/y);

    if (!operator) return false;

    this.#take(/[ \t]+/y);
    const { text } = this.#word(commands);

    if (operator.includes(">") && !operator.endsWith(">&") && text !== "/dev/null") command.output = true;
    if (operator.endsWith("<<<")) command.input = text;
    else if (operator.includes("<<")) this.#documents.push({ command, tag: text, tabs: operator.endsWith("-") });

    return true;
  }

  #readDocuments() {
    for (const { command, tag, tabs } of this.#documents) {
      const lines: string[] = [];
      let ended = false;

      while (this.#at < this.source.length) {
        const line = this.#take(/[^\n]*\n?/y) ?? "";
        const text = (tabs ? line.replace(/^\t+/, "") : line).replace(/\r?\n$/, "");

        ended = text === tag;
        if (ended) break;
        lines.push(text);
      }
      command.input = lines.join("\n");
      this.broken ||= !ended;
    }
    this.#documents = [];
  }

  /** Substitutions inside the word run first, so they join the list before the word's own command. */
  #word(commands: Command[]): Word {
    const word: Word = { text: "", dynamic: false, splits: false };

    while (this.#at < this.source.length) {
      const plain = this.#take(/[^ \t\r\n;&|()<>'"\\`$]+/y);

      if (plain) word.text += plain;
      else if (!this.#quoted(word, commands) && !this.#expansion(word, commands, false)) break;
    }
    // An empty redirect target must still move on.
    return word;
  }

  #quoted(word: Word, commands: Command[]): boolean {
    const single = this.#take(/\$?'/y);

    if (single) {
      const body = this.#take(single === "'" ? /[^']*'/y : /(?:[^'\\]|\\[^])*'/y);

      this.broken ||= !body;
      word.text += body?.slice(0, -1) ?? this.#rest();
      return true;
    }

    const escaped = this.#take(/\\[^]?/y);

    if (escaped) {
      word.text += escaped === "\\\n" ? "" : escaped.slice(1);
      return true;
    }

    if (!this.#take(/\$?"/y)) return false;

    this.#double(word, commands);
    return true;
  }

  #double(word: Word, commands: Command[]) {
    while (this.#at < this.source.length) {
      if (this.#take(/"/y)) return;

      const text = this.#take(/[^"\\`$]+/y);
      const escaped = text ? undefined : this.#take(/\\[^]?/y);

      if (text) word.text += text;
      else if (escaped) word.text += escaped.replace(/^\\(?:\n|(?=["\\`$]))/, "");
      else this.#expansion(word, commands, true);
    }
    this.broken = true;
  }

  #expansion(word: Word, commands: Command[], quoted: boolean): boolean {
    if (this.#take(/\$(?:HOME\b|\{HOME\})/y)) {
      word.text += this.home;
      return true;
    }

    const from = this.#at;

    if (this.#take(/\$\(\((?:[^()]|\([^()]*\))*\)\)/y)) {
      // A substitution inside arithmetic is not read. It cannot hide a call that starts a line.
    } else if (this.#take(/\$\(|[<>]\(/y)) {
      commands.push({ op: ";", words: [], group: this.list(true) });
    } else if (this.source[from] === "`") {
      this.#backticks(commands);
    } else if (!this.#take(/\$(?:\{[^}]*\}|\w+|[?@*#!$-])/y)) {
      const dollar = this.#take(/\$/y);

      word.text += dollar ?? "";
      return dollar !== undefined;
    }

    word.text += this.source.slice(from, this.#at);
    word.dynamic = true;
    word.splits ||= !quoted;
    return true;
  }

  #backticks(commands: Command[]) {
    const body = this.#take(/`(?:[^`\\]|\\[^])*`/y);

    if (!body) {
      this.broken = true;
      this.#rest();
      return;
    }

    const inner = new Reader(body.slice(1, -1).replace(/\\([`\\$])/g, "$1"), this.home);

    commands.push({ op: ";", words: [], group: inner.list() });
    this.broken ||= inner.broken;
  }

  #rest(): string {
    const text = this.source.slice(this.#at);
    this.#at = this.source.length;

    return text;
  }
}
