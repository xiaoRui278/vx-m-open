// 校验 package.json / tauri.conf.json / Cargo.toml / Cargo.lock 版本一致；
// CI 中若由 tag 触发，还要求四处版本与 tag 完全一致。
import { readFileSync } from "node:fs";

const refName = process.env.GITHUB_REF_NAME ?? "";
const tag = /^v\d+\.\d+\.\d+$/.test(refName) ? refName.slice(1) : null;

const pkg = JSON.parse(readFileSync("package.json", "utf8")).version;
const tauri = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).version;

const cargoToml = readFileSync("src-tauri/Cargo.toml", "utf8");
const cargoVersion = cargoToml.match(
  /^\[package\][^[]*?^version\s*=\s*"([^"]+)"/m,
)?.[1];

const cargoLock = readFileSync("src-tauri/Cargo.lock", "utf8");
const lockBlock = cargoLock
  .split("[[package]]")
  .find((block) => /^name\s*=\s*"vx-m-open"$/m.test(block));
const lockVersion = lockBlock?.match(/^version\s*=\s*"([^"]+)"/m)?.[1];

const versions = {
  "package.json": pkg,
  "tauri.conf.json": tauri,
  "Cargo.toml": cargoVersion,
  "Cargo.lock": lockVersion,
};

const missing = Object.entries(versions)
  .filter(([, value]) => !value)
  .map(([file]) => file);
if (missing.length > 0) {
  console.error(`无法读取版本号：${missing.join(", ")}`);
  process.exit(1);
}

const expected = tag ?? pkg;
let failed = false;
for (const [file, value] of Object.entries(versions)) {
  if (value !== expected) {
    console.error(`版本不一致：${file} = ${value}，期望 ${expected}`);
    failed = true;
  }
}
if (failed) {
  process.exit(1);
}
console.log(`版本一致：v${expected}${tag ? "（tag 校验）" : ""}`);
