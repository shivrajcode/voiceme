import { SR } from './api'

const two = (n: number) => String(n).padStart(2, '0')

/** 01:12, or 1:01:12 from one hour on. */
export function clock(samples: number): string {
  const s = Math.max(0, Math.floor(samples / SR + 1e-6))
  const h = Math.floor(s / 3600)
  const rest = `${two(Math.floor(s / 60) % 60)}:${two(s % 60)}`
  return h ? `${h}:${rest}` : rest
}

export const tenth = (samples: number) => String(Math.floor((Math.max(0, samples) / SR) * 10 + 1e-6) % 10)

/** "6 seconds", "1.5 seconds" */
export function length(samples: number): string {
  const s = Math.round((samples / SR) * 10) / 10
  if (s >= 60) return clock(samples)
  return `${s} ${s === 1 ? 'second' : 'seconds'}`
}

/** A real minus sign, as in the rest of the design. */
export const signed = (n: number, digits = 0) => n.toFixed(digits).replace('-', '−').replace(/^−(0(\.0+)?)$/, '$1')

export const level = (db: number) => (db <= -60 ? '−∞ dB' : `${signed(Math.round(db))} dB`)

export function when(seconds: number): string {
  const d = new Date(seconds * 1000)
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime()
  const days = Math.round((day(new Date()) - day(d)) / 86400000)
  if (days <= 0) return 'Today'
  if (days === 1) return 'Yesterday'
  return d.toLocaleDateString('en', { month: 'short', day: 'numeric', year: days > 300 ? 'numeric' : undefined })
}
