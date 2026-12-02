// Exercise the build dependencies that an offline Metro export does not reach.
// The fixtures are synthetic and stay on the disposable CI runner.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const forge = require('node-forge');
const spawn = require('cross-spawn');
const expoSpawn = require('@expo/spawn-async').default;

async function main() {
  const keys = forge.pki.rsa.generateKeyPair(2048);
  const privateKey = forge.pki.privateKeyFromPem(forge.pki.privateKeyToPem(keys.privateKey));
  const cert = forge.pki.createCertificate();
  cert.publicKey = keys.publicKey;
  cert.serialNumber = '01';
  cert.validity.notBefore = new Date(Date.now() - 60000);
  cert.validity.notAfter = new Date(Date.now() + 86400000);
  cert.setSubject([{ name: 'commonName', value: 'example.org' }]);
  cert.setIssuer(cert.subject.attributes);
  cert.sign(privateKey, forge.md.sha256.create());
  const parsed = forge.pki.certificateFromPem(forge.pki.certificateToPem(cert));
  assert.ok(parsed.verify(parsed), 'a generated signing certificate must verify');

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'moli mobile ci '));
  try {
    const script = path.join(dir, 'arguments.cjs');
    fs.writeFileSync(script, 'process.stdout.write(JSON.stringify(process.argv.slice(2)))');
    const args = ['two words', 'plain'];
    let command = process.execPath;
    let commandArgs = [script, ...args];
    if (process.platform === 'win32') {
      // Gradle and npm use batch entrypoints on Windows, often in paths with spaces.
      command = path.join(dir, 'build tool.cmd');
      fs.writeFileSync(command, `@echo off\r\n"${process.execPath}" "${script}" %*\r\n`);
      commandArgs = args;
    }
    const sync = spawn.sync(command, commandArgs, { encoding: 'utf8' });
    assert.equal(sync.status, 0, sync.error?.message || sync.stderr);
    assert.deepEqual(JSON.parse(sync.stdout), args);
    const asyncResult = await expoSpawn(command, commandArgs);
    assert.deepEqual(JSON.parse(asyncResult.stdout), args);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  console.log('Mobile tooling smoke checks passed');
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
