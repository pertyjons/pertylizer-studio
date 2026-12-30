# Identity

How things in a project are named, so that a reference always means the same thing.

- **PID-INV-001** — Each entity has a positive 64-bit number that is unique in the document,
  across all kinds. Each kind has its own newtype. The document has one 128-bit namespace. Names
  and positions are never identity.
- **PID-INV-002** — Numbers are given out in order and are not used again while the document is
  open, also not after deletion or undo. The document saves the highest number given out, and a
  reload starts from the saved one. When the numbers run out, new entities are refused.
- **PID-INV-003** — An identity means something only in its own document. Nothing copies parts of
  one project into another.
- **PID-INV-004** — Save As keeps the namespace, the numbers and the seed. Two copies of a file
  can have the same namespace. They cannot be merged.
- **PID-INV-005** — The seed of a script comes from the project seed, the namespace, the number of
  the node, the voice and the script state. Other random modules use the number of their node, or a
  seed that is saved in the module. Reordering, recompiling and Save As change neither.
- **PID-INV-006** — A document with duplicate, missing or wrong-kind references is refused. The
  namespace is 32 lowercase hex digits. Numbers are decimal strings without leading zeros; JSON
  numbers are refused.
