# Why it is built this way

## The gap

Blender can do nearly everything, by hand. An agent drives it badly: it piles up
boxes and cylinders, the mesh comes out dirty, and before a character can move it
needs topology, a skeleton and painted weights (see for example
[Blender MCP, features and limits](https://www.3daistudio.com/3d-generator-ai-comparison-alternatives-guide/blender-mcp)).

New engines for agents exist, and most of what we found (December 2026) makes
parts rather than characters:

| project | what it is | what we do differently |
|---|---|---|
| [Sculta / Forma](https://dev.to/terminalchai/sculta-the-17-mb-rust-3d-engine-replacing-headless-blender-for-ai-agents-2l4h) | Rust, polygon kernel, parts and STEP for agents, GPL | soft bodies, motion, a live window |
| [Clayvoyant](https://www.blendernation.com/2026/12/21/clayvoyant-open-source-blender-pipeline-for-procedural-sdf-clay-stop-motion-from-yaml/) | clay films from YAML, sculpted from distance fields, rendered by Blender | no Blender: own renderer, seen live |
| [fidget](https://github.com/mkeeter/fidget) | Rust library for implicit surfaces | a whole tool; we wrote our own core |
| [ALICE-SDF](https://github.com/ext-sakamoro/ALICE-SDF) | Rust library for distance fields, proprietary | scenes that move, a language, a window |
| [SDF Modeler](https://www.cgchannel.com/2025/07/check-out-streamlined-free-3d-modeling-tool-sdf-modeler/), Womp, MagicaCSG | the same kind of clay, worked by hand | text first, so an agent can do it |

None of the ideas below is new by itself. We have not found them together: clay
bodies that move, a text that a person and an agent share, and an engine that
tells the agent in words what is wrong.

## The core: distance instead of polygons

A shape is a function: for any point, how far is the surface. Compared:

| | polygons (Blender) | exact solids (CAD) | distance field (ours) |
|---|---|---|---|
| soft joints, bodies | sculpting, retopology | very hard | one number, `soft` |
| motion | skeleton, weights, tearing | no | just compute the next frame |
| written by an agent | long, fragile lists | good for parts | short, forgiving |
| exact edges, STEP | yes / no | yes | no: only meshes |
| textures from pictures | yes | no | not directly |
| drawing | every card is made for it | through a mesh | rays, costs more |
| opening foreign files | yes | yes | only through a conversion |

We chose the field because the goal is characters that move and are described in
words. The price is real: no exact CAD solids, no direct image textures, slower
drawing, and meshes for other programs are a by-product.

## How a frame is made

1. `eval` runs the text for the moment `t` and gives placed shapes.
2. `field` turns them into one flat program: push a shape, join, cut, paint.
3. `Grid` splits space into boxes, coarse to fine. In a box, a shape that is too
   far away to matter is dropped from the program (the idea is "Lipschitz
   pruning", [Barbier and others, 2025](https://diglib.eg.org/handle/10.1111/cgf70057)). A scene of a few
   hundred shapes comes down to a handful per box, in 5 to 60 ms on four cores.
4. Rays walk through the boxes: empty ones are skipped, others run their program.
   Boxes far from a crowd of small things keep a distance and a slope instead of
   a long program.
5. Flat things (`sheet`) are laid over the solids from the farthest to the nearest,
   in the numbers of a picture file, as picture editors do it.
6. `film` bends the whole picture (shake, shock, ripple), adds the moments of an open
   shutter up as light, then the halo and a grain finer than one step.

The same boxes, programs and sheets go to the graphics card, so the window, clips
and pictures agree dot by dot, and nothing is compiled when the scene changes.

### Several moments in one frame

Blur of motion is honest: a frame is up to 16 moments added up. Work is saved where
nobody can see it: what stays still is drawn once, solids are asked again only along
edges and where they move, and the light on them comes from the first moment. The
processor finds its way by narrow beams of rays that prune the program for
themselves.

The card does the same in its own way. `mark.wgsl` finds the edges in the first
moment and widens them by how far each thing goes; `again.wgsl` sends rays only
there. Flat things that stay are drawn once: the farthest ones together with the
solids, others between moving things as layers (`Runs` in `gpu/mod.rs`).

### One grid for several frames

Making the grid of the solids is most of the processor's work, about 90 ms of one core
for the letters of an ad, and the card can only wait for it. So frames are made ready
eight at a time (`Stage::frames`), and while things move by less than a tenth of a box
on average, one grid is made that holds for all of them: every shape gets as much slack
as it moves. Where something rushes about, the eight are halved until each part holds.
The disk is asked about a picture three times a second, not at every use.

`lepka bench ad.lepka` shows what waits for what, by the clocks of both sides.

### Clear things

A clear solid is drawn in two parts: its own light, and what is behind it. The ray
leaves the body a little aside, by how thick the body is there and how much its
surface leans, and goes on; flat things in between are looked up from the same place
aside. That is a lens in one step rather than real refraction, and it costs one more
ray only where something is clear.

### Steam

Noise that is bent and scrolled never looks like steam for long. `examples/bake_steam.rs`
solves the flow of hot air in a plane once and keeps 96 moments of it that repeat
without a seam. A dot of `steam` reads two of them, which is cheaper than the noise was.

### Liquid

A splash made of drops never looks like one: what sells it is the sheet that rises,
tears and falls back. `examples/bake_splash.rs` solves it once. About 1.4 million particles
in a round vessel push each other through a grid (FLIP), one large drop and six small
ones fall in, and a camera above writes down 64 moments: which way the surface leans,
how high it is and where there is any. That is 2.7 MB in the program and two minutes
on four cores.

`pool` dresses those moments. The picture of the soup is looked up where the leaning
surface would show it, beyond the rim it is mirrored, thin liquid takes the colour
of the broth and lets some of the table through, and lamps are white only where the
surface throws them at the camera. So any photograph of soup can be splashed, on
the processor and on the card alike. Solid pieces would be torn by that, so they stand
in the block of the pool: `sheet::swim` asks the same moments how the surface leans
around a piece and moves, tilts and hides it as a whole.

### See-through pictures

`--clear` draws every frame twice, on black and on white. The difference says how much
shows through, for edges, smoke and clear things alike. Light that is added has no
place in such a picture; `--light` draws a third time, takes the scene without its light
away and writes the rest on black. The two laid over anything give what the engine
would have drawn there (`light_can_be_added_later`).

### Pictures

Real photographs in an ad are worth more than modelled food. So pictures are not
textures on solids but things of their own: flat, with transparency, shadow, a
band of light. In a `screen` scene one unit is one dot and they come out exactly.

### Details worth knowing

- **Ellipsoids.** The usual quick formula overshoots several times over for flat
  ones, and rays pass through. Ours takes three Newton steps that approach the
  true distance from below.
- **Every distance is a lower bound** with slope at most one. That is what makes
  dropping shapes and skipping boxes safe.
- **`arm`** finds its elbow from two points and a length. That is the whole
  "rig": move the hand.
- **Meshes** come from dual contouring, which keeps flat sides and sharp edges.
  A cube crossed by several sheets gets a point for each.

## The text is the document

Every value knows where it stands in the file. Dragging changes the last plain
number of an expression: `1.35 + hop * 0.4` becomes `1.62 + hop * 0.4`, and the
eye still hops. So a person and an agent can work on one file in turns.

## Eyes for the agent

`look` draws the scene from all sides and also checks it: a part inside another,
a part that hangs apart in a lump of clay, a cut that touches nothing, a part
under the ground, a jump where the clip repeats. Each remark has a line and a
way out. In the first trial an agent that had never seen the engine built
`examples/barista.lepka` from one sentence.

## Compared with Blender

What lepka does better today: from words to a moving character in minutes, one
short file, no rigging, one 16 MB program that needs no screen.

What Blender does and lepka does not: true refraction and real volumes, images
on curved surfaces, hair, cloth, fluids, physics, sharpness in depth, modelling by
hand in detail, import and export of nearly everything, video editing, and a
quarter of a century of polish.
