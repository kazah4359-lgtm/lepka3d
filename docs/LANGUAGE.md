# The lepka scene language

A scene is a text file, `name.lepka`. It is computed again for every moment of
the clip, so any number in it may depend on time. Line breaks mean nothing.
`// ...` is a comment.

Y is up. A character faces +Z (towards the default camera), +X is on the right
of the picture. The ground is y = 0. Angles are in degrees. Colours are `#f80`
or `#ff8800`. Think of one unit as a metre: a character is 2 or 3 tall.

## A small scene

```
camera((2.7, 2.1, 9), look=(0, 1.38, 0), lens=50)
sky(#4b4f57, #23252a)
sun((3, 4, 4), #ffffff, 1.6, soft=0.2)
ground(#33363c)
length(3)

knob chest = 1 from 0.7 to 1.4 "Chest"

let clay_ = mat(#b9bdc4, rough=0.7)
let hop = bounce(loop * 3)

hero: clay(0.1) at (0, hop * 0.3, 0) color clay_ {
  chest: egg(0.38 * chest, 0.48, 0.27 * chest) at (0, 1.5, 0)
  hips: egg(0.29, 0.26, 0.24) at (0, 0.98, 0)
  head: egg(0.27, 0.34, 0.29) at (0, 2.25, 0)
  arm: arm((0.38, 1.75, 0), (0.85, 1.1 + hop * 0.7, 0.3), 0.98, 0.1, 0.085, bend=(0.4, -1, -0.4)) mirror x
  leg: arm((0.18, 0.9, 0), (0.24, 0.1 - hop * 0.05, 0.03), 0.86, 0.13, 0.1, bend=(0.1, 0, 1)) mirror x
  paint front: box(0.03, 0.9, 1) at (0, 2.3, 0.5) color #ff5a2a soft 0.01
}
```

The figure and the studio are blanks. This guide and the scenes in `examples` show how to
write, not how a scene should look: invent the hero, the place, the light and the colours
for the task at hand.

## A shape

`[name:] [cut|keep|paint] shape(numbers) properties [{ block }]`

Give every part a person may want to talk about a name, in any alphabet.

| shape | what it is |
|---|---|
| `ball(r)` | ball |
| `egg(rx, ry, rz)` | ellipsoid with these radii |
| `box(w, h, d)` | box, full sizes; `round 0.1` rounds its edges |
| `tube(r, h)` | cylinder along Y |
| `cone(r1, r2, h)` | bottom radius, top radius, height; along Y |
| `ring(r, thick)` | torus lying flat; `thick` is the radius of the rod |
| `limb(a, b, r1, r2)` | thick line from point a to point b; `r2` may differ |
| `arm(a, b, len, r1, r2, bend=(x,y,z))` | two limbs of total length `len` from shoulder a to hand b; the elbow is found by itself and points towards `bend`. Legs too: move the foot, the knee follows |
| `rope([p, p, ...], r1, r2)` | smooth curve through points, thickness from r1 to r2: tails, hair, smiles, eyebrows |
| `slab([(x,y), ...], h)` | flat outline, `h` thick along Z. Outlines: `star(5, 1, 0.5)`, `ngon(6, 1)`, `curve([(x,y), ...])` for a smooth one |
| `lathe([(r,y), ...])` | outline turned around Y: bottles, lamps, columns |
| `word("text", h, thick)` | letters `h` tall, standing on y = 0, centred; Latin and Russian, `₽ ₸ € $ № % « » − × ° … ; • · ² ³ @`. `thick` is the radius of the strokes: `h * 0.12` is plump, `h * 0.06` is thin and best for small signs |
| `group { ... }` | shapes together, joined sharply |
| `clay(k) { ... }` | shapes together, melted into each other; `k` is how wide the seams are (0.05 crisp, 0.2 soft) |

Shapes are centred on the origin, except `limb`, `arm`, `rope` (their points)
and `word`.

### How a shape joins the block

In a block each shape works on **what is above it in the same `{ }`**:

- nothing: added;
- `cut`: carved out. The hole takes the cutter's colour;
- `keep`: only the part inside it stays;
- `paint`: recolours the surface where it touches, the form does not change:
  bellies, cheeks, spots, stripes.

`cut` and `paint` cannot reach outside their block. To cut a mouth into a head,
put the `cut` into the head's own block, after the head.

### Properties

Order does not matter. They go after the shape (and also after its block).

| property | meaning |
|---|---|
| `at (x, y, z)` | place |
| `turn (x, y, z)` | degrees around X, then Y, then Z |
| `pivot (x, y, z)` | the point it turns around (own origin by default) |
| `size s` or `size (x, y, z)` | scale; `size (1.1, 0.85, 1.1)` is a squash |
| `soft k` | width of the seam with what is above; for `paint`, how blurred its edge is. Overrides `clay` |
| `color c` | colour or `mat(...)`; children inherit it |
| `rough` `metal` `glow` | 0 mirror .. 1 chalk; 0 or 1; 0 none, 1 a lit screen, 4 a lamp. Glow lights its neighbours only in `--fine` pictures: add a `lamp` for the live view |
| `clear` | 0 solid .. 1 clear as water |
| `mirror x` | also a mirrored copy: eyes, arms, ears. Also `y`, `z` |
| `round r` | rounds edges (on box, tube, cone, slab) or fattens anything else |
| `shell t` | hollow with walls `t` thick; open it with `cut` |
| `twist d`, `bend d` | degrees per unit along Y. A thing 90 units tall in a `screen` scene wants about 0.5 |
| `bump (height, freq)` | uneven surface: stone, fur, bark |
| `show x` | there only while x > 0 |

Glass and water: `mat(#e8f6ff, rough=0.05, clear=0.95)`. What is behind shows through,
bent as by a lens, solids and flat things alike. Drops of soup or juice:
`mat(#ffa21a, rough=0.12, clear=0.5)` with a little `glow`. The shadow of a clear
thing is as dark as any other.

## Flat things

Pictures, smoke and light. They have no thickness, may be see-through, take no part
in `cut`, `keep`, `paint` and `clay`, and give no light to solids. Solids and flat
things hide each other by depth. `at`, `turn`, `size`, `pivot`, `show` and `color`
work as usual; `color` without a picture is the colour of the thing itself.

| flat thing | what it is |
|---|---|
| `picture("soup.png", w, h)` | a .png with its transparency; the path starts at the scene file. Without `w` and `h`: its own size in `screen` scenes, one unit tall elsewhere. With `w` alone the shape is kept. `color` tints it |
| `picture("dill/", w, frame=n)` | one of the .png files of a folder, in the order of their names; after the last comes the first again. A thing that turns: `frame=t * 25`. Such folders are made by `lepka movie --clear` |
| `card(w, h)` | a plain rectangle; `round 8` rounds its corners |
| `puff(r, seed)` | a ball of smoke, dust or flour. Another seed is another shape |
| `steam(w, h, turns, seed)` | steam over a wide pot, worked out as a real flow of hot air. The pot is `0.6 * w` wide, its middle at a quarter of the height: `steam(400, 500, loop * 3) at pot + (0, 130, 0)`. The same again after every whole turn; a turn looks right in 3 to 4 seconds. Two of them with other sizes and seeds look richer |
| `pool(r, t, "soup.png", seed)` | soup, tea, paint in a round vessel seen from above, `t` seconds after something fell into it: the surface swings, laps over the rim, throws fingers and drops and is calm again after 1.75 s. Before 0 it is calm. `r` is the inner radius; the picture is a square whose sides touch that circle, and the liquid bends it. `color` is the broth itself, what thin liquid looks like: `pool(95, after(3.4), "soup.png") at bowl color #ee941c`. Without a picture all of it has that colour. Another seed turns the splash. What is solid in it goes into a block, `pool(...) { picture("egg.png", 40) at (30, 20, 0) }`, measured from the middle: the waves carry, tilt and cover these pieces, but do not bend them as they bend the picture |
| `light(r)` | a soft spot of light that is added to what is behind it. Over white it is not seen, as real light |
| `spark(r)` | a star that glints |
| `hoop(r, thick)` | a ring of light: the front of a blast |

`puff`, `steam`, `light` and `spark` always face the camera.

| property | meaning |
|---|---|
| `opacity x` | 0 not there .. 1 solid. On a group: for all flat things in it |
| `bright x` | the picture lighter or darker, 1 as it is |
| `blur x` | a picture or a card out of focus, by so many units: a real blur, so a small card far out of focus is a round spot. For things near the camera or far behind |
| `shadow [right, up, blur, darkness]` | a shadow on what is behind: `shadow [6, -10, 8, 0.5]`. On a group its pictures cast one together |
| `shine x` or `shine (place, width, strength)` | a band of light over a picture; `place` runs from 0 (left edge) to 1 (right edge) |
| `layer z` | nearer (or with minus farther) by so much, but just as large on the screen. For things at the top level |

Of two flat things at the same distance the later one is in front.

## Values

- `let name = value`, `let f(x, y) = value`. Anywhere, also in blocks.
- `knob name = 1 from 0 to 2 "Title"`: a slider in the window. Top level only.
- `shape name(a, b=1) { ... }`: your own shape, used like the others.
- `for i in 0..12 { ... }`, `if cond { ... } else { ... }`.
- `mat(color, rough=0.65, metal=0, glow=0, clear=0)`. Gold: `mat(#ffc23a, rough=0.3, metal=1)`.
  Metal shows what is around it; with `screen` it stands in a studio lit by the sun's colour.
- Points add and multiply: `hip + (0, 1, 0)`, `p * 2`, `p.y`.
- `+ - * / % ^`, `< > <= >= == !=` (1 or 0), `&&` and `||`.
- `"text"` in quotes, and lists `[a, b, c]`: `pick(["a.png", "b.png"], i)`.

| function | gives |
|---|---|
| `sin cos tan asin acos atan2` | in degrees |
| `abs sign floor ceil int frac sqrt min max clamp(x, lo, hi)` | |
| `mix(a, b, k)` | between numbers, points or colours |
| `smooth(start, end, x)` | 0 before start, 1 after end |
| `keys(t, 0, a, 1, b, 2, c)` | keyframes: time, value, time, value; numbers, points or colours. Slows down at every key, holds the first and the last value outside |
| `wave(x)` | sine, one full swing per 1 |
| `bounce(x)` | 0..1..0 hops, one per 1 |
| `noise(x, seed)` | smooth wander, -1..1 |
| `rand(i, seed)` | 0..1, always the same for the same i |
| `when(cond, a, b)` | a or b |
| `pick([a, b, c], i)` | number i of a list, from 0, round and round |
| `exp(x)` | |
| `pixel("map.png", x, y)` | how bright a dot of a picture is, 0..1, or 0 where it is empty; x from the left, y from the top. Patterns: draw something where it is bright |
| `len dist dot cross unit` | points |
| `polar(deg, r, y)` | point on a circle, 0 is front, 90 is right |
| `elbow(a, b, len, dir)` | where the middle joint of an `arm` is |
| `hsv(0..360, 0..1, 0..1)` | colour |

## Time

`t` is seconds, `loop` goes from 0 to 1 over the clip, `length(4)` sets the clip.
Clips repeat, so make motion from `loop` with **whole** numbers of cycles:
`sin(360 * loop * 3)`, `bounce(loop * 4)`, `frac(loop * 2 + shift)`.

Things that happen once: `after(2.5)` is how many seconds ago the moment 2.5 was.
It goes round the clip, so it runs from minus half the length to plus half, and what
starts near the end carries on at the beginning. Before the moment it is below zero.

| function | gives, with `x = after(moment)` |
|---|---|
| `fade(x, k)` | 1 at once, then dies down; larger k is faster (3 slow, 9 fast) |
| `pulse(x, up, down)` | 0 to 1 in `up` seconds and back in `down` |
| `spring(x, f, d)` | from 0 to 1, overshooting: `f` swings a second, `d` how fast they die. Good for `size` |
| `shiver(x, f, d)` | swings around 0 and calms down |
| `throw(from, speed, gravity, x)` | the point where a thrown thing is |

`splash: for i in 0..30 { let x = after(1) if x > 0 { if x < 0.8 { ball(0.03) at throw(p, (rand(i) - 0.5, 2 + rand(i, 1), 0), 9, x) } } }`

What makes motion alive:

- Squash and stretch: `size (1 + 0.1 * k, 1 - 0.1 * k, 1 + 0.1 * k)` on landing.
- Let parts lag: `sin(360 * loop * 2 - 40)` for the tail or the ears.
- Feet stand on the ground: put `leg: arm(hip, foot, ...)` in the clay with the
  body, move the hip, keep the foot still.
- Particles: `for i in 0..100` with `frac(rand(i) + loop)` for the fall.

## The scene around

Top level, all optional.

- `camera(from, look=(0, 1, 0), lens=45)`: `lens` 24 is wide, 50 natural, 100 a portrait.
- `sky(top, bottom)`: also the light from all around. With `screen` it is the
  backdrop: `top` along the top edge, `bottom` along the bottom, exactly as written.
- `sun(from, color, power=1.5, soft=0.08)`: `from` is a direction. `power=0` for night.
- `lamp(at, color, power=2, radius=0.15)`: up to eight.
- `ground(color, rough=0.9, y=0)` or `ground(off)`.
- `length(seconds)`, `fps(30)`.
- `shutter(0.5)`: for what share of a frame the camera's shutter is open. Fast things
  are blurred along their way in clips; 0 switches it off.
- `halo(strength, size=0.2)`: light around everything that glows (`glow`, `light`,
  `spark`, `hoop`). It is on by default; `size` is a share of the picture's height.

### Things done to the whole picture

- `shake(by, zoom=1, turn=0)`: moves the finished picture. A blow:
  `shake((10 * fade(x, 9) * sin(x * 4700), 0))`.
- `shock(at, r, width, push)`: a wave that bends the picture along a circle:
  `shock(p, when(x > 0, 900 * x, 0), 40, 12 * fade(x, 3))`.
- `ripple(at, r, strength, turns)`: moving water inside a circle: soup in a plate.

### Screens for ads

`screen(480, 1520)` sets everything up for a flat ad: the picture has this size, one
unit is one dot, (0, 0) is the lower left corner, y goes up, the plane z = 0 fills the
picture exactly, and there is no ground. Pictures come out dot for dot. Solid things
(`word`, `ball`, flying bits) stand among them as usual: give them z = 20 or more to
keep them in front. `screen(w, h, far=2)`: with a smaller `far` nearer things grow more.

Order of the text is the order of layers. Clips are H.264, yuv420p, and repeat without a
seam as long as everything comes from `loop` and `after`. `examples/ad/soup.lepka` shows
it all.

## Commands

```
lepka look cat.lepka           sheet of pictures from all sides + a report in words
lepka look cat.lepka --time 1.5
lepka look cat.lepka --focus hero    the sides show this part alone, without walls and props
lepka shot cat.lepka --focus head --from right     one part up close
lepka shot cat.lepka --fine 64 --size 1920x1080    a finished picture
lepka movie cat.lepka -o cat.mp4                   quick light; add --fine 24 for the final one
lepka movie cat.lepka -o cat.mp4 --part 2-3.5      only these seconds, to check them
lepka movie cat.lepka --clear -o cat.mov           nothing behind the scene, to lay over other video
lepka movie cat.lepka --light l.mp4 -o cat.mov     the same with the light in a clip of its own, to be added
lepka movie cat.lepka --clear -o cat/              the same as a folder of .png pictures, for `picture("cat/", frame=...)`
lepka bench                                        how fast this computer makes clips
lepka mesh cat.lepka -o cat.glb
```

`movie` uses the graphics card when there is a real one and says which; `--cpu` and
`--card` choose by hand, `--sharp` leaves out the blur of moving things. `bench ad.lepka`
also says where the time of a frame goes: processor, card or writing the video.

What `--clear` can and cannot do:

- Everything that covers (pictures, solids, smoke, soft edges, shadows) comes out exactly.
- `light`, `spark`, `hoop` and the halo of `glow` add to what is behind them, and a picture
  with transparency has no word for that: they are kept as paint, right over dark video
  and too solid over bright. `--light file` takes them out of the clip and writes them on
  black beside it; lay that over with the mode "add" (or "screen").
- Glass and `shock`, `ripple` bend only what is in the scene. The video that is laid
  underneath later is seen through the glass, but straight. If it must bend too, put it
  into the scene: `picture("video/", 480, frame=t * 25)`.
- Videos have even sizes only; a folder of pictures keeps the size as it is.

`--fine` costs time: rays x dots. On four cores 480x270 with 24 rays takes a few
seconds, 1920x1080 with 64 rays several minutes. Try it small first. A name that
several copies share means the copy the camera sees best.
