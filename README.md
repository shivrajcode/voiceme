<img src="site/img/icon.png" width="72" height="72" alt="">

# VoiceMe

[![Release](https://github.com/shivrajcode/voiceme/actions/workflows/release.yml/badge.svg)](https://github.com/shivrajcode/voiceme/actions/workflows/release.yml)

A Mac app for voice recording and voice-over. It removes typing, mouse clicks and traffic from your recording, and
lets you talk over a video while it plays.

**[Website](https://shivrajcode.github.io/voiceme/)** ·
**[Download for Mac](https://github.com/shivrajcode/voiceme/releases/latest/download/VoiceMe.dmg)** (macOS 15 or
later, Apple silicon)

![VoiceMe with a video, its narration on a timeline and the voice effects](docs/images/voice-over.jpg)

## Voice-over

Talk over a video while it plays. Pause at any moment, then continue from the same frame. Redo a single sentence,
preview only the last part, and let the video's own sound get quieter while you speak.

## Voice recording

Record with a built-in or external microphone. See your level, choose your headphones, and keep as many takes as you
like. The original recording is always kept.

![A recorded take with its waveform and the compressor open](docs/images/record.jpg)

## Editing

Put the best parts of every take on one timeline. Trim, split, move and fade each block, and remove long pauses in one
step.

![The edit timeline with four blocks from three takes](docs/images/edit.jpg)

## Noise suppression

VoiceMe takes typing, mouse clicks, breaths, fans and traffic out of your recording. It runs on your Mac, without
internet. [Listen to this example](https://shivrajcode.github.io/voiceme/#listen).

![The same recording before and after noise suppression](docs/images/noise.svg)

It is one part of a full voice chain: gain, high-pass, noise suppression, gate, equalizer, compressor, de-esser and
limiter. Start from a preset or adjust everything by hand.

## Export

Save as WAV, MP3, M4A or MP4, at the right loudness for podcasts and video.

![The export window with format, voice level and loudness](docs/images/export.jpg)

## Start a project

Choose Voice Recording or Voice Over. Everything else is on one page.

![The new project page with recent projects](docs/images/new-project.jpg)

## Install

1. [Download VoiceMe.dmg](https://github.com/shivrajcode/voiceme/releases/latest/download/VoiceMe.dmg), open it and drag VoiceMe to Applications.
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

Every push to `main` tests the app, builds the installer and publishes it under
[Releases](https://github.com/shivrajcode/voiceme/releases). Changes in `site/` update
the website. Software by others is listed in [NOTICE](src-tauri/licenses/NOTICE.txt).
