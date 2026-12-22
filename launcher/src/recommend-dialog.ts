import { consoleField } from './pages/settings/presets'
import { settingCopy } from './pages/settings/copy'
import {
  activeConsoleProfile, applyWithUndo, consoleProfileEdit, presetOverrides, type GraphicsPreset,
} from './graphics-presets'
import { t } from './i18n'
import { compactGpuName, formatChoiceLabel, settingValue, tx } from './render'
import { cardKnown, effectiveValue, recommend, type Advice } from './recommend'
import { state } from './state'
import type { LaunchOptions } from './types'
import { esc } from './ui'
import { clearTrimUndo } from './vram-fit'

function current(item: Advice): string {
  if (item.key === 'console') return activeConsoleProfile()
  return item.launch ? String(state.config.launch[item.key as keyof LaunchOptions]) : settingValue(item.key)
}

/** The recommendations that would change something on this PC. */
export function pendingAdvice(): Advice[] {
  const hw = state.hardware
  if (!hw || state.hardwarePending || !state.settingsLoaded) return []
  const all = recommend(hw, state.config, state.values)
  const console = all.find(item => item.key === 'console')!.value
  const pins: readonly string[] = presetOverrides()
  const generating = all.find(item => item.key === 'frame_generation')!.value !== 'default'
  return all.filter(item => {
    if (pins.includes(item.key) || (item.key === 'frame_generator' && !generating)) return false
    if (item.launch) return current(item) !== item.value
    return effectiveValue(item.key, current(item), console) !== effectiveValue(item.key, item.value, console)
  })
}

export function adviceEdit(items: Advice[]): GraphicsPreset {
  const edit: GraphicsPreset = { launch: {}, settings: {} }
  for (const item of items) {
    if (item.key === 'console') {
      // Leaving PS5 Pro also gives back its detail overrides.
      const { launch, settings } = consoleProfileEdit(item.value)
      Object.assign(edit.launch, launch)
      edit.settings = { ...settings, ...edit.settings }
    } else if (item.launch) Object.assign(edit.launch, { [item.key]: item.value })
    else edit.settings[item.key] = item.value
  }
  return edit
}

function label(key: string): string {
  return key === 'console' ? t('Console profile') : key === 'resolution' ? t('Resolution') : t(settingCopy[key].label)
}

function choice(key: string, value: string): string {
  if (key === 'console') return t(consoleField.choices!.find(([id]) => id === value)?.[1] ?? value)
  if (key === 'resolution') return value === 'default' ? t('Auto') : value.replace('x', '×')
  if (key === 'frame_generation' && value === 'default') return t('Off')
  return value === 'default' ? t('Default') : formatChoiceLabel(value)
}

function facts(): string {
  const hw = state.hardware!
  const list = [compactGpuName(hw.gpu)]
  if (hw.vramBytes) list.push(t('{0} GB VRAM', Math.round(hw.vramBytes / 2 ** 30)))
  if (hw.logicalCores) list.push(t('{0} threads', hw.logicalCores))
  if (hw.ramBytes) list.push(t('{0} GB RAM', Math.round(hw.ramBytes / 2 ** 30)))
  if (hw.displayWidth && hw.displayHeight) list.push(`${hw.displayWidth}×${hw.displayHeight}`)
  return list.map(fact => `<li><bdi>${esc(fact)}</bdi></li>`).join('')
}

export function showRecommended(): void {
  if (!state.hardware || state.hardwarePending || !state.settingsLoaded || state.editingProfile || state.updateInstalling ||
      document.querySelector('dialog.version-picker')) return
  const items = pendingAdvice()
  const dialog = document.createElement('dialog')
  dialog.className = 'version-picker recommend'
  dialog.setAttribute('aria-labelledby', 'recommend-title')
  dialog.innerHTML = `
    <h2 id="recommend-title">${tx('Recommended for your PC')}</h2>
    <ul class="pc-facts">${facts()}</ul>
    <p>${items.length ? tx('Untick anything you want to keep as it is.') : tx('You already use the recommended settings.')}</p>
    ${cardKnown(state.hardware) ? '' : `<p>${tx('Your card was not recognized, so these choices go by its VRAM.')}</p>`}
    ${items.length ? `<div class="advice" tabindex="-1">${items.map((item, index) => `<label>
      <input type="checkbox" data-advice="${index}" checked>
      <span><strong>${esc(label(item.key))}</strong><small>${tx(...item.reason)}</small></span>
      <span class="advice-change"><s>${esc(choice(item.key, current(item)))}</s> <b>${esc(choice(item.key, item.value))}</b></span>
    </label>`).join('')}</div>
    <p>${tx('Estimated for speed from your hardware, not measured in game. You can undo it from Graphics.')}</p>` : ''}
    <div class="version-actions">
      <button class="btn" type="button">${items.length ? tx('Cancel') : tx('Close')}</button>
      ${items.length ? `<button class="btn primary" type="button">${tx('Apply')}</button>` : ''}
    </div>`
  const [cancel, apply] = dialog.querySelectorAll('button')
  const boxes = [...dialog.querySelectorAll<HTMLInputElement>('[data-advice]')]
  dialog.onclose = () => dialog.remove()
  cancel.onclick = () => dialog.close()
  if (apply) {
    dialog.onchange = () => { apply.disabled = !boxes.some(box => box.checked) }
    apply.onclick = () => {
      if (!dialog.open) return
      dialog.close()
      clearTrimUndo()
      applyWithUndo(adviceEdit(items.filter((_, index) => boxes[index].checked)), t('Recommended for your PC'), undefined, true)
    }
  }
  document.querySelector('#app')!.append(dialog)
  dialog.showModal()
}
