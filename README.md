<div align="center">

# TapeRoom

**A recording studio for Windows: record, edit, mix and master in one small program.**

![Version](https://img.shields.io/badge/version-1.2.0-8b7cf6)
![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4)
![Rust](https://img.shields.io/badge/made%20with-Rust-b7410e)
![Plugins](https://img.shields.io/badge/plugins-VST3-3fd2b4)
![Languages](https://img.shields.io/badge/languages-10-f2c744)

[Download](../../releases/latest) · [Features](#features) · [Getting started](#getting-started) · [Shortcuts](#shortcuts) · [Build](#build-from-source)

<img src="docs/images/main.png" alt="TapeRoom playing a song with eight tracks, with the mixer below" width="100%">

</div>

## Why TapeRoom

- **Made for voices.** Vocal Tune corrects the pitch while you sing. Afterwards you can move single notes, cut out the pauses and keep the best of several takes.
- **Quick to set up.** Templates for vocals, rap, acoustic sessions, bands and podcasts come with their tracks, effects and buses in place.
- **Light.** One file, written in Rust, with nothing to install.

## Features

### Move the notes you sang

Double-click a sung clip to see its notes. Drag one to where it belongs, or press **Correct** to bring all of them to the closest note of a scale. The voice keeps its character, and phrases you leave alone stay exactly as recorded.

<img src="docs/images/notes.png" alt="The note editor with a piano on the left and the notes of a verse" width="100%">

### See what you hear, sing what you see

<table>
<tr>
<td width="50%"><img src="docs/images/equalizer.png" alt="Equalizer with the live spectrum behind its curve"></td>
<td width="50%"><img src="docs/images/lyrics.png" alt="Lyrics shown large while the song plays"></td>
</tr>
<tr>
<td valign="top"><b>Equalizer with a live spectrum</b><br>One of eleven built-in effects, next to compressor, gate, delay, reverb, limiter, de-esser, noise reduction, saturation, chorus and Vocal Tune.</td>
<td valign="top"><b>Lyrics that follow the song</b><br>Import an LRC file or tap the times along. Read them large while singing, and write them on an exported video.</td>
</tr>
</table>

### Sing with yourself, and finish the song

- **Harmonies:** TapeRoom hears the notes and the key of a lead vocal and makes thirds, fifths, sixths or octaves that fit. Each voice is a track of its own that you can mix and correct.
- **Mastering:** one click sets an equalizer, a compressor and a limiter for a balanced sound at the loudness you want, or close to a song you pick. Every setting stays open to change.

### Voice Separation, an optional plugin

Takes the vocals out of a finished song and puts voice and music on two tracks of their own: to practise, to sing karaoke, or to rework your own recordings.

<img src="docs/images/separation.png" alt="A song in TapeRoom with its voice and its music on separate tracks below" width="100%">

- **Private:** it runs on your own computer. Your songs are never uploaded.
- **Pay once:** TapeRoom itself is free. The plugin is sold separately, with a key for two computers and no subscription.
- **Good to know:** it needs 4 GB of free memory and 480 MB on the disk. A song of 4 minutes takes about 12 minutes on a four-core i3 from 2019. A graphics card with DirectX 12 helps on Windows 11: with a GTX 750 Ti from 2014, the same computer needs about 5 to 6 minutes.

It does not make music or copy voices. **Coming soon** in the plugin store inside TapeRoom.

### Everything else

| | |
| --- | --- |
| **Record** | ASIO (including ASIO4ALL) and Windows audio · takes and loop recording · punch in and out · count-in · sound of another program as a track · unsaved work offered again after a crash |
| **Edit** | Trim, split, fade, crossfade · clip gain and normalize · key and speed apart from each other · cut silence · merge clips · key detection · markers · tempo changes |
| **Mix** | Buses and sends · track groups · automation of volume, pan and every effect setting · sidechain · presets and effect chains · freezing tracks · VST3 effects with latency compensation |
| **Finish** | LUFS meter · export at streaming loudness · WAV, FLAC, MP3 · one file per track · video with your mix as its sound |
| **Look** | Dark, light and gradient themes · compact layout · wallpapers · any installed font · your own themes and languages |

### Start from a template, in the look you like

<table>
<tr>
<td width="50%"><img src="docs/images/start.png" alt="Start screen with templates"></td>
<td width="50%"><img src="docs/images/light.png" alt="The same song in a light theme"></td>
</tr>
<tr>
<td align="center">Start screen</td>
<td align="center">Light theme</td>
</tr>
</table>

### Ten languages

English · Tiếng Việt · 简体中文 · Español · Français · Deutsch · Português · 日本語 · 한국어 · Русский

Change it at any time with the globe in the title bar. Languages other than English and Vietnamese were not checked by native speakers, so corrections are welcome.

<details>
<summary>TapeRoom in Japanese</summary>
<img src="docs/images/japanese.png" alt="TapeRoom in Japanese" width="100%">
</details>

## Install

1. Download the file ending in `Setup.exe` from the [latest release](../../releases/latest) and start it. The program is not signed, so Windows may show a SmartScreen notice the first time: choose **More info**, then **Run anyway**.
2. Press **Install**. No administrator rights are needed. TapeRoom is then in the Start menu, and project files open on a double-click.

TapeRoom looks for a new version once a day and tells you on the start screen. **Settings > What's new** has the button to install it, the switch to turn this off, and what each version brought. To remove TapeRoom, use the Windows settings like for any other program. Your projects, recordings and settings stay.

To use it without installing, take the zip instead, unpack it and start `TapeRoom.exe`.

It needs 64-bit Windows 11, or Windows 10 version 2004 or later. For singing with effects in real time, an ASIO driver is recommended: the one of your audio interface, or ASIO4ALL.

## Getting started

1. Open **Settings** and choose the driver type and device. For singing live, use ASIO and lower the buffer size until just before the sound starts to crackle.
2. On a track, choose the input, then press **R** on the track to arm it. Press the headphones button to hear yourself.
3. Press the record button, or R on the keyboard. Press it again to stop.
4. Drag an effect from the browser on the right onto a track, or press **+** beside **Effects** in the mixer. Click an effect to open its window.
5. **File > Export** saves the mix.

Recordings are saved in the `Audio` folder next to the project, or in `Music\TapeRoom\Recordings` until the project has been saved.

## Guide

### Singing along to a browser or another program

ASIO takes over the sound card, so other programs go silent. TapeRoom can bring their sound in:

1. Choose **Track > App audio** and pick the program.
2. In the Windows sound settings, set that program's output to a different device, such as your monitor, and turn that device down. The program needs a working output to play into, and TapeRoom still receives the full sound.

TapeRoom tells you when the program has no output left to play into. With a single sound card, choose Windows (WASAPI) as the driver type instead.

The sound arrives on its own track, where it can be mixed, given effects or recorded.

### Recording several takes

- Record over a part again: the old recording stays as a take. Or switch on the loop, record, and sing the part as often as you like.
- Click the layers icon on the track to see the takes. Drag over the part of a take you want to hear, or double-click to use all of it.
- With **P** on, only the part inside the loop is recorded. Beside it you choose how many bars are played first.

### Lyrics

1. Press **F6**. On the **Text** page, open an LRC file, or write one line of the song in each line. You can also drop an LRC or text file on the window.
2. Without times yet: go to **Timing**, play the song and press **Enter** each time the marked line begins. Click a line to start again from there. The lines also appear on the timeline, where you can drag them.
3. The **Sing** page shows the present line and the next one as large as the window allows.
4. For a karaoke video, choose **Video** in **File > Export** and switch on **Write the lyrics on the pictures**. The pictures are then encoded again, which takes longer.

### Cutting out silence

Select the clips, right-click and choose **Cut silence**. The parts to be removed are shown dark. What is cut is only hidden: drag the edge of a clip to bring it back. **Fade both ends** lets every part fade in and out.

To turn clips into one again, select them, right-click and choose **Merge into one clip**, or right-click the track and choose **Merge all clips into one**. Fades, volume, key and changed notes become part of the new sound. Muted clips are left alone.

### Automation

- Press **A** on the track. The first lane moves the volume; press **+** on a lane to add one for pan or for a setting of an effect.
- Click to add a point, drag to move it (hold Shift to keep its time), right-click to remove it.
- To write a movement down, switch on **W** on the lane, play, and move the fader or knob. Switch **W** off again to hear it.

### Changing notes

1. Double-click a sung clip, or select it and choose **Edit notes** in the panel on the left.
2. Drag a note up or down. It snaps to whole notes; hold **Alt** to move it freely. A frame shows where it was sung.
3. **Correct** moves the selected notes, or all of them, to the closest note of the chosen scale. **Steady** takes the wavering out, **Split** divides a note at the playhead, and **As sung** takes changes back.

This works for one voice at a time, not for a finished mix or a choir.

### Harmonies

1. Select the clips of the lead vocal, right-click and choose **Make harmonies**. The button is also in the panel on the left.
2. Check the key that was found, and choose the voices.
3. **Make the voices** adds a quieter track to the left or right for each. Double-click its clips to change single notes.

This needs a recording of one voice at a time, like changing notes does.

### Mastering

1. Mix the song, then choose **Track > Master the mix**, or click the lightning on the master strip of the mixer.
2. Choose a loudness, and a finished song to come close to if you like.
3. Switch **Hear the mastered mix** off and on while the song plays to compare. **Take it off** removes the effects again.

After you change the mix, choose **Master again**. Effects of your own on the master are left alone.

### Separating the voice from a song

1. Open **Track > Plugin store**. **Buy** opens the payment page in your browser, where Polar, the seller, takes the payment and gives you a key.
2. Enter the key in the store and press **Activate**. TapeRoom installs the plugin. The voice model is downloaded the first time you use it.
3. Select one clip of a song, right-click and choose **Separate the voice**. You can go on working meanwhile.

To move to another computer, choose **Take the key off** in the store first. The key is checked about once a week when there is a connection, and the plugin goes on working without one. Only use songs you have the right to change.

## Shortcuts

| Key | Action |
| --- | --- |
| Space | Play or stop. The arrow button beside Loop makes stopping return to where playback started |
| R | Record |
| Home | Back to start |
| L | Loop on or off |
| P | Record only inside the loop, on or off |
| Alt+1 to Alt+9 | Switch an effect of the selected track on or off |
| Alt+0 | Switch all effects of the selected track on or off |
| S | Split at the playhead |
| 1 / 2 / 3 / 4 | Select, split, erase and mute tools |
| Ctrl or Shift+click | Add a clip to the selection |
| Ctrl+drag | Copy the clips |
| Ctrl+C / Ctrl+X / Ctrl+V | Copy, cut, paste at the playhead |
| Ctrl+A / Ctrl+M | Select all clips, mute clips |
| X | Crossfade overlapping clips |
| M | Add a marker |
| A | Show or hide the automation of the track |
| , / . | Previous or next marker |
| Delete | Delete the selected clips |
| F3 / F4 / F5 / F6 | Show the mixer, inspector, effect browser, lyrics |
| + / - / F | Zoom in, zoom out, show everything |
| Ctrl+wheel | Zoom at the pointer |
| Drag in the strip above the bar numbers | Set the loop |
| Alt while dragging | Ignore the grid |
| The playhead button beside the magnet | Snap the playhead to the grid, or let it follow the pointer (at first) |
| Ctrl+Z / Ctrl+Y | Undo, redo |
| Ctrl+D | Duplicate the clip |
| Ctrl+I | Import audio or video |
| Ctrl+N / Ctrl+O / Ctrl+S | New, open, save |

## Your own themes and languages

**Themes:** in Settings, **Make a theme from this one** saves the current colours to a JSON file in `%APPDATA%\TapeRoom\themes`. Edit it, then choose **Reload themes and languages**.

**Languages:** copy a file from [assets/lang](assets/lang) to `%APPDATA%\TapeRoom\languages`, name it after the language code (`it.json`), and translate the right-hand side.

## Known limits

- VST2 plugins and VST3 instruments are not supported.
- Media formats other than WAV depend on the decoders in Windows. OGG, WebM or HEVC may need an extension from the Microsoft Store.
- On high-resolution screens some plugins look blurry or small. For a blurry one, right-click it in the mixer and choose **Original window size**. Small ones cannot be enlarged.
- Windows audio (WASAPI) has noticeably more delay than ASIO.

## Build from source

Needs [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```
cargo run --release
```

The program ends up in `target\release\taperoom.exe` and runs on its own. `cargo test` runs the tests.

`vendor/epaint` and `vendor/egui_glow` are copies of version 0.38.1 (MIT or Apache-2.0) with small changes for ClearType text, marked `TapeRoom` in the code.

**To publish a release:** raise the version in `Cargo.toml`, describe it in `docs/releases/<version>.md` and push to `main`. GitHub builds the program and publishes it.

## Author

Made by **Le Tien Dung**. Copyright © 2026 Le Tien Dung.
