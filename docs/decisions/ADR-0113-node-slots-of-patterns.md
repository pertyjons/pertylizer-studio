# ADR-0113: Node slots of patterns are made with their first lane

| Field | Value |
|---|---|
| ID | ADR-0113 |
| Status | Accepted |
| Phase | 10D |
| Created | 2026-12-28 |
| Last reviewed | 2026-12-28 |
| Related | — |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

A pattern automates a module through a node slot, which each placement binds to a module of
its own instrument. The saved format holds slots and bindings, and the renderer plays
them, but no operation could make them. The saved format does not change.

## Decision

1. `CreateSlot` adds a slot to a pattern with its first lane and one binding for every
   placement, as one undoable operation. A missing binding is refused, so a clip is never left
   unbound without the author saying so.
2. `BindSlot` sets what one placement binds. The module must belong to the instrument that
   the placement's track plays. Unbinding is always allowed, also when the present
   module is foreign or the track has no instrument.
3. `DeleteSlot` removes a slot and its binding in every placement. The complete edit is
   refused if a lane still uses the slot, whatever the order of its operations.
4. `PlaceClip` keeps its rule: bindings name every slot, and any existing module is accepted.
   A slot or placement made in the same edit cannot be named by guessing its identity.
   Moving a clip or changing a track's instrument keeps the bindings. A foreign one is
   reported when the lane is resolved, never replaced by name or position.
5. An MCP client needs the grant for the arrangement and one for patterns or notes to make or remove a
   slot, since it changes the pattern and its placements. History asks for the same. Deleting a
   whole pattern keeps its present grant, although its lanes and slots go with it.

## Alternatives

- **An operation for a bare slot.** A slot without a lane does nothing, and would need
  cleaning up.
- **Unbind foreign modules when a clip moves.** Moving it back would then not restore it.
- **Slots of automation clips too.** No editor makes those clips yet.

## Consequences

- An editor has to delete a slot together with its last lane.
- Undo of `CreateSlot` takes the slot, its lane and all bindings back.
