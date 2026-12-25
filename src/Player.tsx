import { Maximize } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { type Part, SR, toSource } from './api'
import { live } from './live'

/**
 * WebKit stalls the picture for about 50 ms whenever the speed changes from or
 * to exactly 1. Staying a hair above it makes small corrections invisible.
 */
const NEARLY_ONE = 1.0005

/**
 * The picture. The audio engine plays the sound and is the clock; the video
 * element is muted and follows it.
 */
export function Player(p: { src: string; parts: Part[]; playing: boolean; position: number; badge?: React.ReactNode; onError: (e: string) => void }) {
  const video = useRef<HTMLVideoElement>(null)
  const box = useRef<HTMLDivElement>(null)
  const seekAt = useRef(0)
  const [size, setSize] = useState<{ width: number; height: number }>()
  const [ratio, setRatio] = useState(16 / 9)

  // The largest box with the video's shape that fits the space.
  useEffect(() => {
    const fit = () => {
      const w = box.current!.clientWidth - 40
      const h = box.current!.clientHeight - 32
      const width = Math.max(80, Math.min(w, h * ratio))
      setSize({ width, height: width / ratio })
    }
    const watch = new ResizeObserver(fit)
    watch.observe(box.current!)
    return () => watch.disconnect()
  }, [ratio])

  useEffect(() => {
    const v = video.current!
    v.playbackRate = NEARLY_ONE
    if (p.playing) void v.play().catch(() => {})
    else v.pause()
  }, [p.playing])

  // While stopped, show exactly the frame at the playhead. Seeks are not
  // stacked: a new one starts when the last has finished.
  useEffect(() => {
    if (p.playing) return
    const v = video.current!
    const show = () => {
      const to = Math.min(toSource(p.parts, p.position).src / SR + 0.001, Math.max(0, (v.duration || 1e9) - 0.05))
      if (!v.seeking && Math.abs(v.currentTime - to) > 0.01) v.currentTime = to
    }
    show()
    v.addEventListener('seeked', show)
    v.addEventListener('loadedmetadata', show)
    return () => {
      v.removeEventListener('seeked', show)
      v.removeEventListener('loadedmetadata', show)
    }
  }, [p.position, p.playing, p.parts])

  // Every frame shown tells its own time, so the picture can be steered to
  // within a few milliseconds of the sound.
  useEffect(() => {
    if (!p.playing) return
    const v = video.current!
    let error: number | null = null
    let part = -1
    let id = 0
    const frame = (_: number, shown: VideoFrameCallbackMetadata) => {
      id = v.requestVideoFrameCallback(frame)
      const now = performance.now()
      const at = live.position(true) + ((shown.expectedDisplayTime - now) / 1000) * SR
      if (at <= 0) return
      const { src, index } = toSource(p.parts, at)
      const target = src / SR
      // Jump over a part that was cut out.
      const before = p.parts[part]
      const jump = before && index !== part && before.src + before.len !== p.parts[index].src
      part = index
      if (jump) {
        error = null
        seekAt.current = now
        v.currentTime = target + 0.04
        return
      }
      const off = target - shown.mediaTime
      if (target >= v.duration || v.seeking) return
      if (Math.abs(off) > 0.35) {
        error = null
        if (now - seekAt.current < 700) return
        seekAt.current = now
        v.currentTime = target + 0.06
        return
      }
      error = error === null ? off : error + (off - error) * 0.2
      const fix = Math.abs(error) < 0.008 ? 0 : Math.max(-0.15, Math.min(0.15, error * 2.5))
      const rate = NEARLY_ONE + Math.round(fix * 100) / 100
      if (v.playbackRate !== rate) v.playbackRate = rate
    }
    id = v.requestVideoFrameCallback(frame)
    return () => v.cancelVideoFrameCallback(id)
  }, [p.playing, p.parts])

  return (
    <div className="preview" ref={box}>
      <div className="film" style={size}>
        <video
          ref={video} src={p.src} muted playsInline preload="auto" disablePictureInPicture
          onLoadedMetadata={e => setRatio(e.currentTarget.videoWidth / e.currentTarget.videoHeight || 16 / 9)}
          onError={() => p.onError('The video could not be shown. Try converting it to MP4.')}
        />
        {p.badge}
        <button
          className="plain fullscreen" title="Full screen" aria-label="Full screen"
          onClick={() => (document.fullscreenElement ? document.exitFullscreen() : box.current!.requestFullscreen?.())?.catch(() => {})}
        >
          <Maximize size={18} />
        </button>
      </div>
    </div>
  )
}
