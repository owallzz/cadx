#!/usr/bin/env bun
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

const raw = process.argv[2];
if (!raw) {
  console.error("Usage: bun .agents/skills/release/scripts/bump-version.mjs <X.Y.Z|X.Y.Z-(alpha|beta|rc).N>");
  process.exit(1);
}

const version = raw.startsWith("v") ? raw.slice(1) : raw;
const match = version.match(/^(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta|rc)\.(\d+))?$/);
if (!match) {
  console.error(`Invalid release version '${raw}'. Expected X.Y.Z or X.Y.Z-(alpha|beta|rc).N`);
  process.exit(1);
}

const [, major, minor, patch, preKind, preNum] = match;
const pepMap = { alpha: "a", beta: "b", rc: "rc" };
const pep440 = preKind ? `${major}.${minor}.${patch}${pepMap[preKind]}${preNum}` : version;

const root = resolve(import.meta.dir, "..", "..", "..", "..");

function updateFile(relPath, replacer) {
  const fullPath = resolve(root, relPath);
  const before = readFileSync(fullPath, "utf8");
  const after = replacer(before);
  if (after === before) {
    console.log(`unchanged: ${relPath}`);
    return;
  }
  writeFileSync(fullPath, after, "utf8");
  console.log(`updated:   ${relPath}`);
}

updateFile("Cargo.toml", (text) => {
  let out = text.replace(
    /(\[workspace\.package\][\s\S]*?\nversion\s*=\s*")[^"]+(")/,
    `$1${version}$2`,
  );
  for (const dep of ["cadx-core", "cadx-dxf", "cadx-dwg", "cadx-plot", "cadx"]) {
    const re = new RegExp(`(${dep}\\s*=\\s*\\{\\s*path\\s*=\\s*"[^"]+",\\s*version\\s*=\\s*")[^"]+("\\s*\\})`, "g");
    out = out.replace(re, `$1${version}$2`);
  }
  return out;
});

updateFile("crates/cadx-py/Cargo.toml", (text) =>
  text.replace(/(\[package\][\s\S]*?\nversion\s*=\s*")[^"]+(")/, `$1${version}$2`),
);

updateFile("crates/cadx-py/pyproject.toml", (text) =>
  text.replace(/(\[project\][\s\S]*?\nversion\s*=\s*")[^"]+(")/, `$1${pep440}$2`),
);

updateFile("packages/cadx-ts/package.json", (text) => {
  const pkg = JSON.parse(text);
  pkg.version = version;
  return `${JSON.stringify(pkg, null, 2)}\n`;
});

console.log(`Version set cleanly -> SemVer: ${version}, PEP 440: ${pep440}, Tag: v${version}`);
