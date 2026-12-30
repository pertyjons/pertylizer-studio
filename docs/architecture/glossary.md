# Glossary

| Word | Meaning |
|---|---|
| Admission | Checking a plan against the host profile before playback. The plan is accepted or refused with a reason |
| Automation track | A track without instrument that only moves parameters |
| Channel strip | The mixer channel of an instrument, with effects, fader, pan and mute |
| Epoch | The number of one prepared stream. Engine time starts at zero in each |
| Host profile | The rate, block size and layout of a stream, and the limits for its plans |
| Instrument | One patch with its settings, voices and channel strip. Several tracks can play it |
| Mod Grid | A graph that makes control signals for modulation |
| Mod Matrix | The list of modulation routes in an instrument |
| Note Grid | A graph that changes or makes notes before playback |
| Patch | The graph of modules in an instrument |
| Pattern | Notes and automation that a track can place in the song several times |
| Plan | A project compiled for rendering. It does not change |
| Quantum | The piece of 64 frames that everything is rendered in |
| Reset | A plan change while playing: the new plan starts, and the old one fades out |
| Resource report | What a plan uses of each limit |
| Revision | One state of the open document. Each edit makes a new one |
| Sample map, zone | A list of zones. Each says which keys and velocities play which part of a sample |
| Sample time | Engine time in frames since the stream was prepared. It is not the position in the song |
| Scope | Where a node lives: in each voice, in an instrument, in a channel, in a bus or once for the song |
| Take | One recording of keys, kept in memory until it is applied or discarded |
| Tap, subscription | A tap is a point in the plan that can be read. A subscription reads it, for a meter or a scope |
| Tuning | How keys become frequencies |
| V1, V2 | The former Pertylizer application, and the engine and project of this one. Some names still say V2 |
| YAMS | The script language: Note scripts change notes, Control scripts run once per quantum, Audio scripts once per sample |
