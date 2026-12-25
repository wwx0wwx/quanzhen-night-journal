import fs from 'node:fs'
import path from 'node:path'

import { describe, expect, it } from 'vitest'

import en from '../../i18n/locales/en'
import zh from '../../i18n/locales/zh-CN'

function flattenKeys(obj: Record<string, unknown>, prefix = '', out = new Set<string>()): Set<string> {
  for (const [k, v] of Object.entries(obj)) {
    const key = prefix ? `${prefix}.${k}` : k
    if (v && typeof v === 'object' && !Array.isArray(v)) {
      flattenKeys(v as Record<string, unknown>, key, out)
    } else {
      out.add(key)
    }
  }
  return out
}

function walkFiles(dir: string, out: string[] = []): string[] {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      if (entry.name === '__tests__') continue
      walkFiles(full, out)
    } else if (/\.(vue|ts|js)$/.test(entry.name)) {
      out.push(full)
    }
  }
  return out
}

describe('Anti-rot guards', () => {
  const srcDir = path.resolve(__dirname, '../..')

  it('maintains 100% zh-CN and en i18n key parity', () => {
    const zhKeys = flattenKeys(zh as unknown as Record<string, unknown>)
    const enKeys = flattenKeys(en as unknown as Record<string, unknown>)
    const zhOnly = [...zhKeys].filter((k) => !enKeys.has(k))
    const enOnly = [...enKeys].filter((k) => !zhKeys.has(k))

    expect(zhOnly).toEqual([])
    expect(enOnly).toEqual([])
  })

  it('forbids native window.confirm / window.alert in views and components', () => {
    const targets = [
      ...walkFiles(path.join(srcDir, 'views')),
      ...walkFiles(path.join(srcDir, 'components')),
    ]
    const offenders: string[] = []
    for (const file of targets) {
      const content = fs.readFileSync(file, 'utf8')
      if (/\bwindow\.(confirm|alert)\s*\(/.test(content)) {
        offenders.push(path.relative(srcDir, file))
      }
    }
    expect(offenders).toEqual([])
  })

  it('keeps dead config store removed', () => {
    expect(fs.existsSync(path.join(srcDir, 'stores/config.ts'))).toBe(false)
    expect(fs.existsSync(path.join(srcDir, 'stores/config.js'))).toBe(false)
  })
})
