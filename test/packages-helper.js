// bin/packages.sh and bin/packages-dbus.sh contract for the session D-Bus
// operation API. A stub busctl returns the same JSON envelopes as busctl
// --json=short, so the jq parsing and pass-through paths are exercised without
// touching the live session service.
const assert = require('node:assert')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { execFileSync } = require('node:child_process')

const repo = path.join(__dirname, '..')
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'webb-packages-test-'))

const operation = {
  id: 'op-test-1',
  kind: 'install',
  target: 'hello',
  state: 'awaiting_authorization',
  createdAt: 1,
  updatedAt: 2,
  actor: 'cwebb',
  output: ''
}

const capabilities = {
  os: 'nixos',
  backend: 'nix',
  declarative: true,
  search: true,
  selectedPackages: true,
  generations: true,
  operations: ['install', 'remove', 'rebuild', 'update', 'rollback'],
  supported: true,
  transport: 'dbus',
  adminAvailable: true
}

fs.writeFileSync(path.join(root, 'capabilities.json'), JSON.stringify(capabilities))
fs.writeFileSync(path.join(root, 'operation.json'), JSON.stringify(operation))

const stub = `#!/usr/bin/env node
const fs = require('node:fs')
const path = require('node:path')
const args = process.argv.slice(2)
const root = path.dirname(__filename)
const json = (value) => process.stdout.write(JSON.stringify({ type: 's', data: [value] }) + '\\n')

if (args.includes('introspect')) {
  process.stdout.write([
    '.GetCapabilities method - s',
    '.Search method s s',
    '.GetGenerations method - s',
    '.PreviewOperation method ss s',
    '.RequestOperation method sss s',
    '.GetOperation method s s',
    '.GetActiveOperation method - s',
    '.GetRecentOperations method u s',
    '.CancelOperation method s s'
  ].join('\\n') + '\\n')
  process.exit(0)
}

const methods = [
  'GetCapabilities', 'GetActiveOperation', 'GetRecentOperations',
  'GetOperation', 'CancelOperation', 'RequestOperation', 'PreviewOperation'
]
const method = args.find((arg) => methods.includes(arg))
const operation = JSON.parse(fs.readFileSync(path.join(root, 'operation.json'), 'utf8'))

switch (method) {
  case 'GetCapabilities':
    json(fs.readFileSync(path.join(root, 'capabilities.json'), 'utf8'))
    break
  case 'GetActiveOperation':
    json('null')
    break
  case 'GetRecentOperations':
    json(JSON.stringify([operation]))
    break
  case 'GetOperation':
    json(JSON.stringify(operation))
    break
  case 'CancelOperation':
    json(JSON.stringify({ ...operation, state: 'cancelled', errorCode: 'cancelled_by_request' }))
    break
  case 'RequestOperation':
    json(JSON.stringify(operation))
    break
  case 'PreviewOperation':
    json('pacman transaction preview: extra/hello 1.0-1')
    break
  default:
    process.stderr.write('unexpected busctl call: ' + args.join(' ') + '\\n')
    process.exit(1)
}
`;
fs.writeFileSync(path.join(root, 'busctl'), stub, { mode: 0o755 })

function run(script, args) {
  return execFileSync('bash', [path.join(repo, 'bin', script), ...args], {
    encoding: 'utf8',
    env: {
      ...process.env,
      PATH: `${root}:${process.env.PATH}`
    }
  }).trim()
}

const caps = JSON.parse(run('packages-dbus.sh', ['capabilities']))
assert.strictEqual(caps.backend, 'nix')
assert.deepStrictEqual(caps.operations, capabilities.operations)

const preview = run('packages.sh', ['preview-operation', 'install', 'hello'])
assert.strictEqual(preview, 'pacman transaction preview: extra/hello 1.0-1')

const requested = JSON.parse(run('packages.sh', ['request-operation', 'install', 'hello', 'tok-token']))
assert.strictEqual(requested.id, 'op-test-1')
assert.strictEqual(requested.state, 'awaiting_authorization')

const active = JSON.parse(run('packages.sh', ['active-operation']))
assert.strictEqual(active, null)

const recent = JSON.parse(run('packages.sh', ['recent-operations', '5']))
assert.strictEqual(recent.length, 1)

const fetched = JSON.parse(run('packages-dbus.sh', ['operation', 'op-test-1']))
assert.strictEqual(fetched.target, 'hello')

const cancelled = JSON.parse(run('packages.sh', ['cancel-operation', 'op-test-1']))
assert.strictEqual(cancelled.state, 'cancelled')
assert.strictEqual(cancelled.errorCode, 'cancelled_by_request')

fs.rmSync(root, { recursive: true, force: true })
console.log('packages-helper: OK (capabilities, preview, request, active, recent, operation, cancel)')
