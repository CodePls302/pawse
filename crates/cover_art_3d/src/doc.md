# cover_art_3d

The album artwork as an object that can be turned: a jewel case, a record, a floppy
disk, a cube or a cassette. Everything about it that is not a view lives here, and
both apps use it.

| Module | What it does |
| --- | --- |
| `geometry`, `mesh` | Build the models. `Mesh` has two index lists: `opaque`, then `glass`, which is blended on top. |
| `scene` | Materials, camera, halo and shadow. `RenderScene` is one frame, `View` is its pose worked out. |
| `physics` | Dragging, flicking, settling and idle motion. |
| `beat` | Turns the analyser's levels into the pulse the object moves with. |
| `texture` | The cover as a square texture with mip levels. |
| `art3d.wgsl`, `layout` | The shader, and the vertices and uniforms in the form it reads them. |
| `gpu`, `shade`, `software`, `renderer` | The desktop's two renderers. Feature `offscreen`. |

## Two ways to the screen

The desktop needs pixels it can hand to GPUI, so it renders off screen with `wgpu`
and reads the frame back, or draws on the CPU when there is no usable GPU.

Android has a surface to draw on and OpenGL ES on every phone. Its app takes the
models, uniforms and texture from here and leaves out `offscreen`, which saves the
`wgpu` library. There is one shader: the build script of `pawse_android` has `naga`
translate `art3d.wgsl` to GLSL. Change the look here, never in one app.

`shade.rs` is the exception. It mirrors `art3d.wgsl` by hand for the CPU, and a test
compares the two renderers picture by picture.

## Rules

- Nothing here runs by itself. The view decides when a frame is due, and stops when
  the object rests.
- `scene::target_size` keeps the frame between 512 and 1024 pixels in steps of 64, so
  that resizing doesn't reallocate all the time.
- `layout::GLOBAL_FLOATS` must match the size of `Globals` in the shader. A test
  checks it.
