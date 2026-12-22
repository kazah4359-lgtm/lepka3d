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
target/release/lepka movie examples/ad/soup.lepka -o out/soup.mp4 --part 0.6-1.4
cargo run --release --example speed -- examples/barista.lepka     # where a frame's time goes
target/release/lepka bench                                        # processor and card, whole clip
```

Always build with `--release` to judge speed. `out/` is ignored by git.

The tests `card_matches_core*` (in `gpu/card.rs`) draw the same frame with the
graphics card and with the core and compare dots. They need Vulkan, Metal or
DirectX; on a machine without a card install Mesa's software driver
(`mesa-vulkan-drivers`), or they skip themselves. `LEPKA_KEEP=folder` keeps both
pictures. Run them one at a time (`-- --test-threads=1`): Windows' software card
crashed when several ran at once.

The window without a screen: `Xvfb :7 -screen 0 1280x800x24 &`, then
`DISPLAY=:7 lepka view ...`, `import -window root shot.png`, `xdotool`.

## Where things are

```
crates/core/src        the engine, no window and no graphics card
  lex, parse, ast      text to statements; every node knows its place in the text
  eval, functions      statements + a moment in time = World (placed shapes)
  field                World to a program that gives the distance to the surface;
                       Grid: a shortened program for every small box of space
  render               solids: `solids` (same formulas as the shader), `fine_dots` (path tracing)
  sheet                flat things: pictures, smoke, light; each is a `Sheet` with a rule for its dots
  shelf                the .png files of a scene, in many sizes, with blurred outlines for shadows
  film                 a finished frame: moments (motion blur), solids, sheets, warp, halo, grain
  mesh                 dual contouring; .glb .obj .stl
  look                 the report in words and the sheet of pictures
  edit                 changes made by hand, written back into the text
  letters              our own stroke font, for `word()` and captions
  diag                 messages in Russian and English: tr!("ru", "en")
crates/app/src         the program `lepka`: commands, clips
  window/mod           the live window (egui)
  gpu/                 the same frame on the graphics card: `mod` for the window and clips,
                       `card` without a window; field, sheet, frame .wgsl are twins of the core files
  movie, bench         clips and the measuring of speed
  window/jobs          Claude Code and exports running beside the window
docs/LANGUAGE.md       the language; `lepka guide` prints it, agents learn from it
docs/DESIGN.md         why it is built this way
.claude/skills/lepka   how to use the engine; `lepka new` copies it next to a scene
examples               scenes; a test keeps them free of remarks
```

## Things that must stay true

- **A shortened program gives exactly the same distance as the whole one**
  inside its box. Dropping "almost nothing" shows up as cracks and flicker.
  Tests: `pruning_changes_nothing`, `shared_grid_holds`. Only boxes far from
  everything (`FAR_OFF`) are allowed to guess: they hold a distance and a slope.
- **A shortcut must not show.** `film::frame` draws once what stays still, freezes
  what moves less than a third of a dot (`sheet::settle`) and takes the light on
  moving things from the first moment. `film::whole` has no shortcuts; the test
  `shortcuts_of_motion_do_not_show` compares the two. The card has none either.
- **The distance never promises more free space than there is** (it changes no
  faster than the point moves). Otherwise rays jump through things. A new shape
  goes into the list `SHAPES` in `tests/geometry.rs`.
- **Each shape and formula exists twice**: `field.rs`/`render.rs` and `field.wgsl`,
  `sheet.rs` and `sheet.wgsl`, `film.rs` and `frame.wgsl`. Change both.
- The file is the truth. The window keeps nothing that is not in it.
- Error messages say what is wrong, where, and what to write instead, in both
  languages. Agents learn the language from them.
- A new word of the language goes into `docs/LANGUAGE.md` at once.

## Known limits and bugs

- Real graphics cards have not been tried: only software ones (Mesa's and
  Windows'). Speed on a real card is unknown until someone runs `lepka bench`.
  Windows and macOS build and pass tests in CI, the window there has not been
  opened by hand.
- Clips on four cores without a card: `pelmen` at 960x540, 120 frames, 66 s with
  motion blur, 45 s with `--sharp`. A heavy ad frame at 480x1520 takes up to 1.7 s.
- Mesa's software driver (25.2) crashes in shader loops that no dot of a group
  enters. The first lines of `dot_` in `field.wgsl` are there for that.
- The "say what to do" box was tested with a stand-in for `claude`, not with the
  real program. The language itself was tested with a real agent that only had
  the skill and the program (`examples/barista.lepka` is its work).
- `glow` lights neighbours only in `fine` pictures.
- Solids cannot be see-through: drops of soup look like beads. No reflections of
  neighbours outside `fine`.
- The window cannot pick or drag flat things yet.
- Fast spinning solids keep the light of the first moment while they blur.
- `twist` and `bend` slow the drawing of what is inside them.
- Meshes have no texture coordinates and are heavier than they need to be. In
  rare places two sheets can share an edge (`Health::shared`).
- Dragging a part inside a loop or a `shape` moves all copies: they are one line.
- Non-uniform `size` also squeezes the soft seams inside.

## Next tasks

Take one, top ones first. Each is done when its check passes.

1. **Glass and water.** `mat(..., clear=0..1)`: with refraction in `fine`, a simple
   see-through with a bright edge in quick pictures and on the card. Check: a test
   scene where a line behind a glass ball bends; the guide no longer says that solid
   things cannot be seen through.
2. **Sharpness in depth.** `camera(..., focus=point, blur=0.02)`: things nearer or
   farther than the point get soft, in `film.rs` and `frame.wgsl`. Check: a new test
   shows a soft edge on a near ball and a sharp one in focus; the card matches.
3. **Grab flat things in the window.** Click and drag pictures as solids are dragged
   now. Check: a test in `language.rs` for the text, a picture of the window.
4. **Sound in clips.** `lepka movie --sound music.mp3`, and a variable `beat`
   from `tempo(120)`. Check: ffprobe finds both streams of equal length; `beat`
   is in the guide and used in `pelmen`.
5. **Turn and resize by mouse.** Handles around the selected part that write
   `turn` and `size` through `edit.rs`. Check: tests in `language.rs` for the
   text, a picture of the window in the pull request.
6. **Parts in other files.** `use "hands.lepka"` brings its `shape`s in; the
   window watches both files. Check: errors point into the right file.
7. **A box of ready parts** written in the language itself: hands with fingers,
   shoes, eyes that blink, a mouth for talking, a two-legged walk. Check: a
   character of twenty lines built from them, with a clean report.
8. **Do feet slide?** The report notices a part that touches the ground and
   moves along it. Check: silent for `walk`, speaks when `stride` in the ground's
   motion is changed.
9. **Lighter meshes.** `lepka mesh --tris 20000` by merging edges where the
   surface is flat. Check: the mesh stays closed, the volume changes by less
   than one percent.
10. **A page for the phone.** `lepka page cat.lepka` writes one HTML file that
    plays the scene in a browser (the core in WebAssembly, the shader in WebGPU).
    Check: it opens in a headless browser and its picture matches `draft`.
11. **Open other people's models** as something to stand next to: read `.glb`
    and turn it into distances on a grid. Check: a cube read back equals `box`.
