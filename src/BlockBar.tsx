import { useEffect, useState } from 'react'
import { type Clip, clipTake, SR } from './api'
import { length } from './format'
import { Slider } from './ui'

/** Volume and fades of the chosen block on the edit timeline. */
export function BlockBar(p: { clip: Clip | null; empty: boolean; onChange: (gain: number, fadeIn: number, fadeOut: number) => void }) {
  const { clip } = p
  const [now, setNow] = useState({ gain: 0, fadeIn: 0, fadeOut: 0 })
  useEffect(() => {
    if (clip) setNow({ gain: clip.gain, fadeIn: clip.fadeIn, fadeOut: clip.fadeOut })
  }, [clip])
  if (!clip)
    return (
      <div className="blockBar none">
        <small>
          {p.empty
            ? 'The timeline is empty. Press Add on a take in the left sidebar.'
            : 'Drag a block by its title to move it, and by its edges to trim it. Drag over the waveform to select a part.'}
        </small>
      </div>
    )
  const change = (part: Partial<typeof now>, done: boolean) => {
    const next = { ...now, ...part }
    setNow(next)
    if (done) p.onChange(next.gain, Math.round(next.fadeIn), Math.round(next.fadeOut))
  }
  const seconds = (x: number) => Math.round((x / SR) * 10) / 10
  const longest = Math.max(0.1, Math.min(5, Math.floor((clip.len / SR) * 10) / 10))
  return (
    <div className="blockBar">
      <span className="stack" style={{ gap: 2 }}><b>{clipTake(clip)}</b><small className="num">{length(clip.len)}</small></span>
      <div className="tall"><Slider label="Volume" unit="dB" min={-30} max={12} step={1} value={Math.round(now.gain)} onChange={(v, done) => change({ gain: v }, done)} /></div>
      <div className="tall"><Slider label="Fade in" unit="s" min={0} max={longest} step={0.1} value={seconds(now.fadeIn)} onChange={(v, done) => change({ fadeIn: v * SR }, done)} /></div>
      <div className="tall"><Slider label="Fade out" unit="s" min={0} max={longest} step={0.1} value={seconds(now.fadeOut)} onChange={(v, done) => change({ fadeOut: v * SR }, done)} /></div>
    </div>
  )
}
