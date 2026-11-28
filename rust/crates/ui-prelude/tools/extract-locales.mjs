#!/usr/bin/env node
/** Extract the exact runtime locale dictionaries from the TypeScript client oracle.
 *
 * Source dictionaries are executed through the oracle checkout's `tsx` loader,
 * so spread imports (guide, pairing, onboarding, frequency, recommendation and
 * zoom copy) are materialized exactly as they are at runtime. A `lib/types`
 * compiler projection is accepted only for older oracle checkouts whose source
 * file is absent. This script emits stable JSON consumed by `gen_assets.py`;
 * it writes nothing outside stdout.
 */
import fs from 'node:fs'
import path from 'node:path'
import vm from 'node:vm'
import { createRequire } from 'node:module'
import { pathToFileURL } from 'node:url'

const LANGS = ['en', 'zh', 'ja', 'es', 'fr', 'de', 'ru', 'pt']

/** `{ ns, module, mode }`: module is below `packages/client`; mode is plain,
 * `prefix` (`accessEn`…), `wrapper` (one exported dictionaries object), or
 * `inlineApply` (the browse dialog's registration-local array). */
const SOURCES = [
  { ns: 'common', module: 'locale/lib/types/locales/index.js' },
  { ns: 'settings.locale', module: 'locale/lib/types/locales/settings.js' },
  { ns: 'sidebar', module: 'ui-sidebar/lib/types/client/locales.js' },
  { ns: 'conversation', module: 'ui-conversation/lib/types/client/locales.js' },
  { ns: 'chat', module: 'ui-chat/lib/types/client/locale.js' },
  { ns: 'remoteConnection', module: 'remote-connection/lib/types/client/locales.js' },
  { ns: 'account.notifications', module: 'ui-account-notifications/lib/types/client/locales.js' },
  { ns: 'actionCards', module: 'ui-action-cards/lib/types/client/locales.js' },
  { ns: 'settings.agentPreset', module: 'ui-agent-preset/lib/types/client/locales.js' },
  { ns: 'agent-team', module: 'ui-agent-team/lib/types/client/locales.js' },
  { ns: 'approval', module: 'ui-approval/lib/types/client/locales.js' },
  { ns: 'command', module: 'ui-commands/lib/types/client/locales.js' },
  { ns: 'connectorAccount', module: 'ui-connector-account/lib/types/client/locales.js' },
  { ns: 'contextMenu', module: 'ui-context-menu/lib/types/client/locales.js', mode: 'wrapper' },
  { ns: 'creationRecommendations', module: 'ui-creation-recommendations/lib/types/client/locales.js' },
  { ns: 'deliverables', module: 'ui-deliverables/lib/types/client/locales.js' },
  { ns: 'directory-browser', module: 'ui-directory-picker-browse/lib/types/client/index.js', mode: 'inlineApply' },
  { ns: 'entryCustomization', module: 'ui-entry-customization/lib/types/client/locales.js' },
  { ns: 'fileActions', module: 'ui-file-actions/lib/types/client/locales.js' },
  { ns: 'fileDrag', module: 'ui-file-drag/lib/types/client/locales.js' },
  { ns: 'goal', module: 'ui-goal/lib/types/client/locales.js' },
  { ns: 'slash.menu', module: 'ui-input-trigger/lib/types/client/locales.js' },
  { ns: 'job', module: 'ui-jobs/lib/types/client/locales.js' },
  { ns: 'shortcuts.layout', module: 'ui-layout/lib/types/client/shortcut-locales.js' },
  { ns: 'feedback', module: 'ui-message-feedback/lib/types/client/locales.js' },
  { ns: 'model', module: 'ui-model-selection/lib/types/client/locales.js' },
  { ns: 'open-in-app', module: 'ui-open-in-app/lib/types/client/locales.js' },
  { ns: 'permission.access', module: 'ui-permission-presets/lib/types/client/locales.js', mode: 'prefix', prefix: 'access' },
  { ns: 'settings.permission', module: 'ui-permission-presets/lib/types/client/locales.js' },
  { ns: 'plan', module: 'ui-plan/lib/types/client/locales.js' },
  { ns: 'pluginManager', module: 'ui-plugin-manager/lib/types/client/locales.js' },
  { ns: 'pluginMarket', module: 'ui-plugin-market/lib/types/client/locales.js' },
  { ns: 'pluginRecommendations', module: 'ui-plugin-recommendations/lib/types/client/locales.js' },
  { ns: 'reference', module: 'ui-reference/lib/types/client/locales.js' },
  { ns: 'schedule.catalog', module: 'ui-schedule/lib/types/client/locales.js' },
  { ns: 'schedule.manager', module: 'ui-schedule/lib/types/client/task-manager-locales.js' },
  { ns: 'secretMask', module: 'ui-secret-mask/lib/types/client/locales.js' },
  { ns: 'sessionPanel', module: 'ui-session-panel/lib/types/client/locales.js' },
  { ns: 'settings.account', module: 'ui-settings-account/lib/types/client/locales.js' },
  { ns: 'settings.agentLoop', module: 'ui-settings-agent-loop/lib/types/client/locales.js' },
  { ns: 'settings', module: 'ui-settings-general/lib/types/client/locales.js' },
  { ns: 'settings.models', module: 'ui-settings-models/lib/types/client/locales.js' },
  { ns: 'settings.sessionLog', module: 'ui-settings-session-log/lib/types/client/locales.js' },
  { ns: 'settings.shell', module: 'ui-settings-shell/lib/types/client/locales.js' },
  { ns: 'settings.subagent', module: 'ui-settings-subagent/lib/types/client/locales.js' },
  { ns: 'settings.webSearch', module: 'ui-settings-web-search/lib/types/client/locales.js' },
  { ns: 'shortcuts', module: 'ui-shortcuts/lib/types/client/locales.js' },
  { ns: 'sidebarBrowser', module: 'ui-sidebar-browser/lib/types/client/locales.js' },
  { ns: 'sidebarCodePreview', module: 'ui-sidebar-documentpreview/lib/types/client/code/locales.js' },
  { ns: 'sidebarExcel', module: 'ui-sidebar-documentpreview/lib/types/client/excel/locales.js' },
  { ns: 'documentHtml', module: 'ui-sidebar-documentpreview/lib/types/client/html/locales.js' },
  { ns: 'sidebarImage', module: 'ui-sidebar-documentpreview/lib/types/client/image/locales.js' },
  { ns: 'sidebarDocumentPreview', module: 'ui-sidebar-documentpreview/lib/types/client/locales.js' },
  { ns: 'documentMarkdown', module: 'ui-sidebar-documentpreview/lib/types/client/markdown/locales.js' },
  { ns: 'sidebarOffice', module: 'ui-sidebar-documentpreview/lib/types/client/office/locales.js' },
  { ns: 'sidebarPdf', module: 'ui-sidebar-documentpreview/lib/types/client/pdf/locales.js' },
  { ns: 'sidebarFiles', module: 'ui-sidebar-files/lib/types/client/locales.js' },
  { ns: 'sidebarRight', module: 'ui-sidebar-right/lib/types/client/locales.js' },
  { ns: 'sidebarTerminal', module: 'ui-sidebar-terminal/lib/types/client/locales.js' },
  { ns: 'skill', module: 'ui-skill/lib/types/client/locales.js' },
  { ns: 'subagent', module: 'ui-subagent/lib/types/client/locales.js' },
  { ns: 'settings.theme', module: 'ui-theme/lib/types/client/locales.js' },
  { ns: 'trajectory', module: 'ui-trajectory/lib/types/client/locales.js' },
  { ns: 'question', module: 'ui-user-questions/lib/types/client/locales.js' },
  { ns: 'workflowRun', module: 'ui-workflow-run/lib/types/client/locales.js' },
  { ns: 'workspace', module: 'ui-workspace/lib/types/client/locales.js' },
]

function fail(message) {
  throw new Error(`extract-locales: ${message}`)
}

function exportName(prefix, lang) {
  return prefix + lang[0].toUpperCase() + lang.slice(1)
}

function balanced(text, start, open, close) {
  let depth = 0
  let quote = null
  let escaped = false
  for (let i = start; i < text.length; i += 1) {
    const ch = text[i]
    if (quote !== null) {
      if (escaped) {
        escaped = false
      } else if (ch === '\\') {
        escaped = true
      } else if (ch === quote) {
        quote = null
      }
      continue
    }
    if (ch === "'" || ch === '"' || ch === '`') {
      quote = ch
    } else if (ch === open) {
      depth += 1
    } else if (ch === close) {
      depth -= 1
      if (depth === 0) return text.slice(start, i + 1)
    }
  }
  fail('unterminated inline dictionary array')
}

function inlineApplyDictionaries(file) {
  const text = fs.readFileSync(file, 'utf8')
  const markerAt = text.indexOf('const dictionaries')
  if (markerAt < 0) fail(`inline dictionary marker missing in ${file}`)
  const equalAt = text.indexOf('=', markerAt)
  if (equalAt < 0) fail(`inline dictionary initializer missing in ${file}`)
  const arrayStart = text.indexOf('[', equalAt + 1)
  const literal = balanced(text, arrayStart, '[', ']')
  const value = vm.runInNewContext(literal, Object.freeze({}), { filename: file })
  if (!Array.isArray(value)) fail(`inline dictionaries did not evaluate to an array in ${file}`)
  return Object.fromEntries(value)
}

function sourceCounterpart(file) {
  if (!file.includes(`${path.sep}lib${path.sep}types${path.sep}`) || !file.endsWith('.js')) return null
  const source = file
    .replace(`${path.sep}lib${path.sep}types${path.sep}`, `${path.sep}src${path.sep}`)
    .replace(/\.js$/, '.ts')
  if (fs.existsSync(source)) return source
  const tsx = source.replace(/\.ts$/, '.tsx')
  return fs.existsSync(tsx) ? tsx : null
}

let typescriptLoader = null

async function installTypescriptLoader(root) {
  typescriptLoader ??= (async () => {
    const oracleRequire = createRequire(path.join(root, 'package.json'))
    const tsxApiPath = oracleRequire.resolve('tsx/esm/api')
    const tsx = await import(pathToFileURL(tsxApiPath).href)
    tsx.register({ tsconfig: path.join(root, 'tsconfig.base.json') })
  })()
  return typescriptLoader
}

async function importTypescriptModule(root, file) {
  try {
    await installTypescriptLoader(root)
    return await import(pathToFileURL(file).href)
  } catch (error) {
    throw new Error(`cannot execute TypeScript source ${file}: ${error.message}`)
  }
}

async function importOracleModule(root, file) {
  if (/\.tsx?$/.test(file)) return importTypescriptModule(root, file)
  const source = sourceCounterpart(file)
  if (source !== null) return importTypescriptModule(root, source)
  return import(pathToFileURL(file).href)
}

function oracleModuleFile(root, source) {
  const compiled = path.join(root, 'packages/client', source.module)
  return sourceCounterpart(compiled) ?? compiled
}

async function dictionariesFor(root, source) {
  const file = oracleModuleFile(root, source)
  if (source.mode === 'inlineApply') return inlineApplyDictionaries(file)
  const module = await importOracleModule(root, file)
  if (source.mode === 'wrapper') {
    if (typeof module.dictionaries !== 'object' || module.dictionaries === null) {
      fail(`${source.ns}: no exported dictionaries object`)
    }
    return module.dictionaries
  }
  const result = {}
  for (const lang of LANGS) {
    const name = source.mode === 'prefix' ? exportName(source.prefix, lang) : lang
    if (typeof module[name] !== 'object' || module[name] === null) {
      fail(`${source.ns}: missing export ${name} in ${source.module}`)
    }
    result[lang] = module[name]
  }
  return result
}

async function main() {
  const args = process.argv.slice(2)
  const rootFlag = args.indexOf('--root')
  if (rootFlag < 0 || args[rootFlag + 1] === undefined) fail('usage: extract-locales.mjs --root <typescript-repo>')
  const root = path.resolve(args[rootFlag + 1])
  const rows = []
  const namespaces = {}
  for (const source of SOURCES) {
    const dicts = await dictionariesFor(root, source)
    const referenceKeys = Object.keys(dicts.en ?? {})
    for (const lang of LANGS) {
      const dict = dicts[lang]
      if (typeof dict !== 'object' || dict === null) fail(`${source.ns}: missing ${lang} dictionary`)
      const keys = Object.keys(dict)
      const missing = referenceKeys.filter(key => !(key in dict))
      const extra = keys.filter(key => !referenceKeys.includes(key))
      if (missing.length !== 0 || extra.length !== 0) {
        fail(`${source.ns}/${lang}: key set differs from en (missing ${missing.slice(0, 5).join(', ') || 'none'}; extra ${extra.slice(0, 5).join(', ') || 'none'})`)
      }
    }
    let count = 0
    for (const lang of LANGS) {
      const dict = dicts[lang]
      for (const [key, message] of Object.entries(dict)) {
        if (typeof message !== 'string') fail(`${source.ns}/${lang}/${key}: message is not a string`)
        const expected = [...(dicts.en[key] ?? '').matchAll(/\{(\w+)\}/g)].map(match => match[1]).sort()
        const actual = [...message.matchAll(/\{(\w+)\}/g)].map(match => match[1]).sort()
        if (expected.join('\0') !== actual.join('\0')) {
          fail(`${source.ns}/${lang}/${key}: placeholders differ from en (${actual.join(',') || 'none'} != ${expected.join(',') || 'none'})`)
        }
        rows.push([source.ns, lang, key, message])
        count += 1
      }
    }
    namespaces[source.ns] = count
  }
  process.stdout.write(`${JSON.stringify({ rows, namespaces })}\n`)
}

await main()
