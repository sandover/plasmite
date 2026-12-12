// Identify the binding under test even when it comes from another checkout.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

function sha256(file) {
  return crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
}

function bindingHashes(root, ...files) {
  const dir = `native/${process.platform}-${process.arch}`;
  const library = { darwin: 'libplasmite.2.dylib', win32: 'plasmite2.dll', linux: 'libplasmite.so.2' };
  const inputs = ['index.js', ...files, `${dir}/index.node`, `${dir}/${library[process.platform]}`];
  return Object.fromEntries(inputs.map(file => [file, sha256(path.join(root, file))]));
}

module.exports = { bindingHashes, sha256 };
