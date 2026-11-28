#!/usr/bin/env node
// Extract a deterministic TypeScript/TSX migration IR for Rust porting.
// Usage: node rust/tools/ts2rust-extract.mjs --root <repo> --out <ir.json> <source-file>...
import fs from 'node:fs'
import path from 'node:path'
import { createRequire } from 'node:module'

const args = process.argv.slice(2)
function valueOf(flag, fallback) {
  const index = args.indexOf(flag)
  return index >= 0 ? args[index + 1] : fallback
}
const root = path.resolve(valueOf('--root', process.cwd()))
const oracleRequire = createRequire(path.join(root, 'package.json'))
const ts = oracleRequire('typescript')
const out = path.resolve(valueOf('--out', '-'))
const files = args.filter((x, i) => !x.startsWith('--') && args[i - 1] !== '--root' && args[i - 1] !== '--out')
if (files.length === 0) {
  console.error('no source files provided')
  process.exit(2)
}

const kind = node => ts.SyntaxKind[node.kind] ?? String(node.kind)
const text = (node, sf) => {
  try { return node.getText(sf) } catch { return '' }
}
const typeText = (node, sf) => node?.type ? text(node.type, sf) : null
const nameText = (node, sf) => node?.name ? text(node.name, sf) : null
const modifiers = node => (ts.canHaveModifiers(node) ? ts.getModifiers(node) ?? [] : []).map(x => kind(x))

function importClause(node, sf) {
  const clause = node.importClause
  if (!clause) return { sideEffectOnly: true }
  return {
    default: clause.name?.text ?? null,
    namespace: clause.namedBindings && ts.isNamespaceImport(clause.namedBindings) ? clause.namedBindings.name.text : null,
    named: clause.namedBindings && ts.isNamedImports(clause.namedBindings)
      ? clause.namedBindings.elements.map(x => ({ imported: x.propertyName?.text ?? x.name.text, local: x.name.text }))
      : [],
  }
}

function jsxAttributes(opening, sf) {
  const result = {}
  for (const attr of opening.attributes.properties) {
    if (ts.isJsxAttribute(attr)) result[text(attr.name, sf)] = attr.initializer ? text(attr.initializer, sf) : 'true'
    else if (ts.isJsxSpreadAttribute(attr)) result[`...${text(attr.expression, sf)}`] = 'spread'
  }
  return result
}

function jsxTree(node, sf) {
  if (ts.isJsxElement(node)) {
    return {
      type: 'element', tag: text(node.openingElement.tagName, sf), props: jsxAttributes(node.openingElement, sf),
      children: node.children.map(x => jsxTree(x, sf)).filter(Boolean),
    }
  }
  if (ts.isJsxSelfClosingElement(node)) return { type: 'element', tag: text(node.tagName, sf), props: jsxAttributes(node, sf), children: [] }
  if (ts.isJsxFragment(node)) return { type: 'fragment', children: node.children.map(x => jsxTree(x, sf)).filter(Boolean) }
  if (ts.isJsxExpression(node)) return { type: 'expression', text: node.expression ? text(node.expression, sf) : '' }
  if (ts.isJsxText(node)) {
    const value = node.getText(sf).replace(/\s+/g, ' ').trim()
    return value ? { type: 'text', text: value } : null
  }
  return null
}

function findJsx(node, sf, found) {
  if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node) || ts.isJsxFragment(node)) {
    found.push(jsxTree(node, sf))
    return
  }
  ts.forEachChild(node, child => findJsx(child, sf, found))
}

function params(node, sf) {
  return node.parameters.map(param => ({
    name: text(param.name, sf),
    type: typeText(param, sf),
    optional: Boolean(param.questionToken),
    variadic: Boolean(param.dotDotDotToken),
    default: param.initializer ? text(param.initializer, sf) : null,
  }))
}

function members(node, sf) {
  return node.members.map(member => {
    const base = { kind: kind(member), name: nameText(member, sf), modifiers: modifiers(member), type: typeText(member, sf), optional: Boolean(member.questionToken), readonly: modifiers(member).includes('ReadonlyKeyword') }
    if (ts.isMethodDeclaration(member) || ts.isFunctionDeclaration(member) || ts.isConstructorDeclaration(member) || ts.isGetAccessorDeclaration(member) || ts.isSetAccessorDeclaration(member)) {
      return { ...base, params: params(member, sf), returnType: typeText(member, sf), body: member.body ? text(member.body, sf) : null, async: modifiers(member).includes('AsyncKeyword') }
    }
    if (ts.isPropertyDeclaration(member) && member.initializer) base.initializer = text(member.initializer, sf)
    return base
  })
}

function extractFile(relative) {
  const absolute = path.resolve(root, relative)
  const source = fs.readFileSync(absolute, 'utf8')
  const isTsx = relative.endsWith('.tsx') || source.includes('</') || source.includes('/>')
  const sf = ts.createSourceFile(relative, source, ts.ScriptTarget.ES2022, true, isTsx ? ts.ScriptKind.TSX : ts.ScriptKind.TS)
  const file = { path: relative, bytes: Buffer.byteLength(source), lines: source.split('\n').length, imports: [], exports: [], declarations: [], jsxRoots: [] }
  for (const statement of sf.statements) {
    if (ts.isImportDeclaration(statement)) {
      file.imports.push({ module: statement.moduleSpecifier.text, clause: importClause(statement, sf), typeOnly: Boolean(statement.importClause?.isTypeOnly) })
      continue
    }
    const exported = modifiers(statement).includes('ExportKeyword') || Boolean(statement.modifiers?.some?.(x => x.kind === ts.SyntaxKind.ExportKeyword))
    const declaration = { kind: kind(statement), name: nameText(statement, sf), exported, modifiers: modifiers(statement), text: text(statement, sf) }
    if (ts.isInterfaceDeclaration(statement)) {
      Object.assign(declaration, { interfaceKind: 'interface', heritage: statement.heritageClauses?.map(x => text(x, sf)) ?? [], members: members(statement, sf) })
    } else if (ts.isTypeAliasDeclaration(statement)) {
      Object.assign(declaration, { aliasType: typeText(statement, sf) ?? text(statement.type, sf) })
    } else if (ts.isEnumDeclaration(statement)) {
      Object.assign(declaration, { enumMembers: statement.members.map(x => ({ name: nameText(x, sf), value: x.initializer ? text(x.initializer, sf) : null })) })
    } else if (ts.isFunctionDeclaration(statement)) {
      Object.assign(declaration, { params: params(statement, sf), returnType: typeText(statement, sf), body: statement.body ? text(statement.body, sf) : null, async: modifiers(statement).includes('AsyncKeyword') })
    } else if (ts.isClassDeclaration(statement)) {
      Object.assign(declaration, { heritage: statement.heritageClauses?.map(x => text(x, sf)) ?? [], members: members(statement, sf) })
    } else if (ts.isVariableStatement(statement)) {
      Object.assign(declaration, { variables: statement.declarationList.declarations.map(x => ({ name: text(x.name, sf), type: typeText(x, sf), initializer: x.initializer ? text(x.initializer, sf) : null })) })
    } else if (ts.isModuleDeclaration(statement)) {
      Object.assign(declaration, { moduleBody: statement.body ? text(statement.body, sf) : null })
    }
    file.declarations.push(declaration)
    if (exported) file.exports.push(declaration.name ?? declaration.kind)
  }
  findJsx(sf, sf, file.jsxRoots)
  return file
}

const ir = {
  schema: 'dsh-ts2rust-ir-v1',
  root,
  generatedAt: new Date().toISOString(),
  fileCount: files.length,
  files: files.map(extractFile),
}
const output = JSON.stringify(ir, null, 2)
if (out === '-' || out === process.cwd() + '/-') process.stdout.write(output)
else {
  fs.mkdirSync(path.dirname(out), { recursive: true })
  fs.writeFileSync(out, output)
  console.error(`wrote ${out}: ${ir.fileCount} files`)
}
