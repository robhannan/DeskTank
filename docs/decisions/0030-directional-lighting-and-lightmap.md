# D30 · Directional lighting and 2D lightmap

DeskTank's lighting moves from a single tank-wide colour multiplier (`view.daylight`)
to an optional **2D coloured lightmap** with soft directional shadows
([#502](https://github.com/robhannan/DeskTank/issues/502)). The same lightmap
is designed to accept future placeable **lamp devices** (D27) without changing
the tank's fragment shaders.

**Why a lightmap, not inline raymarching.** `desktank-render` targets WebGL2
downlevel limits (no compute shaders or storage buffers; 16 sampled textures
per stage, 14 used before the lightmap) and must fit inside Chromium 68 SwiftShader's
4096-register cap (D26) and Windows DX12 FXC's shader limits. `fs_ground` has
only ~160 statements of headroom, so per-pixel shadow marching inside the grid
or sprite shaders is ruled out. Instead, lighting is precomputed into one
quarter-resolution `RGBA8Unorm` texture (`160×90` on a `640×360` grid, ~58 KiB)
bound at `@binding(15)` and read with a single bilinear lookup in `grid_post`
and `fs_sprite` (before blinker night-glow, leaving the HUD untouched).

**Channels and lamp readiness.** Rather than storing a one-channel sun shadow
mask, the lightmap stores accumulated light colour in `rgb` and direct-light
visibility in `a` (usable for future caustics or local shading):

- **Phase 1 (directional daylight):** `rgb = ambient + directional * visibility`,
  computed by a CPU sheared top-to-bottom opacity sweep using each material's
  existing `opacity_of`, water absorption and algae coat density. The renderer
  refreshes opacity for dirty cell blocks and when the coat plane changes.
  It runs the sweep after those edits, a light direction step, or a change
  to the active build layer.
  The lightmap adds no GPU render pass (important on SwiftShader and Android
  TV's Mali-G31) and no work on settled frames. The exposed face of the bed
  takes its RGB lighting from the surface above it, so shadows are visible
  across the depth of the sand. Underlying cells still stop the rays and
  retain their direct-light visibility in alpha.
- **Phase 2 (future placed lamps):** Each active lamp device accumulates its
  shadowed cone (`lamp.colour * cone_falloff * visibility`) into the same
  `RGBA8Unorm` lightmap. Whether a tank has zero lamps or several, the fragment
  shaders still perform the same single bilinear lookup. At night, a warm lamp
  naturally illuminates its cone while unlit regions stay dim blue moonlight.

**Render-only vs. simulation-coupled.** Global directional lighting and its
optional solar sweep stay **render-only**, matching `daylight::tint`:
`FieldKind::Light` in `desktank-sim` remains vertical, so toggling directional
lighting or sweeping the sun across the day never wakes chunks, changes plant
or algae ecology, or alters save hashes. When solar sweep is enabled, the light
angle steps in coarse quantized buckets derived from `DaylightSchedule` so a
settled tank does not redraw continuously. Solar sweep is the default. Fixed
angle uses a steady light from the upper left, and Off keeps the flat tint. Future placed lamp devices live in
`desktank-sim` as deterministic world state and will feed both `FieldKind::Light`
(at 1/8 resolution, sharing the same 2D opacity-sweep math) and the renderer's
lightmap (at 1/4 resolution), so plant growth and rendered lamp cones match.

**Terrain bevels and sprites.** Existing neighbor-aware edge shading
(`stone_bevel`, sand, gravel and driftwood) shifts from hardcoded top-left
multipliers to weights driven by `view.light_dir`. Creature sprites have
hand-shaded pixel-art highlights baked into their frames (D19) and mirror
horizontally, so they *receive* the lightmap rather than being relit with
normal maps. Soft dynamic creature drop shadows (stamped into the lightmap or
drawn in an instanced pass respecting D21 depth bands) are deferred to a
follow-up increment.

**Overlay and OLED modes.** In transparent click-through overlay mode, shadows
in water respect `water_opacity()` so dark silhouettes are not painted over
desktop windows. In OLED mode, multiplicative lighting preserves `#000000`
water and air.

**Light flourishes (Phase 1c).** Four effects ride on the lightmap, none of
them in OLED or the overlay and none touching `desktank-sim`:

- *Grade.* The lightmap's direct and ambient colours follow the daylight tint's
  red-blue balance in four steps each way, so lit surfaces turn amber at the
  low sun while the sky-filled shade stays blue, and moonlight is a cool
  blue-white over a bluer shade. The tone is
  quantized to nine levels (−4 to +4), so it changes about twelve times over
  an evening's twilight (four rising to the warm peak, eight falling through
  neutral to night), about once every ten minutes, and the same in Fixed mode,
  whose sun bucket never moves. That is far coarser than the daylight tint,
  which already asks for a frame every minute of a ramp. A step re-sweeps the
  lightmap with a new colour table and uploads it once (58 KiB at 640×360),
  in the frame that tint change was drawing anyway, and a settled tank
  between steps does nothing.
  At midday the grade is neutral, so lighting Off and midday are unchanged.
- *Caustics.* A fragment-only blend pass after the ground (`fs_caustics`, on
  the shared bind layout, built on first use) draws thin, broken filaments of
  warm light, with faint dim patches between them, over the top four cells of
  exposed substrate, hardscape and wood. They are strongest on flat upward
  faces (a bed's top, a flat stone) and fade on the shoulders of round ones,
  judged from the neighbours either side of the topmost cell, and they soften
  with depth. Direct visibility from the lightmap's alpha keeps shadowed tops
  plain, and the sun's height and the daylight scale them. The pattern
  animates by world time in half-second steps but **never requests a frame**:
  it shifts whenever another redraw (creatures, a beam, a glint) happens and
  is otherwise frozen at the last drawn phase, so a settled tank still draws
  zero frames. Animating them alone would need continuous redraws, which the
  resource budget forbids.
- *Glints.* One-texel twinkles (a run of up to three, or a small cross) on the
  surface row, in the beam pass's instance buffer (no new binding or pipeline).
  They share the burst scheduler of the shafts, at 6–12 s every 40–120 s, and
  draw one frame per 150 ms step only if no other frame drew within it. They
  need no wake of their own, since the simulation's 20 Hz tick calls in often
  enough.
- *Fish glimmer.* Species with a `[sheen]` tint and strength briefly
  reflect direct daylight on a facing reversal or a tilt of at least 30°.
  The renderer tracks poses by creature ID and samples direct-light
  visibility at the body centre. Two crisp texel columns sweep from nose
  to tail, pulling the painted highlights toward the species tint for
  0.4 seconds of world time. Flashes start at least two seconds apart in
  the tank and three seconds apart for the same fish. The effect fades
  with the sun and in shadow. It is absent at night, with directional
  lighting Off, in OLED mode and in the overlay, and never requests a frame.
