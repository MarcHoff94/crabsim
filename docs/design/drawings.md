# Reading and drawing a DXF

How the window reads the DXF drawings of a layout and draws them under a model (ADR 0046, spec issue 416, L3). Where they stand and what a layout file says of them is in [layout-file.md](layout-file.md).

## crabsim's own reader

`crabsim-dxf` (`ui/dxf/`) reads a DXF into a `Picture`: per layer the lines and filled triangles to draw, in the drawing's colours, with its line types, hatches, texts and blocks worked out. The spec had crabsim measure a second library before choosing one, because the first, `dxf`, took 2 s and 1.7 GB for a million lines. Both libraries were measured beside a reader of crabsim's own, on made drawings of lines, polylines, circles, texts and block inserts, in the cloud container (release build, medians of 5, the time to a picture ready to draw for crabsim's and to entities in memory for the libraries, which still have to be drawn):

| | 100,000 lines (14 MB) | 1,000,000 lines (141 MB) | Hatches |
|---|---|---|---|
| `crabsim-dxf` | 0.12 s, 10 MB | 1.3 s, 44 MB | yes |
| `dxf` 0.6.2 | 0.39 s, 183 MB | 3.0 s, 1.8 GB | can't read them |
| `dxf-tools-rs` 0.1.3 | 0.67 s, 185 MB | 6.2 s, 2.9 GB | yes |

The other readers on crates.io were weeks old with next to no users. A DXF is a list of numbered values, so the reader is small (about 2,800 lines with its tests), and the time that matters goes into what no library does: turning blocks, hatches, texts and curves into lines and triangles.

It reads in one pass, text and binary files from R12 to today's, and keeps only blocks and what is drawn:
- **Blocks** are worked out once, when first inserted, then placed. One that holds itself is left out, and blocks that multiply stop at what can be drawn.
- **Curves** are cut so that they are at most a millimetre off in the hall, half a pixel at the closest view. That needs the unit, so a drawing whose unit is given later is read again if it was read too coarsely.
- **Coordinates** are counted from the middle of the drawing (`Picture::origin`), so a site plan thousands of kilometres from its zero keeps its precision on the graphics card.
- **The bounds** leave out a few things lying far off (`far_off`), such as a forgotten line at the zero of a site plan. They would make the hall a speck.
- **Texts** are drawn in the window's own font, Inter, in the size and place the file gives. CAD's own fonts aren't there.
- **Colours** are the file's. Its black or white, and any colour too dark to see on the canvas, is white. Line weights aren't drawn, as CAD programs leave them out by default, but a polyline's own width is.
- **What it can't draw** is counted by kind and named in the panel: images, points, 3D solids, tables without their picture, drawings in other files.
- **Limits:** 3,000,000 lines and 4,000,000 corners of fills. Beyond them the rest is left out and the panel says so. A file that breaks off shows as far as it goes. Nothing in a file makes it panic, which its tests check on cut and damaged files.

`cargo run --release -p crabsim-dxf --example look -- hall.dxf hall.svg` says what a file holds and how long it took, and writes what crabsim draws of it as a picture.

**What the layers hold** is kept only for who asks (`read_contents`, spec issue 416, L10): each line, closed line, circle, hatch boundary, text and block of the file as a `Part`, on the layer it is drawn on, with its points in the drawing's own coordinates. `read_drawing` finds a hall in them. The window reads with `read`, which keeps none: the 100,000 lines of the speed test take 82 ms as before, and 98 ms and twice the 9 MB of memory with the parts (cloud container, 2026-12-25). Parts have a limit of their own, 18,000,000 points or as much room, so that no block is cut short for them that the picture shows whole.

**Blocks within blocks** also stop at 16,000,000 points worked out together: a file of thirty blocks of ten copies each took 6.8 GB of memory before, and takes under 1 GB now.

## In the window

- **Reading** happens on a thread of each file (`ui/window/src/drawing_files.rs`), which also cuts the lines and fills into parts of 65,536 corners. The canvas gives the graphics card three parts' worth of corners a frame (`ui/src/drawing_scene.rs`), so that many small layers don't take a frame each, and the window's memory holds none of them after that. A file saved again in CAD is noticed within a second and read again, and the canvas shows it as it was until all of the new one is there.
- **Drawing** is one entity a part, lines a pixel wide, below every object. Moving, turning, fading and switching a layer changes those entities only, never a mesh, so they cost the same however large the drawing is. A layer is drawn as one, those with large fills lowest, so that a hatch covers no text.
- **The drawing thread** looks at the files' times four times a second and otherwise does nothing for a drawing that stays as it is.
- **How long it took** is told by the panel: hovering a drawing's size says how many lines it has and how long after asking for it all of it was on the canvas.

Measured in the real window in the cloud container (software rendering, so a frame's drawing itself is far slower than on a PC, 2026-12-24), on a made drawing of 100,000 lines in 40 layers, 14 MB:

| | |
|---|---|
| On the canvas after opening the demo model that stands in it | 0.17 s |
| The same with the trial network of 197 objects and 3.6 MB | 0.23 s |
| The drawing thread's work a frame while zooming and panning, demo without and with the drawing | 6.5 and 7.5 ms (median) |
| The same, the trial network | 7.6 and 8.4 ms |
| The longest frame's work while the strength is dragged | 24 ms |
| The longest frame's work while a drawing of 1,000,000 lines is read, copied and shown | 37 ms |

What a graphics card makes of it, the time to the first picture and how smooth moving around is, has to be seen on a PC.
