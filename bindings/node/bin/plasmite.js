#!/usr/bin/env node
/*
Purpose: Provide an npm bin entrypoint that runs the packaged platform CLI binary.
Key Exports: CLI entrypoint only.
Role: Ensure `npx plasmite` works from npm-installed package artifacts.
Invariants: Resolves CLI from native/{platform}/ for supported platforms.
Invariants: Forwards argv verbatim and propagates child exit status.
Notes: Prints a concise error when no CLI binary is available.
*/

const unsupportedNode = require("../node-version");
if (unsupportedNode) {
  console.error(unsupportedNode);
  process.exit(1);
}

const { spawn } = require("node:child_process");
const fs = require("node:fs");
const { constants } = require("node:os");
const path = require("node:path");

const platformDir = `${process.platform}-${process.arch}`;
const cliName = process.platform === "win32" ? "plasmite.exe" : "plasmite";
const target = path.join(__dirname, "..", "native", platformDir, cliName);

if (!fs.existsSync(target)) {
  console.error(
    `plasmite: native CLI is unavailable for ${process.platform}-${process.arch}. ` +
      "This package supports remote-only mode without native binaries on unsupported platforms.",
  );
  process.exit(3);
}

const child = spawn(target, process.argv.slice(2), { stdio: "inherit" });
const signals = process.platform === "win32" ? ["SIGINT", "SIGBREAK"] : ["SIGINT", "SIGTERM"];
for (const signal of signals) {
  process.on(signal, () => {
    // Windows delivers console events to the child itself. child.kill() would
    // terminate it forcibly instead of letting it handle the event.
    if (process.platform !== "win32") child.kill(signal);
  });
}

if (process.platform === "linux" && process.env.npm_lifecycle_event === "npx") {
  // npm forwards SIGTERM to its shell. If the shell exits without relaying
  // the signal, Linux reparents this launcher while the native CLI keeps running.
  const shell = process.ppid;
  const checkParent = setInterval(() => {
    if (process.ppid !== shell) {
      clearInterval(checkParent);
      child.kill("SIGTERM");
    }
  }, 100);
  checkParent.unref();
}

child.on("error", error => {
  console.error(`plasmite: could not start ${target}: ${error.message}`);
  process.exitCode = error.code === "ENOENT" ? 3 :
    error.code === "EACCES" || error.code === "EPERM" ? 6 : 8;
});
child.on("exit", (status, signal) => {
  process.exitCode = status ?? (signal ? 128 + constants.signals[signal] : 1);
});
