'use strict'

// The local shell and the main process use the same rules. Only the host
// catalog determines the profile kind. Older helpers omit public_search.
const workspaceModel = (() => {
  function capabilities(host, state = host) {
    const visitor = host.public_search === true
    const visible = !(visitor && host.workspace === 'default')
    const canSelect = visible && Boolean(state.open) && !state.error
    return {
      visible, canSelect,
      canCreate: !visitor,
      canReopen: !visitor && !state.open && !state.error,
      canControl: !visitor && canSelect
    }
  }

  // Keep even an empty visitor profile. Its internal default entry is
  // neither a workspace to count nor a target for selection or previews.
  function build(rows, nameOf) {
    const groups = new Map()
    const workspaces = new Map()
    for (const row of rows) {
      const id = row.profileId
      const allowed = capabilities(row)
      if (!groups.has(id)) {
        groups.set(id, {
          id, color: ['', 'violet', 'amber', 'blue'][groups.size % 4],
          agent: Boolean(row.agent_instance_id), publicSearch: row.public_search === true, canCreate: allowed.canCreate,
          rows: [], requests: 0, names: new Set(), duplicates: new Set()
        })
      }
      if (!allowed.visible) continue
      const group = groups.get(id)
      group.rows.push(row)
      workspaces.set(row.profile, row)
      if (row.control === 'help_requested') group.requests++
      const name = nameOf(row).normalize()
      if (group.names.has(name)) group.duplicates.add(name)
      group.names.add(name)
    }
    for (const group of groups.values()) {
      group.rows.sort((a, b) => {
        if (a.workspace === b.workspace) return 0
        if (a.workspace === 'default') return -1
        if (b.workspace === 'default') return 1
        return a.workspace < b.workspace ? -1 : 1
      })
    }
    return { groups, workspaces }
  }

  function destination(group, previous, openOnly = false) {
    const choices = group.rows.filter(row => {
      const allowed = capabilities(row)
      return allowed.canSelect || (!openOnly && allowed.canReopen)
    })
    return choices.find(row => row.profile === previous) || choices.find(row => row.open) || choices[0]
  }

  // Search the display title and host only. Never index a raw address
  // (including its credentials, path, query or fragment) as a fallback.
  function tabMatches(tabs, titleOf, input) {
    const query = input.trim().normalize().toLowerCase()
    const words = query ? query.split(/\s+/) : []
    const matches = []
    for (const tab of tabs) {
      const title = titleOf(tab)
      let host = ''
      if (query) {
        if (!tab.start && URL.canParse(tab.url)) {
          const url = new URL(tab.url)
          if (url.protocol === 'https:' || url.protocol === 'http:') host = url.host
        }
        const label = title.normalize().toLowerCase()
        if (!words.every(word => label.includes(word) || host.includes(word))) continue
      }
      matches.push({ tab, title, host })
    }
    return matches
  }

  // Keep catalog rows intact. A matching title and a help request on
  // different workspaces must never make the group a match.
  function boardMatches(group, input, helpOnly, nameOf) {
    const words = input.trim().normalize().toLowerCase().split(/\s+/)
    const profile = group.id.toLowerCase()
    const terms = words.filter(word => !profile.includes(word))
    const rows = group.rows.filter(row => {
      if (helpOnly && row.control !== 'help_requested') return false
      if (!terms.length) return true
      const name = nameOf(row).normalize().toLowerCase()
      return terms.every(term => name.includes(term) || row.workspace.toLowerCase().includes(term))
    })
    return { rows, visible: rows.length > 0 || (!helpOnly && !terms.length) }
  }

  return { capabilities, build, destination, tabMatches, boardMatches }
})()

if (typeof module !== 'undefined') module.exports = workspaceModel
