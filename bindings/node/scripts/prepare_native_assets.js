// Stage the same three runtime files from either a Cargo build or an SDK.
const fs = require("node:fs");
const path = require("node:path");
const { parseArgs } = require("node:util");

const root = path.resolve(__dirname, "..");
const { values } = parseArgs({
  options: {
    "sdk-dir": { type: "string", default: path.resolve(root, "../../target/debug") },
    platform: { type: "string", default: `${process.platform}-${process.arch}` },
    addon: { type: "string", default: path.join(root, "index.node") },
  },
});
const platform = values.platform;
if (!require("../package.json").files.includes(`native/${platform}/**`)) {
  throw new Error(`Unsupported platform for native packaging: ${platform}`);
}

const os = platform.split("-")[0];
const [library, cargoLibrary] = {
  linux: ["libplasmite.so.2", "libplasmite.so"],
  darwin: ["libplasmite.2.dylib", "libplasmite.dylib"],
  win32: ["plasmite2.dll", "plasmite.dll"],
}[os];
const cli = os === "win32" ? "plasmite.exe" : "plasmite";
const sdk = path.resolve(values["sdk-dir"]);

function findArtifact(directory, ...names) {
  for (const name of names) {
    for (const base of [path.join(sdk, directory), sdk]) {
      const file = path.join(base, name);
      if (fs.statSync(file, { throwIfNoEntry: false })?.isFile()) return file;
    }
  }
  throw new Error(`${names[0]} not found under ${sdk}`);
}

const sources = {
  "index.node": values.addon,
  [library]: findArtifact("lib", library, cargoLibrary),
  [cli]: findArtifact("bin", cli),
};
if (!fs.statSync(values.addon).isFile()) throw new Error(`Invalid add-on: ${values.addon}`);

const destination = path.join(root, "native", platform);
fs.rmSync(destination, { recursive: true, force: true });
fs.mkdirSync(destination, { recursive: true });
for (const [name, source] of Object.entries(sources)) {
  fs.copyFileSync(source, path.join(destination, name));
}
fs.chmodSync(path.join(destination, cli), 0o755);
