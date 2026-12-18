// Catalog discovery, entry listing, icon serving, and per-person .catalog-skills links.
import {
  existsSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  symlinkSync,
  unlinkSync,
  writeFileSync,
} from 'node:fs'
import { extname, join, resolve } from 'node:path'
import { SLUG_RE, USER_ID_RE } from './auth.mjs'

const ICON_TYPES = {
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.svg': 'image/svg+xml',
}
const MAX_ICON_BYTES = 256 * 1024

function readJsonSafe(filePath, fallback) {
  if (!existsSync(filePath)) return fallback
  try {
    return JSON.parse(readFileSync(filePath, 'utf8'))
  } catch {
    return fallback
  }
}

function readCatalogMeta(catalogDir) {
  const candidates = [
    join(catalogDir, 'repo', 'catalog', 'catalog.json'),
    join(catalogDir, 'catalog.json'),
  ]
  for (const file of candidates) {
    const data = readJsonSafe(file, null)
    if (data && typeof data === 'object' && Array.isArray(data.entries)) {
      return data.entries.filter((e) => e && typeof e === 'object' && typeof e.name === 'string')
    }
  }
  return []
}

function listDirSlugs(dir) {
  if (!existsSync(dir)) return []
  try {
    return readdirSync(dir, { withFileTypes: true })
      .filter((d) => (d.isDirectory() || d.isSymbolicLink()) && SLUG_RE.test(d.name))
      .map((d) => d.name)
      .sort()
  } catch {
    return []
  }
}

export class CatalogStore {
  constructor({ catalogDir, usersDir, mountRoot = '/opt/agent-os/catalog' }) {
    this.catalogDir = resolve(catalogDir)
    this.usersDir = resolve(usersDir)
    this.mountRoot = mountRoot.replace(/\/$/, '')
  }

  /** Read the DSH market index JSON (for GET /index.json), or null if absent. */
  readMarketIndex() {
    const candidates = [
      join(this.catalogDir, 'repo', 'catalog', 'index.json'),
      join(this.catalogDir, 'index.json'),
    ]
    for (const file of candidates) {
      if (existsSync(file)) {
        try {
          return JSON.parse(readFileSync(file, 'utf8'))
        } catch {
          return null
        }
      }
    }
    return null
  }

  /** Read a catalog icon safely (allow-listed types, <= 256 KB, no path traversal). */
  readIcon(name) {
    if (!name || name.includes('/') || name.includes('\\') || name.includes('..')) {
      return { error: 'bad_request', status: 400 }
    }
    const ext = extname(name).toLowerCase()
    const contentType = ICON_TYPES[ext]
    if (!contentType) return { error: 'unsupported_icon_type', status: 400 }

    const roots = [
      join(this.catalogDir, 'repo', 'catalog', 'icons'),
      join(this.catalogDir, 'icons'),
    ]
    for (const root of roots) {
      if (!existsSync(root)) continue
      const realRoot = realpathSync(root)
      const candidate = join(realRoot, name)
      if (!existsSync(candidate)) continue
      const realCandidate = realpathSync(candidate)
      if (!realCandidate.startsWith(realRoot + '/')) {
        return { error: 'forbidden', status: 403 }
      }
      const st = statSync(realCandidate)
      if (!st.isFile() || st.size > MAX_ICON_BYTES) {
        return { error: 'icon_too_large', status: 413 }
      }
      return { contentType, data: readFileSync(realCandidate) }
    }
    return { error: 'not_found', status: 404 }
  }

  /** Discover all platform and team entries visible to the caller's teams. */
  discoverEntries(callerTeams = []) {
    const metaByName = new Map()
    for (const item of readCatalogMeta(this.catalogDir)) {
      metaByName.set(`${item.kind ?? 'skill'}:${item.name}`, item)
    }

    const entries = []

    // Platform skills
    for (const name of listDirSlugs(join(this.catalogDir, 'skills'))) {
      const meta = metaByName.get(`skill:${name}`) ?? {}
      entries.push({
        name,
        kind: 'skill',
        scope: 'platform',
        default_for: meta.default_for === 'opt-in' ? 'opt-in' : 'everyone',
        source: meta.source ?? `skills/${name}`,
        commit: meta.commit ?? null,
        linkTarget: `${this.mountRoot}/skills/${name}`,
      })
    }

    // Platform plugins
    for (const name of listDirSlugs(join(this.catalogDir, 'plugins'))) {
      const meta = metaByName.get(`plugin:${name}`) ?? {}
      entries.push({
        name,
        kind: 'plugin',
        scope: 'platform',
        default_for: meta.default_for === 'opt-in' ? 'opt-in' : 'everyone',
        source: meta.source ?? `plugins/${name}`,
        commit: meta.commit ?? null,
        linkTarget: null,
      })
    }

    // Team-scoped plugins & skills (visible only to members of each team)
    for (const team of callerTeams) {
      if (!SLUG_RE.test(team)) continue
      const teamPluginsDir = join(this.catalogDir, 'teams', team, 'plugins')
      for (const pluginName of listDirSlugs(teamPluginsDir)) {
        const activeDir = join(teamPluginsDir, pluginName, 'active')
        if (!existsSync(activeDir)) continue
        const manifest = readJsonSafe(join(activeDir, 'revision.json'), {})
        entries.push({
          name: pluginName,
          kind: 'plugin',
          scope: `team:${team}`,
          default_for: 'opt-in',
          source: `teams/${team}/plugins/${pluginName}`,
          commit: manifest.version ?? null,
          linkTarget: null,
        })
        const teamSkillsDir = join(activeDir, 'skills')
        for (const skillName of listDirSlugs(teamSkillsDir)) {
          entries.push({
            name: skillName,
            kind: 'skill',
            scope: `team:${team}`,
            default_for: 'opt-in',
            source: `teams/${team}/plugins/${pluginName}/active/skills/${skillName}`,
            commit: manifest.version ?? null,
            linkTarget: `${this.mountRoot}/teams/${team}/plugins/${pluginName}/active/skills/${skillName}`,
          })
        }
      }
    }

    return entries
  }

  _homeDir(userId) {
    if (!USER_ID_RE.test(userId)) throw Object.assign(new Error('invalid user id'), { status: 400 })
    const home = resolve(this.usersDir, userId, 'home')
    if (!home.startsWith(this.usersDir + '/')) {
      throw Object.assign(new Error('invalid user path'), { status: 400 })
    }
    return home
  }

  readPrefs(userId) {
    const file = join(this._homeDir(userId), '.catalog-prefs.json')
    const data = readJsonSafe(file, { enabled: [], disabled: [] })
    return {
      enabled: Array.isArray(data.enabled) ? data.enabled.filter((s) => SLUG_RE.test(s)) : [],
      disabled: Array.isArray(data.disabled) ? data.disabled.filter((s) => SLUG_RE.test(s)) : [],
    }
  }

  writePrefs(userId, prefs) {
    const home = this._homeDir(userId)
    mkdirSync(home, { recursive: true, mode: 0o700 })
    const file = join(home, '.catalog-prefs.json')
    const tmp = `${file}.tmp.${process.pid}`
    writeFileSync(tmp, JSON.stringify(prefs, null, 2) + '\n', { mode: 0o600 })
    renameSync(tmp, file)
  }

  /** List entries visible to caller with per-caller enabled status (never exposes other users). */
  listEntries({ userId, callerTeams = [], kind = '', scope = '' }) {
    const prefs = userId ? this.readPrefs(userId) : { enabled: [], disabled: [] }
    const enabledSet = new Set(prefs.enabled)
    const disabledSet = new Set(prefs.disabled)

    return this.discoverEntries(callerTeams)
      .filter((e) => (!kind || e.kind === kind) && (!scope || e.scope === scope))
      .map((e) => {
        const isEnabled =
          e.default_for === 'everyone'
            ? !disabledSet.has(e.name)
            : enabledSet.has(e.name)
        return {
          name: e.name,
          kind: e.kind,
          scope: e.scope,
          default_for: e.default_for,
          source: e.source,
          commit: e.commit,
          enabled: isEnabled,
        }
      })
  }

  /**
   * Reconcile <usersDir>/<userId>/home/.catalog-skills/ symlinks for this person.
   * Team skills override platform skills on a name clash.
   */
  reconcileLinks(userId, callerTeams = []) {
    const home = this._homeDir(userId)
    const linksDir = join(home, '.catalog-skills')
    mkdirSync(linksDir, { recursive: true, mode: 0o700 })

    const prefs = this.readPrefs(userId)
    const enabledSet = new Set(prefs.enabled)
    const disabledSet = new Set(prefs.disabled)

    // Build desired skill -> mount target map (platform first, then team overrides).
    const desired = new Map()
    const entries = this.discoverEntries(callerTeams).filter((e) => e.kind === 'skill' && e.linkTarget)
    for (const entry of entries) {
      const active =
        entry.default_for === 'everyone'
          ? !disabledSet.has(entry.name)
          : enabledSet.has(entry.name)
      if (!active) continue
      if (entry.scope === 'platform' && desired.has(entry.name)) continue
      desired.set(entry.name, entry.linkTarget)
    }

    // Remove stale or withdrawn links.
    for (const existing of readdirSync(linksDir)) {
      if (!desired.has(existing)) {
        const full = join(linksDir, existing)
        const st = lstatSync(full)
        if (st.isSymbolicLink() || st.isFile()) unlinkSync(full)
        else rmSync(full, { recursive: true, force: true })
      }
    }

    // Create or update desired symlinks atomically.
    for (const [name, target] of desired) {
      const linkPath = join(linksDir, name)
      const tmpLink = join(linksDir, `.${name}.tmp.${process.pid}`)
      try { unlinkSync(tmpLink) } catch { /* ignore */ }
      symlinkSync(target, tmpLink)
      renameSync(tmpLink, linkPath)
    }
  }

  setEnabled(userId, callerTeams, name, enable) {
    if (!SLUG_RE.test(String(name ?? ''))) {
      return { error: 'invalid_name', status: 400 }
    }
    const visible = this.discoverEntries(callerTeams)
    const match = visible.find((e) => e.name === name)
    if (enable && !match) {
      return { error: 'not_found', status: 404 }
    }

    const prefs = this.readPrefs(userId)
    const enabled = new Set(prefs.enabled)
    const disabled = new Set(prefs.disabled)
    if (enable) {
      enabled.add(name)
      disabled.delete(name)
    } else {
      enabled.delete(name)
      disabled.add(name)
    }
    this.writePrefs(userId, {
      enabled: [...enabled].sort(),
      disabled: [...disabled].sort(),
    })
    this.reconcileLinks(userId, callerTeams)
    return { ok: true }
  }
}
