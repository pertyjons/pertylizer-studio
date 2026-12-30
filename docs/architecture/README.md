# How Studio is built

```text
   Studio (views, MCP, command line)
      |                      |
      | edits                | plays
      v                      v
  perty-project  ----->  perty-render  ----->  perty-engine
  the document           project to plan       plan to sound
      |
      v
  perty-files
  save, open, recovery
```

- **The document** (`perty-project`) is the only truth about a song: notes, patches, routing, audio
  and the layout of the editor. Every change is a typed operation on one revision and can be undone.
  It knows nothing of devices, playback or windows.
- **The renderer** (`perty-render`) turns one revision into a plan, and runs live playback, previews,
  recording and export. If the new revision cannot play, the last good plan goes on.
- **The engine** (`perty-engine`) prepares a plan off the audio thread and then renders it without
  allocating, locking or looking things up. The same code renders live and offline.
- **Files** (`perty-files`) save and open projects and keep recovery copies.
- **Studio** (`pertylizer-studio`) owns the window, the audio device and the settings.
- `perty-core` has the values that several crates need: `units`, `midi`, `identity`, `notes`, and
  the choices of the modules in `oscillator`, `filter`, `modulation`, `effects`, `sampler` and
  `sid`. `perty-script` has the script language.

What each part promises is in the [rules](../specs/README.md), and why in the
[decisions](../decisions/README.md). Words are explained in the [glossary](glossary.md). What comes
next is in the [roadmap](../../plans/ROADMAP.md).
