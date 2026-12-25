#!/usr/bin/env bun
// Decision-point budget checker for coding lesson #460.
// Single-pass Rust lexer: handles line comments, nested block comments, regular & raw strings,
// char/byte literals, and balanced-brace #[cfg(test)] / #[cfg(all(test, ...))] item stripping.
//
// Ceilings enforced across every production Rust function, module, and crate:
//   function  preferred <= 10 branch points, hard 15
//   module    <= 60 decision points
//   crate     warn 50, review 60, refuse above 70

import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";

const FUNCTION_PREFERRED = 10;
const FUNCTION_HARD = 15;
const MODULE_CEILING = 60;
const CRATE_WARN = 50;
const CRATE_REVIEW = 60;
const CRATE_REFUSE = 70;

function defaultTargets() {
  if (!existsSync("crates")) return [];
  return readdirSync("crates")
    .map((name) => path.join("crates", name))
    .filter((p) => statSync(p).isDirectory() && existsSync(path.join(p, "Cargo.toml")))
    .sort();
}

function rustFiles(target) {
  if (!statSync(target).isDirectory()) return target.endsWith(".rs") ? [target] : [];
  return readdirSync(target)
    .filter((entry) => entry !== "tests")
    .flatMap((entry) => rustFiles(path.join(target, entry)))
    .sort();
}

/** Single-pass Rust lexer replacing comments with spaces and string/char bodies with "". */
function stripCommentsAndStrings(src) {
  let out = "";
  let i = 0;
  const n = src.length;
  while (i < n) {
    const ch = src[i];
    const next = src[i + 1];
    // Line comment
    if (ch === "/" && next === "/") {
      while (i < n && src[i] !== "\n") i += 1;
      continue;
    }
    // Nested block comment
    if (ch === "/" && next === "*") {
      let depth = 1;
      i += 2;
      while (i < n && depth > 0) {
        if (src[i] === "/" && src[i + 1] === "*") { depth += 1; i += 2; }
        else if (src[i] === "*" && src[i + 1] === "/") { depth -= 1; i += 2; }
        else { if (src[i] === "\n") out += "\n"; i += 1; }
      }
      out += " ";
      continue;
    }
    // Raw string r#"..."# or br#"..."#
    if ((ch === "r" || (ch === "b" && next === "r")) && (src[i + (ch === "b" ? 2 : 1)] === "#" || src[i + (ch === "b" ? 2 : 1)] === "\"")) {
      const start = i + (ch === "b" ? 2 : 1);
      let hashes = 0;
      let j = start;
      while (j < n && src[j] === "#") { hashes += 1; j += 1; }
      if (src[j] === "\"") {
        j += 1;
        const close = "\"" + "#".repeat(hashes);
        const end = src.indexOf(close, j);
        if (end !== -1) {
          out += "\"\"";
          i = end + close.length;
          continue;
        }
      }
    }
    // Regular or byte string
    if (ch === "\"" || (ch === "b" && next === "\"")) {
      i += ch === "b" ? 2 : 1;
      while (i < n) {
        if (src[i] === "\\") { i += 2; continue; }
        if (src[i] === "\"") { i += 1; break; }
        if (src[i] === "\n") out += "\n";
        i += 1;
      }
      out += "\"\"";
      continue;
    }
    // Char or byte literal (not lifetime like 'a or 'static)
    if (ch === "'" || (ch === "b" && next === "'")) {
      const q = ch === "b" ? i + 1 : i;
      if (src[q + 1] === "\\") {
        let j = q + 3;
        while (j < n && src[j] !== "'" && src[j] !== "\n") j += 1;
        if (src[j] === "'") { out += "''"; i = j + 1; continue; }
      } else if (q + 2 < n && src[q + 2] === "'") {
        out += "''";
        i = q + 3;
        continue;
      }
    }
    out += ch;
    i += 1;
  }
  return out;
}

/** Remove only the exact item annotated with #[cfg(test)] or #[cfg(all(test, ...))]. */
function stripCfgTestItems(code) {
  const re = /#\[cfg\((?:all\([^)]*\btest\b[^)]*\)|test)\)\]/g;
  let out = "";
  let pos = 0;
  let m;
  while ((m = re.exec(code)) !== null) {
    if (m.index < pos) continue;
    out += code.slice(pos, m.index);
    let i = m.index + m[0].length;
    // Skip additional attributes #[...]
    while (i < code.length) {
      while (i < code.length && /\s/.test(code[i])) i += 1;
      if (code[i] === "#" && code[i + 1] === "[") {
        let b = 0;
        while (i < code.length) {
          if (code[i] === "[") b += 1;
          else if (code[i] === "]") { b -= 1; if (b === 0) { i += 1; break; } }
          i += 1;
        }
      } else break;
    }
    // Advance to item terminator (either `;` or matching `{ ... }`), ignoring `;` inside `[T; N]` / `(...)`
    let p = 0, br = 0;
    while (i < code.length) {
      if (code[i] === "(") p += 1;
      else if (code[i] === ")") p = Math.max(0, p - 1);
      else if (code[i] === "[") br += 1;
      else if (code[i] === "]") br = Math.max(0, br - 1);
      else if (p === 0 && br === 0 && (code[i] === ";" || code[i] === "{")) break;
      i += 1;
    }
    if (code[i] === ";") {
      i += 1;
    } else if (code[i] === "{") {
      let depth = 0;
      while (i < code.length) {
        if (code[i] === "{") depth += 1;
        else if (code[i] === "}") { depth -= 1; if (depth === 0) { i += 1; break; } }
        i += 1;
      }
    }
    pos = i;
    re.lastIndex = pos;
  }
  out += code.slice(pos);
  return out;
}

export function productionSource(source) {
  return stripCfgTestItems(stripCommentsAndStrings(source));
}

export function branchPoints(code) {
  const withoutImplFor = code.replace(/\bimpl(?:\s*<[^>]*>)?\s+[^{;]*?\bfor\b/gs, "impl");
  const arms = (code.match(/=>/g) || []).length - (code.match(/\bmatch\b/g) || []).length;
  // Exclude `let x = if ... else ...` from letElse so conditionals aren't double-counted
  const letElse = (code.match(/\blet\s+[^;=]+=\s*(?!if\b)[^;{}]+\belse\s*\{/g) || []).length;
  return {
    conditional: (code.match(/(^|[^\w.])if\b/gm) || []).length,
    letElse,
    loop: (withoutImplFor.match(/(^|[^\w.])(while|for|loop)\b/gm) || []).length,
    logical: (code.match(/&&|\|\|/g) || []).length,
    matchesMacro: (code.match(/\bmatches!/g) || []).length,
    matchArms: Math.max(arms, 0),
  };
}

function total(counts) {
  return Object.values(counts).reduce((sum, value) => sum + value, 0);
}

function detail(counts) {
  return Object.entries(counts)
    .filter(([, value]) => value)
    .map(([kind, value]) => `${kind}:${value}`)
    .join(" ");
}

function functionBranches(code) {
  const found = [];
  const pattern = /(?:^|\s)fn\s+([A-Za-z_][A-Za-z0-9_]*)/g;
  let match;
  while ((match = pattern.exec(code)) !== null) {
    // Scan past parameter list `(...)` and return type/where clause, ignoring `;` inside `[T; N]`
    let i = match.index + match[0].length;
    let paren = 0;
    let bracket = 0;
    let open = -1;
    while (i < code.length) {
      const c = code[i];
      if (c === "(") paren += 1;
      else if (c === ")") paren = Math.max(0, paren - 1);
      else if (c === "[") bracket += 1;
      else if (c === "]") bracket = Math.max(0, bracket - 1);
      else if (c === ";" && paren === 0 && bracket === 0) break;
      else if (c === "{" && paren === 0 && bracket === 0) { open = i; break; }
      i += 1;
    }
    if (open === -1) continue;
    let depth = 0;
    let end = open;
    for (; end < code.length; end += 1) {
      if (code[end] === "{") depth += 1;
      if (code[end] === "}") {
        depth -= 1;
        if (depth === 0) break;
      }
    }
    found.push({ name: match[1], points: total(branchPoints(code.slice(open, end + 1))) });
  }
  return found;
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const showFunctions = args.includes("--functions");
  const targets = args.filter((arg) => !arg.startsWith("--"));
  const resolved = targets.length ? targets : defaultTargets();
  const failures = [];

  for (const target of resolved) {
    let subtotal = 0;
    console.log(`\n${target}`);
    for (const file of rustFiles(target)) {
      const code = productionSource(readFileSync(file, "utf8"));
      const counts = branchPoints(code);
      const points = total(counts);
      subtotal += points;
      const label = path.relative(target, file) || path.basename(file);
      console.log(`  ${String(points).padStart(4)}  ${label}${detail(counts) ? `   ${detail(counts)}` : ""}`);
      if (points > MODULE_CEILING) {
        failures.push(`module ${file} is ${points} decision points, ceiling ${MODULE_CEILING}`);
      }
      for (const fn of functionBranches(code)) {
        if (showFunctions && fn.points) {
          console.log(`        ${String(fn.points).padStart(2)}  fn ${fn.name}`);
        }
        if (fn.points > FUNCTION_HARD) {
          failures.push(`fn ${fn.name} in ${file} is ${fn.points} branch points, hard ceiling ${FUNCTION_HARD}`);
        } else if (fn.points > FUNCTION_PREFERRED) {
          console.log(`        note: fn ${fn.name} is ${fn.points} branch points; over preferred ${FUNCTION_PREFERRED}`);
        }
      }
    }
    const band = subtotal > CRATE_REFUSE
      ? "REFUSE"
      : subtotal > CRATE_REVIEW
        ? "review"
        : subtotal > CRATE_WARN
          ? "warn"
          : "ok";
    console.log(`  ${String(subtotal).padStart(4)}  TOTAL  [${band}]`);
    if (subtotal > CRATE_REFUSE) {
      failures.push(`crate target ${target} is ${subtotal} decision points, refuse above ${CRATE_REFUSE}`);
    }
  }

  if (failures.length) {
    console.log("\nOver budget:");
    for (const failure of failures) console.log(`  - ${failure}`);
    process.exit(1);
  }
  console.log("\nEvery target is inside its budget.");
}
