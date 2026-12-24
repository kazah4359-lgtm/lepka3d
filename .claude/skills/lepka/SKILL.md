---
name: lepka
description: Make or change 3D models, characters, scenes and animation with the lepka engine. Use when asked to model, sculpt, animate or render something in 3D in a folder with .lepka files, or when lepka is mentioned.
---

# Making 3D with lepka

A scene is a text file `name.lepka`. The engine turns it into pictures, clips
and meshes. The person may have it open in a live window (`lepka view`): every
save shows at once.

1. Read the language once: `lepka guide`. Do not guess syntax from other tools.
2. For a new scene: `lepka new name`. For a change: read the file first and
   touch only what was asked for. Keep names, comments and knobs.
3. For a new scene decide on its look first (see below), then block out the big
   forms, look, and add detail.
4. **Look at your work after every change**: `lepka look name.lepka`, read the
   report, then open `name.look.png`. The report names parts that cannot be
   seen, float apart, cut nothing or jump where the clip repeats, with the line.
5. Check faces and hands up close: `lepka shot name.lepka --focus head -o head.png`.
6. Say in a sentence or two what is there now. Offer one next step at most.

What goes wrong most often:

- `cut` and `paint` in a block of their own: they only reach shapes above them
  in the same `{ }`.
- Eyes inside the head: the head's surface in front is at z = its `rz`, less to
  the sides. Look from the right side.
- A mouth cut too shallow: its centre must be near the surface.
- Motion that jumps at the end: use `loop` with whole numbers of cycles.
- Everything in one colour: paint bellies, cheeks, soles; vary `rough`.

Characters read best with a clear silhouette, a big head, eyes low and wide
apart, and few parts melted with `clay(0.1)` to `clay(0.2)`.

## The look is yours to invent

The starter is a blank figure in a blank studio, and the examples show how to
write, not how a scene should look. Never carry over their heroes, places,
colours or light. Every task gets its own.

- Before the first shape write one comment line on top of the file: who it is,
  where it happens, where the light comes from, which three or four colours.
- Take the place from what the hero is or does. In the engine's repository a graphics
  card stands before a wall of pixels, memory juggles bits on a motherboard, a hard
  disk walks between server racks. The place moves too, slower and darker than the hero.
- Meadows, clouds, flowers, confetti, pastel skies and candy colours make a picture for
  small children. Use them only when the person asks for that.
- Nothing was said about the place? A studio with one main light and one or two coloured
  lamps behind the hero. Say in your answer what you chose.
- A thing as a character: everything people know it by stays, large and where it
  belongs, and the face is made of its own parts (fans are eyes, a spindle is a nose).
  It must be known without a caption: `lepka shot name.lepka --size 320x180`.

## Ads for screens

For a flat ad start with `screen(width, height)`: one unit is one dot, the text's
order is the order of layers. `examples/ad/soup.lepka` in the engine's repository
shows pictures, steam, soup that splashes over the rim and a blow.

- The person's logo, texts and prices are theirs: put them in as given, change nothing.
- `lepka look` shows eight moments of the ad side by side. Check a fast place with
  `lepka movie ad.lepka -o part.mp4 --part 1-1.6` before the whole clip.
- Small things that fly in crowds (greens, cubes, confetti with detail): model one, turn it,
  draw it once with `lepka movie bit.lepka --clear --sharp -o bit/`, then scatter it with
  `picture("bit/", 60, frame=...)`. A few near the camera, larger and with `blur 4`, give depth.
  `examples/kit` has dill, carrot, cubes and peas made this way.
- Soup, tea, sauce: cut the liquid out of the photo as a square around the inside of the
  bowl and lay `pool(r, after(3), "soup.png")` over it at the moment something lands. Give
  `color` a brighter shade of the broth. That is worth more than any drops made by hand.
  Eggs, dumplings, carrots in it: paint them out of the liquid's picture and put them into the
  block, `pool(...) { picture("egg.png", 40) at (30, 20, 0) shadow [2, -3, 3, 0.45] }`, or the
  wave tears them. `examples/kit/pieces.lepka` has some.
- A clip to be laid over other video: `--clear -o ad.mov`. With light in it (`light`, `hoop`,
  `spark`, `glow`) use `--light light.mp4 -o ad.mov` and tell the person to blend the second with "add".
- Food stays visible: twenty flying pieces are enough, steam at `opacity 0.6` to `1`.
- What flies should be cut food with edges (strips, cubes, rings), not round and smooth: that
  looks like plastic. Start the pieces all over the plate, not in one point.
- What sells: one thing at a time, a price that lands with `shake` and `shock`, a
  second or two of rest after it, and letters nobody covers.
- The end must meet the beginning: take everything from `loop` and `after`.
