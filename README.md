<img src="site/img/icon.png" width="72" height="72" alt="">

# VoiceMe

A Mac app for voice recording and voice-over. It removes typing, mouse clicks and traffic from your recording, and
lets you talk over a video while it plays.

**[Website](https://shivrajcode.github.io/voiceme/)** ·
**[Download for Mac](https://github.com/shivrajcode/voiceme/releases/latest/download/VoiceMe.dmg)** (macOS 15 or
later, Apple silicon)

![VoiceMe with a video, its narration on a timeline and the voice effects](docs/images/voiceme.jpg)

## What it does

- **Voice recording and voice-over.** Pause and continue from the same point, redo one sentence, preview the last part.
- **Editing.** Cut, trim, split, move and fade. Combine the best parts of several takes.
- **Voice effects.** Gain, high-pass, noise suppression, gate, equalizer, compressor, de-esser and limiter, all
  adjustable by hand. The original recording is always kept.
- **Export** as WAV, MP3, M4A or MP4.

## Install

1. Download the file, open it and drag VoiceMe to Applications.
2. Open VoiceMe. macOS says it could not check the app, because it is not registered with Apple yet. Choose **Done**.
3. Go to **System Settings > Privacy & Security**, scroll down and choose **Open Anyway**. You only do this once.

## Build it yourself

Needs Rust, Node and the Xcode Command Line Tools.

```sh
npm install
npm run app      # development build
npm run bundle   # installer, in target/release/bundle
npm test
```

The audio engine is written in Rust (`crates/engine`), the interface in React (`src`), and Tauri joins them
(`src-tauri`). More in [docs/PLAN.md](docs/PLAN.md).

## Releases

Every push to `main` tests the app, builds the installer and publishes it as a new release. Changes in `site/` update
the website. Software by others is listed in [NOTICE](src-tauri/licenses/NOTICE.txt).
