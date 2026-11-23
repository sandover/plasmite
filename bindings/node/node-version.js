"use strict";

const version = process.versions.node;
const major = Number(version.split(".")[0]);

module.exports = major < 24
  ? `Plasmite needs Node.js 24 or newer; this is ${version}`
  : undefined;
