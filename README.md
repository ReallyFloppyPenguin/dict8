# dict8

Ultra-lightweight dictation for Linux. Hold a key, speak, let go: clean text is
typed wherever your cursor is. Everything runs on your CPU; audio never leaves
your machine.

## Install

Needs Rust, a C++ runtime, X11, and `parecord` (`pulseaudio-utils`; works with
PipeWire too).

    ./install.sh               # or: ./install.sh --autostart
    dict8 &

## Use

| Action | Result |
| --- | --- |
| Hold **Right Ctrl** | Record until you let go |
| Tap **Right Ctrl** | Record hands-free; tap again to finish |
| **Escape**, or any key while holding | Cancel |

The pill at the bottom of the screen is white while you hold, orange when
hands-free, blue while transcribing and red on errors.

Filler words ("um", "uh") and stutters ("I, I") are removed. The microphone is
open only while recording, and your clipboard is never touched.

## Configure

`~/.config/dict8/config` (optional; restart dict8 after changes):

    hotkey = Control_R
    threads = 2
    unload_after = 600
    type_delay_ms = 3

    [replace]
    jet boost = Jetboost

- `hotkey`: `Control_R`, `Control_L`, `Alt_R`, `AltGr`, `Super_R`, `Menu`,
  `Pause`, `Scroll_Lock`, `Insert` or `F1` to `F24`. dict8 takes the key over
  completely, so pick one you do not otherwise use.
- `unload_after`: idle seconds before the model is dropped from memory; `0`
  keeps it loaded. It reloads while you speak.
- `type_delay_ms`: raise it if an app drops characters.
- `[replace]`: fixes for names and jargon the model mishears. Whole words, any
  case.

## Footprint

Measured on a 2015 laptop CPU (i5-6200U, no GPU):

| | |
| --- | --- |
| Binary / model | 33 MB / 141 MB |
| Memory | about 255 MB in use, 60 MB once unloaded |
| CPU when idle | none |
| Key release to text, 4 s sentence | about 0.8 s |

## Limits

- X11 only. Wayland does not let apps grab global keys or type into others.
- English only. The model is [Moonshine](https://github.com/moonshine-ai/moonshine)
  base (MIT), run by [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx).
- Clean-up is rule-based; it does not rephrase what you said.

## Test

    cargo test
    dict8 clip.wav    # transcribe a 16 kHz mono WAV file

## License

[MIT](LICENSE)
