import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { registerHooks } from 'node:module'
import test from 'node:test'

registerHooks({
  resolve(specifier, context, next) {
    return next(['./controls', './budget'].includes(specifier) ? specifier + '.ts' : specifier, context)
  },
})
const { evaluateConfigFit } = await import('../src/budget.ts')
const { cardKnown, cardPower, effectiveValue, recommend } = await import('../src/recommend.ts')

const gb = 2 ** 30
const pc = (gpu, vram, screen = [1920, 1080], logicalCores = 16, ram = 32) => ({
  gpu, vramBytes: vram * gb, vendorId: 0x1002, displayWidth: screen[0], displayHeight: screen[1],
  logicalCores, ramBytes: ram * gb,
})
const config = { launch: { console: 'series-x', resolution: 'default', dlssInt8: 'off', dlssPreset: 'default' }, paths: {} }
const advice = hw => Object.fromEntries(recommend(hw, config, {}).map(item => [item.key, item.value]))

test('a card is rated by its own model, or by VRAM when unknown', () => {
  for (const [name, vram, power] of [
    ['AMD Radeon RX 6500 XT', 4, 0], ['AMD Radeon RX 5700 XT', 8, 0], ['AMD Radeon RX 6600', 8, 1],
    ['AMD Radeon RX 7600 XT', 16, 1], ['AMD Radeon RX 6700 XT', 12, 2], ['AMD Radeon RX 7700S', 8, 1],
    ['AMD Radeon RX 6800M', 12, 2], ['AMD Radeon RX 9060 XT', 16, 2], ['AMD Radeon RX 9060', 8, 1],
    ['AMD Radeon RX 6800', 16, 3], ['AMD Radeon RX 7900 XTX', 24, 3], ['AMD Radeon RX 9070 XT', 16, 3],
    ['AMD Radeon(TM) Graphics', 2, 0], ['AMD Radeon 780M Graphics', 16, 0], ['AMD Radeon(TM) 890M Graphics', 8, 0],
    ['AMD Radeon(TM) 8060S Graphics', 96, 1], ['AMD Radeon PRO W7900', 48, 3], ['AMD Radeon PRO W6600', 8, 1],
    ['AMD Radeon PRO W6400', 4, 0], ['AMD Radeon AI PRO R9700', 32, 3], ['AMD Radeon RX 7600M XT', 8, 0], ['Example GPU', 8, 1], ['Example GPU', 24, 2], [undefined, undefined, 0],
  ]) assert.equal(cardPower({ gpu: name, vramBytes: vram && vram * gb }), power, name)
  assert.equal(cardKnown({ gpu: 'AMD Radeon RX 7800 XT' }), true)
  assert.equal(cardKnown({ gpu: 'AMD Radeon 780M Graphics' }), true)
  assert.equal(cardKnown({ gpu: 'AMD Radeon PRO W7800' }), true)
  assert.equal(cardKnown({ gpu: 'Example GPU' }), false)
})

test('different PCs get different settings', () => {
  const entry = advice(pc('AMD Radeon RX 6500 XT', 4, [1920, 1080], 8, 16))
  const high = advice(pc('AMD Radeon RX 7900 XTX', 24, [2560, 1440], 24, 32))
  assert.equal(entry.console, 'series-s')
  assert.equal(entry.texture_detail, '2 levels down')
  assert.equal(entry.frame_generation, 'default')
  assert.equal(entry.crowd_density, '50%')
  assert.equal(high.console, 'series-x')
  assert.equal(high.texture_detail, 'full')
  assert.equal(high.crowd_density, '100%')
  assert.equal(high.draw_scale, '100%')
  assert.equal(high.frame_generation, '2x')
})

test('a larger screen never raises render quality, and little RAM lowers the crowds', () => {
  const order = ['quality', 'balanced', 'performance', 'ultra performance']
  for (const [name, vram] of [['AMD Radeon RX 6600', 8], ['AMD Radeon RX 6700 XT', 12], ['AMD Radeon RX 7900 XT', 20]]) {
    const modes = [[1920, 1080], [2560, 1440], [3840, 2160]].map(screen => order.indexOf(advice(pc(name, vram, screen)).upscaler_mode))
    assert.ok(modes.every(mode => mode >= 0))
    assert.deepEqual(modes, [...modes].sort(), name)
  }
  assert.equal(advice(pc('AMD Radeon RX 7900 XT', 20, [2560, 1440], 24, 12)).traffic_density, '50%')
})

test('recommended settings fit the card from 8 GB up on common screens', () => {
  for (const [name, vram] of [['AMD Radeon RX 6600', 8], ['AMD Radeon RX 6750 XT', 12], ['AMD Radeon RX 7800 XT', 16], ['AMD Radeon RX 7900 XTX', 24]]) {
    for (const screen of [[1920, 1080], [2560, 1440], [3440, 1440], [3840, 2160]]) {
      const hw = pc(name, vram, screen), { console, resolution, ...settings } = advice(hw)
      assert.equal(evaluateConfigFit(hw, { ...config, launch: { ...config.launch, console, resolution } }, settings).verdict, 'fits', name + screen)
    }
  }
})

test('integrated GPUs get light settings whatever memory the BIOS gives them', () => {
  for (const vram of [0.5, 4, 16]) {
    const chip = advice(pc('AMD Radeon 780M Graphics', vram, [1920, 1080], 16, 16))
    assert.deepEqual([chip.console, chip.draw_scale, chip.upscaler_mode, chip.frame_generation], ['series-s', '50%', 'performance', 'default'])
  }
})

test('missing hardware facts still give usable settings', () => {
  const values = advice({ logicalCores: 0, os: '' })
  assert.equal(values.console, 'series-s')
  assert.equal(values.texture_detail, 'full')
  assert.ok(recommend({ logicalCores: 0, os: '' }, config, {}).every(item => !/NaN|undefined/.test(item.reason.join())))
})

test('every proposed value exists in the game settings', () => {
  const source = readFileSync(new URL('../../crates/larp-game/src/settings.rs', import.meta.url), 'utf8')
  for (const hw of [pc('AMD Radeon RX 6500 XT', 4), pc('AMD Radeon RX 6700 XT', 12, [3840, 2160], 12), pc('AMD Radeon RX 9070 XT', 16)]) {
    for (const { key, value, launch } of recommend(hw, config, {})) {
      if (launch || value === 'default') continue
      assert.ok(source.includes('"' + key + '"'), key)
      assert.ok(source.includes('"' + value + '"'), key + '=' + value)
    }
  }
})

test('the game is never left on its 30 FPS default, and a 120 FPS choice stays', () => {
  const hw = pc('AMD Radeon RX 6500 XT', 4)
  assert.equal(advice(hw).frame_rate, '60')
  assert.equal(recommend(hw, config, { frame_rate: '120' }).find(item => item.key === 'frame_rate').value, '120')
  assert.notEqual(effectiveValue('frame_rate', 'default', 'series-s'), '60')
})

test('defaults are compared by what they do', () => {
  assert.equal(effectiveValue('upscaler', 'default', 'series-x'), effectiveValue('upscaler', 'fsr', 'series-x'))
  assert.notEqual(effectiveValue('upscaler', 'off', 'series-x'), 'fsr')
  assert.equal(effectiveValue('frame_generation', 'off', 'series-x'), effectiveValue('frame_generation', 'default', 'series-x'))
  assert.equal(effectiveValue('draw_scale', 'default', 'series-x'), '100%')
})
