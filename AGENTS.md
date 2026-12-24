# Notes for agents

lepka3d is a 3D engine for characters, scenes and animation that is driven by
words: an agent writes a `.lepka` file, the engine shows it live, the person
changes it by words or by hand. Its owner wants it to be their own and unlike
others, not a wrapper around someone else's modeller. Characters, scenes and
animation come first; parts for printing come later.

## Rules

1. **Change the existing file.** Never add a copy with a new ending (`_v2`,
   `_new`, `_old`). Remove what your change makes useless.
1. **One task, one pull request, opened as a draft.** The owner merges. Never
   merge your own work and never set up anything that does.
2. **Tests pass before you push**: the commands below, with no warnings. Do not
   switch off, loosen or delete a test to get there. A bug fix comes with a test
   that fails without it.
3. **Examples get imitated.** Agents took the meadow and the confetti of the first
   scenes for the style of the engine. So every example has a place, light and colours of
   its own, none looks made for small children, and `starter.lepka`, which `lepka new`
   hands out, stays a blank figure in a blank studio.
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
target/release/lepka look examples/hdd.lepka -o out/look.png
target/release/lepka view examples/hdd.lepka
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
  shelf                the .png files of a scene, in many sizes, with blurred outlines for shadows;
                       also our own `assets/steam.png` and `splash.png`, made by `examples/bake_*.rs`
  film                 a finished frame: moments (motion blur), solids, sheets, warp, halo, grain
  mesh                 dual contouring; .glb .obj .stl
  look                 the report in words and the sheet of pictures
  edit                 changes made by hand, written back into the text
  letters              our own stroke font, for `word()` and captions
  diag                 messages in Russian and English: tr!("ru", "en")
crates/app/src         the program `lepka`: commands, clips
  window/mod           the live window (egui); `frame`: where an ad's screen goes in it
  gpu/                 the same frame on the graphics card: `mod` for the window and clips,
                       `card` without a window, `clock` for `bench`; field, sheet, frame .wgsl are twins of the core files;
                       mark, again .wgsl: where later moments differ, and how they take light from the first
  movie, bench         clips and the measuring of speed
  window/jobs          Claude Code and exports running beside the window
docs/LANGUAGE.md       the language; `lepka guide` prints it, agents learn from it
docs/DESIGN.md         why it is built this way
.claude/skills/lepka   how to use the engine; `lepka new` copies it next to a scene
examples               scenes; a test keeps them free of remarks (not `kit`, those are turned into pictures)
```

## Things that must stay true

- **A shortened program gives exactly the same distance as the whole one**
  inside its box. Dropping "almost nothing" shows up as cracks and flicker.
  Tests: `pruning_changes_nothing`, `shared_grid_holds`, `frames_share_a_grid`. Only boxes far from
  everything (`FAR_OFF`) are allowed to guess: they hold a distance and a slope.
- **A shortcut must not show.** `film::frame` draws once what stays still, freezes
  what moves less than a third of a dot (`sheet::settle`) and takes the light on
  moving things from the first moment. `film::whole` has no shortcuts; the test
  `shortcuts_of_motion_do_not_show` compares the two. The card has the same
  shortcuts, and `card_matches_core_moving` watches them.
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

- Real cards: tried three times on an RTX 4090 under Windows (Vulkan, a 32-thread
  processor), the last time at 7e08ade (a comment to pull request 6). All tests passed.
  `ad/soup` as a clip at 480x1520: 3.9 s, it was 5.5 before the grids got cheaper. A scene
  of two characters at a table, a frame: 0.51 s at 1920x1080 with motion blur; at 3840x2160
  0.86 s with `--sharp`, about 1.7 with blur. There the card is busy with the clay and the
  processor hardly waits, so a long 4K film takes hours. `lepka bench` at 7693eb1: `pelmen`
  at 1920x1080 0.044 s a frame (processor 0.33), when it still danced under confetti
  and not before a screen of 576 cards. macOS, Linux with a real card and weaker cards
  have not been tried.
- The window was used on that computer: about 65 frames a second at 1280x800, and "say what
  to do" works with the real Claude Code. Not tried: scaling above 100 %, touchpads.
- For flat ads with thousands of things the processor's time goes into reading the
  words (`eval`): about 20 ms of one core for a moment with 4700 pictures. Names are
  looked up by comparing text each time.
- `ripple` bends everything over its circle, also what flies above it: keep it below
  0.5 while something does.
- Clips on four cores without a card: `pelmen` at 960x540 takes 0.53 s a frame with
  motion blur, 0.35 s with `--sharp`. A heavy ad frame at 480x1520 takes about 2 s.
- Mesa's software driver (25.2) crashes in shader loops that no dot of a group
  enters. The first lines of `dot_` in `field.wgsl` are there for that.
- The language was tested with a real agent that only had the skill and the program
  (`examples/barista.lepka` is its work).
- `glow` lights neighbours only in `fine` pictures.
- Clear things bend the view in one step, cast full shadows and show at most two
  more clear things behind them. No reflections of neighbours outside `fine`.
- The window cannot pick or drag flat things yet.
- Fast spinning solids keep the light of the first moment while they blur.
- After any change to the card, draw a real ad on both and compare the frames:
  `lepka movie ad.lepka --card -o a/` and `--cpu -o b/`. The tests are small scenes
  and once missed that pictures of a folder got mixed up between moments.
- `pool` is one splash seen from straight above; a seed only turns it. From the side
  or for a jug that pours there is nothing yet: another scene for `bake_splash.rs`.
- `twist` and `bend` slow the drawing of what is inside them.
- Meshes have no texture coordinates and are heavier than they need to be. In
  rare places two sheets can share an edge (`Health::shared`).
- Dragging a part inside a loop or a `shape` moves all copies: they are one line.
- Non-uniform `size` also squeezes the soft seams inside.

## Next tasks

Take one, top ones first. Each is done when its check passes.

1. **Letters of a brand.** `word("...", font="brand.ttf")` and flat text from the
   same file, for adverts that have a style book. Check: a letter's outline equals
   the font's to a hundredth of its height.
2. **Sharpness in depth.** `camera(..., focus=point, blur=0.02)`: things nearer or
   farther than the point get soft, in `film.rs` and `frame.wgsl`. Check: a new test
   shows a soft edge on a near ball and a sharp one in focus; the card matches.
   Until then `blur` does it for pictures by hand.
3. **Read the words faster.** Names in `eval.rs` as numbers given out once by the parser,
   no lists on the heap for a call. Check: `bench` on an ad with thousands of pictures
   prepares a frame in half the time, all tests of the language pass.
4. **Grab flat things in the window.** Click and drag pictures as solids are dragged
   now. Check: a test in `language.rs` for the text, a picture of the window.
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
   moves along it. Check: silent for `hdd`, speaks when `bay` is changed.
10. **Lighter meshes.** `lepka mesh --tris 20000` by merging edges where the
   surface is flat. Check: the mesh stays closed, the volume changes by less
   than one percent.
11. **A page for the phone.** `lepka page cat.lepka` writes one HTML file that
    plays the scene in a browser (the core in WebAssembly, the shader in WebGPU).
    Check: it opens in a headless browser and its picture matches `draft`.
12. **Open other people's models** as something to stand next to: read `.glb`
    and turn it into distances on a grid. Check: a cube read back equals `box`.
