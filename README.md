# TapeRoom

TapeRoom is a digital audio workstation (DAW) for Windows that covers the whole process, from recording to the final master.

## What works now

- Multitrack recording and playback through ASIO (including ASIO4ALL) or Windows audio (WASAPI)
- Several takes of the same part, by recording again or going round a loop, and the best of each joined by dragging over it
- Punch in and out, and a lead-in of some bars before a recording
- Unsaved work copied every five seconds and offered again after a crash
- Editing with select, split, erase and mute tools: move, trim, fade, crossfade, copy and paste, clip gain, normalize, several clips at once, undo and redo
- Pauses cut out of recordings in one go, shown on the clips before you do it
- Key and speed of a clip changed apart from each other, for example to bring a backing track into your key
- Finds the key of a song, and sets Vocal Tune to it
- Markers, a choice of grid, and tracks that can be resized, reordered and duplicated
- Mixer with volume, pan, mute, solo, live monitoring, buses and sends
- Automation of volume, pan and every setting of an effect, drawn with the mouse or written down while you move the control
- Built-in equalizer that shows the spectrum behind its curve, compressor, gate, delay, reverb, limiter, de-esser, noise reduction, saturation and chorus, and Vocal Tune for pitch correction
- Sidechain: the compressor and the gate can react to another track, for example to turn the music down under a voice
- Presets for effects, saved effect chains and your own project templates
- Loudness meter (LUFS), and export at the loudness that streaming services expect
- VST3 effects on tracks and on the master, with latency compensation
- Sound from another program, such as a browser, as a track input
- Video import with a preview that follows the playhead
- Lyrics from an LRC file or typed in, timed by tapping along, shown large while you sing, and written on the exported video if you like
- Tempo grid with tempo changes within the song, metronome, count-in and looping
- Freezing tracks to save computing power, and groups of tracks with their own volume, mute and solo
- Export to WAV, FLAC or MP3, as one mix or one file per track, or to a video with the mix as its sound
- English and Vietnamese, light, dark and gradient themes, a compact layout, a wallpaper, any installed font, and support for your own themes and languages
- Text smoothed like the rest of Windows (ClearType), with lines drawn in real screen pixels

## Build and run

Needs Windows 10 (version 2004 or later) or Windows 11, [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```
cargo run --release
```

The program ends up in `target\release\taperoom.exe` and runs on its own.

## Getting started

1. Open **Settings** and choose the driver type and device. For singing live, use ASIO and lower the buffer size until just before the sound starts to crackle.
2. On a track, choose the input, then press **R** to arm it for recording. Press the headphones button to hear yourself.
3. Press the record button, or R on the keyboard. Press it again to stop.
4. Drag an effect from the browser on the right onto a track, or press **+** beside **Effects** in the mixer. Click an effect to open its window, or right-click it for more.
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
| Ctrl+Z / Ctrl+Y | Undo, redo |
| Ctrl+D | Duplicate the clip |
| Ctrl+I | Import audio or video |
| Ctrl+N / Ctrl+O / Ctrl+S | New, open, save |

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

Select the clips, right-click and choose **Cut silence**. The parts to be removed are shown dark. What is cut is only hidden: drag the edge of a clip to bring it back.

### Automation

- Press **A** on the track. The first lane moves the volume; press **+** on a lane to add one for pan or for a setting of an effect.
- Click to add a point, drag to move it (hold Shift to keep its time), right-click to remove it.
- To write a movement down, switch on **W** on the lane, play, and move the fader or knob. Switch **W** off again to hear it.

## Themes and languages


**Themes:** in Settings, **Make a theme from this one** saves the current colours to a JSON file in `%APPDATA%\TapeRoom\themes`. Edit it, then choose **Reload themes and languages**.

**Languages:** copy [assets/lang/vi.json](assets/lang/vi.json) to `%APPDATA%\TapeRoom\languages`, name it after the language code (`fr.json`), and translate the right-hand side.

## Known limits

- Media formats other than WAV depend on the decoders in Windows. OGG, WebM or HEVC may need an extension from the Microsoft Store.
- On high-resolution screens some plugins look blurry or small. For a blurry one, right-click it in the mixer and choose **Original window size**. Small ones cannot be enlarged.
- Windows audio (WASAPI) has noticeably more delay than ASIO.
- VST2 plugins and VST3 instruments are not supported.

## How it works



## Status

Early development. Expect rough edges, and keep copies of important recordings.

## Changed libraries

`vendor/epaint` and `vendor/egui_glow` are copies of version 0.38.1 (MIT or Apache-2.0) with small changes for ClearType text, marked `TapeRoom` in the code. When you update egui, carry these changes over.

## Author

TapeRoom is made by Le Tien Dung.
