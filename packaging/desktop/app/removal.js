'use strict'

// Local chrome only. Review a profile's entire catalog, independent of the
// overview's current search, selected tab or human handoff.
function removalDialog({ $, text, node, workspaceName, workspaceCount, perform }) {
  const sheet = $('removal')
  const title = $('removal-title')
  const scope = $('removal-scope')
  const items = $('removal-items')
  const error = $('removal-error')
  const cancel = $('removal-cancel')
  const submit = $('removal-confirm')
  const all = $('remove-closed')
  const profileAction = $('removal-profile-action')
  const profileButton = $('remove-profile')
  let visit

  function close() {
    if (visit?.committing) return
    visit = null
    sheet.close()
  }

  function row(entry, choose) {
    const li = node('li')
    const label = workspaceName(entry)
    const caption = node('div')
    caption.append(node('bdi', '', label))
    if (label !== entry.workspace) caption.append(node('small', '', entry.workspace))
    li.append(caption)
    if (choose) {
      const button = node('button', 'danger', text('Delete…'))
      button.setAttribute('aria-label', text('Delete workspace {0}', label + ' · ' + entry.workspace))
      button.onclick = choose
      li.append(button)
    }
    return li
  }

  function failed() {
    error.textContent = text('Could not delete. Check the list and try again.')
    error.hidden = false
    submit.hidden = true
    cancel.disabled = false
    cancel.focus()
  }

  async function review(session, target, id) {
    if (visit !== session || session.reviewing) return
    session.reviewing = true
    all.hidden = profileAction.hidden = true
    items.replaceChildren()
    scope.textContent = text('Checking selection…')
    cancel.focus()
    const command = { op: 'delete', target, profile: session.id }
    if (target === 'workspace') command.id = id
    try {
      const preview = await perform(command)
      if (visit !== session) return
      const whole = target === 'profile'
      if (preview.profile !== session.id || preview.deleted || !/^[a-f0-9]{64}$/.test(preview.confirm) ||
          !Array.isArray(preview.workspaces) || preview.count !== preview.workspaces.length ||
          (!whole && !preview.count)) return failed()
      title.textContent = whole ? text('Delete profile?') : text('Permanently delete {0}?', workspaceCount(preview.count))
      if (whole) $('removal-profile').textContent = session.id + ' · ' + workspaceCount(preview.count)
      scope.textContent = text(whole
        ? 'All workspaces, sign-ins, site data, downloads and history in this profile will be lost. This cannot be undone.'
        : 'Removes conversation links, downloads and history for the listed workspaces. Shared sign-ins stay. This cannot be undone.')
      items.replaceChildren(...preview.workspaces.map(entry => row(entry)))
      submit.hidden = false
      submit.disabled = false
      submit.onclick = async () => {
        if (visit !== session || session.committing) return
        session.committing = true
        submit.disabled = cancel.disabled = true
        try {
          const result = await perform({ ...command, confirm: preview.confirm })
          if (result.profile !== session.id || !result.deleted) throw new Error('Invalid deletion response')
          session.committing = false
          close()
        } catch {
          session.committing = false
          failed()
        }
      }
    } catch {
      if (visit === session) failed()
    }
  }

  function show(group) {
    if (!group || sheet.open) return
    const session = { id: group.id }
    visit = session
    const candidates = group.rows.filter(r => !r.open && !r.error && r.workspace !== 'default')
    const busy = group.rows.some(r => r.open || r.error)
    $('removal-profile').textContent = group.id
    title.textContent = text('Closed workspaces') + ' (' + candidates.length + ')'
    scope.textContent = text(candidates.length
      ? 'All closed workspaces in this profile are shown, including filtered results. Open and default workspaces are kept.'
      : 'No closed workspaces to delete. Open and default workspaces are kept.')
    items.replaceChildren(...candidates.map(entry => row(entry, () => review(session, 'workspace', entry.workspace))))
    error.hidden = submit.hidden = true
    submit.onclick = null
    cancel.disabled = false
    all.hidden = !candidates.length
    all.onclick = () => review(session, 'closed')
    profileAction.hidden = group.id === 'default'
    $('removal-warning').textContent = text(busy
      ? 'Close all workspaces before deleting this profile.'
      : 'Deleting this profile also removes its sign-ins.')
    profileButton.disabled = busy
    profileButton.onclick = () => review(session, 'profile')
    sheet.showModal()
    cancel.focus()
  }

  cancel.onclick = close
  sheet.oncancel = event => { event.preventDefault(); close() }
  sheet.onclose = () => {
    if (sheet.open) return
    items.replaceChildren()
    all.onclick = profileButton.onclick = submit.onclick = null
  }
  return { show, close, get open() { return sheet.open } }
}
