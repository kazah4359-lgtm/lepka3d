# Notes for agents

lepka3d is a 3D engine for characters, scenes and animation that is driven by
words: an agent writes a `.lepka` file, the engine shows it live, the person
changes it by words or by hand. Its owner wants it to be their own and unlike
others, not a wrapper around someone else's modeller. Characters, scenes and
animation come first; parts for printing come later.

## Rules

1. **Change the existing file.** Never add a copy with a new ending (`_v2`,
   `_new`, `_old`). Remove what your change makes useless.
2. **One task, one pull request, opened as a draft.** The owner merges. Never
   merge your own work and never set up anything that does.
3. **Tests pass before you push**: the commands below, with no warnings. Do not
   switch off, loosen or delete a test to get there. A bug fix comes with a test
   that fails without it.
4. Look at the pictures you change. Numbers do not show an ugly face.
5. No ready-made modelling kernel or renderer (Open CASCADE, Blender code,
   fidget, truck). Ordinary crates are fine: windows, maths, file formats.
   Say in the pull request why a new one is needed and what its licence is.
6. Nothing private in the repository: no names, addresses, keys, chat quotes.
7. Do not copy characters, looks or names that belong to someone.
8. When you finish a task from the list below, take it off the list. When you
   learn something the next agent needs, change these notes in the same pull
   request. Keep them short.

## Build, run, test

```
cargo test --release                         # about a minute after the first build
cargo build --release                        # target/release/lepka
target/release/lepka look examples/walk.lepka -o out/look.png
target/release/lepka view examples/walk.lepka
cargo run --release --example speed -- examples/barista.lepka
```

Always build with `--release` to judge speed. `out/` is ignored by git.

The test `shader_matches_core` draws the same scene with the shader and with
the core and compares dots. It needs Vulkan, Metal or DirectX; on a machine
without a card install Mesa's software driver (`mesa-vulkan-drivers`), or the
test skips itself. `LEPKA_KEEP=folder` keeps both pictures.

The window without a screen: `Xvfb :7 -screen 0 1280x800x24 &`, then
`DISPLAY=:7 lepka view ...`, `import -window root shot.png`, `xdotool`.

## Where things are

```
crates/core/src        the engine, no window and no graphics card
  lex, parse, ast      text to statements; every node knows its place in the text
  eval, functions      statements + a moment in time = World (placed shapes)
  field                World to a program that gives the distance to the surface;
                       Grid: a shortened program for every small box of space
  render               pictures: `draft` (same formulas as the shader), `fine` (path tracing)
  mesh                 dual contouring; .glb .obj .stl
  look                 the report in words and the sheet of pictures
  edit                 changes made by hand, written back into the text
  letters              our own stroke font, for `word()` and captions
  diag                 messages in Russian and English: tr!("ru", "en")
crates/app/src         the program `lepka`: commands, clips
  window/mod           the live window (egui)
  window/gpu, field.wgsl   the same field on the graphics card
  window/jobs          Claude Code and exports running beside the window
docs/LANGUAGE.md       the language; `lepka guide` prints it, agents learn from it
docs/DESIGN.md         why it is built this way
.claude/skills/lepka   how to use the engine; `lepka new` copies it next to a scene
examples               scenes; a test keeps them free of remarks
```

## Things that must stay true

- **A shortened program gives exactly the same distance as the whole one**
  inside its box. Dropping "almost nothing" shows up as cracks and flicker.
  Test: `pruning_changes_nothing`.
- **The distance never promises more free space than there is** (it changes no
  faster than the point moves). Otherwise rays jump through things. A new shape
  goes into the list `SHAPES` in `tests/geometry.rs`.
- **Each shape and formula exists twice**, in `field.rs`/`render.rs` and in
  `field.wgsl`. Change both.
- The file is the truth. The window keeps nothing that is not in it.
- Error messages say what is wrong, where, and what to write instead, in both
  languages. Agents learn the language from them.
- A new word of the language goes into `docs/LANGUAGE.md` at once.

## Known limits and bugs

- Real graphics cards have not been tried: only Mesa's software driver. Speed in
  the window on a real card is unknown. Windows and macOS build and pass tests
  in CI, the window there has not been opened by hand.
- Mesa's software driver (25.2) crashes in shader loops that no dot of a group
  enters. The first lines of `dot_` in `field.wgsl` are there for that.
- The "say what to do" box was tested with a stand-in for `claude`, not with the
  real program. The language itself was tested with a real agent that only had
  the skill and the program (`examples/barista.lepka` is its work).
- `glow` lights neighbours only in `fine` pictures and has no halo.
- `twist` and `bend` slow the drawing of what is inside them.
- Meshes have no texture coordinates and are heavier than they need to be. In
  rare places two sheets can share an edge (`Health::shared`).
- Dragging a part inside a loop or a `shape` moves all copies: they are one line.
- Non-uniform `size` also squeezes the soft seams inside.

## Next tasks

Take one, top ones first. Each is done when its check passes.

1. **Halo around glowing things.** Blur what is brighter than white and add it,
   in `draft`, `fine` and the window. Check: a new test shows light around a
   glowing ball on a dark sky and no change in a scene without glow;
   `shader_matches_core` still passes.
2. **Steam and smoke.** A shape `puff(r, thick)` that light passes through,
   first in the core, then in the shader. Check: a wall behind it is seen
   through its edge; `barista` uses it instead of white ropes.
3. **Glass and water in `fine`.** `mat(..., clear=0..1)` with refraction; in
   `draft` a simple see-through. Check: a test scene where a line behind a glass
   ball bends; the guide no longer says there is no transparency.
4. **Clips on the graphics card.** `lepka movie --live` draws frames with
   `window/gpu.rs` without a window. Check: a frame equals `draft`, and the time
   for `pelmen` is printed next to the processor's.
5. **Sound in clips.** `lepka movie --sound music.mp3`, and a variable `beat`
   from `tempo(120)`. Check: ffprobe finds both streams of equal length; `beat`
   is in the guide and used in `pelmen`.
6. **Turn and resize by mouse.** Handles around the selected part that write
   `turn` and `size` through `edit.rs`. Check: tests in `language.rs` for the
   text, a picture of the window in the pull request.
7. **Parts in other files.** `use "hands.lepka"` brings its `shape`s in; the
   window watches both files. Check: errors point into the right file.
8. **A box of ready parts** written in the language itself: hands with fingers,
   shoes, eyes that blink, a mouth for talking, a two-legged walk. Check: a
   character of twenty lines built from them, with a clean report.
9. **Do feet slide?** The report notices a part that touches the ground and
   moves along it. Check: silent for `walk`, speaks when `stride` in the ground's
   motion is changed.
10. **Lighter meshes.** `lepka mesh --tris 20000` by merging edges where the
    surface is flat. Check: the mesh stays closed, the volume changes by less
    than one percent.
11. **A page for the phone.** `lepka page cat.lepka` writes one HTML file that
    plays the scene in a browser (the core in WebAssembly, the shader in WebGPU).
    Check: it opens in a headless browser and its picture matches `draft`.
12. **Open other people's models** as something to stand next to: read `.glb`
    and turn it into distances on a grid. Check: a cube read back equals `box`.
