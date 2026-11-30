const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

test('packed remote-only package uses portable checked views without native artifacts', t => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-portable-package-'));
  t.after(() => fs.rmSync(directory, { recursive: true, force: true }));
  const source = path.resolve(__dirname, '..');
  const root = path.join(directory, 'package'); fs.mkdirSync(root);
  for (const name of ['index.js', 'node-version.js', 'follow.js', 'remote.js', 'views.js', 'input.js', 'message.js', 'mappings.js', 'errors.js', 'types.d.ts', 'advanced.js', 'advanced.d.ts',
    'portable.js', 'portable', 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'bin']) {
    fs.cpSync(path.join(source, name), path.join(root, name), { recursive: true });
  }
  fs.copyFileSync(path.join(source, 'package.json'), path.join(root, 'package.json'));
  const npmEnv = { ...process.env, npm_config_cache: path.join(directory, 'npm-cache') };
  const npm = process.platform === 'win32'
    ? [process.execPath, path.join(path.dirname(process.execPath), 'node_modules', 'npm', 'bin', 'npm-cli.js')]
    : ['npm'];
  const runNpm = (args, options) => execFileSync(npm[0], [...npm.slice(1), ...args], options);
  const packed = JSON.parse(runNpm(['pack', '--ignore-scripts', '--json'], { cwd: root, encoding: 'utf8', env: npmEnv }))[0];
  assert.ok(packed.files.some(file => file.path === 'portable/plasmite_core.wasm.br'));
  assert.ok(packed.files.some(file => file.path === 'portable/COPYRIGHT.musl'));
  assert.equal(packed.files.some(file => file.path.endsWith('.node')), false);
  const consumer = path.join(directory, 'consumer'); fs.mkdirSync(consumer);
  runNpm(['install', '--ignore-scripts', '--no-audit', '--no-fund', '--prefix', consumer,
    path.join(root, packed.filename)], { stdio: 'pipe', env: npmEnv });
  const output = execFileSync(process.execPath, ['-e', `
    const assert=require('node:assert/strict');
    const p = require('plasmite');
    const path = require('node:path');
    const portable = require(path.join(path.dirname(require.resolve('plasmite')), 'portable'));
    const advanced = require('plasmite/advanced');
    assert.equal(portable.diagnostics().initialized,false);
    new advanced.RemoteClient('http://127.0.0.1:1');
    assert.equal(p.RemoteClient, undefined);
    (async()=>{
      const fetch = global.fetch;
      const methods = [];
      global.fetch = async (url, options) => {
        assert.equal(String(url), 'http://127.0.0.1:1/pools/events');
        methods.push(options.method);
        assert.equal(options.body, undefined);
        return new Response(null, {status: 204});
      };
      try {
        await using pool = await p.openPool('http://127.0.0.1:1/events');
        await using created = await p.openPool('http://127.0.0.1:1/events', { create: true });
        assert.equal(typeof pool.feed, 'function');
        assert.equal(typeof created.feed, 'function');
        assert.deepEqual(methods, ['GET', 'PUT']);
      } finally { global.fetch = fetch; }
      const bytes=await portable.encodeMessage({maximum:9223372036854775807n,bytes:Buffer.from([0,255])},['tag']);
      const view=await portable.decodeMessage(bytes,3n,123456789n);
      assert.equal(view.data.maximum,9223372036854775807n);
      assert.deepEqual([...view.data.bytes],[0,255]);
      assert.equal(advanced.toNative(view.data).maximum,9223372036854775807n);
      assert.equal(advanced.toJson(view.data.bytes),'"AP8="');
      assert.equal(Object.keys(require.cache).some(name=>name.endsWith('.node')),false);
      console.log('packed-portable-only-ok');
    })().catch(error=>{console.error(error);process.exitCode=1});
  `], { cwd: consumer, encoding: 'utf8', env: { ...process.env, NODE_PATH: '' } });
  assert.match(output, /packed-portable-only-ok/);
});
