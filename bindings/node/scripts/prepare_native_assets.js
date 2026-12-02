/*
Purpose: Stage native SDK assets under native/{platform}/ before npm packing.
Key Exports: Script entrypoint only.
Role: Copy addon + shared library + CLI into platform-specific package subdir.
Invariants: Accepts --sdk-dir (SDK layout), then uses repo-local target/debug.
Invariants: Fails when platform mapping or required artifacts are unavailable.
Notes: Intended for prepack usage and local packaging workflows.
*/

const fs = require("node:fs");
const path = require("node:path");

const packageRoot = path.resolve(__dirname, "..");
const repoRoot = path.resolve(packageRoot, "..", "..");
const [option, directory, ...extra] = process.argv.slice(2);
if (option !== undefined && (option !== "--sdk-dir" || !directory || extra.length)) {
  throw new Error("usage: npm run prepare-native -- [--sdk-dir DIR]");
}
const sdkRoot = directory ? path.resolve(directory) : path.join(repoRoot, "target", "debug");
const platformByOsArch = {
  "linux-x64": "linux-x64",
  "linux-arm64": "linux-arm64",
  "darwin-x64": "darwin-x64",
  "darwin-arm64": "darwin-arm64",
  "win32-x64": "win32-x64",
  "win32-arm64": "win32-arm64",
};
const runtimeKey = `${process.platform}-${process.arch}`;
const platformDir = platformByOsArch[runtimeKey];

if (!platformDir) {
  throw new Error(`Unsupported platform for native packaging: ${runtimeKey}`);
}

const libNameByPlatform = {
  linux: "libplasmite.so.2",
  darwin: "libplasmite.2.dylib",
  win32: "plasmite2.dll",
};
const libName = libNameByPlatform[process.platform];
const cliName = process.platform === "win32" ? "plasmite.exe" : "plasmite";
const libCandidates = [
  path.join(sdkRoot, "lib", libName),
  path.join(sdkRoot, libName),
];
const cliCandidates = [
  path.join(sdkRoot, "bin", cliName),
  path.join(sdkRoot, cliName),
];
const addonCandidates = [path.join(packageRoot, "index.node")];

function firstExisting(candidates) {
  return candidates.find((candidate) => fs.existsSync(candidate));
}

const libSource = firstExisting(libCandidates);
if (!libSource) {
  throw new Error(`libplasmite not found in SDK root: ${sdkRoot}`);
}
const cliSource = firstExisting(cliCandidates);
if (!cliSource) {
  throw new Error(`plasmite CLI not found in SDK root: ${sdkRoot}`);
}
const addonSource = firstExisting(addonCandidates);
if (!addonSource) {
  throw new Error(`index.node not found in package root: ${packageRoot}`);
}

const destination = path.join(packageRoot, "native", platformDir);
if (fs.existsSync(destination)) {
  fs.rmSync(destination, { recursive: true, force: true });
}
fs.mkdirSync(destination, { recursive: true });

fs.copyFileSync(addonSource, path.join(destination, "index.node"));
fs.copyFileSync(libSource, path.join(destination, libName));
const cliDest = path.join(destination, cliName);
fs.copyFileSync(cliSource, cliDest);
fs.chmodSync(cliDest, 0o755);
