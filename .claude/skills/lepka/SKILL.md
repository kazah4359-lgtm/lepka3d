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
3. Block out the big forms first, look, then add detail.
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
