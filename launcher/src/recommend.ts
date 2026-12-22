import { evaluateConfigFit } from './budget'
import { defaultUpscalerMode, outputSize } from './controls'
import type { Config, Hardware, Values } from './types'

/** One proposed change. The reason is a source string with its arguments. */
export type Advice = { key: string; launch?: true; value: string; reason: [string, ...(string | number)[]] }

const gb = 2 ** 30

// Radeon 680M, 780M, 890M, 8060S... or a plain "Radeon(TM) Graphics".
const integrated = /\bRadeon(?:\(TM\))?\s+(?:(\d{3,4})[MS]\b|(?:Vega\s+\d+\s+)?Graphics\b)/i
const workstation = /\bPRO\s+[WVR]([6-9])(\d{3})/i

/**
 * Rough strength of a card, 0 (entry) to 3 (high end), from its name alone.
 * Names outside the Radeon families from RX 6000 on fall back to their VRAM.
 */
export function cardPower(hw: Hardware): number {
  // The memory an integrated GPU reports is a BIOS choice, not a sign of speed.
  const chip = integrated.exec(hw.gpu ?? '')
  if (chip) return Number(chip[1] ?? 0) >= 8000 ? 1 : 0
  const pro = workstation.exec(hw.gpu ?? '')
  if (pro) return pro[1] === '9' || Number(pro[2]) >= 800 ? 3 : Number(pro[2]) >= 700 ? 2 : Number(pro[2]) >= 500 ? 1 : 0
  const match = /\bRX\s*([5-9])(\d{3})\s*(XTX|XT|GRE|M|S)?\b/i.exec(hw.gpu ?? '')
  const vram = (hw.vramBytes ?? 0) / gb
  if (!match) return vram >= 15 ? 2 : vram >= 7.5 ? 1 : 0
  const family = Number(match[1]), model = Number(match[2]), suffix = (match[3] ?? '').toUpperCase()
  if (family === 5) return 0
  if (family === 9) return model >= 70 ? 3 : model >= 60 && suffix === 'XT' ? 2 : 1
  const power = model >= 800 ? 3 : model >= 700 ? 2 : model >= 600 ? 1 : 0
  return Math.max(0, power - (suffix === 'M' || suffix === 'S' ? 1 : 0))
}

export function cardKnown(hw: Hardware): boolean {
  const name = hw.gpu ?? ''
  return /\bRX\s*[5-9]\d{3}/i.test(name) || integrated.test(name) || workstation.test(name)
}

// Output megapixels each strength handles. Ray tracing keeps the GPU the limit,
// so a card at its comfort already takes the performance mode.
const comfort = [1, 2.1, 3.7, 8.3]
const drawDistance = ['50%', '70%', '80%', '100%']

function upscalerMode(power: number, output: string): string {
  const [w, h] = output.split('x').map(Number)
  const load = w * h / 1e6 / comfort[power]
  return load > 3 ? 'ultra performance' : load > 0.8 ? 'performance' : load > 0.45 ? 'balanced' : 'quality'
}

/** Settings for the most speed on this PC. Nothing here is specific to one machine. */
export function recommend(hw: Hardware, config: Config, values: Values): Advice[] {
  const power = cardPower(hw)
  const vram = (hw.vramBytes ?? 0) / gb
  const ram = (hw.ramBytes ?? 0) / gb
  const threads = hw.logicalCores
  const console = power === 3 && vram >= 11.5 ? 'series-x' : 'series-s'
  const output = outputSize(console, 'default', hw, config.launch.ultrawide)
  // Installed memory reads slightly under its nominal size.
  const lowRam = ram > 0 && ram < 15
  const crowd = lowRam || power === 0 || threads <= 8 ? '50%' : threads <= 12 ? '75%' : '100%'

  const settings: Values = {
    upscaler: 'fsr',
    upscaler_mode: upscalerMode(power, output),
    texture_detail: 'full',
    draw_scale: drawDistance[power],
    crowd_density: crowd,
    traffic_density: crowd,
    frame_generator: 'fsr',
    frame_generation: power ? '2x' : 'default',
    // Left on Auto the game can hold 30 FPS. A higher cap already chosen stays.
    frame_rate: values.frame_rate === '120' ? '120' : '60',
  }
  const fits = () => evaluateConfigFit(hw, { ...config, launch: { ...config.launch, console, resolution: 'default' } },
    { ...values, ...settings }).verdict === 'fits'
  // Unknown VRAM cannot be budgeted: keep the card-independent choices.
  if (vram > 0) {
    for (const [key, value] of [
      ['texture_detail', '1 level down'], ['texture_detail', '2 levels down'], ['frame_generation', 'default'],
    ] as const) {
      if (fits()) break
      settings[key] = value
    }
  }

  const vramText = Math.round(vram)
  const crowdReason: Advice['reason'] = lowRam
    ? ['Saves memory on a PC with {0} GB of RAM.', Math.round(ram)] : ['Set for your processor’s {0} threads.', threads]
  const reasons: Record<string, Advice['reason']> = {
    upscaler: ['Made for Radeon cards.'],
    upscaler_mode: ['Best speed for your card at {0}.', output.replace('x', '×')],
    texture_detail: ['Keeps textures within your {0} GB of VRAM.', vramText],
    draw_scale: ['Set for your graphics card.'],
    crowd_density: crowdReason,
    traffic_density: crowdReason,
    frame_generator: ['Made for Radeon cards.'],
    frame_generation: settings.frame_generation === '2x'
      ? ['Smoother motion, with slightly more input lag.'] : ['Too heavy for this card.'],
    frame_rate: ['Left on Auto, the game can stay at 30 FPS.'],
  }
  const screen = hw.displayWidth && hw.displayHeight ? `${hw.displayWidth}×${hw.displayHeight}` : ''
  return [
    { key: 'console', launch: true, value: console, reason: vram > 0
      ? ['Suits your card and its {0} GB of VRAM.', vramText] : ['Set for your graphics card.'] },
    { key: 'resolution', launch: true, value: 'default', reason: screen
      ? ['Follows your {0} screen.', screen] : ['Follows your screen.'] },
    ...Object.entries(settings).map(([key, value]) => ({ key, value, reason: reasons[key] })),
  ]
}

/** What a saved 'default' stands for, so that an equal choice is not proposed. */
export function effectiveValue(key: string, value: string, console: string): string {
  if (value !== 'default' && value !== 'off') return value
  switch (key) {
    case 'upscaler': return value === 'off' ? 'off' : 'fsr'
    case 'frame_generator': return 'fsr'
    case 'upscaler_mode': return defaultUpscalerMode(console)
    case 'texture_detail': return 'full'
    case 'draw_scale': case 'crowd_density': case 'traffic_density': return '100%'
    default: return 'default'
  }
}
