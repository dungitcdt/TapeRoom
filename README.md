# TapeRoom

TapeRoom is a digital audio workstation (DAW) for Windows that covers the whole process, from recording to the final master.

## What works now

- Multitrack recording and playback through ASIO (including ASIO4ALL) or Windows audio (WASAPI)
- Editing: move, cut, trim, fade, duplicate, clip gain, undo and redo
- Mixer with volume, pan, mute, solo and live monitoring
- VST3 effects on tracks and on the master, with latency compensation
- Sound from another program, such as a browser, as a track input
- Video import with a preview that follows the playhead
- Tempo grid, metronome, count-in and looping
- Export to WAV (16-bit, 24-bit or 32-bit float)
- English and Vietnamese, three themes, and support for your own

## Build and run

Needs Windows 10 (version 2004 or later) or Windows 11, [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```
cargo run --release
```

The program ends up in `target\release\taperoom.exe` and runs on its own.

## Getting started

1. Open **Settings** and choose the driver type and device. For singing live, use ASIO and lower the buffer size until just before the sound starts to crackle.
2. On a track, choose the input, then press **R** to arm it for recording. Press **I** to hear yourself.
3. Press the record button, or R on the keyboard. Press it again to stop.
4. In the mixer, **+ Effect** adds a VST3 effect. Click an effect to open its window, or right-click it for more.
5. **File > Export** saves the mix.

Recordings are saved in the `Audio` folder next to the project, or in `Music\TapeRoom\Recordings` until the project has been saved.

### Singing along to a browser or another program

ASIO takes over the sound card, so other programs go silent. TapeRoom can bring their sound in:

1. Choose **Track > App audio** and pick the program.
2. In the Windows sound settings, set that program's output to a different device, such as your monitor, and turn that device down. The program needs a working output to play into, and TapeRoom still receives the full sound.

The sound arrives on its own track, where it can be mixed, given effects or recorded.

### Shortcuts

| Key | Action |
| --- | --- |
| Space | Play or stop |
| R | Record |
| Home | Back to start |
| L | Loop on or off |
| S | Split at the playhead |
| Delete | Delete the clip |
| + / - / F | Zoom in, zoom out, show everything |
| Ctrl+wheel | Zoom at the pointer |
| Shift+drag on the ruler | Set the loop |
| Alt while dragging | Ignore the grid |
| Ctrl+Z / Ctrl+Y | Undo, redo |
| Ctrl+D | Duplicate the clip |
| Ctrl+I | Import audio or video |
| Ctrl+N / Ctrl+O / Ctrl+S | New, open, save |

## Themes and languages

**Themes:** in Settings, **Make a theme from this one** saves the current colours to a JSON file in `%APPDATA%\TapeRoom\themes`. Edit it, then choose **Reload themes and languages**.

**Languages:** copy [assets/lang/vi.json](assets/lang/vi.json) to `%APPDATA%\TapeRoom\languages`, name it after the language code (`fr.json`), and translate the right-hand side.

## Known limits

- Media formats other than WAV depend on the decoders in Windows. OGG, WebM or HEVC may need an extension from the Microsoft Store.
- On high-resolution screens some plugins look blurry or small. For a blurry one, right-click it in the mixer and choose **Original window size**. Small ones cannot be enlarged.
- Windows audio (WASAPI) has noticeably more delay than ASIO.
- VST2 plugins and VST3 instruments are not supported.

## Roadmap

- Crossfades, effect sends
- Built-in EQ, compressor, reverb and delay
- Mastering chain with limiter and LUFS loudness metering
- FLAC and MP3 export

## Status

Early development. Expect rough edges, and keep copies of important recordings.
