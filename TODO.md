# TODO

Ideas that no plan has picked up yet. Active work is in
[plans/studio/NEXT.md](plans/studio/NEXT.md).

- [ ] **Keyboard sets.** Let the user choose between sets of keyboard shortcuts,
  such as one in classic tracker style and one with the `pert-ui` defaults.
  Later, perhaps also let the user edit them.
- [ ] **Play the keyboard and pattern loops with a Mod Grid.** Investigate further before
  planning. Today almost any [Mod Grid](crates/studio/README.md#note-grid-and-mod-grid) in
  the project stops every single instrument and pattern loop, also when it only concerns
  another track. The check looks at neither **Scope** (where a grid runs) nor **Target**
  (what it changes). The exception is a lone macro on the master volume. **Render note**
  in Analyze works, because it renders a temporary copy of the song.
  - Proposed rule: ignore grids that do not affect what is played, run those that only
    concern its own track and instrument, and refuse the rest with the reason.
  - Decide whether the track's volume and pan should then be heard. The keyboard leaves
    them out today, but a grid on **This track** moves them.
  - Decide what a grid does that reaches both its own track and others, that listens to
    another track through an **Audio Tap**, or that changes a return or the master.
  - Decide where **Transport** and free-running LFOs start when there is no song position.
  - Tracks that share an instrument cannot be moved one by one, so Chrome & Graph Teaching
    Demo would still be refused. See [the open question](plans/studio/NEXT.md#mod-grid).
  - From reading the code, not tried: the plan of a single instrument could be extended
    with the track mix and its grids without changing the real-time engine. Playing live
    in the plan of the whole project is larger, since that plan only takes compiled notes.
  - Make the difference between Mod Grid, Mod Matrix and automation, and between
    **Scope** and **Target**, easier to understand in Studio.
