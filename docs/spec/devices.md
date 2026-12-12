# Devices and prefabs

### 2.8 Devices and prefabs (D27)

Decision: [0027](../decisions/0027-prefab-devices.md). Work packages:
the `MD — Devices` milestone (DV1–DV7).

Equipment in the tank is a **prefab device**: a hand-drawn object with
its own state, placed and removed whole, rather than a blob of device
cells. Filters come first (four kinds); the bubbler follows (DV7).

- **Model.** The world keeps a **device table** (id → kind, anchor,
  facing, parameters, state), built like the rigid-body and plant tables.
  The device's **footprint** is every cell its art covers; those cells
  are solid cells of the `device` material holding the device's id in
  their `state`, so powders, bodies and creatures collide with it.
  Scooping (or overwriting) **any** footprint cell removes the **whole**
  device: its other cells become water under the water line and air
  above it. Kinds are data (`assets/devices/<kind>.toml`): name, label,
  mount, the nozzle (and later intake) cells, and the art. At most
  `MAX_DEVICES` (16) devices per tank. The state hash includes the
  table.
- **Sizes.** Internal, sponge and HOB filters come in Small, Medium and
  Large. Choose a size when placing the filter or resize it at its mount
  later if the new footprint fits. A resize preserves facing, depth bands,
  media load, maturity and the intake guard. Medium uses the original art
  and flow. The other sizes repeat or remove whole rows or columns of cells
  in both sprite resolutions. The ratio of the selected size's rated L/h to
  Medium scales jet strength, intake draw and the mechanical and biological
  capacity of the media. Intake reach in the current field scales with the
  square root of that ratio. Small and Medium capture particles within one
  cell of an intake, and Large captures within two. The bubbler, under-gravel
  filter and panel have a fixed Medium size. Connected panels extend the
  under-gravel filter's working area. Saves before version 28 load every
  device as Medium. The heater has four sizes, Small to Extra large as 50,
  100, 200 and 300 W (below), chosen and resized the same way; a size a kind
  doesn't offer counts as the nearest smaller one it does.
- **Art.** Each kind is a sprite in the house style (D19, [creatures](creatures.md) §2.4): its
  silhouette traced from a reference photo of the real device, then
  shaded (an outline in a dark shade of the local colour, never black,
  dithered light and shade bands, texel-level detail), with coarse frames
  at two texels per cell and fine frames at four. It is drawn facing
  right (mounted on the left glass) and mirrored on the right. The
  renderer draws footprint cells as air above the water line and water
  at or below it, and the sprite on top, in the creature sprite pass:
  depth-sorted with creatures at `DEVICE_DEPTH` (just behind the front
  band), or split into `DEVICE_DEPTH` (body) and the back depth band
  (`DEPTH_BANDS - 1`) for a HOB's intake tube (DV5), with plant occlusion
  as for creature sprites. Devices pack into the creature atlas, which
  stays within WebGL2's 2048-texel limit.
- **Mounts.** Where a kind may go:
  - *side glass:* against the nearer side glass at any height wholly
    under the water line (internal filter);
  - *rim:* hanging on the top edge, partly above the water line (HOB);
  - *bed:* dropped onto what is below, like the bubbler (sponge filter,
    prefab bubbler);
  - *floor:* a plate under the substrate with an uplift tube in a back corner
    (under-gravel filter).

  Devices are placed whole. Side-glass and bed mounts try nearby heights
  if the footprint is blocked. Floor mounts can shift powder substrate
  into free space above or beside the footprint. Placement is refused if
  the tank is too shallow, the nozzle is buried, hardscape blocks the
  footprint, or displaced substrate has nowhere to go.
- **The four filters** (reference photos supplied by the owner; not
  committed, as one is a copyrighted product advert):

  | Filter | Mount | Flow | Distinctive behaviour |
  |---|---|---|---|
  | Internal | Suction-cupped to the side glass at any height | Intake slots at the bottom, nozzle jet at the top | Closest to the old outlet |
  | HOB (hang-on-back) | Hangs on the rim, partly above the water line | Intake tube down into the tank, waterfall outlet at the surface | Ripples the surface |
  | Sponge | Sits on the bed and drops like the bubbler | Air-driven uplift: bubbles rise from its tube, gentle flow | Fry-safe; shrimp graze the sponge |
  | Under-gravel | Plates under the substrate, with an uplift tube in a back corner | Pulls water down through the gravel and up the tube | Fry-safe; rooted plants decline over the plate |

  The references, by appearance:
  - *Internal:* a tall black vertical box, about three to four times as
    tall as wide, with two suction-cup knobs on its back, a short
    horizontal nozzle near the top jetting sideways, diagonal blue-tinted
    slot vents on the lower body and a small +/− flow slider.
  - *HOB:* a black boxy body hanging outside the glass on the rim of a
    rimless tank, a ribbed spillway lip pouring into the tank, and a
    black intake tube dropping into the water to a slotted, ribbed
    strainer.
  - *Sponge:* a black ribbed cylindrical sponge on a round weighted base,
    with a clear uplift tube on top and bubbles rising out of it.
  - *Under-gravel:* interlocking dark-charcoal slotted plates under the
    gravel. A frosted-white collar in a back corner holds a clear uplift
    tube with a blue air stone inside. Bubbles rise through the tube,
    which bends into a clear horizontal deflector spout.
- **The prefab bubbler** (DV7): a low charcoal air-stone puck
  sitting on the bed (`Mount::Bed`, dropped onto substrate, hardscape or the
  floor, placed and removed whole), with a porous grey stone seen side-on above the narrow
  housing lip and a short ribbed airline fitting. It emits a dense curtain
  of rising air bubbles across its diffuser top while conserving the tank
  water level, drives no water-current jet of its own, and has no filtration
  intakes (intrinsically fry-safe; zero intake or bio-maturity work per tick).
- **The heater** (#662): a submersible glass aquarium heater, drawn from
  the owner's photo of four of them: a clear glass tube with a white coil,
  a black ribbed top cap with a red thermostat knob and a black rounded
  base. It stands upright on the side glass like the internal filter
  (`Mount::SideGlass`, wholly under the water line) and makes no current
  and filters nothing. It is placed in **50, 100, 200 and 300 W** sizes
  (default 100 W). The tube grows with the power, by whole turns of the
  coil only: three cells repeat (or are cut from the middle of) the coil
  band at a time, so the tubes are 41, 50, 59 and 71 cells long (about
  20.5, 25, 29.5 and 35.5 cm at two cells per cm, the closest whole-turn
  lengths to the real 20, 25, 30 and 35 cm). Each heater has its own
  **thermostat target** (18 to 32 °C, 25 °C by default), set with
  `World::set_heater_target` and saved with the device.

  In **Full** ecosystem mode the heater warms the water: on each field
  step, if the temperature at its sensing cell (the field cell at the
  middle of its tube) is more than 0.1 °C below its target, it switches on
  and stays on until the heat it adds brings that cell up to the target (a
  thermostat's hysteresis, so near the target it cycles, on for a few steps
  and then off for several, instead of toggling every step); while on it adds `heater_rate_per_watt` × watts × the step's time (in `[ecosystem.temperature]`,
  `assets/fields.toml`) degrees, shared among its footprint cells, to the
  field cells it covers, never taking one above the target. It never cools;
  with no heater a tank rests at the room's 20 °C. In **Simple** mode it is
  placeable but does nothing. The shipped rate makes a 100 W heater in the
  default 160 × 90 tank warm the whole tank's mean by 1 °C in about two
  minutes and 2 °C in five, a 50 W heater take about 1.7 times as long for
  2 °C, and a 300 W heater about a third less (the water beside the heater
  reaches the target within seconds; the rest follows by diffusion, so the
  last degrees take much longer, and the room draws the far end a little
  under the target). A heater too small for the room gap, such as a 50 W one
  in a wide tank with a high target, can't even bring its own tube to the
  target and the tank settles below it. `Device::heating` is true for a
  field step on which the heater added heat (its lamp lights while it is
  actually warming, and goes on and off as the thermostat cycles at the
  target); it is runtime
  state derived from the temperature field, so it isn't saved or hashed, and
  is always false in Simple mode. Heating writes the field only where bits
  change, bumps no field version, wakes no chunk and runs on live ticks only
  (away-time catch-up never heats). The device's size and target are in the
  state hash, so a heater in a Simple tank changes the hash as any device
  does and nothing more. Saves from version 31 store each heater's target
  (earlier saves have no heaters, or ones at the default); version 30's
  tank-level setting is ignored on load.
- **Flow** (DV2). The current is a static 2D vector field (`[vx, vy]` in
  cells per second) at 1/8 resolution ([world](world.md) §2.1 *Devices*),
  rebuilt when a filter changes size or crosses a clog threshold, a device
  is added or removed, or an 8×8 block
  flips between open water and blocked (mostly solid hardscape/substrate/device
  or pure air): each device's nozzle drives a directed jet (`nozzle_dir`)
  and each intake (`intakes`) draws water radially inwards, projected
  onto an incompressible MAC flow (`∇ · u = target_div`, zero normal
  flow at tank walls and blocked cells) so jets deflect off walls and
  rocks and circulate back towards intakes. Dissolved fields (nutrients,
  CO₂) advect in 2D; floaters, non-water dense liquids, light loose
  powders (density < 1.5), rising bubbles, marimo and creatures follow
  the current's direction. Where the 2D current at the water surface
  exceeds `surface_ripple_speed` (`assets/fields.toml`, #165), the world
  records per-column surface agitation (rebuilt only with the current,
  at zero per-tick chunk-wake or idle-frame cost) and the renderer
  ripples the water line in the flow direction, blending seamlessly with
  HOB spillway ripples (DV5). The Flow overlay renders speed tint and
  per-block directional arrows.
- **Filtration** (DV3). Intakes capture suspended particles (food,
  waste and detritus) into the device's **media load**.
  Load clogs the filter and flow drops as it clogs, but **never below
  about 30%** at full clog: the screensaver and lock screen can't rinse,
  so an unrinsed filter must not kill the tank. A **Rinse** action
  clears the load. The media **matures** as bacteria colonise it; in
  simple mode (D3) a mature filter breaks waste down faster and raises
  the water-quality score. Rinsing hard or replacing the media sets
  maturity back. The real ammonia/nitrite/nitrate chemistry stays in E1 (#136),
  which takes over maturity as its bacteria colony.
- **Fry and shrimp.** Intakes suck in fry and small shrimp unless the
  filter's **intake guard** is on. The sponge (DV4) and under-gravel
  (DV6) filters are always fry-safe. Hungry shrimp graze biofilm from the
  sponge's foam body (gently trimming mechanical media load without erasing
  device cells).
- **Depth and collision** (D21). A HOB's intake tube is in the back
  depth band, so fish pass in front of it. Internal, sponge and
  under-gravel bodies and tubes are solid in every band.
- **Interaction** ([interaction](interaction-and-saves.md) §2.5). The palette's Build › Devices sub-tab holds the
  prefab bubbler and the filters as each lands (DV7: prefab bubbler; DV1:
  internal filter; DV4: sponge filter; DV5: HOB filter; DV6: under-gravel
  filter and modular panels). Side-glass facing is chosen automatically from
  the nearer wall (with a **flip** key `X` or button to mirror onto the
  other glass); bed-mounted devices drop straight down onto substrate,
  hardscape or the floor (symmetric, ignoring flip); rim-mounted devices
  (HOB, DV5) hang on the top rim partly above the water line, mirror
  left/right with flip, and ripple the water surface beneath their
  spillway in the renderer (at zero idle cost). The under-gravel filter
  mounts flush with the floor under existing substrate. Its telescoping
  uplift tube reaches just beneath the water surface when placed. Flip
  mirrors the tube and spout left/right. Modular under-gravel panels
  (`UnderGravelPanel`) snap flush beside the filter or another panel to
  expand its floor footprint. A panel draws water through the gravel only
  while connected edge-to-edge to the main filter, directly or through
  other panels. Rooted plants decline over the active plates.
  Removing the filter preserves the substrate. The placement preview
  is a see-through **ghost** of the footprint at the pointer (tinted red
  where it doesn't fit). The inspect card (the one creatures use) shows a
  filter's status: mount position, flow, media load, maturity, Rinse
  (gentle, hard, replace), and the intake-guard toggle (hidden for
  intrinsically fry-safe filters, which show `fry-safe`); for a
  pure air diffuser (the prefab bubbler, DV7) it shows its mount position
  and `air diffuser`. A panel shows its floor mount and `connected` or
  `disconnected`. The diffuser and panels have no filtration actions.
  For an internal, sponge or HOB filter, the card also shows its size and
  rated flow in L/h. On desktop, `[` and `]` choose the next filter's
  size, and `,` and `.` resize the inspected filter at its mount. On the
  web, the palette and the owner's inspect controls offer Small, Medium
  and Large buttons. The placement ghost shows the selected size. A
  resize that would not fit leaves the filter unchanged and reports why.
  **A heater's card** shows its power (`Size: 100 W`), its thermostat
  `Target:` in °C, its `Status:` (`heating` while its LED is lit, `above
  target` when the water is warmer than a lowered target, `at target`
  otherwise, or `off (Simple mode)`) and, in a Full tank, the
  `Water:` temperature at its sensing cell. Its sizes are named by their
  watts everywhere (50, 100, 200 and 300 W: the toasts on desktop, the
  buttons on the web, the spoken line), never Small to Extra large, and a
  refused resize says so in watts (`300 W heater doesn't fit here`). `[` /
  `]` and `,` / `.` choose and change its size as a filter's, and on
  desktop `-` and `+` (or `=`) step an inspected heater's target down and
  up by half a degree (`HEATER_TARGET_STEP`, snapped to half degrees and
  held within 18 to 32 °C; the Magnify tool keeps those keys for zoom); the
  title bar says `- / + target · , / . resize` and the new target. The
  web's inspect controls give a heater four size buttons in watts and
  Cooler and Warmer buttons for the target, and say it all in the spoken
  inspect line; the Android host has no device size, target or rinse
  controls at all (its inspect card is read-only). A heater's **LED** is the
  second frame of its art (a bright amber dot with a small glow just under
  the cap, in both resolutions and every size, above the stretched coil, so
  it never moves; mirrored with the heater on the right glass), drawn
  while `Device::heating` is true and the dull dark amber first frame
  otherwise. Placement ghosts always draw the first. A lamp change counts
  in `World::lamps_version` (runtime state, not saved or hashed) so the
  renderer redraws once for it and a steady lamp costs no frames.
  Drag-to-move (keeping state) and flow/air dials come
  later. Non-interactive hosts (screensaver, lock screen) just run the
  devices.
- **Migration** (save format v12–v13). Version 12 saves the device table;
  version 13 adds each device's filtration state (media load, biological
  maturity and intake guard; version 12 migrates with clean fresh media
  and guard off).
  Loading a version 11 or older save turns each connected group of
  legacy `filter_outlet` cells into an internal filter at the group's
  centre on the nearer glass; a group with no room for one (boxed in by
  rock, say) is left as legacy outlet cells, which still drive the jet.
  Loading any save with legacy `bubbler` cells (v12 and earlier, as well as
  pre-DV7 v13 saves) turns each connected group into a bed-mounted prefab
  bubbler at the group's centre, leaving any boxed-in group that cannot fit
  as legacy `bubbler` cells (which still emit bubbles) without mutating or
  waking chunks. Nothing places legacy `filter_outlet` or `bubbler` cells
  any more; scripts naming `filter_outlet` place an internal filter and
  scripts naming `bubbler` place a prefab bubbler.
- **Resources** ([architecture](architecture.md) §6). An idle device adds no per-tick work of its own:
  the current is rebuilt only when a device changes or a dirty block's
  open/blocked state flips, intake work (DV3) touches only intake cells,
  and a device's state changes only when it works. The current pass
  (`run_current`) tracks carryable cells per 8×8 field block (recounted
  only where cells changed) and skips blocks with nothing to carry, so a
  settled tank performs zero rebuilds and zero block scans per tick.
  Sprites stay within the WebGL2 limits (one atlas, the creature instance
  buffer).
