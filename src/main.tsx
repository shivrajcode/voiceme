import { X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { type Boot, call, type Opened, type Preset } from './api'
import { Home } from './Home'
import { Workspace } from './Workspace'
import './styles.css'

function App() {
  const [boot, setBoot] = useState<Boot | null>(null)
  const [opened, setOpened] = useState<Opened | null>(null)
  const [presets, setPresets] = useState<Preset[]>([])
  const [monitor, setMonitor] = useState(false)
  const [monitorFast, setMonitorFast] = useState(false)
  const [countdown, setCountdown] = useState(3)
  const [note, setNote] = useState('')
  const timer = useRef(0)

  const notify = (text: unknown) => {
    setNote(String(text instanceof Error ? text.message : text))
    clearTimeout(timer.current)
    timer.current = window.setTimeout(() => setNote(''), 7000)
  }
  const load = () =>
    call<Boot>('boot')
      .then(b => {
        setBoot(b)
        setPresets(b.presets)
        setMonitor(b.monitor)
        setMonitorFast(b.monitorFast)
        setCountdown(b.countdown)
      })
      .catch(notify)
  useEffect(() => void load(), [])

  return (
    <>
      {opened ? (
        <Workspace
          key={opened.project.dir} opened={opened} presets={presets} onPresets={setPresets} monitor={monitor} monitorFast={monitorFast} countdown={countdown}
          onMonitor={(on, fast) => {
            setMonitor(on)
            setMonitorFast(fast)
            void call('set_monitor', { on, fast })
          }}
          onCountdown={seconds => {
            setCountdown(seconds)
            void call('set_countdown', { seconds })
          }}
          onHome={() => void load().then(() => setOpened(null))}
          notify={notify}
        />
      ) : (
        boot && <Home boot={boot} onError={notify} onOpen={o => (setNote(''), setOpened(o))} />
      )}
      {note && (
        <div className="toast" role="alert">
          {note}
          <button className="plain" aria-label="Dismiss" onClick={() => setNote('')}><X size={15} /></button>
        </div>
      )}
    </>
  )
}

window.addEventListener('contextmenu', e => {
  if (!(e.target instanceof HTMLInputElement) && !import.meta.env.DEV) e.preventDefault()
})
createRoot(document.getElementById('root')!).render(<App />)
