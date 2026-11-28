#!/usr/bin/env node
// Render deterministic Rust porting skeletons from dsh-ts2rust-ir-v2/v3.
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
const stylesPath = valueOf('--styles', '')
if (!irPath || !outDir) {
  console.error('usage: node rust/tools/ts2rust-skeleton.mjs --ir <ir.json> --out <dir> [--styles <styles.generated.json>]')
  process.exit(2)
}
const ir = JSON.parse(fs.readFileSync(irPath, 'utf8'))
let styleSheets = null
if (stylesPath) {
  const styles = JSON.parse(fs.readFileSync(path.resolve(stylesPath), 'utf8'))
  styleSheets = {
    artifact: path.basename(stylesPath),
    schema: styles.schema,
    files: styles.totals?.files ?? 0,
    moduleFiles: styles.totals?.moduleFiles ?? 0,
    rules: styles.totals?.rules ?? 0,
    classes: styles.totals?.classes ?? 0,
    customPropertyDefinitions: styles.totals?.customPropertyDefinitions ?? 0,
    customPropertyReferences: styles.totals?.customPropertyReferences ?? 0,
    statePseudoClasses: styles.totals?.statePseudoClasses ?? 0,
    atRules: styles.totals?.atRules ?? 0,
    parseDiagnostics: styles.totals?.parseDiagnostics ?? 0,
  }
}
fs.mkdirSync(outDir, { recursive: true })

const snake = value => value
  .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
  .replace(/[^A-Za-z0-9]+/g, '_')
  .replace(/^_+|_+$/g, '')
  .toLowerCase() || 'value'
const upperCamel = value => value.split(/[^A-Za-z0-9]+/).filter(Boolean).map(x => x[0].toUpperCase() + x.slice(1)).join('') || 'Value'
const RUST_KEYWORDS = new Set('as break const continue crate else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while async await dyn abstract become box do final macro override priv typeof unsized virtual yield try union'.split(' '))
const rustIdent = value => {
  let ident = snake(value)
  if (/^[0-9]/.test(ident)) ident = `_${ident}`
  return RUST_KEYWORDS.has(ident) ? `r#${ident}` : ident
}
const rustTypeIdent = value => {
  const parts = String(value).split('.').filter(Boolean)
  return parts.map(part => upperCamel(part)).join('::') || 'Value'
}
const escapeComment = value => String(value).replace(/\*\//g, '* /')

const typeNotes = []
const noteKeys = new Set()
function noteTypeLoss(kindName, tsType, rust, reason, context) {
  const key = [kindName, tsType, rust, reason, context].join('\0')
  if (noteKeys.has(key)) return
  noteKeys.add(key)
  typeNotes.push({ kind: kindName, typescript: tsType, rust, reason, context })
}

function splitTopLevel(input, delimiter) {
  const parts = []
  let current = ''
  let angle = 0
  let paren = 0
  let bracket = 0
  let brace = 0
  let quote = null
  for (let i = 0; i < input.length; i += 1) {
    const ch = input[i]
    const prev = input[i - 1]
    if (quote) {
      current += ch
      if (ch === quote && prev !== '\\') quote = null
      continue
    }
    if (ch === '\'' || ch === '"' || ch === '`') { quote = ch; current += ch; continue }
    if (ch === '<') angle += 1
    if (ch === '>') angle = Math.max(0, angle - 1)
    if (ch === '(') paren += 1
    if (ch === ')') paren = Math.max(0, paren - 1)
    if (ch === '[') bracket += 1
    if (ch === ']') bracket = Math.max(0, bracket - 1)
    if (ch === '{') brace += 1
    if (ch === '}') brace = Math.max(0, brace - 1)
    if (ch === delimiter && angle === 0 && paren === 0 && bracket === 0 && brace === 0) {
      parts.push(current.trim())
      current = ''
    } else {
      current += ch
    }
  }
  parts.push(current.trim())
  return parts.filter(Boolean)
}

function stripOuterParens(value) {
  let result = value.trim()
  while (result.startsWith('(') && result.endsWith(')')) {
    let depth = 0
    let valid = true
    for (let i = 0; i < result.length; i += 1) {
      if (result[i] === '(') depth += 1
      if (result[i] === ')') depth -= 1
      if (depth === 0 && i < result.length - 1) { valid = false; break }
    }
    if (!valid || depth !== 0) break
    result = result.slice(1, -1).trim()
  }
  return result
}

function genericInner(t, name) {
  const prefix = `${name}<`
  if (!t.startsWith(prefix) || !t.endsWith('>')) return null
  return t.slice(prefix.length, -1)
}

function isStringLiteralType(value) {
  return /^'([^'\\]|\\.)*'$/.test(value) || /^"([^"\\]|\\.)*"$/.test(value)
}

function rustTypeInner(tsType, context) {
  if (!tsType) return { rust: 'serde_json::Value' }
  let t = stripOuterParens(String(tsType).trim().replace(/\s+/g, ' '))
  if (!t) return { rust: 'serde_json::Value' }
  let optional = false

  const unionParts = splitTopLevel(t, '|')
  if (unionParts.length > 1) {
    const nonNull = unionParts.filter(x => x !== 'undefined' && x !== 'null')
    optional = nonNull.length !== unionParts.length
    if (nonNull.length === 0) return { rust: '()' }
    if (nonNull.length === 1) {
      const inner = rustTypeInner(nonNull[0], context)
      return { rust: optional && inner.rust !== '()' ? `Option<${inner.rust}>` : inner.rust }
    }
    if (nonNull.every(isStringLiteralType)) {
      noteTypeLoss('literal-union-erasure', t, 'String', 'inline string literal union constraint is not represented without a named enum', context)
      return { rust: optional ? 'Option<String>' : 'String' }
    }
    noteTypeLoss('union-erasure', t, 'serde_json::Value', 'non-literal or mixed union requires a named serde enum; skeleton avoids inventing a corrupt type name', context)
    return { rust: optional ? 'Option<serde_json::Value>' : 'serde_json::Value' }
  }

  const intersectionParts = splitTopLevel(t, '&')
  if (intersectionParts.length > 1) {
    noteTypeLoss('intersection-erasure', t, 'serde_json::Value', 'intersection composition cannot be represented mechanically without type resolution', context)
    return { rust: 'serde_json::Value' }
  }

  if (/^(string|String)$/.test(t)) return { rust: 'String' }
  if (/^(number|integer|float|double)$/.test(t)) return { rust: 'f64' }
  if (/^(boolean)$/.test(t) || /^(true|false)$/.test(t)) return { rust: 'bool' }
  if (/^(void|undefined|null)$/.test(t)) return { rust: '()' }
  if (/^(unknown|any|object)$/.test(t)) return { rust: 'serde_json::Value' }
  if (/^readonly\s+/.test(t)) return rustTypeInner(t.replace(/^readonly\s+/, ''), context)
  if (/^-?\d+(?:\.\d+)?$/.test(t)) return { rust: 'f64' }
  if (isStringLiteralType(t)) return { rust: 'String' }

  if (t.endsWith('[]')) {
    const arrayItem = stripOuterParens(t.slice(0, -2).trim())
    const inner = rustTypeInner(arrayItem, context)
    return { rust: `Vec<${inner.rust}>` }
  }

  for (const [name, render] of [
    ['Array', inner => `Vec<${rustTypeInner(inner, context).rust}>`],
    ['ReadonlyArray', inner => `Vec<${rustTypeInner(inner, context).rust}>`],
    ['Set', inner => `std::collections::HashSet<${rustTypeInner(inner, context).rust}>`],
    ['Promise', inner => rustTypeInner(inner, context).rust],
  ]) {
    const inner = genericInner(t, name)
    if (inner !== null) return { rust: render(inner) }
  }

  const recordInner = genericInner(t, 'Record')
  if (recordInner !== null) {
    const parts = splitTopLevel(recordInner, ',')
    if (parts.length === 2) return { rust: `std::collections::HashMap<${rustTypeInner(parts[0], context).rust}, ${rustTypeInner(parts[1], context).rust}>` }
  }
  for (const mapName of ['Map', 'ReadonlyMap']) {
    const mapInner = genericInner(t, mapName)
    if (mapInner !== null) {
      const parts = splitTopLevel(mapInner, ',')
      if (parts.length === 2) return { rust: `std::collections::HashMap<${rustTypeInner(parts[0], context).rust}, ${rustTypeInner(parts[1], context).rust}>` }
    }
  }
  const brandedInner = genericInner(t, 'Branded')
  if (brandedInner !== null) {
    noteTypeLoss('branded-type-erasure', t, 'String', 'branded identity needs a Rust newtype; skeleton uses String rather than inventing a corrupt identifier', context)
    return { rust: 'String' }
  }

  if (t.startsWith('[') && t.endsWith(']')) {
    const parts = splitTopLevel(t.slice(1, -1), ',')
    if (parts.length > 1) return { rust: `(${parts.map(x => rustTypeInner(x, context).rust).join(', ')})` }
  }
  if (t.includes('=>')) {
    noteTypeLoss('function-type-erasure', t, 'serde_json::Value', 'function types need explicit Rust trait/closure design', context)
    return { rust: 'serde_json::Value' }
  }
  if (t.startsWith('{') || t.startsWith('keyof ') || t.startsWith('typeof ') || t.includes(' extends ') || t.includes('`')) {
    noteTypeLoss('advanced-type-erasure', t, 'serde_json::Value', 'object, indexed, mapped, conditional, or template literal type requires explicit Rust modeling', context)
    return { rust: 'serde_json::Value' }
  }

  const genericReference = t.match(/^([A-Za-z_$][A-Za-z0-9_$]*(?:\.[A-Za-z_$][A-Za-z0-9_$]*)*)<(.+)>$/)
  if (genericReference) {
    const argsInner = splitTopLevel(genericReference[2], ',').map(x => rustTypeInner(x, context).rust).join(', ')
    return { rust: `${rustTypeIdent(genericReference[1])}<${argsInner}>` }
  }
  if (/^[A-Za-z_$][A-Za-z0-9_$]*(?:\.[A-Za-z_$][A-Za-z0-9_$]*)*$/.test(t)) return { rust: rustTypeIdent(t) }

  noteTypeLoss('unrepresented-type', t, 'serde_json::Value', 'unrecognized TypeScript type syntax; skeleton uses serde_json::Value instead of fabricating an invalid identifier', context)
  return { rust: 'serde_json::Value' }
}

function rustType(tsType, context = 'type') {
  return rustTypeInner(tsType, context).rust
}

function renderTypeParameters(decl) {
  const names = (decl.typeParameters ?? []).map(x => upperCamel(x.name))
  return names.length ? `<${names.join(', ')}>` : ''
}

function renderInterface(decl) {
  const name = rustTypeIdent(decl.name || 'Anonymous')
  const fields = []
  const omitted = []
  for (const member of decl.members ?? []) {
    if (!member.name) {
      if (member.kind === 'IndexSignature') omitted.push(`// omitted index signature: ${escapeComment(member.text ?? member.type ?? '')}`)
      continue
    }
    if (member.kind !== 'PropertySignature') {
      omitted.push(`// omitted interface member ${member.kind} ${member.name}`)
      continue
    }
    const field = rustIdent(member.name)
    let ty = rustType(member.type, `${decl.name}.${member.name}`)
    if (member.optional && !ty.startsWith('Option<') && ty !== '()') ty = `Option<${ty}>`
    const plainField = field.replace(/^r#/, '')
    const rename = plainField === member.name ? '' : `    #[serde(rename = "${member.name}")]\n`
    fields.push(`${rename}    pub ${field}: ${ty},`)
  }
  return `#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]\npub struct ${name}${renderTypeParameters(decl)} {\n${fields.join('\n')}\n}\n${omitted.length ? `\n${omitted.join('\n')}\n` : ''}`
}

function enumVariantNames(values) {
  const used = new Set()
  return values.map((value, index) => {
    let variant = upperCamel(value)
    if (used.has(variant)) variant = `${variant}${index}`
    used.add(variant)
    return variant
  })
}

function renderEnum(decl) {
  const name = rustTypeIdent(decl.name || 'Anonymous')
  const membersIn = decl.enumMembers ?? []
  const allString = membersIn.length > 0 && membersIn.every(x => x.value && isStringLiteralType(x.value))
  if (!allString) {
    noteTypeLoss('numeric-or-computed-enum-erasure', decl.name ?? 'enum', 'serde_json::Value', 'numeric/computed TypeScript enum representation requires explicit serde design', decl.name ?? 'enum')
    return `// TODO: exact TypeScript numeric/computed enum representation requires manual design.\npub type ${name} = serde_json::Value;\n`
  }
  const rawValues = membersIn.map(x => x.value.slice(1, -1))
  const variants = enumVariantNames(rawValues)
  const body = membersIn.map((member, index) => `    #[serde(rename = "${rawValues[index]}")]\n    ${variants[index]},`).join('\n')
  return `#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]\npub enum ${name} {\n${body}\n}\n`
}

function literalUnionValues(typeText) {
  if (!typeText) return null
  const parts = splitTopLevel(typeText, '|')
  if (parts.length < 2) return null
  if (!parts.every(isStringLiteralType)) return null
  return parts.map(x => x.slice(1, -1))
}

function renderTypeAlias(decl) {
  const name = rustTypeIdent(decl.name || 'Anonymous')
  const union = literalUnionValues(decl.aliasType)
  if (union) {
    const variants = enumVariantNames(union)
    const body = union.map((value, index) => `    #[serde(rename = "${value}")]\n    ${variants[index]},`).join('\n')
    return `#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]\npub enum ${name} {\n${body}\n}\n`
  }
  return `pub type ${name}${renderTypeParameters(decl)} = ${rustType(decl.aliasType, decl.name ?? 'type alias')};\n`
}

function paramParts(paramsIn, context) {
  return (paramsIn ?? []).map((param, index) => {
    const simple = /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(param.name ?? '')
    const name = simple ? rustIdent(param.name.replace(/^\.\.\./, '')) : `arg_${index}`
    if (!simple) noteTypeLoss('destructured-parameter-erasure', param.name ?? '', name, 'destructured parameter needs explicit Rust struct/pattern conversion', context)
    let ty = rustType(param.type, context)
    if (param.optional && !ty.startsWith('Option<') && ty !== '()') ty = `Option<${ty}>`
    if (param.variadic) noteTypeLoss('variadic-parameter-erasure', param.name ?? '', ty, 'TypeScript rest parameter needs explicit Rust Vec/slice calling convention', context)
    return `${name}: ${ty}`
  }).join(', ')
}

function behaviorComment(behavior) {
  if (!behavior) return ''
  const hooks = {}
  for (const hook of behavior.hooks ?? []) hooks[hook.name ?? hook.operation] = (hooks[hook.name ?? hook.operation] ?? 0) + 1
  const parts = []
  const hookText = Object.keys(hooks).sort().map(name => `${name}=${hooks[name]}`).join(',')
  if (hookText) parts.push(`hooks(${hookText})`)
  for (const [key, label] of [['refs', 'refs'], ['timers', 'timers'], ['subscriptions', 'subscriptions'], ['focusScroll', 'focus-scroll'], ['nestedComponents', 'nested-components']]) {
    const count = behavior[key]?.length ?? 0
    if (count > 0) parts.push(`${label}=${count}`)
  }
  return parts.length ? `// behavior oracle: ${parts.join(' ')}; exact entries are in component-behavior.generated.json.\n` : ''
}

function renderFunction(nameInput, callable, context) {
  const name = rustIdent(nameInput)
  const paramsRendered = paramParts(callable.params ?? [], context)
  const ret = rustType(callable.returnType, context)
  const wrapperComment = (callable.wrappers ?? []).length
    ? `// wrapper oracle: ${callable.wrappers.map(x => x.callee).join(' -> ')}; preserve wrapper semantics before the function body.\n`
    : ''
  return `${wrapperComment}${behaviorComment(callable.behavior)}pub ${callable.async ? 'async ' : ''}fn ${name}${renderTypeParameters(callable)}(${paramsRendered}) -> ${ret} {\n    todo!("port exact TypeScript body from migration IR")\n}\n`
}

function functionParts(decl) {
  const output = []
  if (decl.kind === 'FunctionDeclaration' && decl.name) output.push({ name: decl.name, rust: renderFunction(decl.name, decl, decl.name) })
  if (decl.kind === 'VariableStatement') {
    for (const variable of decl.variables ?? []) {
      if (variable.callable) output.push({ name: variable.name, rust: renderFunction(variable.name, variable.callable, variable.name) })
      for (const member of variable.objectLiteral ?? []) {
        if (member.callable) {
          const callableName = `${variable.name}_${member.name ?? 'callable'}`
          output.push({ name: callableName, rust: renderFunction(callableName, member.callable, callableName) })
        }
      }
    }
  }
  return output
}

function renderClass(decl) {
  const name = rustTypeIdent(decl.name || 'Anonymous')
  const properties = []
  const methods = []
  for (const [index, member] of (decl.members ?? []).entries()) {
    if (member.kind === 'PropertyDeclaration' && member.name) {
      properties.push(`    pub ${rustIdent(member.name)}: ${rustType(member.type, `${decl.name}.${member.name}`)},`)
    }
    if (['Constructor', 'MethodDeclaration', 'GetAccessor', 'SetAccessor'].includes(member.kind)) {
      const methodName = member.kind === 'Constructor' ? 'new' : (member.name || `method_${index}`)
      const isStatic = (member.modifiers ?? []).includes('StaticKeyword')
      const paramsRendered = paramParts(member.params ?? [], `${decl.name}.${methodName}`)
      const receiver = member.kind === 'Constructor' || isStatic ? '' : (paramsRendered ? '&self, ' : '&self')
      const joined = receiver + paramsRendered
      const ret = member.kind === 'Constructor' ? 'Self' : rustType(member.returnType, `${decl.name}.${methodName}`)
      const note = behaviorComment(member.behavior)
      const notePrefix = note ? `        ${note.trimEnd()}\n` : ''
      methods.push(`    pub ${member.async ? 'async ' : ''}fn ${rustIdent(methodName)}(${joined}) -> ${ret} {\n${notePrefix}        todo!("port exact TypeScript method body from migration IR")\n    }`)
    }
  }
  return {
    type: `#[derive(Clone, Debug, Default)]\npub struct ${name}${renderTypeParameters(decl)} {\n${properties.join('\n')}\n}\n`,
    functions: `impl${renderTypeParameters(decl)} ${name}${renderTypeParameters(decl)} {\n${methods.join('\n')}\n}\n`,
  }
}

let typesOut = '// GENERATED MIGRATION SKELETON — complete exact behavior from IR.\n#![allow(dead_code)]\n\n'
let functionsOut = '// GENERATED MIGRATION SKELETON — complete exact behavior from IR.\n#![allow(dead_code, unused_variables)]\n\n'
const componentMap = { schema: ir.schema === 'dsh-ts2rust-ir-v3' ? 'dsh-ts2rust-jsxmap-v3' : 'dsh-ts2rust-jsxmap-v2', sources: [] }
const componentBehavior = { schema: 'dsh-ts2rust-component-behavior-v1', sources: [], files: [] }
const index = { schema: 'dsh-ts2rust-skeleton-index-v3', sources: [], interfaces: [], enums: [], typeAliases: [], classes: [], functions: [], components: [], jsxRoots: 0, componentBehaviorEntries: 0, topLevelBehaviorFiles: 0, typeConversionNotes: 0, styleSheets }

for (const file of ir.files) {
  index.sources.push({ path: file.path, lines: file.lines, bytes: file.bytes, parseDiagnostics: (file.parseDiagnostics ?? []).length })
  if (file.topLevelBehavior && Object.values(file.topLevelBehavior).some(entries => entries.length > 0)) {
    index.topLevelBehaviorFiles += 1
    componentBehavior.files.push({ source: file.path, topLevelBehavior: file.topLevelBehavior })
  }
  for (const decl of file.declarations) {
    if (decl.kind === 'InterfaceDeclaration') { typesOut += `\n// source: ${file.path}\n${renderInterface(decl)}\n`; index.interfaces.push(decl.name) }
    if (decl.kind === 'EnumDeclaration') { typesOut += `\n// source: ${file.path}\n${renderEnum(decl)}\n`; index.enums.push(decl.name) }
    if (decl.kind === 'TypeAliasDeclaration') { typesOut += `\n// source: ${file.path}\n${renderTypeAlias(decl)}\n`; index.typeAliases.push(decl.name) }
    if (decl.kind === 'ClassDeclaration') {
      const rendered = renderClass(decl)
      typesOut += `\n// source: ${file.path}\n${rendered.type}\n`
      functionsOut += `\n// source: ${file.path}\n${rendered.functions}\n`
      index.classes.push(decl.name)
    }
    for (const fun of functionParts(decl)) {
      functionsOut += `\n// source: ${file.path}\n${fun.rust}\n`
      index.functions.push(fun.name)
    }
  }
  for (const component of file.components ?? []) {
    index.components.push(component.name)
    index.componentBehaviorEntries += 1
    componentBehavior.sources.push({ source: file.path, ...component })
  }
  for (const [rootIndex, root] of (file.jsxRoots ?? []).entries()) {
    index.jsxRoots += 1
    componentMap.sources.push({ source: file.path, rootIndex, tree: root })
  }
}
index.typeConversionNotes = typeNotes.length

fs.writeFileSync(path.join(outDir, 'types.generated.rs'), typesOut)
fs.writeFileSync(path.join(outDir, 'functions.generated.rs'), functionsOut)
fs.writeFileSync(path.join(outDir, 'components.generated.jsxmap'), JSON.stringify(componentMap, null, 2) + '\n')
fs.writeFileSync(path.join(outDir, 'component-behavior.generated.json'), JSON.stringify(componentBehavior, null, 2) + '\n')
fs.writeFileSync(path.join(outDir, 'skeleton-index.json'), JSON.stringify(index, null, 2) + '\n')
fs.writeFileSync(path.join(outDir, 'type-conversion-notes.json'), JSON.stringify({ schema: 'dsh-ts2rust-type-notes-v1', notes: typeNotes }, null, 2) + '\n')
fs.writeFileSync(path.join(outDir, 'README.md'), `# TypeScript-to-Rust migration bundle\n\nGenerated from \`${ir.fileCount}\` TypeScript source file(s).\n\n- \`types.generated.rs\`: mechanically translated interfaces/enums/type aliases; review variance, nullability, branded types, and exact serde representation before use.\n- \`functions.generated.rs\`: function, arrow-function, and class-method signatures with \`todo!\` bodies; translate bodies from the IR, not from memory. Behavior comments are loss prevention cues, not implementations.\n- \`components.generated.jsxmap\`: schema-versioned deterministic JSX tree/props/expression map for GPUI or Leptos reconstruction, including event/ref/controlled-attribute roles and child-component boundaries.\n- \`component-behavior.generated.json\`: schema-versioned component ownership for hooks, refs, effect dependencies/cleanup, timers, subscriptions, focus/scroll operations, nested/factory-produced component boundaries, and per-component JSX summaries.\n- \`styles.generated.json\` and \`style-token-map.generated.json\` when produced by \`ts2rust_bundle.py\`: byte-exact oracle stylesheets plus class/token/state/visual-property resolution evidence. Treat them as mandatory UI conversion inputs.\n- \`assets.generated.json\` when produced by \`ts2rust_bundle.py\`: exact visual-input references, digests, unresolved inputs, imported stylesheet inputs, and assigned-package asset inventory. Copy or embed resolved assets byte-exactly; never infer artwork by hand.\n- \`skeleton-index.json\`: inventory and coverage checklist.\n- \`type-conversion-notes.json\`: explicit lossy conversion notes. Unknown types intentionally fall back to \`serde_json::Value\` rather than fabricated identifiers.\n\nDo not commit these generated files blindly as implementation. Use them as the mechanical starting point, then validate against TypeScript tests/oracles.\n`)
console.log(`wrote ${outDir}: ${index.interfaces.length} interfaces, ${index.enums.length} enums, ${index.typeAliases.length} aliases, ${index.classes.length} classes, ${index.functions.length} functions, ${index.components.length} components, ${index.jsxRoots} jsx roots, ${typeNotes.length} type notes`)
