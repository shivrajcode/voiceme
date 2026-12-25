import { Check, ChevronsUpDown, type LucideIcon } from 'lucide-react'
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'

export function Switch(p: { on: boolean; label: string; onChange: (on: boolean) => void; disabled?: boolean }) {
  return (
    <button
      role="switch" className="switch" aria-label={p.label} aria-checked={p.on} disabled={p.disabled}
      onClick={() => p.onChange(!p.on)}
    />
  )
}

export function Plain(p: { icon: LucideIcon; label: string; onClick: () => void; disabled?: boolean; size?: number; className?: string }) {
  return (
    <button className={`plain ${p.className ?? ''}`} title={p.label} aria-label={p.label} disabled={p.disabled} onClick={p.onClick}>
      <p.icon size={p.size ?? 18} />
    </button>
  )
}

export function Segments<T extends string>(p: { value: T; options: [T, string][]; onChange: (v: T) => void; label: string }) {
  return (
    <div className="seg" role="group" aria-label={p.label}>
      {p.options.map(([v, text]) => (
        <button key={v} aria-pressed={v === p.value} className={v === p.value ? 'selected' : ''} onClick={() => p.onChange(v)}>
          {text}
        </button>
      ))}
    </div>
  )
}

export type Option<T> = { value: T; text: string; icon?: LucideIcon; action?: { icon: LucideIcon; label: string; run: () => void } }

/** One menu for every choice in the app, so they all look and work the same. */
export function Select<T extends string | number>(p: {
  value: T | null
  options: Option<T>[]
  onChange: (v: T) => void
  label: string
  icon?: LucideIcon
  text?: string
  className?: string
  disabled?: boolean
}) {
  const [open, setOpen] = useState(false)
  const button = useRef<HTMLButtonElement>(null)
  const current = p.options.find(o => o.value === p.value)
  const Icon = current?.icon ?? p.icon
  return (
    <>
      <button
        ref={button} className={`field ${p.className ?? ''}`} aria-label={p.label} aria-haspopup="listbox"
        aria-expanded={open} disabled={p.disabled} onClick={() => setOpen(!open)}
        onKeyDown={e => {
          if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault()
            setOpen(true)
          }
        }}
      >
        {Icon && <Icon size={17} />}
        <span className="clip-text">{p.text ?? current?.text ?? ''}</span>
        <ChevronsUpDown size={15} className="right" />
      </button>
      {open && (
        <Menu
          anchor={button} label={p.label} value={p.value} options={p.options} onClose={() => setOpen(false)}
          onPick={v => {
            setOpen(false)
            button.current?.focus()
            p.onChange(v)
          }}
        />
      )}
    </>
  )
}

export function Menu<T extends string | number>(p: {
  anchor: React.RefObject<HTMLElement | null>
  label: string
  value: T | null
  options: Option<T>[]
  onPick: (v: T) => void
  onClose: () => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const [at, setAt] = useState<{ left: number; top: number; width: number }>()
  useLayoutEffect(() => {
    const a = p.anchor.current!.getBoundingClientRect()
    const m = box.current!.getBoundingClientRect()
    const width = Math.max(a.width, m.width)
    const below = a.bottom + 5
    setAt({
      width,
      left: Math.max(8, Math.min(a.left, innerWidth - width - 8)),
      top: below + m.height > innerHeight - 8 ? Math.max(8, a.top - m.height - 5) : below,
    })
  }, [])
  useEffect(() => {
    if (!at) return
    const items = [...box.current!.querySelectorAll<HTMLElement>('[role=option]')]
    ;(items.find(i => i.ariaSelected === 'true') ?? items[0])?.focus()
  }, [at])
  useEffect(() => {
    const away = (e: PointerEvent) => {
      const t = e.target as Node
      if (!box.current?.contains(t) && !p.anchor.current?.contains(t)) p.onClose()
    }
    document.addEventListener('pointerdown', away, true)
    window.addEventListener('blur', p.onClose)
    return () => {
      document.removeEventListener('pointerdown', away, true)
      window.removeEventListener('blur', p.onClose)
    }
  })
  return createPortal(
    <div
      ref={box} className="menu" role="listbox" aria-label={p.label}
      style={at ? { left: at.left, top: at.top, minWidth: at.width } : { visibility: 'hidden' }}
      onKeyDown={e => {
        e.stopPropagation()
        const items = [...box.current!.querySelectorAll<HTMLElement>('[role=option]')]
        const i = items.indexOf(document.activeElement as HTMLElement)
        if (e.key === 'Escape' || e.key === 'Tab') {
          e.preventDefault()
          p.onClose()
          p.anchor.current?.focus()
        } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
          e.preventDefault()
          items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus()
        }
      }}
    >
      {p.options.map(o => (
        <div className="menuRow" key={o.value}>
          <button role="option" aria-selected={o.value === p.value} onClick={() => p.onPick(o.value)}>
            {o.icon && <o.icon size={17} />}
            {o.text}
            <span className="right">{o.value === p.value && <Check size={16} />}</span>
          </button>
          {o.action && (
            <button className="plain" title={o.action.label} aria-label={o.action.label} onClick={o.action.run}>
              <o.action.icon size={15} />
            </button>
          )}
        </div>
      ))}
    </div>,
    document.body,
  )
}

/** A slider with a number box beside it. `done` is false while it moves. */
export function Slider(p: {
  label: string
  value: number
  min: number
  max: number
  step: number
  unit: string
  /** Even steps to the ear, for frequencies. */
  log?: boolean
  disabled?: boolean
  onChange: (v: number, done: boolean) => void
}) {
  const [text, setText] = useState<string | null>(null)
  const moving = useRef(false)
  const last = useRef(p.value)
  last.current = p.value
  const toSlider = (v: number) => (p.log ? Math.log(v / p.min) / Math.log(p.max / p.min) : (v - p.min) / (p.max - p.min))
  const snap = (v: number) => {
    const digits = p.step < 1 ? 1 : 0
    return Number(Math.min(p.max, Math.max(p.min, Math.round(v / p.step) * p.step)).toFixed(digits))
  }
  const fromSlider = (x: number) => snap(p.log ? p.min * (p.max / p.min) ** x : p.min + x * (p.max - p.min))
  const release = () => {
    if (moving.current) p.onChange(last.current, true)
    moving.current = false
  }
  const commit = () => {
    if (text !== null && text.trim() !== '' && Number.isFinite(Number(text))) p.onChange(snap(Number(text)), true)
    setText(null)
  }
  const share = Math.min(1, Math.max(0, toSlider(p.value)))
  return (
    <label className="control">
      <span>{p.label}</span>
      <input
        type="range" min={0} max={1} step="any" value={share} disabled={p.disabled}
        aria-label={`${p.label} ${p.unit}`} aria-valuetext={`${p.value} ${p.unit}`}
        style={{ '--v': `${share * 100}%` } as React.CSSProperties}
        onChange={e => {
          moving.current = true
          const v = fromSlider(Number(e.target.value))
          last.current = v
          p.onChange(v, false)
        }}
        onKeyDown={e => {
          const by = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[e.key]
          if (!by) return
          e.preventDefault()
          e.stopPropagation()
          const step = p.log ? p.value * 0.05 : p.step
          p.onChange(snap(p.value + by * Math.max(step, p.step) * (e.shiftKey ? 5 : 1)), true)
        }}
        onPointerUp={release} onBlur={release}
      />
      <span className="value">
        <input
          type="text" inputMode="decimal" aria-label={`${p.label}, number`} disabled={p.disabled}
          value={text ?? String(p.value)}
          onFocus={e => e.target.select()}
          onChange={e => setText(e.target.value.replace('−', '-').replace(',', '.'))}
          onBlur={commit}
          onKeyDown={e => {
            e.stopPropagation()
            if (e.key === 'Enter') e.currentTarget.blur()
            if (e.key === 'Escape') {
              setText(null)
              e.currentTarget.blur()
            }
          }}
        />
        {p.unit}
      </span>
    </label>
  )
}

/** A level bar from −60 to 0 dB. It rises at once and falls slowly. */
export function useMeter() {
  const bar = useRef<HTMLDivElement>(null)
  const shown = useRef(-60)
  const set = (db: number) => {
    shown.current = Math.max(db, shown.current - 1.1, -60)
    bar.current?.style.setProperty('--level', `${Math.min(100, 100 + (shown.current / 60) * 100)}%`)
  }
  return { bar, set }
}

export function Dialog(p: { title: string; onClose: () => void; children: ReactNode; wide?: boolean }) {
  const box = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    box.current?.showModal()
  }, [])
  return (
    <dialog
      ref={box} className="sheet stack" aria-label={p.title}
      onKeyDown={e => e.stopPropagation()}
      onCancel={e => {
        e.preventDefault()
        p.onClose()
      }}
    >
      <h2>{p.title}</h2>
      {p.children}
    </dialog>
  )
}
