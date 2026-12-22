# The lepka scene language

A scene is a text file, `name.lepka`. It is computed again for every moment of
the clip, so any number in it may depend on time. Line breaks mean nothing.
`// ...` is a comment.

Y is up. A character faces +Z (towards the default camera), +X is on the right
of the picture. The ground is y = 0. Angles are in degrees. Colours are `#f80`
or `#ff8800`. Think of one unit as a metre: a character is 2 or 3 tall.

## A small scene

```
camera((2.2, 2.4, 6.5), look=(0, 1.1, 0), lens=50)
length(3)

knob belly = 1 from 0.7 to 1.4 "Belly"
let skin = mat(#7cc6a4, rough=0.6)
let hop = bounce(loop * 3)

hero: clay(0.2) at (0, 0.2 + hop * 0.4, 0) color skin {
  body: egg(0.75 * belly, 0.85, 0.7 * belly) at (0, 1, 0)
  arm: arm((0.6, 1.3, 0), (1.15, 1.1 + hop * 0.6, 0.35), 0.9, 0.14, 0.12, bend=(0, -1, 0)) mirror x
  paint egg(0.45, 0.5, 0.4) at (0, 0.95, 0.5 * belly) color #fff4d6 soft 0.06
}
eyes: ball(0.1) at (0.24, 1.55 + hop * 0.4, 0.55 * belly) mirror x color #20242c rough 0.15
```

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
| `word("text", h, thick)` | letters `h` tall, standing on y = 0, centred; Latin and Russian. `thick` is the radius of the strokes: `h * 0.12` is plump, `h * 0.06` is thin and best for small signs |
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
| `mirror x` | also a mirrored copy: eyes, arms, ears. Also `y`, `z` |
| `round r` | rounds edges (on box, tube, cone, slab) or fattens anything else |
| `shell t` | hollow with walls `t` thick; open it with `cut` |
| `twist d`, `bend d` | degrees per unit along Y |
| `bump (height, freq)` | uneven surface: stone, fur, bark |
| `show x` | there only while x > 0 |

There is no transparency yet. Glass: a polished solid (`rough=0.05`) or an open
shell. Steam and smoke: a few thin white `rope`s or `clay` puffs that rise and shrink.

## Values

- `let name = value`, `let f(x, y) = value`. Anywhere, also in blocks.
- `knob name = 1 from 0 to 2 "Title"`: a slider in the window. Top level only.
- `shape name(a, b=1) { ... }`: your own shape, used like the others.
- `for i in 0..12 { ... }`, `if cond { ... } else { ... }`.
- `mat(color, rough=0.65, metal=0, glow=0)`.
- Points add and multiply: `hip + (0, 1, 0)`, `p * 2`, `p.y`.
- `+ - * / % ^`, `< > <= >= == !=` (1 or 0).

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
| `len dist dot cross unit` | points |
| `polar(deg, r, y)` | point on a circle, 0 is front, 90 is right |
| `elbow(a, b, len, dir)` | where the middle joint of an `arm` is |
| `hsv(0..360, 0..1, 0..1)` | colour |

## Time

`t` is seconds, `loop` goes from 0 to 1 over the clip, `length(4)` sets the clip.
Clips repeat, so make motion from `loop` with **whole** numbers of cycles:
`sin(360 * loop * 3)`, `bounce(loop * 4)`, `frac(loop * 2 + shift)`.

What makes motion alive:

- Squash and stretch: `size (1 + 0.1 * k, 1 - 0.1 * k, 1 + 0.1 * k)` on landing.
- Let parts lag: `sin(360 * loop * 2 - 40)` for the tail or the ears.
- Feet stand on the ground: put `leg: arm(hip, foot, ...)` in the clay with the
  body, move the hip, keep the foot still.
- Particles: `for i in 0..100` with `frac(rand(i) + loop)` for the fall.

## The scene around

Top level, all optional.

- `camera(from, look=(0, 1, 0), lens=45)`: `lens` 24 is wide, 50 natural, 100 a portrait.
- `sky(top, bottom)`: also the light from all around.
- `sun(from, color, power=1.5, soft=0.08)`: `from` is a direction. `power=0` for night.
- `lamp(at, color, power=2, radius=0.15)`: up to eight.
- `ground(color, rough=0.9, y=0)` or `ground(off)`.
- `length(seconds)`, `fps(30)`.

## Commands

```
lepka look cat.lepka           sheet of pictures from all sides + a report in words
lepka look cat.lepka --time 1.5
lepka look cat.lepka --focus hero    the sides show this part alone, without walls and props
lepka shot cat.lepka --focus head --from right     one part up close
lepka shot cat.lepka --fine 64 --size 1920x1080    a finished picture
lepka movie cat.lepka -o cat.mp4                   quick light; add --fine 24 for the final one
lepka mesh cat.lepka -o cat.glb
```

`--fine` costs time: rays x dots. On four cores 480x270 with 24 rays takes a few
seconds, 1920x1080 with 64 rays several minutes. Try it small first. A name that
several copies share means the copy the camera sees best.
