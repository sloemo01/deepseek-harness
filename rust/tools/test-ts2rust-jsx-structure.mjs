#!/usr/bin/env node
// Focused JSX-structure regression probe for ts2rust-extract.mjs.
// Usage: node rust/tools/test-ts2rust-jsx-structure.mjs --oracle-root <TypeScript checkout>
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
  console.error('usage: node rust/tools/test-ts2rust-jsx-structure.mjs --oracle-root <TypeScript checkout>')
  process.exit(2)
}

const fixture = `export function JsxStructureFixture({ items, cond, Tag, props, onClick, fallback }: any) {
  if (!items) return <p role="alert">missing</p>
  return (
    <>
      {cond ? (
        <Tag {...props} data-x="a" onClick={(event) => { onClick(event) }}>
          Hello <b>world</b>!
        </Tag>
      ) : fallback}
      {cond && items.map((item: any, index: number) => {
        if (!item.visible) return null
        const error = item.error === undefined ? null : <em role="alert">{item.error}</em>
        return <li key={item.id}>{index}: {item.label}{error}</li>
      })}
      <section>{items.map((item: any) => <i key={item.id}>{item.label}</i>)}</section>
    </>
  )
}
`

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'dsh-ts2rust-jsx-structure-'))
try {
  const fixturePath = path.join(tmp, 'jsx-structure-fixture.tsx')
  const irPath = path.join(tmp, 'ir.json')
  fs.writeFileSync(fixturePath, fixture)
  const relativeFixture = path.relative(oracleRoot, fixturePath)
  const extractor = path.join(path.dirname(fileURLToPath(import.meta.url)), 'ts2rust-extract.mjs')
  const run = spawnSync(process.execPath, [extractor, '--root', oracleRoot, '--out', irPath, relativeFixture], { encoding: 'utf8' })
  assert.equal(run.status, 0, run.stderr)
  const ir = JSON.parse(fs.readFileSync(irPath, 'utf8'))
  assert.equal(ir.schema, 'dsh-ts2rust-ir-v3')
  assert.equal(ir.files[0].parseDiagnostics.length, 0)
  const early = ir.files[0].jsxRoots[0]
  assert.equal(early.tag, 'p')
  assert.equal(early.functionChain.at(-1).name, 'JsxStructureFixture')
  assert.deepEqual(early.controlAncestors.map(entry => entry.type), ['if', 'return'])
  assert.equal(early.controlAncestors[0].branch, 'then')
  const root = ir.files[0].jsxRoots[1]
  assert.equal(root.type, 'fragment')
  assert.equal(root.functionChain.at(-1).name, 'JsxStructureFixture')
  assert.ok(root.controlAncestors.some(entry => entry.type === 'return'))

  const conditional = root.children[0]
  assert.equal(conditional.control.type, 'conditional')
  assert.equal(conditional.control.condition.text, 'cond')
  assert.equal(conditional.control.whenFalse.text, 'fallback')
  const tagTree = conditional.control.whenTrue.control.expression.jsx[0]
  assert.equal(tagTree.tag, 'Tag')
  assert.equal(tagTree.orderedProps[0].type, 'spread')
  assert.equal(tagTree.orderedProps[0].name, '...props')
  const click = tagTree.orderedProps.find(prop => prop.name === 'onClick')
  assert.equal(click.expression.callable.params[0].name, 'event')
  assert.equal(click.expression.callable.statements[0].expression.text, 'onClick(event)')
  const texts = tagTree.children.filter(child => child.type === 'text')
  assert.equal(texts[0].text, 'Hello')
  assert.equal(texts[0].rawText, 'Hello ')
  assert.equal(texts[1].rawText, '!\n        ')

  const logical = root.children[1]
  assert.equal(logical.control.type, 'logical')
  assert.equal(logical.control.operator, '&&')
  const map = logical.control.right.control
  assert.equal(map.type, 'map')
  assert.equal(map.subject.text, 'items')
  assert.deepEqual(map.callback.params.map(param => param.name), ['item', 'index'])
  assert.equal(map.callback.statements[0].kind, 'IfStatement')
  const local = map.callback.statements[1].declarationList.declarations[0]
  assert.equal(local.name, 'error')
  assert.equal(local.initializer.control.type, 'conditional')
  assert.equal(local.initializer.control.whenFalse.jsx[0].tag, 'em')
  const returned = map.callback.statements[2].expression
  assert.equal(returned.kind, 'JsxElement')
  assert.equal(returned.jsx[0].tag, 'li')

  const section = root.children.find(child => child.type === 'element' && child.tag === 'section')
  assert.equal(section.children[0].control.type, 'map')
  assert.equal(section.children[0].control.callback.expression.jsx[0].tag, 'i')
  console.log('ts2rust JSX structure probe passed')
} finally {
  fs.rmSync(tmp, { recursive: true, force: true })
}
