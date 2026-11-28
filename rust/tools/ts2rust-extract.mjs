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

function expressionEventHandlers(expression, sf) {
  const found = []
  if (!expression) return found
  const visit = node => {
    if ((ts.isPropertyAssignment(node) || ts.isShorthandPropertyAssignment(node) || ts.isMethodDeclaration(node)) && node.name) {
      const name = text(node.name, sf)
      if (/^on[A-Z]/.test(name)) {
        const initializer = ts.isPropertyAssignment(node) ? node.initializer : null
        found.push({
          property: name,
          event: name.slice(2),
          kind: kind(node),
          handlerKind: initializer ? kind(initializer) : null,
          handler: initializer ? text(initializer, sf) : ts.isShorthandPropertyAssignment(node) ? name : text(node, sf),
          line: lineNumber(node, sf),
        })
      }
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
    eventHandlers: expressionEventHandlers(expression, sf),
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

const CONTROLLED_ATTRIBUTE_NAMES = new Set(['value', 'checked', 'selected', 'defaultValue', 'defaultChecked'])
const TIMER_NAMES = new Set(['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'requestAnimationFrame', 'cancelAnimationFrame'])
const SUBSCRIPTION_NAMES = new Set(['addEventListener', 'removeEventListener', 'subscribe', 'unsubscribe', 'observe', 'unobserve', 'disconnect'])
const OBSERVER_NAMES = new Set(['ResizeObserver', 'MutationObserver', 'IntersectionObserver', 'PerformanceObserver'])
const FOCUS_SCROLL_NAMES = new Set(['focus', 'blur', 'scrollTo', 'scrollBy', 'scrollIntoView'])

function lineNumber(node, sf) {
  return sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1
}

function calleeDetails(expression, sf) {
  if (ts.isIdentifier(expression)) return { callee: expression.text, operation: expression.text, receiver: null }
  if (ts.isPropertyAccessExpression(expression)) {
    return { callee: text(expression, sf), operation: expression.name.text, receiver: text(expression.expression, sf) }
  }
  return { callee: text(expression, sf), operation: text(expression, sf), receiver: null }
}

function bindingName(node, sf) {
  let current = node.parent
  while (current) {
    if (ts.isVariableDeclaration(current) || ts.isPropertyAssignment(current) || ts.isParameter(current)) return text(current.name, sf)
    if (ts.isBinaryExpression(current) && current.operatorToken.kind === ts.SyntaxKind.EqualsToken) return text(current.left, sf)
    current = current.parent
  }
  return null
}

function inNestedFunction(node, root) {
  let current = node.parent
  while (current && current !== root) {
    if (
      ts.isArrowFunction(current) || ts.isFunctionExpression(current) || ts.isFunctionDeclaration(current) ||
      ts.isMethodDeclaration(current) || ts.isGetAccessorDeclaration(current) || ts.isSetAccessorDeclaration(current)
    ) return true
    current = current.parent
  }
  return false
}

function dependencyInfo(call, sf) {
  const dependency = call.arguments[1]
  if (!dependency) return null
  return {
    text: text(dependency, sf),
    elements: ts.isArrayLiteralExpression(dependency) ? dependency.elements.map(x => text(x, sf)) : null,
  }
}

function returnsCleanup(functionNode) {
  if (!functionNode || !functionNode.body) return false
  let found = false
  const visit = node => {
    if (found) return
    if (node !== functionNode && (
      ts.isArrowFunction(node) || ts.isFunctionExpression(node) || ts.isFunctionDeclaration(node) || ts.isMethodDeclaration(node)
    )) return
    if (ts.isReturnStatement(node) && node.expression && (ts.isArrowFunction(node.expression) || ts.isFunctionExpression(node.expression))) {
      found = true
      return
    }
    ts.forEachChild(node, visit)
  }
  visit(functionNode.body)
  return found
}

function collectBehavior(rootNode, sf, skipFunctionBodies = false) {
  const behavior = {
    hooks: [],
    refs: [],
    timers: [],
    subscriptions: [],
    focusScroll: [],
    nestedComponents: [],
  }
  const root = rootNode?.body ?? rootNode
  if (!root) return behavior
  const visit = node => {
    if (skipFunctionBodies && node !== root && (
      ts.isArrowFunction(node) || ts.isFunctionExpression(node) || ts.isFunctionDeclaration(node) ||
      ts.isMethodDeclaration(node) || ts.isGetAccessorDeclaration(node) || ts.isSetAccessorDeclaration(node) || ts.isConstructorDeclaration(node) ||
      ts.isPropertyDeclaration(node)
    )) return
    if (!skipFunctionBodies && node !== rootNode && ts.isFunctionDeclaration(node) && node.name && /^[A-Z]/.test(node.name.text)) {
      const jsxRoots = []
      findJsx(node, sf, jsxRoots)
      if (jsxRoots.length > 0 || /ReactNode|JSX\.Element|ReactElement/.test(typeText(node, sf) ?? '')) {
        behavior.nestedComponents.push({ name: node.name.text, kind: 'FunctionDeclaration', line: lineNumber(node, sf), jsxRootCount: jsxRoots.length })
      }
    }
    if (!skipFunctionBodies && ts.isVariableDeclaration(node) && /^[A-Z]/.test(text(node.name, sf)) && node.initializer && (ts.isArrowFunction(node.initializer) || ts.isFunctionExpression(node.initializer))) {
      const jsxRoots = []
      findJsx(node.initializer, sf, jsxRoots)
      if (jsxRoots.length > 0 || /ReactNode|JSX\.Element|ReactElement/.test(typeText(node.initializer, sf) ?? '')) {
        behavior.nestedComponents.push({ name: text(node.name, sf), kind: kind(node.initializer), line: lineNumber(node, sf), jsxRootCount: jsxRoots.length })
      }
    }
    if (ts.isCallExpression(node)) {
      const details = calleeDetails(node.expression, sf)
      const base = {
        operation: details.operation,
        callee: details.callee,
        receiver: details.receiver,
        binding: bindingName(node, sf),
        arguments: node.arguments.map(x => text(x, sf)),
        line: lineNumber(node, sf),
        inNestedFunction: inNestedFunction(node, rootNode),
      }
      if (details.operation === 'use' || /^use[A-Z0-9]/.test(details.operation)) {
        const hook = {
          ...base,
          name: details.operation,
          initial: ['useState', 'useRef', 'use'].includes(details.operation) && node.arguments[0] ? text(node.arguments[0], sf) : null,
          dependencies: ['useEffect', 'useLayoutEffect', 'useMemo', 'useCallback'].includes(details.operation) ? dependencyInfo(node, sf) : null,
          cleanup: ['useEffect', 'useLayoutEffect'].includes(details.operation) ? returnsCleanup(node.arguments[0]) : null,
        }
        behavior.hooks.push(hook)
        if (details.operation === 'useRef') behavior.refs.push({ kind: 'useRef', binding: hook.binding, initial: hook.initial, line: hook.line, inNestedFunction: hook.inNestedFunction })
      }
      if (details.operation === 'createRef') {
        behavior.refs.push({ kind: 'createRef', binding: base.binding, initial: node.arguments[0] ? text(node.arguments[0], sf) : null, line: base.line, inNestedFunction: base.inNestedFunction })
      }
      if (TIMER_NAMES.has(details.operation)) behavior.timers.push(base)
      if (SUBSCRIPTION_NAMES.has(details.operation)) behavior.subscriptions.push(base)
      if (FOCUS_SCROLL_NAMES.has(details.operation)) behavior.focusScroll.push(base)
    }
    if (ts.isNewExpression(node)) {
      const details = calleeDetails(node.expression, sf)
      if (OBSERVER_NAMES.has(details.operation)) {
        behavior.subscriptions.push({
          operation: details.operation,
          callee: details.callee,
          receiver: details.receiver,
          binding: bindingName(node, sf),
          arguments: (node.arguments ?? []).map(x => text(x, sf)),
          line: lineNumber(node, sf),
          inNestedFunction: inNestedFunction(node, rootNode),
          construction: true,
        })
      }
    }
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken && ts.isPropertyAccessExpression(node.left)) {
      const property = node.left.name.text
      if (property === 'scrollLeft' || property === 'scrollTop') {
        behavior.focusScroll.push({
          operation: `${property}=`,
          callee: text(node.left, sf),
          receiver: text(node.left.expression, sf),
          binding: null,
          arguments: [text(node.right, sf)],
          line: lineNumber(node, sf),
          inNestedFunction: inNestedFunction(node, rootNode),
          assignment: true,
        })
      }
    }
    ts.forEachChild(node, visit)
  }
  visit(root)
  return behavior
}

function behaviorInfo(functionNode, sf) {
  return collectBehavior(functionNode, sf, false)
}

function topLevelBehaviorInfo(sf) {
  return collectBehavior(sf, sf, true)
}

function jsxAttributes(opening, sf) {
  const props = {}
  const ordered = []
  for (const attr of opening.attributes.properties) {
    if (ts.isJsxAttribute(attr)) {
      const name = text(attr.name, sf)
      const initializer = attr.initializer ?? null
      props[name] = initializer ? text(initializer, sf) : 'true'
      const behaviorRole = /^on[A-Z]/.test(name) ? 'event-handler'
        : name === 'ref' ? 'ref'
        : CONTROLLED_ATTRIBUTE_NAMES.has(name) ? 'controlled-attribute'
        : null
      ordered.push({
        type: 'attribute',
        name,
        text: initializer ? text(initializer, sf) : 'true',
        valueKind: initializer ? kind(initializer) : 'true',
        behaviorRole,
        event: behaviorRole === 'event-handler' ? name.slice(2) : null,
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

function jsxElementBehavior(tag, attributes) {
  const eventHandlers = attributes.ordered.filter(x => x.behaviorRole === 'event-handler').map(x => ({
    attribute: x.name,
    event: x.event,
    expression: x.expression,
  }))
  const nestedEventHandlers = attributes.ordered.flatMap(x => x.expression?.eventHandlers ?? [])
  const refs = attributes.ordered.filter(x => x.behaviorRole === 'ref').map(x => ({ attribute: x.name, expression: x.expression }))
  const controlledAttributes = attributes.ordered.filter(x => x.behaviorRole === 'controlled-attribute').map(x => ({
    attribute: x.name,
    expression: x.expression,
    text: x.text,
  }))
  return {
    componentBoundary: /^[A-Z]/.test(tag),
    eventHandlers,
    nestedEventHandlers,
    refs,
    controlledAttributes,
    controlled: controlledAttributes.length > 0 && eventHandlers.some(x => ['Change', 'Input', 'Select'].includes(x.event)),
  }
}

function jsxTree(node, sf) {
  if (ts.isJsxElement(node)) {
    const attributes = jsxAttributes(node.openingElement, sf)
    const tag = text(node.openingElement.tagName, sf)
    return {
      type: 'element', tag, props: attributes.props, orderedProps: attributes.ordered, behavior: jsxElementBehavior(tag, attributes),
      children: node.children.map(x => jsxTree(x, sf)).filter(Boolean),
    }
  }
  if (ts.isJsxSelfClosingElement(node)) {
    const attributes = jsxAttributes(node, sf)
    const tag = text(node.tagName, sf)
    return { type: 'element', tag, props: attributes.props, orderedProps: attributes.ordered, behavior: jsxElementBehavior(tag, attributes), children: [] }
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
    behavior: behaviorInfo(node, sf),
    async: modifiers(node).includes('AsyncKeyword'),
    typeParameters: typeParameters(node, sf),
  }
}

function unwrappedCallableInitializer(node, sf) {
  if (!node) return { callable: null, wrappers: [] }
  if (ts.isArrowFunction(node) || ts.isFunctionExpression(node)) return { callable: node, wrappers: [] }
  if (!ts.isCallExpression(node)) return { callable: null, wrappers: [] }
  const details = calleeDetails(node.expression, sf)
  if (!['memo', 'forwardRef'].includes(details.operation)) return { callable: null, wrappers: [] }
  const inner = node.arguments[0] ? unwrappedCallableInitializer(node.arguments[0], sf) : { callable: null, wrappers: [] }
  return {
    callable: inner.callable,
    wrappers: [{
      name: details.operation,
      callee: details.callee,
      arguments: node.arguments.map(x => text(x, sf)),
    }, ...inner.wrappers],
  }
}

function callableInitializer(node, sf) {
  const unwrapped = unwrappedCallableInitializer(node, sf)
  if (!unwrapped.callable) return null
  return {
    callableKind: kind(unwrapped.callable),
    initializerKind: kind(node),
    wrappers: unwrapped.wrappers,
    ...functionLikeInfo(unwrapped.callable, sf),
  }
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

function expressionNestedJsx(expression) {
  const found = []
  const visitValue = value => {
    if (!value || typeof value !== 'object') return
    if (Array.isArray(value)) {
      for (const child of value) visitValue(child)
      return
    }
    if (Array.isArray(value.jsx)) found.push(...value.jsx.filter(Boolean))
    for (const [key, child] of Object.entries(value)) {
      if (key !== 'jsx' && child && typeof child === 'object') visitValue(child)
    }
  }
  visitValue(expression)
  return found
}

function summarizeJsxTrees(roots) {
  const summary = { eventHandlers: 0, refs: 0, controlledAttributes: 0, controlledElements: 0, componentBoundaries: [] }
  const seenBoundaries = new Set()
  const visit = node => {
    if (!node) return
    if (node.type === 'element') {
      summary.eventHandlers += (node.behavior?.eventHandlers?.length ?? 0) + (node.behavior?.nestedEventHandlers?.length ?? 0)
      summary.refs += node.behavior?.refs?.length ?? 0
      summary.controlledAttributes += node.behavior?.controlledAttributes?.length ?? 0
      if (node.behavior?.controlled) summary.controlledElements += 1
      if (node.behavior?.componentBoundary && !seenBoundaries.has(node.tag)) {
        seenBoundaries.add(node.tag)
        summary.componentBoundaries.push(node.tag)
      }
    }
    for (const child of node.children ?? []) visit(child)
    if (node.type === 'expression') for (const nested of expressionNestedJsx(node)) visit(nested)
    for (const prop of node.orderedProps ?? []) {
      for (const nested of expressionNestedJsx(prop.expression)) visit(nested)
    }
  }
  for (const root of roots) visit(root)
  return summary
}

function componentCandidate(name, callable, sourceNode, exported, declarationKind, sf) {
  if (!name || !/^[A-Z]/.test(name)) return null
  const jsxRoots = []
  findJsx(sourceNode, sf, jsxRoots)
  const reactReturn = /ReactNode|JSX\.Element|ReactElement/.test(callable.returnType ?? '')
  if (jsxRoots.length === 0 && !reactReturn) return null
  return {
    name,
    exported,
    declarationKind,
    componentType: 'function',
    params: callable.params ?? [],
    returnType: callable.returnType ?? null,
    wrappers: callable.wrappers ?? [],
    behavior: callable.behavior ?? behaviorInfo(sourceNode, sf),
    jsxRoots,
    jsxSummary: summarizeJsxTrees(jsxRoots),
  }
}

function emptyBehavior() {
  return { hooks: [], refs: [], timers: [], subscriptions: [], focusScroll: [], nestedComponents: [] }
}

function mergeMemberBehavior(memberBehavior) {
  const merged = emptyBehavior()
  for (const member of memberBehavior) {
    for (const key of Object.keys(merged)) {
      for (const entry of member.behavior?.[key] ?? []) merged[key].push({ ...entry, member: member.name })
    }
  }
  return merged
}

function classRefFields(statement, sf) {
  const refs = []
  for (const member of statement.members) {
    if (!ts.isPropertyDeclaration(member) || !member.initializer) continue
    const visit = node => {
      if (ts.isCallExpression(node)) {
        const details = calleeDetails(node.expression, sf)
        if (details.operation === 'createRef') {
          refs.push({
            kind: 'createRef',
            binding: nameText(member, sf),
            initial: node.arguments[0] ? text(node.arguments[0], sf) : null,
            line: lineNumber(node, sf),
            inNestedFunction: false,
            classField: true,
          })
        }
      }
      ts.forEachChild(node, visit)
    }
    visit(member.initializer)
  }
  return refs
}

function classComponentEntry(statement, declaration, sf) {
  const name = declaration.name
  if (!name || !/^[A-Z]/.test(name)) return null
  const heritage = declaration.heritage ?? []
  const reactComponent = heritage.some(x => /(?:^|\.)(?:Pure)?Component\b/.test(x))
  const renderMember = declaration.members?.find(x => x.name === 'render' && ['MethodDeclaration', 'MethodSignature'].includes(x.kind))
  const renderNode = statement.members.find(x => ts.isMethodDeclaration(x) && nameText(x, sf) === 'render')
  const jsxRoots = []
  if (renderNode) findJsx(renderNode, sf, jsxRoots)
  if (!reactComponent && jsxRoots.length === 0) return null
  const memberBehavior = (declaration.members ?? [])
    .filter(x => x.behavior && Object.values(x.behavior).some(entries => entries.length > 0))
    .map(x => ({ name: x.name ?? x.kind, kind: x.kind, behavior: x.behavior }))
  const behavior = mergeMemberBehavior(memberBehavior)
  behavior.refs.unshift(...classRefFields(statement, sf))
  return {
    name,
    exported: declaration.exported,
    declarationKind: declaration.kind,
    componentType: 'class',
    heritage,
    params: renderMember?.params ?? [],
    returnType: renderMember?.returnType ?? null,
    wrappers: [],
    behavior,
    memberBehavior,
    fields: (declaration.members ?? []).filter(x => x.kind === 'PropertyDeclaration').map(x => ({
      name: x.name,
      type: x.type ?? null,
      initializer: x.initializer ?? null,
      modifiers: x.modifiers ?? [],
      readonly: x.readonly ?? false,
    })),
    lifecycle: (declaration.members ?? []).filter(x => [
      'componentDidMount', 'componentDidUpdate', 'componentWillUnmount', 'getSnapshotBeforeUpdate', 'shouldComponentUpdate',
    ].includes(x.name)).map(x => x.name),
    jsxRoots,
    jsxSummary: summarizeJsxTrees(jsxRoots),
  }
}

function componentFactories(sf) {
  const factories = new Map()
  for (const statement of sf.statements) {
    if (!ts.isFunctionDeclaration(statement) || !statement.name) continue
    const returnType = typeText(statement, sf) ?? ''
    if (/=>\s*(?:React\.)?(?:JSX\.Element|ReactNode|ReactElement)\b/.test(returnType)) factories.set(statement.name.text, statement)
  }
  return factories
}

function factoryComponentEntry(name, variable, exported, factories, sf) {
  if (!/^[A-Z]/.test(name) || !variable.initializer || !ts.isCallExpression(variable.initializer)) return null
  const details = calleeDetails(variable.initializer.expression, sf)
  const factory = factories.get(details.operation)
  if (!factory) return null
  const callable = { params: [], returnType: typeText(factory, sf), behavior: behaviorInfo(factory, sf), wrappers: [] }
  const entry = componentCandidate(name, callable, factory, exported, 'FactoryProducedComponent', sf)
  if (!entry) return null
  entry.componentType = 'factory-produced-function'
  entry.factory = {
    callee: details.callee,
    arguments: variable.initializer.arguments.map(x => text(x, sf)),
    returnType: typeText(factory, sf),
    note: 'params are intentionally not equated with factory arguments; convert the factory invocation before the produced component props',
  }
  return entry
}

function componentEntries(statement, declaration, sf, factories) {
  const entries = []
  if (ts.isClassDeclaration(statement)) {
    const entry = classComponentEntry(statement, declaration, sf)
    if (entry) entries.push(entry)
  }
  if (ts.isFunctionDeclaration(statement)) {
    const entry = componentCandidate(declaration.name, declaration, statement, declaration.exported, declaration.kind, sf)
    if (entry) entries.push(entry)
  }
  if (ts.isVariableStatement(statement)) {
    for (const [index, variable] of statement.declarationList.declarations.entries()) {
      const extracted = declaration.variables?.[index]
      if (extracted?.callable) {
        const entry = componentCandidate(extracted.name, extracted.callable, variable.initializer, declaration.exported, extracted.callable.callableKind, sf)
        if (entry) entries.push(entry)
        continue
      }
      const produced = factoryComponentEntry(extracted?.name ?? text(variable.name, sf), variable, declaration.exported, factories, sf)
      if (produced) entries.push(produced)
    }
  }
  return entries
}

function extractFile(relative) {
  const absolute = path.resolve(root, relative)
  const source = fs.readFileSync(absolute, 'utf8')
  const scriptKind = relative.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS
  const sf = ts.createSourceFile(relative, source, ts.ScriptTarget.ES2022, true, scriptKind)
  const factories = componentFactories(sf)
  const file = {
    path: relative,
    bytes: Buffer.byteLength(source),
    lines: source.split('\n').length,
    parseDiagnostics: parseDiagnostics(sf),
    imports: [],
    exports: [],
    exportDetails: [],
    declarations: [],
    components: [],
    topLevelBehavior: topLevelBehaviorInfo(sf),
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
    file.components.push(...componentEntries(statement, declaration, sf, factories))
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
