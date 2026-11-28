#!/usr/bin/env node
// Focused component-state/behavior regression probe for ts2rust extraction.
// Usage: node rust/tools/test-ts2rust-component-behavior.mjs --oracle-root <TypeScript checkout>
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const args = process.argv.slice(2)
const oracleIndex = args.indexOf('--oracle-root')
const oracleRoot = oracleIndex >= 0 ? path.resolve(args[oracleIndex + 1] ?? '') : null
if (!oracleRoot) {
  console.error('usage: node rust/tools/test-ts2rust-component-behavior.mjs --oracle-root <TypeScript checkout>')
  process.exit(2)
}

const fixture = `export function ProbeComponent({ items, enabled }: any) {
  const [value, setValue] = useState('')
  const inputRef = useRef(null)
  useEffect(() => {
    const timer = setTimeout(() => inputRef.current?.focus(), 10)
    const resize = () => window.scrollTo(0, 0)
    window.addEventListener('resize', resize)
    return () => {
      clearTimeout(timer)
      window.removeEventListener('resize', resize)
    }
  }, [value])
  return (
    <div>
      {enabled ? items.map((item: any) => (
        <section key={item.id}>
          <input ref={inputRef} value={value} onChange={(event) => setValue(event.target.value)} />
          <span>{item.label}</span>
        </section>
      )) : <p>empty</p>}
    </div>
  )
}

export const MemoProbe = memo(function MemoProbeInner(props: any) {
  return <ProbeComponent {...props} />
}, (left: any, right: any) => left === right)
`

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'dsh-ts2rust-component-behavior-'))
try {
  const fixturePath = path.join(tmp, 'component-behavior-fixture.tsx')
  const irPath = path.join(tmp, 'ir.json')
  const skeletonOut = path.join(tmp, 'skeleton')
  fs.writeFileSync(fixturePath, fixture)
  const relativeFixture = path.relative(oracleRoot, fixturePath)
  const tools = path.dirname(fileURLToPath(import.meta.url))
  const extractor = path.join(tools, 'ts2rust-extract.mjs')
  const run = spawnSync(process.execPath, [extractor, '--root', oracleRoot, '--out', irPath, relativeFixture], { encoding: 'utf8' })
  assert.equal(run.status, 0, run.stderr)
  const ir = JSON.parse(fs.readFileSync(irPath, 'utf8'))
  assert.equal(ir.schema, 'dsh-ts2rust-ir-v3')
  const file = ir.files[0]
  const component = file.components.find(entry => entry.name === 'ProbeComponent')
  assert.ok(component, 'ProbeComponent component boundary missing')
  const hookNames = component.behavior.hooks.map(hook => hook.name)
  assert.deepEqual(hookNames, ['useState', 'useRef', 'useEffect'])
  const effect = component.behavior.hooks.find(hook => hook.name === 'useEffect')
  assert.equal(effect.binding, null)
  assert.deepEqual(effect.dependencies.elements, ['value'])
  assert.equal(effect.cleanup, true)
  assert.ok(component.behavior.refs.some(ref => ref.kind === 'useRef' && ref.binding === 'inputRef'))
  assert.ok(component.behavior.timers.some(timer => timer.operation === 'setTimeout'))
  assert.ok(component.behavior.timers.some(timer => timer.operation === 'clearTimeout'))
  assert.ok(component.behavior.subscriptions.some(entry => entry.operation === 'addEventListener'))
  assert.ok(component.behavior.subscriptions.some(entry => entry.operation === 'removeEventListener'))
  assert.equal(component.jsxSummary.controlledElements, 1)
  assert.ok(component.jsxSummary.eventHandlers >= 1)

  const memo = file.components.find(entry => entry.name === 'MemoProbe')
  assert.ok(memo, 'memo component boundary missing')
  assert.equal(memo.wrappers[0].name, 'memo')
  assert.equal(memo.wrappers[0].arguments.length, 2)

  const skeleton = path.join(tools, 'ts2rust-skeleton.mjs')
  const skeletonRun = spawnSync(process.execPath, [skeleton, '--ir', irPath, '--out', skeletonOut], { encoding: 'utf8' })
  assert.equal(skeletonRun.status, 0, skeletonRun.stderr)
  const behavior = JSON.parse(fs.readFileSync(path.join(skeletonOut, 'component-behavior.generated.json'), 'utf8'))
  assert.equal(behavior.schema, 'dsh-ts2rust-component-behavior-v1')
  assert.ok(behavior.sources.some(entry => entry.name === 'ProbeComponent'))
  const index = JSON.parse(fs.readFileSync(path.join(skeletonOut, 'skeleton-index.json'), 'utf8'))
  assert.deepEqual(index.components.sort(), ['MemoProbe', 'ProbeComponent'])
  console.log('ts2rust component behavior probe passed')
} finally {
  fs.rmSync(tmp, { recursive: true, force: true })
}
