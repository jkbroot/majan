#!/usr/bin/env node
/**
 * majan-plugin build [entry] [--out file]   build the manifest (default: plugin.js → plugin.json)
 * majan-plugin run <operation> [json] [--manifest file]   run an operation locally
 * majan-plugin install [--manifest file] [--url URL]   install on a server (token in MAJAN_TOKEN)
 */
import { readFile, writeFile } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

import { buildManifest, install, type Manifest, type PluginDefinition, PluginError, runLocal } from './index.js'

const USAGE = `majan-plugin: build, test and install Majan plugins

  majan-plugin build [entry.js] [--out plugin.json]
  majan-plugin run <operation> ['{"input": "json"}'] [--manifest plugin.json]
  majan-plugin install [--manifest plugin.json] [--url http://localhost:8080]

install reads a platform super admin token from the MAJAN_TOKEN environment variable.`

function flag(args: string[], name: string, fallback: string): string {
  const i = args.indexOf(name)
  if (i === -1) return fallback
  const v = args[i + 1]
  if (!v) throw new PluginError(`${name} needs a value`)
  args.splice(i, 2)
  return v
}

async function loadManifest(path: string): Promise<Manifest> {
  try {
    return JSON.parse(await readFile(path, 'utf8')) as Manifest
  } catch (e) {
    throw new PluginError(`cannot read ${path}: ${(e as Error).message} (run majan-plugin build first)`)
  }
}

async function main(argv: string[]): Promise<void> {
  const args = [...argv]
  const cmd = args.shift()
  switch (cmd) {
    case 'build': {
      const out = flag(args, '--out', 'plugin.json')
      const entry = resolve(args[0] ?? 'plugin.js')
      const mod = (await import(pathToFileURL(entry).href)) as { default?: PluginDefinition }
      const manifest = buildManifest(mod.default as PluginDefinition, { root: dirname(entry) })
      await writeFile(out, JSON.stringify(manifest, null, 2) + '\n')
      const p = manifest.panel
      const ext = p ? Object.keys(p.interfaces ?? {}).length + Object.keys(p.layouts ?? {}).length + Object.keys(p.modules ?? {}).length : 0
      console.log(
        `${manifest.id} ${manifest.version}: ${Object.keys(manifest.operations).length} operation(s)` +
          (ext ? `, ${ext} panel extension(s)` : '') +
          ` → ${out}`,
      )
      return
    }
    case 'run': {
      const file = flag(args, '--manifest', 'plugin.json')
      const [op, raw] = args
      if (!op) throw new PluginError('name the operation to run')
      const input = raw ? (JSON.parse(raw) as Record<string, unknown>) : {}
      console.log(JSON.stringify(runLocal(await loadManifest(file), op, input), null, 2))
      return
    }
    case 'install': {
      const file = flag(args, '--manifest', 'plugin.json')
      const url = flag(args, '--url', process.env.MAJAN_URL ?? 'http://localhost:8080')
      const token = process.env.MAJAN_TOKEN
      if (!token) throw new PluginError('set MAJAN_TOKEN to a platform super admin token')
      const manifest = await loadManifest(file)
      await install(manifest, { url, token })
      console.log(`installed ${manifest.id} ${manifest.version} on ${url}`)
      return
    }
    default:
      console.log(USAGE)
      if (cmd && cmd !== 'help' && cmd !== '--help') process.exitCode = 1
  }
}

main(process.argv.slice(2)).catch((e: unknown) => {
  console.error(e instanceof PluginError || e instanceof SyntaxError ? `error: ${e.message}` : e)
  process.exitCode = 1
})
