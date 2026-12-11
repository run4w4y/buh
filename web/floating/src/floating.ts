import {
  autoUpdate,
  computePosition,
  flip,
  hide,
  offset,
  shift,
  size,
  type Middleware,
  type Placement,
} from '@floating-ui/dom'

export type ReferenceTarget =
  | { readonly by: 'id'; readonly value: string }
  | { readonly by: 'selector'; readonly value: string }

export type MatchWidth =
  | { readonly mode: 'exact' }
  | { readonly mode: 'min'; readonly min_px: number }

export interface HeightConstraint {
  readonly min_px: number
  readonly max_px?: number
}

export interface FloatingOptions {
  readonly reference: ReferenceTarget
  readonly floating_id: string
  readonly placement: Placement
  readonly offset: number
  readonly padding: number
  readonly exclusive_group?: string
  readonly match_width?: MatchWidth
  readonly constrain_height?: HeightConstraint
  readonly close_on_tab?: boolean
  readonly close_on_reference_hidden?: boolean
  readonly refocus_on_escape?: boolean
  readonly listbox_keyboard?: boolean
}

export type CloseCallback = (notify: boolean) => void

export interface FloatingApi {
  readonly mountFloating: (options: FloatingOptions, onDone: CloseCallback) => void
  readonly unmount: (floatingId: string) => void
  readonly initTooltips: () => void
}

interface ActiveEntry {
  readonly id: string
  readonly exclusiveGroup: string | undefined
  readonly floating: HTMLElement
  readonly close: (notify: boolean, refocus: boolean) => void
}

interface ActiveTooltip {
  readonly trigger: HTMLElement
  readonly tooltip: HTMLElement
  stopAutoUpdate: () => void
  reqId: number
}

const TOOLTIP_PLACEMENTS: Readonly<Record<string, Placement>> = {
  top: 'top',
  bottom: 'bottom',
  left: 'left',
  right: 'right',
}

export const parseTooltipPlacement = (raw: string | undefined): Placement =>
  (raw !== undefined ? TOOLTIP_PLACEMENTS[raw] : undefined) ?? 'top'

export const resolveMaxHeight = (availableHeight: number, constraint: HeightConstraint): number => {
  const clamped = Math.max(constraint.min_px, availableHeight)
  return constraint.max_px !== undefined ? Math.min(constraint.max_px, clamped) : clamped
}

export const resolveWidthStyle = (
  referenceWidth: number,
  matchWidth: MatchWidth,
): { readonly width?: string; readonly minWidth?: string } => {
  if (matchWidth.mode === 'exact') {
    return { width: `${Math.round(referenceWidth)}px` }
  }

  return { minWidth: `${Math.round(Math.max(referenceWidth, matchWidth.min_px))}px` }
}

export const nextListboxIndex = (
  key: string,
  activeIndex: number,
  count: number,
): number | null => {
  if (count <= 0) {
    return null
  }

  switch (key) {
    case 'Home':
      return 0
    case 'End':
      return count - 1
    case 'ArrowDown':
      return activeIndex >= 0 ? (activeIndex + 1) % count : 0
    case 'ArrowUp':
      return activeIndex >= 0 ? (activeIndex - 1 + count) % count : count - 1
    default:
      return null
  }
}

const showPopoverSafe = (el: HTMLElement): void => {
  try {
    if (!el.matches(':popover-open')) {
      el.showPopover()
    }
  } catch {
    // Ignore environments without Popover API support.
  }
}

const hidePopoverSafe = (el: HTMLElement): void => {
  try {
    if (el.matches(':popover-open')) {
      el.hidePopover()
    }
  } catch {
    // Ignore environments without Popover API support.
  }
}

const resolveReference = (target: ReferenceTarget): HTMLElement | null => {
  const el =
    target.by === 'id'
      ? document.getElementById(target.value)
      : document.querySelector(target.value)
  return el instanceof HTMLElement ? el : null
}

const activeEntries = new Map<string, ActiveEntry>()
const openStack: string[] = []

const removeFromStack = (id: string): void => {
  const idx = openStack.indexOf(id)
  if (idx >= 0) {
    openStack.splice(idx, 1)
  }
}

const isInsideHigherFloating = (id: string, target: Node): boolean => {
  const idx = openStack.indexOf(id)
  if (idx < 0) {
    return false
  }

  for (let i = idx + 1; i < openStack.length; i += 1) {
    const higherId = openStack[i]
    const higher = higherId !== undefined ? activeEntries.get(higherId) : undefined
    if (higher?.floating.contains(target)) {
      return true
    }
  }

  return false
}

const updateSelectScrollIndicators = (floating: HTMLElement): void => {
  const scrollUp = floating.querySelector<HTMLElement>('[data-select-scroll-up]')
  const scrollDown = floating.querySelector<HTMLElement>('[data-select-scroll-down]')
  if (!scrollUp || !scrollDown) {
    return
  }

  const canUp = floating.scrollTop > 2
  const canDown = floating.scrollTop + floating.clientHeight < floating.scrollHeight - 2
  scrollUp.style.display = canUp ? 'flex' : 'none'
  scrollDown.style.display = canDown ? 'flex' : 'none'
}

export const mountFloating = (options: FloatingOptions, onDone: CloseCallback): void => {
  const reference = resolveReference(options.reference)
  const floating = document.getElementById(options.floating_id)

  if (!reference || !floating) {
    onDone(true)
    return
  }

  // Close any stale entry for the same element silently.
  activeEntries.get(options.floating_id)?.close(false, false)

  // Close other active entries sharing the same exclusive group (e.g. selects or menus).
  if (options.exclusive_group !== undefined) {
    for (const [otherId, entry] of [...activeEntries.entries()]) {
      if (otherId !== options.floating_id && entry.exclusiveGroup === options.exclusive_group) {
        entry.close(true, false)
      }
    }
  }

  let closed = false
  let revealed = false
  let reqId = 0
  let stopAutoUpdate: (() => void) | null = null

  const onFloatingScroll = (): void => {
    updateSelectScrollIndicators(floating)
  }

  const close = (notify: boolean, refocus: boolean): void => {
    if (closed) {
      return
    }
    closed = true

    stopAutoUpdate?.()
    stopAutoUpdate = null
    activeEntries.delete(options.floating_id)
    removeFromStack(options.floating_id)

    document.removeEventListener('pointerdown', onPointerDown, true)
    document.removeEventListener('keydown', onKeyDown, true)
    floating.removeEventListener('scroll', onFloatingScroll)

    floating.style.opacity = ''
    hidePopoverSafe(floating)

    if (refocus) {
      try {
        reference.focus()
      } catch {
        // Ignore non-focusable reference elements.
      }
    }

    onDone(notify)
  }

  const onPointerDown = (e: PointerEvent): void => {
    const target = e.target
    if (!(target instanceof Node)) {
      return
    }

    if (
      floating.contains(target) ||
      reference.contains(target) ||
      isInsideHigherFloating(options.floating_id, target)
    ) {
      return
    }

    close(true, false)
  }

  const getListboxOptions = (): HTMLElement[] =>
    Array.from(
      floating.querySelectorAll<HTMLElement>('[data-select-option]:not([aria-disabled="true"])'),
    )

  const onKeyDown = (e: KeyboardEvent): void => {
    if (openStack[openStack.length - 1] !== options.floating_id) {
      return
    }

    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      close(true, Boolean(options.refocus_on_escape))
      return
    }

    if (options.close_on_tab && e.key === 'Tab') {
      close(true, false)
      return
    }

    if (options.listbox_keyboard) {
      const opts = getListboxOptions()
      const activeIdx =
        document.activeElement instanceof HTMLElement ? opts.indexOf(document.activeElement) : -1
      const nextIdx = nextListboxIndex(e.key, activeIdx, opts.length)
      if (nextIdx !== null) {
        e.preventDefault()
        e.stopPropagation()
        const target = opts[nextIdx]
        if (target) {
          target.focus()
          target.scrollIntoView({ block: 'nearest' })
        }
      }
    }
  }

  const middleware: Middleware[] = [
    offset(options.offset),
    flip({ padding: options.padding }),
    shift({ padding: options.padding }),
    size({
      padding: options.padding,
      apply: ({ rects, availableHeight, availableWidth, elements }) => {
        const style = elements.floating.style
        style.maxWidth = `${Math.max(0, Math.floor(availableWidth))}px`

        if (options.match_width !== undefined) {
          const widthStyle = resolveWidthStyle(rects.reference.width, options.match_width)
          if (widthStyle.width !== undefined) {
            style.width = widthStyle.width
          }
          if (widthStyle.minWidth !== undefined) {
            style.minWidth = widthStyle.minWidth
          }
        }

        if (options.constrain_height !== undefined) {
          const maxHeight = resolveMaxHeight(availableHeight, options.constrain_height)
          style.maxHeight = `${Math.floor(maxHeight)}px`
        }
      },
    }),
  ]

  if (options.close_on_reference_hidden) {
    middleware.push(hide({ padding: 0 }))
  }

  floating.style.position = 'fixed'
  floating.style.margin = '0'
  floating.style.inset = 'auto'
  floating.style.opacity = '0'

  showPopoverSafe(floating)

  activeEntries.set(options.floating_id, {
    id: options.floating_id,
    exclusiveGroup: options.exclusive_group,
    floating,
    close,
  })
  openStack.push(options.floating_id)

  const updatePosition = (): void => {
    if (closed || !floating.isConnected || !reference.isConnected) {
      close(true, false)
      return
    }

    const currentReq = ++reqId

    void computePosition(reference, floating, {
      strategy: 'fixed',
      placement: options.placement,
      middleware,
    }).then(({ x, y, placement: finalPlacement, middlewareData }) => {
      if (closed || currentReq !== reqId || !floating.isConnected) {
        return
      }

      if (options.close_on_reference_hidden && middlewareData.hide?.referenceHidden) {
        close(true, false)
        return
      }

      const side = finalPlacement.split('-')[0] ?? 'bottom'
      floating.style.left = `${Math.round(x)}px`
      floating.style.top = `${Math.round(y)}px`
      floating.dataset.placement = finalPlacement
      floating.dataset.side = side

      if (floating.dataset.name === 'SelectContent') {
        floating.setAttribute('data-position', side === 'top' ? 'Above' : 'Below')
      }

      if (!revealed) {
        revealed = true
        floating.style.opacity = ''

        if (options.listbox_keyboard) {
          const selected = floating.querySelector<HTMLElement>('[aria-selected="true"]')
          selected?.scrollIntoView({ block: 'nearest' })
        }
      }

      updateSelectScrollIndicators(floating)
    })
  }

  stopAutoUpdate = autoUpdate(reference, floating, updatePosition)

  document.addEventListener('pointerdown', onPointerDown, true)
  document.addEventListener('keydown', onKeyDown, true)
  floating.addEventListener('scroll', onFloatingScroll)
}

export const unmount = (floatingId: string): void => {
  activeEntries.get(floatingId)?.close(false, false)
}

let tooltipsInitialized = false
let activeTooltip: ActiveTooltip | null = null

const findTooltipTrigger = (target: EventTarget | null): HTMLElement | null => {
  if (!(target instanceof Element)) {
    return null
  }
  const el = target.closest('[data-buh-tooltip-trigger]')
  return el instanceof HTMLElement ? el : null
}

const hideActiveTooltip = (): void => {
  if (!activeTooltip) {
    return
  }

  const current = activeTooltip
  activeTooltip = null
  current.stopAutoUpdate()
  current.tooltip.style.opacity = ''
  hidePopoverSafe(current.tooltip)
}

const showTooltipForTrigger = (trigger: HTMLElement): void => {
  if (activeTooltip?.trigger === trigger) {
    return
  }

  const tooltipId = trigger.dataset.buhTooltipTrigger
  if (!tooltipId) {
    return
  }

  const tooltip = document.getElementById(tooltipId)
  if (!tooltip || !tooltip.textContent?.trim()) {
    return
  }

  hideActiveTooltip()

  const preferredPlacement = parseTooltipPlacement(trigger.dataset.buhTooltipSide)
  tooltip.style.position = 'fixed'
  tooltip.style.margin = '0'
  tooltip.style.inset = 'auto'
  tooltip.style.opacity = '0'
  showPopoverSafe(tooltip)

  const entry: ActiveTooltip = {
    trigger,
    tooltip,
    stopAutoUpdate: () => {},
    reqId: 0,
  }
  activeTooltip = entry

  const updateTooltip = (): void => {
    if (activeTooltip !== entry || !trigger.isConnected || !tooltip.isConnected) {
      hideActiveTooltip()
      return
    }

    const currentReq = ++entry.reqId

    void computePosition(trigger, tooltip, {
      strategy: 'fixed',
      placement: preferredPlacement,
      middleware: [offset(6), flip({ padding: 8 }), shift({ padding: 8 })],
    }).then(({ x, y, placement: finalPlacement }) => {
      if (activeTooltip !== entry || currentReq !== entry.reqId || !tooltip.isConnected) {
        return
      }

      tooltip.style.left = `${Math.round(x)}px`
      tooltip.style.top = `${Math.round(y)}px`
      tooltip.dataset.placement = finalPlacement
      tooltip.dataset.side = finalPlacement.split('-')[0] ?? 'top'
      tooltip.style.opacity = ''
    })
  }

  entry.stopAutoUpdate = autoUpdate(trigger, tooltip, updateTooltip)
}

export const initTooltips = (): void => {
  if (tooltipsInitialized) {
    return
  }
  tooltipsInitialized = true

  document.addEventListener('mouseover', (e) => {
    const trigger = findTooltipTrigger(e.target)
    if (trigger) {
      showTooltipForTrigger(trigger)
    }
  })

  document.addEventListener('mouseout', (e) => {
    if (!activeTooltip) {
      return
    }
    const related = e.relatedTarget
    if (related instanceof Node && activeTooltip.trigger.contains(related)) {
      return
    }
    hideActiveTooltip()
  })

  document.addEventListener('focusin', (e) => {
    const trigger = findTooltipTrigger(e.target)
    if (trigger) {
      showTooltipForTrigger(trigger)
    }
  })

  document.addEventListener('focusout', (e) => {
    if (!activeTooltip) {
      return
    }
    const related = e.relatedTarget
    if (related instanceof Node && activeTooltip.trigger.contains(related)) {
      return
    }
    hideActiveTooltip()
  })

  document.addEventListener(
    'pointerdown',
    () => {
      hideActiveTooltip()
    },
    true,
  )

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && activeTooltip) {
      hideActiveTooltip()
    }
  })
}
