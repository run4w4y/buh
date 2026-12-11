import { describe, expect, it } from 'vitest'

import {
  nextListboxIndex,
  parseTooltipPlacement,
  resolveMaxHeight,
  resolveWidthStyle,
} from './floating.ts'

describe('parseTooltipPlacement', () => {
  it('maps valid tooltip sides and falls back to top', () => {
    expect(parseTooltipPlacement('top')).toBe('top')
    expect(parseTooltipPlacement('bottom')).toBe('bottom')
    expect(parseTooltipPlacement('left')).toBe('left')
    expect(parseTooltipPlacement('right')).toBe('right')
    expect(parseTooltipPlacement(undefined)).toBe('top')
    expect(parseTooltipPlacement('diagonal')).toBe('top')
  })
})

describe('resolveMaxHeight', () => {
  it('clamps available height between min_px and optional max_px', () => {
    expect(resolveMaxHeight(500, { min_px: 120, max_px: 300 })).toBe(300)
    expect(resolveMaxHeight(220, { min_px: 120, max_px: 300 })).toBe(220)
    expect(resolveMaxHeight(80, { min_px: 120, max_px: 300 })).toBe(120)
    expect(resolveMaxHeight(500, { min_px: 120 })).toBe(500)
    expect(resolveMaxHeight(60, { min_px: 120 })).toBe(120)
  })
})

describe('resolveWidthStyle', () => {
  it('computes exact width or floored minWidth from reference width', () => {
    expect(resolveWidthStyle(182.4, { mode: 'exact' })).toEqual({ width: '182px' })
    expect(resolveWidthStyle(96, { mode: 'min', min_px: 140 })).toEqual({ minWidth: '140px' })
    expect(resolveWidthStyle(220.6, { mode: 'min', min_px: 140 })).toEqual({ minWidth: '221px' })
  })
})

describe('nextListboxIndex', () => {
  it('navigates and wraps listbox indices cleanly', () => {
    expect(nextListboxIndex('ArrowDown', -1, 4)).toBe(0)
    expect(nextListboxIndex('ArrowDown', 3, 4)).toBe(0)
    expect(nextListboxIndex('ArrowUp', -1, 4)).toBe(3)
    expect(nextListboxIndex('ArrowUp', 0, 4)).toBe(3)
    expect(nextListboxIndex('Home', 2, 4)).toBe(0)
    expect(nextListboxIndex('End', 1, 4)).toBe(3)
    expect(nextListboxIndex('Enter', 1, 4)).toBeNull()
    expect(nextListboxIndex('ArrowDown', 0, 0)).toBeNull()
  })
})
