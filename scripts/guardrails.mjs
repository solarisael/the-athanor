#!/usr/bin/env bun
// Mechanical architectural guardrails for the clean-core refactor.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { productionSource } from "./decision-points.mjs";

const PURE_CRATES = ["crates/hearth-ids", "crates/hearth"];
const FORBIDDEN_CORE_DEPS = ["sqlx", "tokio", "reqwest", "axum", "async-nats", "serde_json"];
const FORBIDDEN_CORE_TOKENS = [
  /\bstd::(?:fs|env|net|process|io)\b/,
  /\bstd::\{[^}]*\b(?:fs|env|net|process|io)\b/,
  /\b(?:SystemTime|Instant|Utc|Local)::now\b/,
  /\bserde_json::Value\b/,
];

function walkRs(dir) {
  if (!existsSync(dir)) return [];
  const out = [];
  for (const entry of readdirSync(dir)) {
    if (entry === "tests") continue;
    const full = path.join(dir, entry);
    if (statSync(full).isDirectory()) out.push(...walkRs(full));
    else if (full.endsWith(".rs")) out.push(full);
  }
  return out.sort();
}

function nonDevDepsFromCargoToml(toml) {
  const deps = new Set();
  let section = "";
  for (const rawLine of toml.split("\n")) {
    const line = rawLine.replace(/#.*$/, "").trim();
    if (!line) continue;
    const secMatch = line.match(/^\[([^\]]+)\]$/);
    if (secMatch) {
      section = secMatch[1].trim();
      const subDep = section.match(/^(?:target\.[^.]+\.)?(?:dependencies|build-dependencies)\.([A-Za-z0-9_-]+)$/);
      if (subDep) deps.add(subDep[1]);
      continue;
    }
    const isProdDepSec =
      section === "dependencies" ||
      section === "build-dependencies" ||
      /^target\..+\.(?:dependencies|build-dependencies)$/.test(section);
    if (isProdDepSec) {
      const keyMatch = line.match(/^([A-Za-z0-9_-]+)(?:\.[A-Za-z0-9_-]+)?\s*=/);
      if (keyMatch) deps.add(keyMatch[1]);
      const pkgMatch = line.match(/\bpackage\s*=\s*"([A-Za-z0-9_-]+)"/);
      if (pkgMatch) deps.add(pkgMatch[1]);
    }
  }
  return deps;
}

const violations = [];

for (const crateDir of PURE_CRATES) {
  const tomlPath = path.join(crateDir, "Cargo.toml");
  if (!existsSync(tomlPath)) continue;
  const deps = nonDevDepsFromCargoToml(readFileSync(tomlPath, "utf8"));
  for (const dep of FORBIDDEN_CORE_DEPS) {
    if (deps.has(dep)) violations.push(`${tomlPath}: forbidden core dependency "${dep}"`);
  }
  for (const file of walkRs(path.join(crateDir, "src"))) {
    const prod = productionSource(readFileSync(file, "utf8"));
    for (const pat of FORBIDDEN_CORE_TOKENS) {
      if (pat.test(prod)) violations.push(`${file}: forbidden core token ${pat}`);
    }
  }
}

for (const file of walkRs("crates/protocol/src")) {
  const prod = productionSource(readFileSync(file, "utf8"));
  if (/\b(?:serde_json::)?Value\b/.test(prod)) {
    violations.push(`${file}: untyped JSON Value bag forbidden in protocol`);
  }
}

for (const file of walkRs("crates")) {
  const prod = productionSource(readFileSync(file, "utf8"));
  if (/\.\s*(?:unwrap|unwrap_unchecked)\s*\(/.test(prod) || /\.\s*expect\s*\(/.test(prod) || /\bpanic!\s*\(/.test(prod)) {
    violations.push(`${file}: unwrap/expect/panic forbidden in production code`);
  }
  if (/allow\(clippy::too_many_arguments\)/.test(prod)) {
    violations.push(`${file}: #[allow(clippy::too_many_arguments)] forbidden`);
  }
}

const dp = spawnSync("bun", ["scripts/decision-points.mjs"], { stdio: "inherit" });
if (dp.status !== 0) violations.push("scripts/decision-points.mjs exceeded complexity budget");

if (violations.length) {
  console.error("\nGUARDRAIL VIOLATIONS:");
  for (const v of violations) console.error(`  - ${v}`);
  process.exit(1);
}
console.log("\nALL GUARDRAILS GREEN.");
