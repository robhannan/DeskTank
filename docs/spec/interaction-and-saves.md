# Interaction, Time & Persistence

### 2.5 Interaction (D6)

- **Interact mode** has two triggers:
  - **Hold** a modifier chord: by default ⌃⌥ on macOS and Ctrl+Alt on
    Windows and Linux, configurable. A chord avoids stealing ⌥-clicks
    from other apps and Windows' Alt-key menu activation. 🔍 We need to
    check it doesn't clash with AltGr layouts; if it does, the Windows
    default changes. Releasing the chord ends interact mode.
  - **Toggle** with the tray item or `desktank interact toggle`. While
    toggled on, the interact window takes keyboard focus, so **Esc**
    ends it, as does toggling again. Focus returns to the previous app
    on exit.
- While interact mode is on:
  - an input-catching window covers the display. In overlay mode it is
    the overlay. In wallpaper-only mode the tank is temporarily drawn in
    that window, with opaque water, so you can see what you are pouring
    through your other windows;
  - a small pixel-art palette appears in a screen corner. It is a
    two-level tree: a row of top tabs, a row of the open tab's
    sub-tabs (none where a tab has only one sub-category) and the open
    sub-category's items:
    - **Tools**: scoop, net, inspect, glue, magnify;
    - **Build**: Substrate (sand, gravel, aquasoil, clown vomit gravel),
      Hardscape (rock, driftwood), Devices (bubbler, internal filter: a see-through
      placement ghost at the pointer and a flip key (X) or button for the
      other glass; see [devices](devices.md)), Ornaments (volcano bubbler, stone
      castle and pastel castle, each placed whole with a preview under the
      pointer and removed whole by the scoop);
    - **Water**: water, air bubbles, CO₂ bubbles;
    - **Food**: Fish food (flakes, pellets, frozen bloodworms, algae
      wafers, frozen brine shrimp), Live (live bloodworms, live brine shrimp);
    - **Care**: root tabs, liquid fertiliser, waste, detritus;
    - **Plants**: Stem, Rosette, Carpet, Floating, Moss & epiphytes
      (one item per plant species; `P` or the "as" chips pick how it
      starts: its propagules, or a whole **juvenile** or **mature** plant
      with a see-through placement ghost at the pointer and the same flip
      key (X) or button as a device, mirroring it left to right; see
      [plants](plants.md) §2.7);
    - **Fish**, by stocking role: Schooling (neon tetra, harlequin
      rasbora, guppy), Centrepiece (angelfish, betta, flowerhorn, honey
      gourami, pea puffer), Coldwater (common and fancy goldfish),
      Clean-up crew (corydoras, kuhli loach, bristlenose pleco,
      otocinclus);
    - **Invertebrates**: Shrimp & crabs, Snails;
    - **Amphibians**: the frogs and the axolotl (one sub-category, so no
      sub-tab row).

    The stocking tabs have one item per stocked species; cheat-only
    species aren't offered.

    The open tab opens into a lighter panel holding its sub-tabs and
    items, and sub-tabs are framed in their own colour, so the two
    levels never read as one row of the same kind. Every tab, sub-tab
    and chip is square-cornered pixel art; on the web the sub-tabs and
    propagule and colour morph chips are smaller, lighter bevelled
    buttons, with the active choice drawn pressed in.
    On the canvas palette (desktop window and Android) each slot is 18
    palette pixels with a 16×16 face (`icons.rs`), so that no two items
    in a sub-category look alike. Tools, the cog and the automatic-morph
    arrows are hand-drawn glyphs with outlines in a dark shade of their
    colour. Materials are swatches with their tank texture (grains,
    pebbles, strata, wood grain, bubbles or scattered food). Plants are
    a crop of their species card sprite. Creatures, ornaments and
    morphs are their own sprite, drawn whole or scaled down with a
    dark-shade outline (a long, thin one is cropped to its body).
    Devices are their hand-drawn icon, doubled. The web's item and
    colour morph buttons show the same faces at 2×, beside their names.
    On a short surface the canvas palette drops to a smaller scale
    rather than lose its lower rows or the species card below it.
    Chaos materials (not built yet, §2.2) will name categories too and
    be offered only while their setting is on.
    `G` / `Shift+G` step the top tabs, `H` / `Shift+H` the sub-tabs, `1`–`0`
    pick within the open sub-category, `P` picks how the selected plant
    starts, and `C` picks the selected creature’s colour morph. On desktop,
    `[` and `]` pick the placement size for a selected internal, sponge or
    HOB filter or the heater, and `,` and `.` resize one while inspecting
    it; `-` and `+` (or `=`) step an inspected heater's target by half a
    degree (with the Magnify tool they still zoom). Scrolling
    over the palette steps through the sub-categories on into the next
    tab. The `palette = "top/sub"` field in each material, plant or
    species TOML sets where it appears. A tab with one sub-category can
    use `"top"`. The field is checked at
    load against the tree in `desktank_sim::palette` (an unknown path, or
    one for another kind of asset, is a load error naming the valid
    ones); assets without one aren't offered.
    `desktank_sim::tools::Tools::palette_tree` gives every host the same
    tree.

    On Android touch and web touch or pen, pressing with a device,
    ornament or plant placement tool shows its ghost immediately.
    Dragging moves the ghost, and lifting places it where it fits.
    The ghost turns red at an invalid spot. Leaving the tank, entering
    an Android system gesture margin, adding a second finger or cancelling
    the gesture discards the preview. A second finger only cancels the
    placement: it does not start a two-finger scoop, so a stray finger
    never scoops by accident (lift and press again with two fingers to
    scoop). Holding the ghost in place does not
    open the inspect card. With other tools, a long touch still inspects,
    including with Inspect and Android's No tool. Plant seeds use the
    pour gesture. A mouse previews on hover and places on click.

    Selecting a creature with multiple colour morphs shows a picker
    below the palette items. Each species keeps its pick across selection
    changes and tank resets. Species that cycle through colours when
    stocked offer a **Cycle** choice to restore that behaviour.
    A named pick sets the colour for every new placement of that species
    and updates its sprite in the species card.

    Selecting a creature or plant shows its **species card** on the side
    of the tank nearest the palette: directly below it where the palette
    is drawn in the canvas, and in the bottom-left on the web, whose
    palette is DOM below the canvas (the host tells the renderer which
    edge its palette is on, top by default). The card shows its name, Latin
    name, sprite (male and female side by side where they are drawn
    differently; for a plant, a small sprite of a mature example of it,
    drawn on the CPU from its growth form, shapes and colours in
    `desktank_render::plant_sprite`), adult size (both sexes'
    where they differ), diet, behaviour, needs (or a plant's form, needs
    and a **Roots in** row when it roots in substrate) and description,
    all from the species data. It is drawn in the canvas on every host
    from a second region of the HUD texture, in a small CPU-built pixel
    font (`desktank_render::font`, shared with the in-tank inspect card),
    so it needs no new pipeline and is WebGL2-safe. It is built only when
    the species or morph selection changes and costs nothing while
    nothing is selected.
    Every card is shown at one scale on a given canvas
    (`desktank_render::card_scale`), chosen from the largest card rather
    than the one being shown, so choosing another species never resizes
    it: the largest scale (up to the palette's, or the cell scale, but at
    least 2, or the host's minimum) at which the largest card fits the
    canvas and, above pixel scale 1, covers at most half its width, so a
    phone keeps most of the tank clear while the text stays readable.
    Scales count canvas pixels, so on a high-density display 2 is too
    small to read: the web host sets the minimum to its device-pixel
    ratio rounded up (a phone at 3 gets scale 3 where it fits); desktop
    hosts set none. Clicks on it never reach the
    tank; a click closes it until another species is selected.
- **Tools:**
  - **pour** the selected material: left-drag, with the scroll wheel
    setting brush size (on Android a two-finger pinch and the palette's size
    row do, platforms §3.6);
  - **scoop**: erase cells with right-drag;
  - **glue** (D17): click or drag over rigid bodies to glue them in place
    (static) or free them. The first body a stroke touches is toggled and
    sets the way for the rest of the stroke. Glued cells are drawn with a
    subtle amber cast;
  - **net**: pick up and move a creature;
  - **inspect**: show a creature's card and name it in the card.

    Inspecting pins the **inspect card** beside what it finds (a
    creature, plant, device or cell), drawn in the canvas: to its right
    (or left, nearer the right glass), centred on it, following it as it
    swims and clamped inside the tank. Page 1 is the live state: a
    creature's species and number, its name (the **Name** row, below),
    what it is doing (the **Activity** row, below), stage and sex, age,
    health, energy, colour morph, days left carrying and any unmet need; a plant's age, health, size
    by part and what holds it back; a device's mount and, for a filter,
    flow, media load, maturity and intake guard (an air diffuser or a
    floor panel's connection otherwise); a cell's material and what kind
    of material it is. Creatures and plants have a second page, their
    species card, and then both pages are numbered in the top-right
    corner and a click on the card turns the page. Devices and materials
    have no encyclopedia entry yet, so theirs is one page. The next
    inspection moves the card, picking another tool removes it (so it
    can't catch that tool's clicks), and it goes by itself when its
    creature, plant or device does.

    **Activity** is the first row under the name: what the creature is
    doing right now in plain words (`World::creature_activity`), such as
    "Looking for food", "Exploring", "Going up for air", "Breathing at the
    surface", "Hiding", "Sleeping", "Schooling", "Guarding its patch",
    "Courting", "Heading home", "Fleeing", "Hunting" or "Suffocating".
    The sim reads it from state it already keeps and three transient notes
    (the tick of a creature's last bite, whether it is in the bed, and
    which branch of steering set its target this tick), which are neither
    saved, hashed nor compared, which nothing in the simulation reads, and
    it scans no grid or shoal. A creature held in the net, out of air,
    buried in the bed, asleep or afraid is named for that first; then one
    whose steering took it to the surface for a breath (not one the cursor
    held off, whatever its breath timer says) and over a chase, which an
    urgent rise leaves running, one in a chase (hunting prey or live food,
    else driving off a rival), one that bit food or grazed in the last two
    seconds ("Eating", "Grazing"), one skimming with its body at the
    surface after a breath (a bite outranks the optional skim); then what
    its needs chose, then (a species without needs, or a creature whose
    needs chose nothing) how it moves:
    swimming, walking, crawling or resting. A change shows once it
    has lasted a second, so a creature that flickers between two (swimming
    and resting between decisions) doesn't rebuild the card each tick.

    **Naming happens in the card** on every host; there is no separate
    name panel or title-bar name field. A creature's page 1 has a Name row
    (in the card's pixel font and scale): its name or, where the host
    allows naming (every desktop window; the web's owner tab, not a
    viewer), the prompt "N or tap to name". A click or tap on the row,
    or N, starts editing, with the card on page 1: the row shows the
    text typed with a steady caret (no blink, so it never asks for
    timed redraws) and the hint "Enter saves, Esc cancels". Enter names
    the creature (a blank name removes it), Escape cancels, and a click
    elsewhere ends it too (on the web, where the text box losing focus
    ends it, what was typed is kept, so a phone keyboard's Done names
    the creature); names are cut to 24 characters
    (`MAX_NAME_CHARS`), which always fits the row on one line. A click on
    the row doesn't turn the page; a click anywhere else on the card
    does, and no click on the card reaches the tank. The tank only draws
    the edit (`Tank::set_inspect_name_edit`; `Tank::inspect_name_rect`
    is the row's hit rectangle, `Tank::set_inspect_naming` the host's
    permission), and the image is rebuilt when the edit text changes.
    The window reads the keys itself. The web has no name panel either:
    text entry needs a real input so phone keyboards open, so an
    invisible, focusable `<input>` (owner-only) is laid over the row,
    following the card, and its value is mirrored into the tank on each
    `input` event; a tap on the row focuses it (the input is at least 32
    CSS pixels tall, centred on the row and clamped to the canvas, so a
    phone's few-pixel row is still a tap target, and a tap on it never
    turns the page), and its keys never reach the page's shortcuts.
    Screen readers still hear the inspection and the new name.

    The card is drawn from a third HUD-texture region at the species
    card's scale (`card_scale`: both pages and the species card match on
    a given canvas, including the host's minimum on a high-density
    screen), dropped only if the card itself doesn't fit, and the live
    page is rebuilt only when its text changes, never per frame; nothing is built or drawn while nothing is inspected. It
    needs only the tank (`Tank::set_inspected`), so the screensaver and
    wallpaper can draw it too. The screensaver's camera tour (D29) can
    show it for the creature in focus, stepping through the pages on a
    timer, and then the card shows a name only if the creature has one,
    never the prompt or name entry. Nothing
    else repeats what it shows: the window's title bar keeps only the
    keys that act on it (R, Shift+R, M and I for a filter), and the web's readout line is left for messages (refusals,
    cheat results), with the inspection read out to screen readers only.

    A creature of a species with needs, and every plant, also shows a
    **Needs** section of labelled horizontal meters with trend chevrons
    (empty is unmet, full satisfied; green, yellow, amber and red bands
    with a bright cap so the length reads in greyscale). A plant's are its
    **Light**, **CO₂** and **Nutrients**: how well each suits its species
    (`World::plant_needs`, 100 at the species' optimum, 0 outside its
    range), read from the fields over the plant's own cells; every species
    depends on all three, so all three show. It sits beside the **Growth**
    line, which names the factor that holds the plant back most at its
    last update. The readings are derived from the world, so they add
    nothing to saves; the trends come from a short history kept only while
    the plant is inspected, and a reading that merely shimmers by a point
    or two does not move a meter. Screen readers hear the same levels
    (`Light 87%, comfortable`).

  The tray menu also has quick actions: Feed (default food), Water
  change, and Pause.
- **Cheats** (D20): the Konami code (↑ ↑ ↓ ↓ ← → ← → B A) opens a small
  text field over the tank. Enter runs the typed line as a cheat and
  closes the field; an unknown or malformed cheat shows a short message
  and leaves the field open; Esc closes it. Cheats are harmless shortcuts
  to what the tools already do: `help`, `feed`, `spawn SPECIES [N]` (N up
  to 10, within the population cap) and `clean` (a water change), plus
  two easter-egg phrases (the whole line, any case): `why not?` adds a
  medical crab and `home owner!` a home owning crab, each within the
  cap. These two crabs are cheat-only: not in the palette, `spawn` or
  stocking, and they never breed. Peaceful bottom walkers, they eat
  everything edible that isn't alive (every food, algae, detritus, dead
  plant matter and corpses, but not live plants, propagules or waste),
  leave a dropping of waste every 4 s (species key `waste_every`; no
  stocked species has one), and the home owner picks a home on the
  substrate soon after it arrives, plants three dwarf hairgrass
  plantlets there once (species key `home_carpet`) and keeps within 12
  cells of it, weighing Hunger against Home (see *Creatures*). The home
  is saved (format version 5). A third phrase,
  `radiation leak`, adds a blinker: a cheat-only 15 cm three-eyed mutant
  fish (30×22 cells) that lives like a goldfish (mid water, peaceful,
  eats every food, algae, detritus, dead plant matter and corpses,
  swallows creatures up to 1.5 cm when hungry, a dropping every 3 s, the
  heaviest bioload) and glows a faint pulsing green at night (species
  key `[glow]`, drawn emissive after the daylight tint). A tank too
  shallow or narrow for its body turns the cheat down. The
  detector and the registry are platform-free
  (`desktank_sim::cheats`); hosts feed key presses (no auto-repeats) and
  draw the field. Where it works:
  - **window** and **web**: the host has keyboard focus, so the code is
    typed as is. The window shows the field in its title bar (as it does
    naming); the web uses a text input and shows the result in the
    readout line. A web viewer tab can't
    cheat.
  - **overlay and wallpaper** (O5): only while interact mode is on, and
    in chord mode only while the chord is held (`Konami::with_chord`);
    letting go starts over. The overlay sees the arrow and letter keys
    only once interact mode gives it key focus, since chord detection
    reads modifier flags only (§3.3); checking that ⌃⌥ + arrows aren't
    taken by the OS (macOS Spaces uses ⌃ + arrows) is part of O5.
  - **screensaver**: no, any key ends it.
  - **lock screen**: never; it must not take typed input beyond the OS's
    own password field.
- On Wayland, global key state isn't readable. There, the CLI
  `desktank interact toggle` talks to the running app over IPC, so you
  can bind it to a key in the compositor (§4.3).
- **Ruler overlay.** A centimetre scale drawn along the bottom and left
  edges of the tank, 0 cm at the bottom-left corner, one centimetre per
  `CELLS_PER_CM` cells (the scale the creatures' sizes use), so a fish
  can be read against it. Off by default. `U` toggles it in `window` and
  on the web (`--ruler` starts `window` and `capture` with it on; the
  web also has a "Ruler overlay (cm)" checkbox in Settings, saved with
  the other settings and restored by Defaults). Android has a
  **Ruler overlay (cm)** toggle under **Settings → Debug**. The host passes
  it to the renderer (`Tank::set_ruler`). While off it costs nothing, and
  changing it only asks for one frame: no pipeline is rebuilt and an
  idle tank still draws no extra frames.
- **Field overlay.** Tints the tank by the selected field. `F` cycles it
  in `window`, and the web and Android offer a **Field overlay** choice in
  Settings (under **Debug** on Android): Off, Nutrients, CO₂, Light, or
  Water flow. Both Android Debug settings default to off, apply to the
  app's tank immediately, and are saved across restarts. The screensaver
  always draws with both overlays off.
- **Advanced building** (#188, D21). Things are built in one of the eight
  depth bands, and the bands in front of it are ghosted or hidden, so the
  player can scape behind existing structures. Off by default, and only
  in the interactive hosts (`window` and the web): the wallpaper,
  screensaver, lock screen and overlay never ghost. While it is on, the
  host sets the tools' active band (`Tools::set_active_band`: rigid
  bodies, plants, devices and ornaments placed go into it, and a
  placement ghost shows in it) and the renderer's view
  (`Tank::set_building(Some(Building { band, front }))`). The layer is
  always shown, 1-based with 1 the front glass: "Layer 4 of 8 ·
  ghosted" in a bar under the web canvas, and in the title bar of
  `window`. It starts at layer 4, the middle. **Page Up** builds one
  layer nearer the front glass and **Page Down** one further back;
  **V** switches the layers in front between ghosted and hidden (the web
  bar has Nearer, Further and Front buttons for the same). The web
  setting "Advanced building" is saved with the layer and the ghost or
  hide choice, and restored by Defaults to off. In `window`,
  `[building]` in `config.toml` sets what it starts with (`advanced`,
  `layer` 1–8 and `front` = `"ghost"` or `"hide"`, reloaded when the file
  changes); the keys change the layer and mode for the session only.
  Ghosted plant cells, rigid bodies, creatures and devices in front of
  the active band keep about a third of their opacity (outlines stay
  readable); hidden ones are not drawn. Neither occludes sprites behind it
  any more, so a fish behind a hidden rock shows. Placement previews
  stay fully visible. The renderer needs no second pass, texture or
  pipeline: the setting is one `vec4` in the view uniform, and each
  grid or sprite fragment compares its band with it (a sprite carries its
  band, a device its front band, as a vertex attribute), so with it off
  the cost is one uniform compare, the same single grid pass and one
  sprite draw as ever (D21), within WebGL2's limits. Changing it asks for
  one frame.
  With it on, the web New Tank dialog builds a layered scape
  (`NewTankConfig::layered`, #524, #537): the presets set
  `World::set_build_band` around each placement, so stems and
  tall plants stand in the back bands (5–7 of 0–7), hardscape (its focal
  piece a band nearer than its companions) and rosettes in the middle
  (2–5), carpets and foreground plants in front (0–2), epiphytes in their
  hardscape's band and devices against the back glass. The bands come
  from a stream of their own, and a tank built with it off is unchanged
  (the same cells, bit for bit).
  The substrate slopes across the bands too (D31, #531). A layered bed puts
  each grain in the band of its height above the floor (one band per
  `ceil(tallest column / bands)` rows, at least two, so the front glass
  always shows a couple of band-0 rows): band 0 at the glass, rising a band
  at a time to the band the bed tops out at where it is tallest, so every
  settled column's bands never decrease going up and no grain sits diagonally
  above a band it would fall through. A bed laid this way holds still when
  ticked. Rooted plants use soil at or in front of their own band for
  support. Shoots can grow in front of deeper grains at the same screen
  coordinates (#539). Per preset:
  - **Dutch**: a deep aquasoil bank (up to 22% of the tank and at most a
    third of the water) varies in height across the tank and rises through
    the depth bands to band 6 where space allows. A low Monte Carlo carpet
    in band 1, with patches of dwarf hairgrass in band 2, roots on the
    front shelves. Grouped cryptocoryne and trimmed stems in band 3 root
    on a higher shelf within the bank. Tall stem streets and an occasional
    vallisneria backdrop root on the bank's upper surface in bands 5–7.
    All three layers extend across the tank.
  - **Nature**: the soil tops out at band 5 under the background stems,
    stands at bands 2–3 about the driftwood and its stones (whose bases
    nearer soil wraps) and at bands 0–1 or 2 on the low side's beach or
    carpet, which keeps the sand beach in the front bands. Juvenile
    cryptocoryne form a second midground layer in front of the stems; where
    the bed is too high for the carpet's front bands the carpet grades into
    juvenile crypts instead.
  - **Iwagumi**: the soil tops out at band 2, so the whole carpet roots in
    the front bands (0–2) while nearer soil wraps the stones' buried bases.
  - **Artificial**: the gravel tops out at band 3, and the gravel poured up
    to an ornament's base goes in by row in the same bands.

For both flat and layered portrait tanks (height greater than width), bed
depth follows the shorter side. Nature builds either a forked spider-wood
tree or a tall trunk on a root mass. Moss and epiphytes cluster along the
limbs and around the foothill stones, with low rosettes and carpet across
the foreground. Iwagumi's mossy stone ridges lean towards one another
over a sand lane bordered by carpet and short plants. Dutch steps down
from mature stems and Vallisneria into shorter streets and carpet.
The plants' natural heights limit the backdrop on taller grids.
Artificial stacks glued cobbles into a tower on one side, with open water
opposite. Starter internal filters hang in the upper third of the water
and bubblers rest on the bed.

### 2.6 Time and persistence

- **World time advances only while a tank is being simulated**: while it
  is visible, or while the saver is running. Hidden or closed time
  doesn't advance world time.
- **Consequence:** a tank that stays covered by windows all workday
  stands still. That is the price of zero CPU while hidden, and the
  catch-up option exists for it.
- **Optional catch-up** (D5, off by default): on resume, the wall-clock
  time spent hidden or closed, up to 24 hours, is applied as one
  summarised step. Creatures
  age, eat from what's available and may breed or die. Plants grow, and
  detritus decays. This is a coarse, cheap model, not a per-cell replay.
  A gap under a minute or a clock that went backwards is skipped. Only
  the host that owns the saved tank catches up. The window measures closed
  time from the save's modification time and the web uses its IndexedDB
  save timestamp (`savedAt`).
- **Day and night** follow local time. The host injects the local minute
  on startup and resume, and once a minute while the tank runs. Hidden
  or paused tanks never tick the clock. The web and the Android Activity
  and Dream use the fixed schedule. The schedule says when the sun rises
  and sets, and so when the light ramps and the creatures sleep and wake.
  It is a host input, like the time of day: it isn't saved.
  - **Fixed** (`daylight.schedule = "fixed"`, the default): sunrise at 06:30 and sunset at 20:30 every day, with the
    lamp ramping through dawn 05:30 to 07:30 and dusk 19:30 to 21:30, and
    creatures resting from 21:00 to 06:00. No location is ever read.
  - **Location** (`daylight.schedule = "location"`): sunrise and sunset
    for today at the device's place, from the NOAA solar position
    approximation (good to a few minutes outside the polar circles), so
    days are long in summer and short in winter. The tint ramps an hour
    each way around the sun's rise and set (less in a short day or
    night), and creatures wake half an hour before sunrise and settle half
    an hour after sunset, each at its own stagger. Where the sun doesn't
    rise or set the tank is lit all day (midnight sun, and creatures
    don't sleep for the night) or all night (polar night, and creatures
    keep the fixed rest times).
  - **Where the device is:** the OS's location where there is a backend
    (macOS `CoreLocation`; the other platforms follow), asked only while
    location sync is on and only for the last known fix, never blocking
    the frame loop. Access is requested once, and updates run only until a
    recent fix arrives, then again every six hours. If there is no fix
    (services off, access denied, no backend yet), the config's
    `daylight.latitude` and `daylight.longitude` (degrees north and east,
    set together; `--latitude` and `--longitude`) are used, and failing
    those the fixed schedule. `window` has no tick and doesn't ask the OS:
    it needs the coordinates (`--daylight-schedule location --latitude 51.5
    --longitude 0 --time 16:30` lights the tank for that hour of today at
    that place). The date and the UTC offset (daylight saving
    included) come from the OS's local clock; the schedule is recomputed
    only when the day, the offset or the place changes.
  - **No cost when off:** with the fixed schedule no location service is
    touched, and changing back to it releases the OS location.
- **Time ratio** (`life.time_ratio` in `config.toml`, `--time-ratio` on
  `window`; 0.1 to 100, default 1 for real time) multiplies how fast life
  runs: ageing, growth, energy use, breeding and plant growth, in both
  normal ticks and catch-up. Movement and cells stay at normal speed. The
  ratio is saved with the tank (format version 19; older tanks load at 1).
  While it isn't 1, and unless location sync is on, the day/night clock
  runs at the same ratio instead of following the wall clock: the host's
  first local minute seeds it and later minutes are ignored (60 passes a
  day in 24 minutes). The location schedule keeps day and night on the
  wall clock at any ratio (the sun doesn't speed up), so the ratio then
  scales life only. `--time` and `capture` pin the time instead.
  The clock advances only in simulated ticks and catch-up, never while
  hidden, and requests a frame only when the tint changes.
- **OLED mode** (`display.oled` in `config.toml`, `--oled` on `window`
  and `capture`, a checkbox in the web's settings panel, an adb flag on
  Android (§3.6); off by default everywhere) renders every background
  pixel of the opaque tank as exactly sRGB 0,0,0: the water (no depth
  darkening, grain, surface highlight or day/night tint), the air above
  it and the letterbox, so an OLED panel switches those pixels off. The
  depth haze fades colours to black instead of blue. Creatures, plants,
  ground, devices, bubbles, algae and ripples draw as usual, and a
  creature or plant lit by the day/night tint still is. The click-through
  overlay (translucent water) ignores it. The host passes it to the
  renderer (`Tank::set_oled`) and changing it only redraws: no pipeline
  is rebuilt and the frame rate is unchanged. `config.toml` changes apply
  live in `window`.
- **UI size** (`display.ui_size` in `config.toml`, a select in the web's
  settings panel, a choice row in Android's Settings (§3.6); `normal` by
  default) steps the HUD: the palette, the species and inspect cards and
  the magnifier's bezel (and Android's menu button; the web's DOM palette
  by CSS zoom). It is separate from the tank's pixel scale. The steps are
  `small`, `normal`, `large` and `extra-large`, 3/4, 1, 3/2 and 2 times the
  usual whole-number scale, rounded to a whole number (`UiSize::apply`), so
  pixel art stays crisp. It is applied once where each piece picks its
  scale (`Tank::set_ui_size`) and the piece still shrinks until it fits
  the surface, so a larger size never runs off a small screen. Changing it
  redraws once and nothing redraws while idle. It changes only the HUD, so
  no new tank is needed.
- **Persistence.** Each tank (one per display, or one spanning tank) is
  saved to the platform data dir every 5 minutes and on exit.
  - **Envelope:** magic bytes, format version, payload length, CRC32,
    then the payload. Each format version has a migration to the next.
  - **Payload:**
    - the world clock and tick count;
    - the RNG seed (streams are derived, §2.1);
    - the material table version;
    - the grid, run-length encoded and then compressed;
    - the fields;
    - the plant table (§2.7: species by name, age, health, stored energy,
      lineage), which the grid alone can't rebuild;
    - the creatures (genetics, age and names included; T9 part 1 adds
      age, growth, energy and stress, the corpses, easy mode and the
      population cap in format version 2, migrating version 1 creatures
      to well-fed adults just mature; T9 part 2 adds sex, morph alleles,
      pregnancy and rest, the egg clutches and the species' morph names in
      version 3; 2.5D depth adds each creature's depth and each corpse's
      band in version 4, D21; a home owning crab's home in version 5,
      migrating version 4 creatures without one; each creature's name in
      version 6, T9 part 3, migrating version 5 creatures unnamed; each
      creature's quarry, pursuit counter and fright in version 9, hunting
      and territory, migrating version 8 creatures calm; whether each
      creature is asleep for the night and how long it stays up after
      being woken in version 15, migrating version 14 creatures awake;
      the pane each creature crawls in version 16, #371, migrating
      version 15 creatures off the panes). Version 27 (#644) uses a
      36,000-tick satiety scale. Loading versions 1–26 multiplies
      satiety by 15 and caps it at 36,000;
    - each floater's raft, its motion as a buoyant body (offset,
      velocity, rest ticks, awake; version 7, T6c part 2, D22; a version 6
      tank had no floaters and migrates with none);
    - each plant's colouration (version 8, T6d; a version 7 tank's
      plants migrate uncoloured);
    - the sub-cell outline of rigid cells (rock, driftwood) and of the
      rigid bodies' reference shapes: a 4×4 coverage mask per partial cell,
      stored sparsely (version 10; a version 9 tank's rigid cells migrate
      whole, drawn square as before);
    - per-cell driftwood waterlogging stored in the upper seven bits of
      `Cell::variant` (version 11; pre-v11 driftwood cells migrate to dry
      while preserving glue);
    - the device table (version 12, D27; loading version 11 or older
      turns legacy filter outlet cells into internal filters, see
      [devices](devices.md) *Migration*);
    - the size option for each device (version 28, #618). Earlier saves
      load all devices as Medium;
    - the surface and glass algae planes, each byte a variety and a
      density (version 17, D28, #369). Older saves replace algae material
      cells with water and start with bare surfaces;
    - each creature's swim pitch in whole degrees (version 25, #532).
      Versions 18–24 stored eighth turns (#98) and convert at 45 degrees
      per eighth turn. Saves before version 18 start with level swim poses;
    - the sparse depth bands of loose particles (version 26, D32).
      Older saves load their loose particles unbanded.
    - the time ratio (version 19, #74). Older saves load at real time;
    - the last social satisfaction reading and action commitment of each
      creature (version 20, #433). Older saves start undecided with no
      observed company. While away, there is no new social observation and
      commitments expire. Hunger follows the existing away-time feeding
      rules. Versions 20–23 use one byte for either social satisfaction or
      shelter exposure (#436). Version 24 gives those observations separate
      slots and migrates the old byte to the species' applicable need. It
      has slots for Territory, Air, Breeding, Home and Space, with four
      coarse cell bounds for Space. The top bit of the exposure byte (which only reaches 100) marks
      a walker or crawler whose last walk for cover found none it could
      reach. Territory keeps its pressure (#437). Air keeps a facultative
      gulper's staleness; an obligate air-breather's Air bar is read from
      the saved breath timer, so its Air slot stays zero. Home keeps the
      pressure built up away from a claimed home; the top bit of its byte
      (which only reaches 100) marks a crab that gave up a blocked walk
      home and is leaving it alone until its next try. Space keeps the
      recent roaming extent in the four bounds (min x, max x, min y, max y
      in coarse cells of four cells, counted from 1; all zero until a
      creature has made its first look) and two flags in its byte (slot 6,
      which holds only these four flags): bit 0 marks a roam underway and bit 1 a
      roam given up until its next try. A roam is saved as the wander action
      (code 3) with bit 0 set, so the three action bits need no fourth
      code; its target and patience are the creature's saved target and
      retarget countdown. Breeding keeps the creature's urge to breed in
      its slot (slot 4, 0 to 100, zero for a creature with none: the bar
      reads 100 minus it) and a courtship in two more bits of the Space
      byte: bit 2 marks a courtship underway and bit 3 one given up until
      its next window. A courtship is saved as the wander action (code 3)
      with bit 2 set, as a roam is with bit 0, so it needs no code of its
      own; its target is the creature's saved target, which it looks for
      again at every look, and it keeps no patience (a window of 90 s in
      every 150 s, from the tick and the creature's id, bounds it). A bit
      for an action not saved, or a courtship that is also a roam or also
      given up, is refused. A saved action or observation for a need the
      species lacks is refused, and so is Home pressure or a walk home for
      a creature that hasn't claimed a home, a roaming extent, a roam or a
      given-up roam for a species without Space, and an urge, a courtship
      or a given-up courtship for a species without Breeding. A box must
      have min ≤ max on each axis, start at 1 and lie inside the tank, or
      be all zeros; the roam and court bits never both set. Saves before
      v24 start every creature with no extent, comfortable until its first
      look, and with no urge. Breeding changed no format: the slot and the
      bits were reserved and zero;
    - the ecosystem state.
  - **Writes are atomic**: write to a temporary file, fsync, then rename.
    The last 3 saves are kept.

  Wallpaper, overlay and screensaver show the **same tank** (D10). While
  the app runs, wallpaper and overlay share one simulation.
- **Tank ownership.** (On the web, the same rule applies with tabs instead of processes; see §3.5.) Exactly one process owns a tank at a time: it
  simulates the tank and is the only one that writes its save. Ownership
  is an OS advisory lock on the save file, which is released
  automatically if the process crashes.
  - A **saver host** starting up asks the running app over IPC to hand
    over. The app saves, pauses that tank and releases the lock. The
    saver then takes the lock, simulates, and saves on exit. The app
    takes the lock back and reloads.
  - If the app isn't running, the saver takes the lock directly.
  - If the handover times out (1 s), the saver shows the latest save
    read-only and discards its changes.

  So time and events during the saver are kept, and there is never more
  than one writer.
- **Multi-monitor** (configurable): separate tanks per display (the
  default), or one spanning tank where creatures and materials cross
  between adjacent screen edges (stretch goal).
