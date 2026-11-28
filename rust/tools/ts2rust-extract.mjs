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
const declarationKind = node => ts.isVariableStatement(node) ? 'VariableStatement' : kind(node)
const text = (node, sf) => {
  try { return node.getText(sf) } catch { return '' }
}
const typeText = (node, sf) => node?.type ? text(node.type, sf) : null
const nameText = (node, sf) => node?.name ? text(node.name, sf) : null
const modifiers = node => (ts.canHaveModifiers(node) ? ts.getModifiers(node) ?? [] : []).map(x => kind(x))
const decorators = (node, sf) => (typeof ts.getDecorators === 'function' ? ts.getDecorators(node) ?? [] : []).map(x => text(x, sf))

function typeParameters(node, sf) {
  return (node.typeParameters ?? []).map(param => ({
    name: text(param.name, sf),
    constraint: param.constraint ? text(param.constraint, sf) : null,
    default: param.default ? text(param.default, sf) : null,
  }))
}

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

function collectNestedJsx(expression, sf) {
  const found = []
  if (!expression) return found
  const visit = node => {
    if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node) || ts.isJsxFragment(node)) {
      found.push(jsxTree(node, sf))
      return
    }
    ts.forEachChild(node, visit)
  }
  visit(expression)
  return found
}

function expressionInfo(expression, sf) {
  if (!expression) return null
  return {
    kind: kind(expression),
    text: text(expression, sf),
    jsx: collectNestedJsx(expression, sf),
  }
}

function jsxAttributes(opening, sf) {
  const props = {}
  const ordered = []
  for (const attr of opening.attributes.properties) {
    if (ts.isJsxAttribute(attr)) {
      const name = text(attr.name, sf)
      const initializer = attr.initializer ?? null
      props[name] = initializer ? text(initializer, sf) : 'true'
      ordered.push({
        type: 'attribute',
        name,
        text: initializer ? text(initializer, sf) : 'true',
        valueKind: initializer ? kind(initializer) : 'true',
        expression: initializer && ts.isJsxExpression(initializer) ? expressionInfo(initializer.expression, sf) : null,
      })
    } else if (ts.isJsxSpreadAttribute(attr)) {
      const name = `...${text(attr.expression, sf)}`
      props[name] = 'spread'
      ordered.push({ type: 'spread', name, expression: expressionInfo(attr.expression, sf) })
    }
  }
  return { props, ordered }
}

function jsxTree(node, sf) {
  if (ts.isJsxElement(node)) {
    const attributes = jsxAttributes(node.openingElement, sf)
    return {
      type: 'element', tag: text(node.openingElement.tagName, sf), props: attributes.props, orderedProps: attributes.ordered,
      children: node.children.map(x => jsxTree(x, sf)).filter(Boolean),
    }
  }
  if (ts.isJsxSelfClosingElement(node)) {
    const attributes = jsxAttributes(node, sf)
    return { type: 'element', tag: text(node.tagName, sf), props: attributes.props, orderedProps: attributes.ordered, children: [] }
  }
  if (ts.isJsxFragment(node)) return { type: 'fragment', children: node.children.map(x => jsxTree(x, sf)).filter(Boolean) }
  if (ts.isJsxExpression(node)) {
    return {
      type: 'expression',
      kind: node.expression ? kind(node.expression) : null,
      text: node.expression ? text(node.expression, sf) : '',
      jsx: collectNestedJsx(node.expression, sf),
    }
  }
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

function functionLikeInfo(node, sf) {
  return {
    params: params(node, sf),
    returnType: typeText(node, sf),
    body: node.body ? text(node.body, sf) : null,
    async: modifiers(node).includes('AsyncKeyword'),
    typeParameters: typeParameters(node, sf),
  }
}

function callableInitializer(node, sf) {
  if (!node || !(ts.isArrowFunction(node) || ts.isFunctionExpression(node))) return null
  return { callableKind: kind(node), ...functionLikeInfo(node, sf) }
}

function objectLiteralInfo(node, sf) {
  if (!node || !ts.isObjectLiteralExpression(node)) return null
  return node.properties.map(property => {
    const base = { kind: kind(property), name: nameText(property, sf), text: text(property, sf) }
    if (ts.isMethodDeclaration(property)) return { ...base, callable: { callableKind: kind(property), ...functionLikeInfo(property, sf) } }
    if (ts.isPropertyAssignment(property) || ts.isShorthandPropertyAssignment(property)) {
      const initializer = ts.isPropertyAssignment(property) ? property.initializer : null
      return {
        ...base,
        initializer: initializer ? text(initializer, sf) : null,
        initializerKind: initializer ? kind(initializer) : null,
        callable: callableInitializer(initializer, sf),
      }
    }
    return base
  })
}

function variableDeclarator(node, sf) {
  const callable = callableInitializer(node.initializer, sf)
  return {
    name: text(node.name, sf),
    type: typeText(node, sf),
    initializer: node.initializer ? text(node.initializer, sf) : null,
    initializerKind: node.initializer ? kind(node.initializer) : null,
    callable,
    objectLiteral: objectLiteralInfo(node.initializer, sf),
  }
}

function members(node, sf) {
  return node.members.map(member => {
    const base = {
      kind: kind(member),
      name: nameText(member, sf),
      modifiers: modifiers(member),
      decorators: decorators(member, sf),
      type: typeText(member, sf),
      optional: Boolean(member.questionToken),
      readonly: modifiers(member).includes('ReadonlyKeyword'),
    }
    if (
      ts.isMethodDeclaration(member) || ts.isMethodSignature(member) || ts.isFunctionDeclaration(member) ||
      ts.isConstructorDeclaration(member) || ts.isGetAccessorDeclaration(member) || ts.isSetAccessorDeclaration(member)
    ) {
      return { ...base, ...functionLikeInfo(member, sf) }
    }
    if (ts.isIndexSignatureDeclaration(member)) {
      return { ...base, params: params(member, sf) }
    }
    if ((ts.isPropertyDeclaration(member) || ts.isPropertySignature(member)) && member.initializer) {
      base.initializer = text(member.initializer, sf)
      base.initializerKind = kind(member.initializer)
      base.callable = callableInitializer(member.initializer, sf)
    }
    return base
  })
}

function parseDiagnostics(sf) {
  return (sf.parseDiagnostics ?? []).map(diagnostic => {
    const position = sf.getLineAndCharacterOfPosition(diagnostic.start ?? 0)
    return {
      line: position.line + 1,
      character: position.character + 1,
      code: diagnostic.code,
      message: ts.flattenDiagnosticMessageText(diagnostic.messageText, ' '),
    }
  })
}

function exportDetails(statement, declaration, exported, sf) {
  if (!exported) return []
  if (declaration.variables) {
    return declaration.variables.map(variable => ({ name: variable.name, kind: 'VariableDeclaration', default: false }))
  }
  if (ts.isExportAssignment(statement)) {
    return [{ name: text(statement.expression, sf), kind: 'ExportAssignment', default: true }]
  }
  return [{ name: declaration.name ?? declaration.kind, kind: declaration.kind, default: modifiers(statement).includes('DefaultKeyword') }]
}

function extractFile(relative) {
  const absolute = path.resolve(root, relative)
  const source = fs.readFileSync(absolute, 'utf8')
  const scriptKind = relative.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS
  const sf = ts.createSourceFile(relative, source, ts.ScriptTarget.ES2022, true, scriptKind)
  const file = {
    path: relative,
    bytes: Buffer.byteLength(source),
    lines: source.split('\n').length,
    parseDiagnostics: parseDiagnostics(sf),
    imports: [],
    exports: [],
    exportDetails: [],
    declarations: [],
    jsxRoots: [],
  }
  for (const statement of sf.statements) {
    if (ts.isImportDeclaration(statement)) {
      file.imports.push({ module: statement.moduleSpecifier.text, clause: importClause(statement, sf), typeOnly: Boolean(statement.importClause?.isTypeOnly) })
      continue
    }
    const exported = modifiers(statement).includes('ExportKeyword') || Boolean(statement.modifiers?.some?.(x => x.kind === ts.SyntaxKind.ExportKeyword))
    const declaration = {
      kind: declarationKind(statement),
      name: nameText(statement, sf),
      exported,
      modifiers: modifiers(statement),
      decorators: decorators(statement, sf),
      typeParameters: typeParameters(statement, sf),
      text: text(statement, sf),
    }
    if (ts.isInterfaceDeclaration(statement)) {
      Object.assign(declaration, { interfaceKind: 'interface', heritage: statement.heritageClauses?.map(x => text(x, sf)) ?? [], members: members(statement, sf) })
    } else if (ts.isTypeAliasDeclaration(statement)) {
      Object.assign(declaration, { aliasType: typeText(statement, sf) ?? text(statement.type, sf) })
    } else if (ts.isEnumDeclaration(statement)) {
      Object.assign(declaration, { enumMembers: statement.members.map(x => ({ name: nameText(x, sf), value: x.initializer ? text(x.initializer, sf) : null })) })
    } else if (ts.isFunctionDeclaration(statement)) {
      Object.assign(declaration, functionLikeInfo(statement, sf))
    } else if (ts.isClassDeclaration(statement)) {
      Object.assign(declaration, { heritage: statement.heritageClauses?.map(x => text(x, sf)) ?? [], members: members(statement, sf) })
    } else if (ts.isVariableStatement(statement)) {
      Object.assign(declaration, {
        declarationType: (statement.declarationList.flags & ts.NodeFlags.Const) ? 'const' : (statement.declarationList.flags & ts.NodeFlags.Let) ? 'let' : 'var',
        variables: statement.declarationList.declarations.map(x => variableDeclarator(x, sf)),
      })
    } else if (ts.isModuleDeclaration(statement)) {
      Object.assign(declaration, { moduleBody: statement.body ? text(statement.body, sf) : null })
    } else if (ts.isExportDeclaration(statement)) {
      Object.assign(declaration, {
        module: statement.moduleSpecifier ? statement.moduleSpecifier.text : null,
        typeOnly: Boolean(statement.isTypeOnly),
        exportClause: statement.exportClause ? text(statement.exportClause, sf) : null,
      })
    } else if (ts.isExportAssignment(statement)) {
      Object.assign(declaration, { expression: text(statement.expression, sf) })
    }
    file.declarations.push(declaration)
    const details = exportDetails(statement, declaration, exported, sf)
    file.exportDetails.push(...details)
    file.exports.push(...details.map(x => x.name))
  }
  findJsx(sf, sf, file.jsxRoots)
  return file
}

const ir = {
  schema: 'dsh-ts2rust-ir-v2',
  root,
  fileCount: files.length,
  files: files.map(extractFile),
}
const output = JSON.stringify(ir, null, 2) + '\n'
if (out === '-' || out === process.cwd() + '/-') process.stdout.write(output)
else {
  fs.mkdirSync(path.dirname(out), { recursive: true })
  fs.writeFileSync(out, output)
  console.error(`wrote ${out}: ${ir.fileCount} files`)
}
