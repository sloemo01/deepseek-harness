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

const KIND_ALIAS_PREFERRED = {
  FirstAssignment: 'EqualsToken',
  FirstCompoundAssignment: 'PlusEqualsToken',
  FirstReservedWord: 'BreakKeyword',
  FirstKeyword: 'BreakKeyword',
  FirstFutureReservedWord: 'ImplementsKeyword',
  FirstTypeNode: 'TypePredicate',
  FirstPunctuation: 'OpenBraceToken',
  FirstToken: 'Unknown',
  FirstTriviaToken: 'SingleLineCommentTrivia',
  FirstLiteralToken: 'NumericLiteral',
  FirstTemplateToken: 'NoSubstitutionTemplateLiteral',
  FirstBinaryOperator: 'LessThanToken',
  FirstStatement: 'VariableStatement',
  FirstNode: 'QualifiedName',
  FirstJSDocNode: 'JSDocTypeExpression',
  FirstJSDocTagNode: 'JSDocTag',
  FirstContextualKeyword: 'AbstractKeyword',
}
const kind = node => {
  const value = ts.SyntaxKind[node.kind] ?? String(node.kind)
  return KIND_ALIAS_PREFERRED[value] ?? value
}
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
  const control = controlFlowInfo(expression, sf)
  const callable = inlineCallableInfo(expression, sf)
  const info = {
    kind: kind(expression),
    text: text(expression, sf),
    // A lowered control or callable tree owns the exact nested JSX positions.
    // Keep the legacy flat inventory only where no lowering exists, so consumers
    // never render the same node once from `jsx` and again from structure.
    jsx: control || callable ? [] : collectNestedJsx(expression, sf),
  }
  if (control) info.control = control
  if (callable) info.callable = callable
  return info
}

function variableDeclarationListInfo(list, sf) {
  return {
    kind: kind(list),
    declarationType: (list.flags & ts.NodeFlags.Const) ? 'const' : (list.flags & ts.NodeFlags.Let) ? 'let' : 'var',
    declarations: list.declarations.map(declaration => ({
      name: text(declaration.name, sf),
      type: typeText(declaration, sf),
      initializerKind: declaration.initializer ? kind(declaration.initializer) : null,
      initializer: expressionInfo(declaration.initializer, sf),
    })),
  }
}

function statementInfo(statement, sf) {
  const info = { kind: kind(statement), text: text(statement, sf) }
  if (ts.isVariableStatement(statement)) {
    info.declarationList = variableDeclarationListInfo(statement.declarationList, sf)
  } else if (ts.isReturnStatement(statement) || ts.isExpressionStatement(statement) || ts.isThrowStatement(statement)) {
    info.expression = expressionInfo(statement.expression, sf)
  } else if (ts.isIfStatement(statement)) {
    info.condition = expressionInfo(statement.expression, sf)
    info.thenStatement = statementInfo(statement.thenStatement, sf)
    info.elseStatement = statement.elseStatement ? statementInfo(statement.elseStatement, sf) : null
  } else if (ts.isBlock(statement)) {
    info.statements = statement.statements.map(child => statementInfo(child, sf))
  } else if (ts.isForStatement(statement)) {
    info.initializer = statement.initializer
      ? (ts.isVariableDeclarationList(statement.initializer) ? variableDeclarationListInfo(statement.initializer, sf) : expressionInfo(statement.initializer, sf))
      : null
    info.condition = expressionInfo(statement.condition, sf)
    info.incrementor = expressionInfo(statement.incrementor, sf)
    info.statement = statementInfo(statement.statement, sf)
  } else if (ts.isForInStatement(statement) || ts.isForOfStatement(statement)) {
    info.initializer = ts.isVariableDeclarationList(statement.initializer)
      ? variableDeclarationListInfo(statement.initializer, sf)
      : expressionInfo(statement.initializer, sf)
    info.expression = expressionInfo(statement.expression, sf)
    info.statement = statementInfo(statement.statement, sf)
  } else if (ts.isWhileStatement(statement) || ts.isDoStatement(statement)) {
    info.condition = expressionInfo(statement.expression, sf)
    info.statement = statementInfo(statement.statement, sf)
  } else if (ts.isSwitchStatement(statement)) {
    info.expression = expressionInfo(statement.expression, sf)
    info.clauses = statement.caseBlock.clauses.map(clause => ({
      kind: kind(clause),
      text: text(clause, sf),
      expression: ts.isCaseClause(clause) ? expressionInfo(clause.expression, sf) : null,
      statements: clause.statements.map(child => statementInfo(child, sf)),
    }))
  } else if (ts.isTryStatement(statement)) {
    info.block = statementInfo(statement.tryBlock, sf)
    info.catchClause = statement.catchClause ? {
      variableDeclaration: statement.catchClause.variableDeclaration ? text(statement.catchClause.variableDeclaration, sf) : null,
      block: statementInfo(statement.catchClause.block, sf),
    } : null
    info.finallyBlock = statement.finallyBlock ? statementInfo(statement.finallyBlock, sf) : null
  } else if (ts.isLabeledStatement(statement)) {
    info.label = text(statement.label, sf)
    info.statement = statementInfo(statement.statement, sf)
  }
  return info
}

function inlineCallableInfo(node, sf) {
  if (!(ts.isArrowFunction(node) || ts.isFunctionExpression(node))) return null
  const callable = {
    callableKind: kind(node),
    params: params(node, sf),
    returnType: typeText(node, sf),
    async: modifiers(node).includes('AsyncKeyword'),
    typeParameters: typeParameters(node, sf),
    bodyKind: kind(node.body),
    bodyText: text(node.body, sf),
  }
  if (ts.isBlock(node.body)) callable.statements = node.body.statements.map(statement => statementInfo(statement, sf))
  else callable.expression = expressionInfo(node.body, sf)
  return callable
}

function mapCallbackInfo(callbackNode, sf) {
  const callable = inlineCallableInfo(callbackNode, sf)
  if (callable) return { kind: kind(callbackNode), text: text(callbackNode, sf), ...callable }
  return { kind: kind(callbackNode), text: text(callbackNode, sf) }
}

function mapControlInfo(expression, sf) {
  if (!ts.isCallExpression(expression) || expression.arguments.length === 0) return null
  const callee = expression.expression
  if (!ts.isPropertyAccessExpression(callee) || callee.name.text !== 'map') return null
  return {
    type: 'map',
    subject: expressionInfo(callee.expression, sf),
    callback: mapCallbackInfo(expression.arguments[0], sf),
  }
}

function controlFlowInfo(expression, sf) {
  if (ts.isConditionalExpression(expression)) {
    return {
      type: 'conditional',
      condition: expressionInfo(expression.condition, sf),
      whenTrue: expressionInfo(expression.whenTrue, sf),
      whenFalse: expressionInfo(expression.whenFalse, sf),
    }
  }
  if (ts.isBinaryExpression(expression) && [
    ts.SyntaxKind.AmpersandAmpersandToken,
    ts.SyntaxKind.BarBarToken,
    ts.SyntaxKind.QuestionQuestionToken,
  ].includes(expression.operatorToken.kind)) {
    return {
      type: 'logical',
      operator: text(expression.operatorToken, sf),
      operatorKind: kind(expression.operatorToken),
      left: expressionInfo(expression.left, sf),
      right: expressionInfo(expression.right, sf),
    }
  }
  if (ts.isParenthesizedExpression(expression)) {
    return { type: 'parenthesized', expression: expressionInfo(expression.expression, sf) }
  }
  return mapControlInfo(expression, sf)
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
      ...(expressionInfo(node.expression, sf) ?? { kind: null, text: '', jsx: [] }),
    }
  }
  if (ts.isJsxText(node)) {
    const rawText = node.getText(sf)
    const value = rawText.replace(/\s+/g, ' ').trim()
    return rawText ? { type: 'text', text: value, rawText } : null
  }
  return null
}

function positionInfo(node, sf) {
  const start = node.getStart(sf)
  const position = sf.getLineAndCharacterOfPosition(start)
  return { start, end: node.getEnd(), line: position.line + 1, character: position.character + 1 }
}

function isFunctionBoundary(node) {
  return ts.isArrowFunction(node) || ts.isFunctionExpression(node) || ts.isFunctionDeclaration(node)
    || ts.isMethodDeclaration(node) || ts.isConstructorDeclaration(node)
    || ts.isGetAccessorDeclaration(node) || ts.isSetAccessorDeclaration(node)
}

function inferredCallableName(node, sf) {
  if (node.name) return text(node.name, sf)
  const parent = node.parent
  if (parent && ts.isVariableDeclaration(parent) && parent.initializer === node) return text(parent.name, sf)
  if (parent && ts.isPropertyAssignment(parent) && parent.initializer === node) return text(parent.name, sf)
  return null
}

function functionChain(node, sf) {
  const chain = []
  for (let current = node.parent; current; current = current.parent) {
    if (!isFunctionBoundary(current)) continue
    chain.push({
      kind: kind(current),
      name: inferredCallableName(current, sf),
      position: positionInfo(current, sf),
    })
  }
  return chain
}

function withinNode(node, ancestor) {
  for (let current = node; current; current = current.parent) {
    if (current === ancestor) return true
  }
  return false
}

function controlAncestors(node, sf) {
  const ancestors = []
  for (let child = node, current = node.parent; current && !isFunctionBoundary(current); child = current, current = current.parent) {
    if (ts.isReturnStatement(current)) {
      ancestors.push({ type: 'return', position: positionInfo(current, sf) })
    } else if (ts.isIfStatement(current)) {
      ancestors.push({
        type: 'if',
        branch: withinNode(node, current.thenStatement) ? 'then' : current.elseStatement && withinNode(node, current.elseStatement) ? 'else' : 'condition',
        condition: text(current.expression, sf),
        position: positionInfo(current, sf),
      })
    } else if (ts.isConditionalExpression(current)) {
      ancestors.push({
        type: 'conditional',
        branch: withinNode(node, current.whenTrue) ? 'whenTrue' : withinNode(node, current.whenFalse) ? 'whenFalse' : 'condition',
        condition: text(current.condition, sf),
        position: positionInfo(current, sf),
      })
    } else if (ts.isBinaryExpression(current) && [
      ts.SyntaxKind.AmpersandAmpersandToken,
      ts.SyntaxKind.BarBarToken,
      ts.SyntaxKind.QuestionQuestionToken,
    ].includes(current.operatorToken.kind)) {
      ancestors.push({
        type: 'logical',
        operator: text(current.operatorToken, sf),
        branch: withinNode(node, current.left) ? 'left' : withinNode(node, current.right) ? 'right' : 'unknown',
        position: positionInfo(current, sf),
      })
    } else if (ts.isVariableDeclaration(current) && current.initializer === child) {
      ancestors.push({ type: 'variable', name: text(current.name, sf), position: positionInfo(current, sf) })
    } else if ((ts.isForStatement(current) || ts.isForInStatement(current) || ts.isForOfStatement(current) || ts.isWhileStatement(current) || ts.isDoStatement(current)) && withinNode(node, current.statement)) {
      ancestors.push({ type: 'loop', kind: kind(current), position: positionInfo(current, sf) })
    }
  }
  return ancestors.reverse()
}

function findJsx(node, sf, found) {
  if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node) || ts.isJsxFragment(node)) {
    const tree = jsxTree(node, sf)
    tree.position = positionInfo(node, sf)
    tree.functionChain = functionChain(node, sf)
    tree.controlAncestors = controlAncestors(node, sf)
    found.push(tree)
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
  schema: 'dsh-ts2rust-ir-v3',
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
