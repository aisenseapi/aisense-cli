// The license texts of every package the program is compiled from, on every platform a release is built for, in
// one file: vendor/THIRD-PARTY-LICENSES.txt. The program carries that file and prints it with `aisense licenses`, so a
// copy that travels alone still has the notices its parts ask for.
//
//   node licenses.mjs           writes the file
//   node licenses.mjs --check   exits 1 when the file is not what would be written now
//
// cargo runs offline, from the packages this machine already holds. CARGO names another cargo.
import {execFileSync} from "node:child_process";
import {existsSync, readFileSync, readdirSync, writeFileSync} from "node:fs";
import {dirname, join} from "node:path";
import {homedir} from "node:os";
import {fileURLToPath} from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const FILE = join(HERE, "vendor", "THIRD-PARTY-LICENSES.txt");
// The program for Linux is linked with musl, as the Rust toolchain brings it. A release build checks the version.
const MUSL = "musl 1.2.5", MUSL_FILE = join(HERE, "vendor", "musl-1.2.5-COPYRIGHT.txt");
const TARGETS = ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu",
  "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl", "x86_64-apple-darwin", "aarch64-apple-darwin"];
const LICENSE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense)([-._].*)?$/i;
const NOT_A_TEXT = /\.(rs|toml|json|py|sh|yml|html)$/i;
const NOT_COMPILED = new Set(["tests", "test", "benches", "examples", "target", "node_modules", ".git"]);

function cargo(args) {
  const own = join(homedir(), ".cargo", "bin", process.platform === "win32" ? "cargo.exe" : "cargo");
  return execFileSync(process.env.CARGO || (existsSync(own) ? own : "cargo"), args,
    {cwd: HERE, encoding: "utf8", maxBuffer: 64 << 20, stdio: ["ignore", "pipe", "inherit"]});
}

/** The license files of one package, the nested ones of code it has taken in included, in a fixed order. */
function licenseFiles(folder, at = "", depth = 0) {
  const found = [];
  for (const entry of readdirSync(join(folder, at), {withFileTypes: true}).sort((a, b) => a.name < b.name ? -1 : 1)) {
    const path = at ? `${at}/${entry.name}` : entry.name;
    if (entry.isDirectory()) {
      if (depth < 5 && !NOT_COMPILED.has(entry.name.toLowerCase())) found.push(...licenseFiles(folder, path, depth + 1));
    } else if (LICENSE_FILE.test(entry.name) && !NOT_A_TEXT.test(entry.name)) {
      found.push(path);
    }
  }
  return found;
}

const tidy = text => text.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n").replace(/[ \t\f]+$/gm, "").replace(/^\n+|\n+$/g, "");

const known = new Map(JSON.parse(cargo(["metadata", "--offline", "--locked", "--format-version", "1"])).packages
  .map(p => [`${p.name} ${p.version}`, p]));
const own = new Set([...known.values()].filter(p => p.source === null).map(p => `${p.name} ${p.version}`));
const packages = new Set();
for (const target of TARGETS) {
  for (const line of cargo(["tree", "--offline", "--locked", "--target", target, "--edges", "normal", "--prefix", "none", "--format", "{p}"]).split("\n")) {
    const hit = /^(\S+) v(\S+)/.exec(line);
    if (hit && !own.has(`${hit[1]} ${hit[2]}`)) packages.add(`${hit[1]} ${hit[2]}`);
  }
}

const texts = new Map(), rows = [], without = [];
for (const name of [...packages].sort()) {
  const folder = dirname(known.get(name).manifest_path), numbers = [];
  for (const path of licenseFiles(folder)) {
    const text = tidy(readFileSync(join(folder, path), "utf8")), key = text.replace(/\s+/g, " ");
    if (!key) continue;
    if (!texts.has(key)) texts.set(key, {number: texts.size + 1, text, from: []});
    const entry = texts.get(key);
    entry.from.push(path.includes("/") ? `${name} (${path})` : name);
    if (!numbers.includes(entry.number)) numbers.push(entry.number);
  }
  if (!numbers.length || !known.get(name).license) without.push(name);
  rows.push([name, known.get(name).license, numbers]);
}
if (without.length) {
  console.error(`licenses: no license or no license text in ${without.join(", ")}`);
  process.exit(1);
}

texts.set(MUSL, {number: texts.size + 1, text: tidy(readFileSync(MUSL_FILE, "utf8")), from: [`${MUSL}, in the program for Linux`]});

const wide = Math.max(...rows.map(r => r[0].length)), wider = Math.max(...rows.map(r => r[1].length));
const out = `Third-party licenses of aisense, the AI SENSE command line

The program is compiled from the packages below, some of them on one platform only. Each stands with the license
it states and the number of every license text it carries. A text that several packages carry stands once.

The Rust standard library is compiled in as well. It is copyright The Rust Project Developers, under MIT OR
Apache-2.0, with parts under other terms. They are listed in COPYRIGHT-library.html of the Rust release that
built the program, and that file is part of every release of aisense.

The program for Linux is linked with ${MUSL}, a C library. Its notice is the last text of this file.

Packages

${rows.map(([name, license, numbers]) => `  ${name.padEnd(wide)}  ${license.padEnd(wider)}  ${numbers.join(", ")}`).join("\n")}

${[...texts.values()].map(t => `${"=".repeat(78)}\nText ${t.number}, carried by ${[...new Set(t.from)].join(", ")}\n\n${t.text}\n`).join("\n")}`;

if (process.argv.includes("--check")) {
  const now = existsSync(FILE) ? readFileSync(FILE, "utf8").replace(/\r\n/g, "\n") : "";
  if (now !== out) {
    console.error("licenses: THIRD-PARTY-LICENSES.txt is not what the packages of Cargo.lock carry, run node licenses.mjs");
    process.exit(1);
  }
  console.log(`licenses: ${rows.length} packages, ${texts.size} texts`);
} else {
  writeFileSync(FILE, out);
  console.log(`licenses: wrote ${rows.length} packages and ${texts.size} texts, ${Buffer.byteLength(out)} bytes`);
}
