// Narrow persistent JavaScript compatibility worker for legacy dynamic client halves.
// Protocol: newline-delimited JSON on stdin/stdout. This file is embedded in Rust
// and executed with `node -e`; it is never part of the native product UI.

const readline = require('node:readline')

const TIMER_REDIRECT = 'browser timer globals are unavailable in dynamic packages. Declare inject: [\'timer\'] on the returned plugin, query Client Service.listService for the exact API, and close over that plugin ctx. In React, create timers from an event handler or React.useEffect and return callback-form disposers from the effect cleanup.'
const REDIRECTS = {
  setTimeout: TIMER_REDIRECT,
  setInterval: TIMER_REDIRECT,
  clearTimeout: TIMER_REDIRECT,
  clearInterval: TIMER_REDIRECT,
  fetch: 'network belongs to the HOST half: register a handler there with harness.handle(method, fn) and call it here via host.call(method, args).',
  require: 'modules cannot be imported here. React arrives as the `React` closure symbol; everything else goes through ctx services or host.call.',
}

const evaluations = new Map()
const plugins = new Map()
const activations = new Map()
const hostCalls = new Map()
let nextHostCall = 1
let nextComponent = 1

function send(message) {
  process.stdout.write(`${JSON.stringify(message)}\n`)
}

function errorDetails(error) {
  if (typeof error !== 'object' || error === null) return { message: String(error) }
  const message = 'message' in error && typeof error.message === 'string'
    ? error.message
    : Object.prototype.toString.call(error)
  const stack = 'stack' in error && typeof error.stack === 'string' ? error.stack : undefined
  return { message, ...stack === undefined ? {} : { stack } }
}

function hostCall(key, method, args) {
  const id = `hc-${nextHostCall++}`
  return new Promise((resolve, reject) => {
    hostCalls.set(id, { resolve, reject })
    send({ type: 'hostCall', id, key, method, args })
  })
}

function errorText(arg) {
  if (arg instanceof Error) return arg.message
  if (typeof arg === 'string') return arg
  if (arg === undefined) return 'undefined'
  try { return JSON.stringify(arg) } catch { return '[unserializable console argument]' }
}

function taggedConsole(key, pluginId) {
  const forward = level => (...args) => {
    // Keep the page-visible tag exact; the native host decides whether and how
    // it mirrors non-error levels in its own diagnostics.
    console[level](`[cordis:${pluginId}]`, ...args)
    if (level === 'error') {
      send({ type: 'consoleError', key, message: args.map(errorText).join(' ').slice(0, 500) })
    }
  }
  return {
    log: forward('log'),
    info: forward('info'),
    warn: forward('warn'),
    error: forward('error'),
    debug: forward('debug'),
    trace: forward('debug'),
  }
}

function closureTraps() {
  const traps = {}
  for (const [name, redirect] of Object.entries(REDIRECTS)) {
    traps[name] = () => { throw new Error(`${name} is not available in a dynamic client half — ${redirect}`) }
  }
  return traps
}

function harnessTrap() {
  return new Proxy({}, {
    get(_target, prop) {
      throw new Error(
        `harness.${String(prop)} belongs to the HOST half (\`code\`): register handlers there with harness.handle(method, fn); `
        + 'the browser half calls them via host.call(method, args).',
      )
    },
  })
}

function makeStyles(key) {
  const live = new Set()
  return {
    insert(css) {
      if (typeof css !== 'string') throw new Error('styles.insert(css) needs a CSS string')
      const id = `style-${nextComponent++}`
      live.add(id)
      send({ type: 'styleInsert', key, id, css })
      return () => {
        if (!live.delete(id)) return
        send({ type: 'styleRemove', key, id })
      }
    },
    _live: live,
  }
}

const React = {
  createElement(type, props, ...children) {
    return { $$typeof: 'dsh.dynamic.react.element', type, props: props ?? {}, children }
  },
  Fragment: 'dsh.dynamic.react.fragment',
  useState() { throw new Error('React hooks can only run while a dynamic component is rendering') },
  useEffect() { throw new Error('React hooks can only run while a dynamic component is rendering') },
  useMemo() { throw new Error('React hooks can only run while a dynamic component is rendering') },
  useCallback() { throw new Error('React hooks can only run while a dynamic component is rendering') },
  useRef() { throw new Error('React hooks can only run while a dynamic component is rendering') },
}

function isPlugin(value) {
  if (typeof value === 'function') return true
  return typeof value === 'object' && value !== null && typeof value.apply === 'function'
}

function pluginMetadata(value) {
  if (typeof value === 'function') {
    return { functionForm: true, hasApply: true, inject: [] }
  }
  return {
    functionForm: false,
    hasApply: true,
    name: typeof value.name === 'string' ? value.name : undefined,
    inject: Array.isArray(value.inject) ? value.inject.filter(item => typeof item === 'string') : [],
  }
}

function nonPluginError(value) {
  if (value === undefined) {
    return new Error(
      'client half returned `undefined` — did you forget `return`?\n'
      + '  ✓ return (ctx) => { … }\n'
      + '  ✓ return { name: \'…\', inject: [\'slots\'], apply(ctx) { … } }',
    )
  }
  return new Error('client half must `return` a plugin: a function, or an object with an `apply(ctx)` method')
}

function normalizeSlotOptions(factory, rawOptions, operations) {
  if (typeof rawOptions !== 'object' || rawOptions === null) {
    throw new Error('slots.register(options, component) needs an options object with a `name`')
  }
  const options = { ...rawOptions }
  if (typeof options.name !== 'string' || options.name.length === 0) {
    throw new Error(`slots.${factory ? 'registerFactory' : 'register'} options need a string \`name\``)
  }
  const componentToken = `component-${nextComponent++}`
  operations.push({
    type: factory ? 'registerFactory' : 'registerSlot',
    options,
    componentToken,
  })
  return componentToken
}

function makeContext(key, activation) {
  const operations = []
  const effects = []
  const listeners = []
  const services = activation.services ?? {}
  const declared = new Set(activation.inject ?? [])
  const readOnly = prop => {
    throw new Error(`dynamic ctx is read-only; cannot assign "${String(prop)}"`)
  }
  const slots = {
    register(options, component) {
      const componentToken = normalizeSlotOptions(false, options, operations)
      let disposed = false
      return () => {
        if (disposed) return
        disposed = true
        operations.push({ type: 'disposeSlot', componentToken })
      }
    },
    registerFactory(options, component) {
      const componentToken = normalizeSlotOptions(true, options, operations)
      let disposed = false
      return () => {
        if (disposed) return
        disposed = true
        operations.push({ type: 'disposeFactory', componentToken })
      }
    },
    inject(key, callback) {
      // Slot declarations are owned by the native composition. The native
      // backend performs the authoritative inject semantics after activation;
      // calling the callback here preserves the overwhelmingly common already
      // mounted case for legacy packages.
      return callback()
    },
  }
  const theme = {
    overrideTokens(_source, tokens) {
      const themeToken = `component-${nextComponent++}`
      operations.push({ type: 'overrideThemeTokens', tokens, themeToken, sourceIsObject: typeof _source === 'object' && _source !== null, tokensPresent: tokens !== undefined })
      let disposed = false
      return () => {
        if (disposed) return
        disposed = true
        operations.push({ type: 'removeThemeTokens', themeToken })
      }
    },
  }
  const service = name => {
    if (name === 'slots') return slots
    if (name === 'theme') return theme
    return services[name]
  }
  const target = {}
  return {
    facade: new Proxy(target, {
      get(_target, prop) {
        if (prop === 'get') return name => service(String(name))
        if (typeof prop !== 'string') return undefined
        if (prop === 'effect') {
          return (callback, label) => {
            if (typeof callback !== 'function') throw new Error('ctx.effect(callback) needs a function')
            effects.push({ callback, label: typeof label === 'string' ? label : undefined })
            return () => {
              const index = effects.findIndex(effect => effect.callback === callback)
              if (index >= 0) effects.splice(index, 1)
            }
          }
        }
        if (prop === 'on' || prop === 'once') {
          return (name, listener) => {
            listeners.push({ name, listener, once: prop === 'once' })
            return () => {
              const index = listeners.findIndex(item => item.listener === listener)
              if (index >= 0) listeners.splice(index, 1)
            }
          }
        }
        if (prop === 'provide') {
          return (name, value) => {
            const serviceToken = `component-${nextComponent++}`
            operations.push({ type: 'provideService', name: String(name), value, serviceToken })
            let disposed = false
            return () => {
              if (disposed) return
              disposed = true
              operations.push({ type: 'unprovideService', serviceToken })
            }
          }
        }
        if (['timeout', 'setTimeout'].includes(prop)) {
          if (!declared.has('timer')) throw new Error('service "timer" is not declared by your plugin. Declare it on the plugin you return: { inject: [\'timer\', …], apply(ctx) { … } } — a plain `function` has no declaration site, so use the object form. The runtime then parks the package if the provider unloads.')
          return (callback, ms) => {
            const timer = setTimeout(callback, ms)
            return () => clearTimeout(timer)
          }
        }
        if (['interval', 'setInterval'].includes(prop)) {
          if (!declared.has('timer')) throw new Error('service "timer" is not declared by your plugin. Declare it on the plugin you return: { inject: [\'timer\', …], apply(ctx) { … } } — a plain `function` has no declaration site, so use the object form. The runtime then parks the package if the provider unloads.')
          return (callback, ms) => {
            const timer = setInterval(callback, ms)
            return () => clearInterval(timer)
          }
        }
        if (!declared.has(prop)) {
          throw new Error(`service "${prop}" is not declared by your plugin. Declare it on the plugin you return: { inject: ['${prop}', …], apply(ctx) { … } } — a plain \`function\` has no declaration site, so use the object form. The runtime then parks the package if the provider unloads.`)
        }
        return service(prop)
      },
      set: readOnly,
    }),
    operations,
    effects,
    listeners,
  }
}

async function evaluate(message) {
  const key = `eval-${message.id}`
  const traps = closureTraps()
  const parameters = ['React', 'console', 'styles', 'host', 'harness', ...Object.keys(traps), 'process', 'Buffer']
  let closure
  try {
    // Evaluating an accepted dynamic browser half is the explicit purpose of
    // this compatibility worker; the host has already syntax-prechecked it.
    const factory = new Function(...parameters, `return (async () => {\n${message.code}\n})()`)
    closure = factory
  } catch (error) {
    if (!(error instanceof SyntaxError)) throw error
    throw new Error(
      `client half failed to parse in this browser: ${error.message}\n`
      + 'The browser half is plain JavaScript (no JSX, no TypeScript); build elements with React.createElement.',
    )
  }
  const styles = makeStyles(key)
  const host = { call: (method, args = null) => hostCall(key, method, args) }
  const returned = await closure(
    React,
    taggedConsole(key, message.pluginId),
    styles,
    host,
    harnessTrap(),
    ...Object.values(traps),
    undefined,
    undefined,
  )
  if (!isPlugin(returned)) throw nonPluginError(returned)
  evaluations.set(key, { pluginId: message.pluginId, styles })
  plugins.set(key, returned)
  return pluginMetadata(returned)
}

async function apply(message) {
  const plugin = plugins.get(message.pluginKey)
  if (plugin === undefined) throw new Error(`dynamic plugin ${message.pluginKey} is no longer loaded`)
  const context = makeContext(message.pluginKey, message)
  const value = typeof plugin === 'function'
    ? plugin(context.facade)
    : plugin.apply(context.facade, message.config)
  await value
  activations.set(message.activationId, { pluginKey: message.pluginKey, context })
  return {
    operations: context.operations,
    effectCount: context.effects.length,
    listenerCount: context.listeners.length,
  }
}

async function disposeActivation(message) {
  const activation = activations.get(message.activationId)
  if (activation === undefined) return { disposedEffects: 0, errors: [] }
  activations.delete(message.activationId)
  const errors = []
  let disposedEffects = 0
  for (const effect of [...activation.context.effects].reverse()) {
    try {
      await effect.callback()
      disposedEffects += 1
    } catch (error) {
      errors.push(errorDetails(error).message)
    }
  }
  activation.context.effects.length = 0
  return { disposedEffects, errors }
}

async function handle(message) {
  try {
    if (message.type === 'evaluate') {
      send({ type: 'response', id: message.id, ok: true, plugin: await evaluate(message) })
    } else if (message.type === 'apply') {
      send({ type: 'response', id: message.id, ok: true, report: await apply(message) })
    } else if (message.type === 'dispose') {
      send({ type: 'response', id: message.id, ok: true, report: await disposeActivation(message) })
    } else if (message.type === 'unload') {
      evaluations.delete(message.pluginKey)
      plugins.delete(message.pluginKey)
      send({ type: 'response', id: message.id, ok: true })
    } else if (message.type === 'hostResult') {
      const pending = hostCalls.get(message.id)
      if (pending !== undefined) {
        hostCalls.delete(message.id)
        if (message.ok) pending.resolve(message.value)
        else {
          const error = new Error(message.message ?? 'host call failed')
          if (typeof message.stack === 'string') {
            error.stack = `${error.stack ?? error.message}\nHost stack:\n${message.stack}`
          }
          pending.reject(error)
        }
      }
    } else if (message.type === 'shutdown') {
      send({ type: 'response', id: message.id, ok: true })
      process.exit(0)
    }
  } catch (error) {
    send({ type: 'response', id: message.id, ok: false, ...errorDetails(error) })
  }
}

const lines = readline.createInterface({ input: process.stdin, terminal: false })
lines.on('line', line => {
  if (line.trim() === '') return
  let message
  try {
    message = JSON.parse(line)
  } catch (error) {
    send({ type: 'protocolError', message: error.message })
    return
  }
  void handle(message)
})
