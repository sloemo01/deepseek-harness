#!/usr/bin/env node
// Render deterministic Rust porting skeletons from dsh-ts2rust-ir-v1.
// The output is a migration aid, not final production code: exact bodies are
// carried as references and must be completed/validated by the owning lane.
import fs from 'node:fs'
import path from 'node:path'

const args = process.argv.slice(2)
function valueOf(flag, fallback) {
  const index = args.indexOf(flag)
  return index >= 0 ? args[index + 1] : fallback
}
const irPath = path.resolve(valueOf('--ir', ''))
const outDir = path.resolve(valueOf('--out', ''))
if (!irPath || !outDir) {
  console.error('usage: node rust/tools/ts2rust-skeleton.mjs --ir <ir.json> --out <dir>')
  process.exit(2)
}
const ir = JSON.parse(fs.readFileSync(irPath, 'utf8'))
fs.mkdirSync(outDir, { recursive: true })

const snake = value => value
  .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
  .replace(/[^A-Za-z0-9]+/g, '_')
  .replace(/^_+|_+$/g, '')
  .toLowerCase() || 'value'
const upperCamel = value => value.split(/[^A-Za-z0-9]+/).filter(Boolean).map(x => x[0].toUpperCase() + x.slice(1)).join('') || 'Value'
const escapeComment = value => value.replace(/\*\//g, '* /')

function rustType(tsType) {
  if (!tsType) return 'serde_json::Value'
  let t = tsType.trim().replace(/\s+/g, ' ')
  const optional = /(^|\| )\s*(undefined|null)\s*($|\|)/.test(t)
  t = t.split('|').map(x => x.trim()).filter(x => x !== 'undefined' && x !== 'null').join(' | ')
  let base
  if (/^(string|String)$/.test(t)) base = 'String'
  else if (/^(number|integer|float|double)$/.test(t)) base = 'f64'
  else if (/^(boolean)$/.test(t)) base = 'bool'
  else if (/^(void|undefined|null)$/.test(t)) base = '()'
  else if (/^(unknown|any|object)$/.test(t)) base = 'serde_json::Value'
  else if (/^readonly\s+/.test(t)) base = rustType(t.replace(/^readonly\s+/, ''))
  else if (/^Array<(.+)>$/.test(t)) base = `Vec<${rustType(t.match(/^Array<(.+)>$/)[1])}>`
  else if (/^(.+)\[\]$/.test(t)) base = `Vec<${rustType(t.match(/^(.+)\[\]$/)[1])}>`
  else if (/^Record<\s*string\s*,\s*(.+)>$/.test(t)) base = `std::collections::HashMap<String, ${rustType(t.match(/^Record<\s*string\s*,\s*(.+)>$/)[1])}>`
  else if (/^Map<\s*([^,]+)\s*,\s*(.+)>$/.test(t)) {
    const m = t.match(/^Map<\s*([^,]+)\s*,\s*(.+)>$/)
    base = `std::collections::HashMap<${rustType(m[1])}, ${rustType(m[2])}>`
  } else if (/^Set<(.+)>$/.test(t)) base = `std::collections::HashSet<${rustType(t.match(/^Set<(.+)>$/)[1])}>`
  else if (/^Promise<(.+)>$/.test(t)) base = rustType(t.match(/^Promise<(.+)>$/)[1])
  else if (/^'[^']*'(\s*\|\s*'[^']*')*$/.test(t) || /^"[^"]*"(\s*\|\s*"[^"]*")*$/.test(t)) base = 'String'
  else if (/^{/.test(t)) base = 'serde_json::Value'
  else base = upperCamel(t.replace(/<.*$/, ''))
  return optional && base !== '()' ? `Option<${base}>` : base
}

function renderInterface(decl) {
  const name = upperCamel(decl.name || 'Anonymous')
  const fields = []
  for (const member of decl.members ?? []) {
    if (!member.name || member.kind !== 'PropertySignature') continue
    const field = snake(member.name)
    let ty = rustType(member.type)
    if (member.optional && !ty.startsWith('Option<')) ty = `Option<${ty}>`
    const rename = field === member.name ? '' : `    #[serde(rename = "${member.name}")]\n`
    fields.push(`${rename}    pub ${field}: ${ty},`)
  }
  return `#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]\npub struct ${name} {\n${fields.join('\n')}\n}\n`
}

function renderEnum(decl) {
  const name = upperCamel(decl.name || 'Anonymous')
  const variants = (decl.enumMembers ?? []).map(x => `    ${upperCamel(x.name)},`).join('\n')
  return `#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]\npub enum ${name} {\n${variants}\n}\n`
}

function literalUnionValues(typeText) {
  if (!typeText) return null
  const parts = typeText.split('|').map(x => x.trim())
  if (parts.length < 2) return null
  const values = []
  for (const part of parts) {
    const m = part.match(/^['"](.*)['"]$/)
    if (!m) return null
    values.push(m[1])
  }
  return values
}

function renderTypeAlias(decl) {
  const name = upperCamel(decl.name || 'Anonymous')
  const union = literalUnionValues(decl.aliasType)
  if (union) {
    const variants = union.map(x => `    #[serde(rename = "${x}")]\n    ${upperCamel(x)},`).join('\n')
    return `#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]\npub enum ${name} {\n${variants}\n}\n`
  }
  return `pub type ${name} = ${rustType(decl.aliasType)};\n`
}

function functionParts(decl) {
  if (!decl.name || !(decl.kind === 'FunctionDeclaration' || decl.kind === 'VariableStatement')) return null
  if (decl.kind === 'FunctionDeclaration') {
    const params = (decl.params ?? []).map(p => `${snake(p.name.replace(/^\.\.\./, ''))}: ${rustType(p.type)}`).join(', ')
    const ret = rustType(decl.returnType)
    return `pub ${decl.async ? 'async ' : ''}fn ${snake(decl.name)}(${params}) -> ${ret} {\n    todo!("port exact TypeScript body from migration IR")\n}\n`
  }
  return null
}

let typesOut = '// GENERATED MIGRATION SKELETON — complete exact behavior from IR.\n#![allow(dead_code)]\n\n'
let functionsOut = '// GENERATED MIGRATION SKELETON — complete exact behavior from IR.\n#![allow(dead_code, unused_variables)]\n\n'
let componentsOut = '// GENERATED UI MIGRATION MAP — exact JSX/component structure for GPUI porting.\n'
let index = { schema: 'dsh-ts2rust-skeleton-index-v1', sources: [], interfaces: [], enums: [], typeAliases: [], functions: [], jsxRoots: 0 }

for (const file of ir.files) {
  index.sources.push({ path: file.path, lines: file.lines, bytes: file.bytes })
  for (const decl of file.declarations) {
    if (decl.kind === 'InterfaceDeclaration') { typesOut += `\n// source: ${file.path}\n${renderInterface(decl)}\n`; index.interfaces.push(decl.name) }
    if (decl.kind === 'EnumDeclaration') { typesOut += `\n// source: ${file.path}\n${renderEnum(decl)}\n`; index.enums.push(decl.name) }
    if (decl.kind === 'TypeAliasDeclaration') { typesOut += `\n// source: ${file.path}\n${renderTypeAlias(decl)}\n`; index.typeAliases.push(decl.name) }
    const fun = functionParts(decl)
    if (fun) { functionsOut += `\n// source: ${file.path}\n${fun}\n`; index.functions.push(decl.name) }
  }
  for (const root of file.jsxRoots ?? []) {
    index.jsxRoots += 1
    componentsOut += `\n// source: ${file.path}\n${JSON.stringify(root, null, 2)}\n`
  }
}

fs.writeFileSync(path.join(outDir, 'types.generated.rs'), typesOut)
fs.writeFileSync(path.join(outDir, 'functions.generated.rs'), functionsOut)
fs.writeFileSync(path.join(outDir, 'components.generated.jsxmap'), componentsOut)
fs.writeFileSync(path.join(outDir, 'skeleton-index.json'), JSON.stringify(index, null, 2))
fs.writeFileSync(path.join(outDir, 'README.md'), `# TypeScript-to-Rust migration bundle\n\nGenerated from \`${ir.fileCount}\` TypeScript source file(s).\n\n- \`types.generated.rs\`: mechanically translated interfaces/enums/type aliases; review variance, nullability, branded types, and exact serde representation before use.\n- \`functions.generated.rs\`: exact function signatures with \`todo!\` bodies; translate bodies from the IR, not from memory.\n- \`components.generated.jsxmap\`: deterministic JSX tree/props map for GPUI reconstruction.\n- \`skeleton-index.json\`: inventory and coverage checklist.\n\nDo not commit these generated files blindly as implementation. Use them as the mechanical starting point, then validate against TypeScript tests/oracles.\n`)
console.log(`wrote ${outDir}: ${index.interfaces.length} interfaces, ${index.enums.length} enums, ${index.typeAliases.length} aliases, ${index.functions.length} functions, ${index.jsxRoots} jsx roots`)
