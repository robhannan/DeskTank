# Creatures

### 2.4 Creatures

- **Species are data** (D8). A TOML entry plus a sprite sheet defines:
  - scientific name (`scientific_name`) and a short species card description
    (`description`);
  - size;
  - zone: surface, mid-water, bottom or surfaces;
  - temperament: schooling, shoaling, peaceful or territorial;
  - diet: which food it eats and surfaces or materials it grazes, such as algae film and
    detritus, and which plant species (by their palatability, §2.7). A
    species that grazes algae can set how well it takes each algae variety
    (`grazing`, a percentage of a full bite, [world](world.md) *Algae
    varieties*): otocinclus rasp diatoms off at once, shrimp take soft
    films but not hard spots or dust, and only a nerite takes some green spot
    algae;
  - lifespan and maturity age;
  - breeding: egg layer (and which egg material) or livebearer;
  - tolerances;
  - colour variants.

  v1 ships about 8 real freshwater species across fish, shrimp, snails
  and a frog. Examples of the kind we mean: a schooling tetra, a
  livebearer such as a guppy, a betta, a corydoras, cherry and amano-type
  shrimp, a nerite-type and a ramshorn-type snail, and a dwarf frog that
  surfaces to breathe. Fictional species are a stretch goal.
  *Stocked species (23):* neon tetra, betta, corydoras, nerite, cherry
  shrimp (*Neocaridina davidi*), amano shrimp (*Caridina multidentata*),
  Thai micro crab (*Limnopilos naiyanetri*, a surface crawler beyond
  the examples above), honey gourami (*Trichogaster chuna*, an
  air-breather like the betta), guppy (*Poecilia reticulata*, the
  livebearer, with female frames since T9 part 2), harlequin rasbora
  (*Trigonostigma heteromorpha*, a second schooler) and otocinclus (a
  sucker-mouth catfish that crawls surfaces like the nerite). Common goldfish, fancy goldfish, angelfish, pea puffer and flowerhorn are also available. Bettas have heritable red, royal blue and copper colours. Bristlenose plecos and both mystery and ramshorn snails graze submerged surfaces. Kuhli loaches and axolotls forage on the bed; axolotls have heritable wild, leucistic and golden albino colours. African dwarf frogs cross the water column to breathe, while common frogs stay near the surface. Species keys extend the list above: `reach`
  (cells past the body it eats from, default 1; the crab's filter-feeding
  fans reach 2), `hop_every` (seconds between a bottom walker's short
  hops off the substrate, for shrimp), `swim_every` (seconds between a
  bottom dweller's chances of a short swim: shrimp, plecos, loaches and
  corydoras can swim but would rather not; snails and crabs, without it,
  can't), `burrow_every` (seconds between a bottom walker's chances to
  burrow into loose substrate, never rock: the kuhli loach; digging
  moves the grains it displaces onto spoil heaps beside it and draws them
  back over its body, conserving the substrate), `top_frames` and
  `under_frames` (with `top_fine_frames` and `under_fine_frames`) give
  a pane crawler's look from above on the back glass and from below on
  the front glass (#371). The same four fields with `female_` and
  `carrying_` prefixes provide alternate pane art, each with the base
  sprite's pose count. Each pair of views shares a size. Female pane art
  can have its own size, and carrying pane art requires female pane art
  of that size. `bands` gives the depth bands it
  keeps to (front and back, D21; every band by default). Other keys are
  `rests` (where
  it rests at night, *Night* below), `shy` (seeks cover and startles
  easily, false by default), `curious` (investigates the cursor and
  nearby pours, false by default), and `skittish` (tail-flips away from
  larger swimmers, false by default, allowed only for bottom walkers
  with `hop_every`). A species can enable only one of
  `shy` and `curious`. Every species also gives its
  real-world body length, `length_cm` (nose to tail without antennae or
  an outsized fin tail such as a male guppy's; a crab's carapace), and is drawn at a shared 2 cells per cm, so species
  sit at true relative sizes: Thai micro crab 0.5 cm (legs spanning
  1.5 cm), cherry shrimp 2.5 cm (a female 3 cm), guppy 3 cm (a female 4.5
  cm, a male 4.5 cm with its tail), neon tetra and otocinclus 3.5 cm, amano
  shrimp 4 cm, harlequin rasbora 4.5 cm, honey gourami 4.5 cm (a female 5
  cm) and betta 6 cm (a female 5 cm).
- **Behaviour** is steering-based:
  - wander;
  - schooling for schoolers: loose and irregular, speeding up and slowing
    with the lead's pace, splitting now and then into groups that travel
    apart (a sub-lead each) and rejoining, with followers always aiming
    inside the zone and the side walls;
  - Neon tetras and harlequin rasboras choose among wandering, foraging and
    schooling (#433, #437).
    Hunger satisfaction comes from feeding satiety. Social satisfaction
    reflects the last decision-time observation of up to two schoolmates, measured
    within two and a half adult body lengths. Inspect reads both as 0–100%
    from the simulation. Species weights and stable individual quirks scale
    the deficits used in the choice. The fish scores available food and
    schoolmates with a travel-distance discount and small seeded variation
    near ties. Satiety reaches food-seeking through an appetite that counts
    the first bite's worth three times as much as the rest, so a fish that
    has just eaten hangs back with its school for part of the 7½ minutes of
    life that bite lasts (#434, #644). It still eats food in reach if
    another bite fits. It commits for roughly one second, with an early
    decision if its opportunity
    disappears and an immediate interruption on danger.
    Existing movement and feeding rules still apply.
  - Corydoras, guppies, common goldfish, otocinclus and kuhli loaches weigh
    Hunger against Social (#437). They count company within four adult
    body lengths and approach mates when the shoal spreads further apart.
    Otocinclus follows food and company along surfaces and can swim
    towards company during its usual swim windows. Kuhli loaches also
    weigh Shelter against food and company.
  - Honey gouramis weigh hunger against shelter (#436), and have no social
    need: they don't school, and a tetra has no shelter need. Each species
    lists only the needs that apply in its `[needs]` table (a zero or
    missing weight leaves a need out), and Inspect shows exactly those
    bars. A needs table must weight at least one need, and schoolers with
    needs require Social. Schoolers and shoalers can also have Shelter,
    which records exposure independently of company. A look for plant
    cover every half second (four plant cells within two
    bands and two cells of the body) adds a point of exposure in open water
    and takes five off in cover, so a fresh fish is sheltered and a fish
    in the open for fifty seconds is wholly exposed. The bar reads 100%
    minus the exposure. A fish in the open ignores exposure up to a
    tolerance of its own (30 points, 70–130% by boldness) and then looks
    for cover within 40 cells; a fish hiding in cover holds still until it
    has settled. Hunger competes on the same scale, so a starving fish with
    food in reach still feeds, and a fed one hides. With no cover in
    reach, or in a tank without plants, the bar only empties and the fish
    wanders as before. Fright and cursor avoidance still interrupt a cover
    commitment at once, and a breath that is thirty seconds overdue does
    too (a breath that has only just fallen due is weighed against hiding;
    see Air below). A fish returns to its cover after a breath.
  - Cherry and amano shrimp, bristlenose plecos, Thai micro crabs and
    axolotls weigh Hunger against Shelter (#437). Cherry shrimp put more
    weight on hiding than amano shrimp. A pleco seeks shelter sooner in
    daylight. Bottom walkers look for plant cover along the bed in their
    current band, including slopes they can step over. Surface crawlers
    look along connected runs of support in their current band and stay
    attached while seeking cover. A walk along a bed or surface costs far
    more than a scan of open water, so a walker or crawler first glances at
    whether four plant cells lie within reach of where it could walk, at
    every decision, and walks only if they do; cover that comes into reach
    is walked to at the next decision, however exposed it is. One whose walk
    found no cover it could reach (the plants are behind a wall) walks again
    only in a 24-tick window every 72 ticks (every 576 once it is wholly
    exposed), until it settles in cover, a glance finds no plants in reach,
    or the plants in reach change: it remembers a byte that tells them apart
    (which plants meet its box, and how many cells of each part they have), so
    one planted, grown, trimmed or gone is walked to at its next decision
    too. Both ride in spare bits of the v24 layout (the top bit of the
    exposure byte and the high bits of the action and remaining bytes); only
    a v24 save of a bottom walker or surface crawler may carry them.
    A stepped bed (D31) drops away towards the front glass, and each band
    behind stands a step higher on it. A walker eases into a nearer band
    only where it stands on that band's bed (or is going for food, which may
    lie on the near side of a rock), so a meal can take it down a step. A
    walker's downward bias hitting the bed it stands on is never a reason to
    change band (a move along the bed that a plant or rock blocks in the band
    still is), or the first tick after it climbed it would drop back down the
    step to its food. It may always go back: where the bed in the band
    behind rises over grains that start between the bands (and nothing else
    blocks it), it climbs the step, up to 16 rows, so a fed tank's shrimp
    stay on their terraces and keep their cover. Level beds are unaffected.
    Mystery, nerite and ramshorn snails and fancy goldfish have Hunger.
    Live bloodworms and live brine shrimp have Shelter alone.
  - Angelfish, bettas, flowerhorns and pea puffers weigh Hunger against
    Territory (#437). Adults sample for intruders every half second.
    An unchallenged rival adds eight points of territory pressure, or
    six while the fish rests after a chase and can't drive it off yet. A
    clear claim removes four, or eight while the fish is patrolling.
    Driving off a rival removes four points per sample, less than the
    rest that follows puts back, so a rival that keeps returning keeps
    the bar low or middling rather than wearing it down to nothing.
    Inspect shows 100% minus the pressure. At 50% satisfaction or below,
    a fish can patrol inside its claim when it sees no rival and isn't
    resting from a chase. The more it wants to eat, the less that patrol
    pulls while food is in reach, so a starving fish with food in reach
    eats rather than browses its claim, and a crowded tank can't stop it
    feeding. A starving fish with no food about patrols. A curious fish
    on such a patrol still goes to a nearby cursor and hovers by it, but
    only inside its claim: outside, it swims back first.
  - Bettas, honey gouramis, African dwarf frogs and common frogs weigh Air
    against Hunger and their other needs, and axolotls weigh it with
    Hunger and Shelter (#437). Inspect lists Air last.
    - **Obligate air-breathers** (`breathes_air`) read the existing breath
      timer as the bar, with no second timer and nothing new saved. It is
      full just after a breath and falls evenly to 50% when the next breath
      is due. The optional `breath_interval_seconds` sets the base interval
      in world seconds (10–600, default 20). Bettas and honey gouramis
      use 120 s and both frogs use 60 s. Each individual's interval is
      80–125% of its species' base. The bar then falls evenly to empty over
      the 45 s grace and `air_tolerance_seconds`, where the creature
      would suffocate. A breath is wanted once it is due. Surfacing is
      then a Surface action: its score is the Air deficit (at least 50)
      times the species' weight and the individual's (85–115%), without a
      distance discount, against the same scores for food, cover and
      driving off a rival. A fed fish with a breath due goes up, a starving
      one beside food finishes its meal, and a betta drives off a rival
      first. Surfacing searches in the usual windows when there is a gap in
      the surface. If the way straight up is blocked, a fish looks for a
      route to a reachable gap that fits its body. It may swim farther down
      or change depth bands to get around an obstacle. Fish in the same
      body size class, zone and depth range share a distance field. It starts
      at the nominal waterline and follows the current obstacles. Air,
      water and bubbles are equally open in the field, so ripples leave it
      cached. If more than sixteen distinct fields are needed at once,
      blocked searchers claim them in creature update order. The cache is
      released after three seconds without a route search. Each step
      checks the current obstacles, and the final approach aims at the
      current waterline. A fish at the surface
      when a breath falls due takes it at once, and after a breath it skims
      the surface for floating food for a few seconds unless a chase is on.
      Once a breath is 30 s overdue, short of the 45 s that starts
      suffocation, the emergency trip to the surface takes priority over
      the fish's other needs. A species that weights no Air surfaces the
      moment a breath is due, as before. A newly placed fish's first breath
      falls due a whole time between breaths away, as after a breath, so its
      bar starts full like its other needs. Loading a save keeps the scheduled
      breath's due tick. When it breathes, the species interval schedules the
      next breath.
    - **Facultative gulpers** (`gulps_air`, the axolotl) breathe through
      their gills and swim up for air now and then. The flag is separate
      from `breathes_air`, which keeps meaning "must reach air or die", and
      needs an `air` weight. The Air observation is saved and rises a point
      every 3 s (80–125% by individual, so five to six minutes from a gulp
      to a wholly stale observation) and a gulp at the surface clears it.
      The bar reads 100% minus it. A gulper ignores the first 40 points
      (70–130% by individual) and then wants a gulp, scored as the stale
      part times its weight (100, so at most about 60), below hunger and
      full exposure, so a hungry or exposed axolotl finishes first. A trip
      is only chosen once it scores more than wandering does with its
      jitter, so a gulper just past its tolerance doesn't flip between
      rising and wandering, and a trip it has set out on carries on to the
      gulp past the end of its 60 s search window, for up to 40 s more (the
      window is when it sets out, not when it turns back). Its windows
      come every 150 s, so a surface it can't reach (walled off, or
      lidded where it is) costs one bounded trip of at most 100 s and then
      a break in which it wanders and feeds. It swims up at top speed and doesn't
      sink back while rising, gulps where the water meets the air, then
      sinks back to the bed and walks as before. An empty bar only makes the trip more urgent: it never
      costs health, and the axolotl never drowns. With the surface covered
      it stays on the bed with an empty bar.
  - The home owning crab (cheat-only) weighs Hunger against Home (#437).
    It has no Shelter: dwarf hairgrass is far too low to hide a 7-cell
    crab, and seeking cover would take it out of its home range.
    - Home reads 100% minus an away pressure that builds while the crab is
      outside its home span (12 cells either side of the home it claimed)
      and settles inside it. A look every half second (the usual sense
      cadence, at a tick of the creature's own) adds 4 points outside and
      takes off 8 inside, so the bar empties in 12 s away and refills in
      about 6 s at home. The pressure is saved; nothing else is.
    - Before the crab has claimed a home (half a minute at most) it has
      nothing to be away from, and the bar reads 100% (comfortable). It
      stays on the card rather than appearing at the claim, so the card
      doesn't change shape under the viewer, as Territory shows 100% before
      a claim. A new crab never starts low.
    - Walking home is a ReturnHome action, available only while the crab is
      outside its span with at least 15 points of pressure (a couple of
      seconds out for a meal costs nothing). Its score is the pressure
      times the species' weight (100) and the individual's (85–115%),
      with no distance discount, and it walks the bed back towards its
      home column. Once it has set out it carries on until the pressure has
      settled (a few looks inside the span), not only to the span's edge,
      so food just past the edge isn't paced before. It competes with
      Forage, scored as for any hungry fish (weight 150): a starving crab
      beside food (about 144) goes on eating however long it has been out,
      and one that has fed up to 75% (an appetite of about 10) heads
      home. With Home empty, food 24 cells away is worth the same as home,
      and individuals differ either side of it. Wandering, foraging
      within 24 cells of home, fleeing and bottom walking are unchanged.
    - A walk home that can't make progress is bounded. A crab that is
      blocked (stepping against something in the way, such as an edge
      that spans every depth band) for 12 s in all during one walk gives
      it up: it wanders and feeds as usual and its Home bar stays low
      meanwhile. It tries again at a phase of its own every 45 s (as a
      gulper's rise does), or as soon as it is back inside its span. The
      patience is for being blocked, not for the walk's length, so a crab
      far from a reachable home still walks the whole way in one go. It
      is kept in the walk's retarget countdown, which a walk home doesn't
      otherwise use, and a give-up in the top bit of the saved Home byte
      (see *Saves*): no new saved state. In a mixed Dutch bed the crab
      that had pressed against an edge for most of half an hour now walks
      home for about a fifth of it, in walks of 12 s or so.
  - Free swimmers that want room weigh a Space need against their others
    (#437): neon tetras, harlequin rasboras, guppies, common and fancy
    goldfish, angelfish, flowerhorns, honey gouramis, bettas and pea
    puffers. Inspect lists it last. It is filled by roaming far enough, not
    by moving a lot in a small area.
    - **The extent.** Each such creature keeps the box of the places it
      has visited lately, in coarse cells (four cells, 2 cm, counted from
      1 so that a box of zeros means none has begun), saved as min x, max x,
      min y and max y. A look every half second (the usual sense cadence, at
      a tick of its own) widens the box to take in where it is, and each of
      its four edges draws in a coarse cell towards the creature, never
      past it, for every 40 cells the fish would swim at its own cruising
      pace: every 8 s at 5 cells/s (the quickest, and never faster), every
      15 s for a fancy goldfish (2.8), rounded up to a look. A slow
      swimmer can only add to its extent so fast, so it keeps it longer;
      the box a fish can hold is the one its pace allows. A fish that
      stays put loses its extent in a few minutes (a 100 cm box in about
      three at 5 cells/s), and one that swims about a small area never adds
      to it however fast it goes: the box counts the area covered, not the
      distance travelled. Being carried in the net is not roaming: the box
      moves with the fish (as far as the tank lets it), so a fish netted
      across the tank reads what it did before, not a full bar.
    - **The bar.** The box's diagonal over the species' `space_cm` (the
      range it wants, in cm of diagonal, at two cells to the cm), capped at
      100%. The tank's size is not taken off: a fish in a tank it cannot
      cross twice stays low, which is honest and a nudge to whoever keeps
      it. Where the species is limited otherwise (an adult territorial
      fish keeps to its claim, so its range is what the claim allows, not
      a tank's width), the range is set to what a fish crossing that region
      every half minute holds. A young creature wants the range its body
      does (its size as a share of the adult's).
    - **Starting comfortable.** Until its first look a creature's bar reads
      100%, and its first look starts the box as a strip of the wanted
      width centred on where it is (slid to fit inside the tank, and as
      short as the tank where the tank is too small), so a new fish, or one
      from a save that predates the need, is comfortable and then drains
      like any other. Nothing about it is saved until the first look.
    - **Roam.** Roaming is an action of its own. Its score is the Space
      deficit times the species' weight and the individual's (85–115%),
      with no distance discount (a trip made whatever its length, like
      surfacing for air). A new roam is a choice only once it is worth more
      than wandering by more than the jitter, and one underway keeps a lead
      of one jitter over the alternatives, so a deficit near that does not
      flip a decision every second. It needs room: some side of the box has
      at least 12 cells between it and the edge of the region the fish
      wanders in (the zone inside the walls; for an adult territorial fish
      its claim; along the bed for a bottom walker), so a fish that already
      spans its region has nowhere to go and carries on wandering, and a
      tank too small for a species leaves the bar low without a fish
      zipping about it for ever. The target is on the side with the most
      room (a vertical side counts half; a side without 12 cells is not
      weighed at all, so room only up or down is still a roam), in the far
      half of that room, and across the rest of the region as a wander
      target is. A claim holder's target is brought inside the circle of
      its claim (the region is the claim's rectangle, whose corners are
      outside it), and a curious one on a roam hovers at the cursor only
      inside its claim, as on a patrol. It goes at cruise.
    - **Settling for less.** Decay takes room back as fast as a roam wins
      it, so a fish that wants more than it can keep up would otherwise
      hover at the edge of roaming, paced wall to wall in roam after roam
      (a fancy goldfish in 160 x 90 cells did so 95% of the time). A roam
      that reaches its target, or has no room left to grow the extent, and
      leaves the deficit still worth more than wandering (a score of 4)
      got all it could from the trip: it is given up like one that fails,
      and the fish wanders and feeds until its next try, which comes at a
      phase of its own every 90 s, so it roams at most once in that time.
      A roam that does leave it content is simply over. Its bar in a tank
      too small for it stays low, which is honest.
    - **Bounded.** A roam's patience is one and a half times the time its
      target takes at cruise, and six seconds more, kept in the retarget
      countdown. A tick it moves towards its target slower than a quarter
      of its cruising pace (pressed against something and sliding along
      it) takes five more ticks off, and one that can't move at all is
      given up at once, so a swimmer wedged among plants frees itself by
      trying other aims, as a wanderer does, not by pressing on at one. A
      roam that reaches its target content, or is dropped (the fish is
      picked up, woken or freed), ends and may begin again; one given up
      (see *Settling for less*) or out of patience short of its target is
      left alone: the fish wanders and feeds until its next try, which comes at a phase of its own every
      90 s (as a crab's walk home does). A fish in a pocket it cannot leave
      tries for a few seconds in every minute and a half, not for ever.
    - **Against its other needs.** A roam is worth at most the species'
      Space weight (20–55), so a meal (Hunger 125–180), a hiding place
      (Shelter 120–145), defending a claim (Territory 170–225) and a breath
      (Air 130–140) are each worth more at any real need and win; a
      curious fish that sees the cursor goes to it, as on any other trip.
    - **Schools and shoals.** A schooler's company is worth at least 50
      while mates are near, which a roam of at most 20 cannot outweigh, so
      a follower never leaves its school to roam (a follower far from its
      mates, whose company is discounted by the distance, is not offered
      one either, and rejoins), and only the school's lead (or a sub-lead
      of a part that has divided off) roams, the others following it as
      they follow it wherever it goes; its own company
      candidate is dropped for that decision, since the school is not what
      keeps it back. A shoaler's wander targets are drawn near its mates,
      so it must be worth more than its company (20) before it leaves them:
      the Space score of a species that shoals has 20 taken off.
    - **Weights and ranges.** Neon tetra 20 cm, weight 20; harlequin
      rasbora 25 cm, 20; guppy 30 cm, 35; common goldfish 100 cm, 55;
      fancy goldfish 70 cm, 35; angelfish 36 cm, 35; flowerhorn 24 cm, 35;
      honey gourami 30 cm, 25; betta 12 cm, 20; pea puffer 5 cm, 25. A
      betta (12 cm) is content in a 60 cm tank where a goldfish (100 cm)
      reads about half or less. The claim holders' ranges are what their
      claims allow, and a large cichlid wants a lot of them (angelfish 36 cm
      in a 30 cm radius, a big patch of mid-water to patrol; flowerhorn 24
      in 25 cm; betta 12 in 15 cm; pea puffer 5 in 5 cm), so a territorial fish roams within its claim and
      Space is how well it patrols it, not a reason to leave. An angelfish
      wants three times a betta's range, and its claim is twice the size. Free swimmers in an open tank fill the bar by wandering and
      roam a few per cent of the time (up to about a fifth in a tank near
      the size of their range, and at most about 30% where the tank is too
      small for the species: goldfish in 160 x 90 or 240 x 120 cells, over
      900 s on ten seeds). The corydoras, kuhli loach, otocinclus,
      shrimp, snails, frogs, axolotl, crabs and live food have no
      Space: a bottom walker's reach is set by bed steps, rocks, its
      cover search and its hops, which a long trip fights, and the rest
      stay near a surface, a plant or a home by design. The cheat-only
      blinker has it, as a goldfish does (55, 110 cm: a 15 cm swimmer).
  - Adults of the species that breed in a tank weigh a Breeding need
    against their others (#437): angelfish, African dwarf frogs,
    axolotls, bettas, bristlenose plecos, cherry shrimp, common and fancy
    goldfish, corydoras, guppies, harlequin rasboras, honey gouramis,
    kuhli loaches, neon tetras, otocinclus, pea puffers and ramshorn snails
    (every species with a `[breeding]` table; the blinker, the crabs and
    live food never breed, so have none). The weight is accepted only
    for a species with that table. Inspect lists it last, after Space (a
    card shows up to five needs). The bar is how little the creature wants
    a mate: full when it has no urge, emptying as the urge builds.
    - **The urge.** A creature has none until it is an adult (juveniles and
      fry read a full bar and never court; an elder's is dropped), and a
      new creature starts with none, comfortable like its other needs. While
      it is an adult, healthy (no water stress, at least half its energy
      reserve, not netted, awake), fed (its appetite no more than 50, or at
      least 17% satiety), not carrying young and with a mate to be had, the
      urge builds a point for every hundredth of a quarter of its species'
      rest between broods,
      in ticks of life (so it keeps pace with the time ratio and with time
      away): full in 17.5 min for the guppy and cherry shrimp (7 days'
      rest), 35 min for the betta, neon tetra, rasbora, gourami and cory
      (14), 70 min for the others (28) and 75 min for the otocinclus (30).
      A female's builds through her rest, so a female that is ready again
      is eager at once; a hungry or hurt creature holds what it has, which
      is honest: it is not growing keener. There is no saved timer: a point
      is added when its age passes a multiple of the period.
      - **A mate is to be had.** The urge builds only while the tank holds
        one the creature could court: for a male, an adult female of his
        species who is ready (not resting since a brood or carrying young,
        fit to breed, free and awake); for a female, any such adult male.
        This is the tick's snapshot of mates (the same one a courtship is
        chosen from, kept for the tick, with a count of each sex), so
        asking costs nothing per creature. With none the urge holds where it
        is: a lone fish, or a male whose females all rest, stays as
        comfortable as it was and does not grow keener for nobody; a male in
        a tank with a ready female still becomes urgent. Time away takes
        the snapshot at the start of each minute it steps. Nothing is saved
        for it: the urge is the same one byte.
    - **Courting.** Courting is an action of its own: the creature swims at
      cruise to its nearest mate, and once within its reach of her or him
      (three of its body lengths, at least eight cells) courts her or him
      in sight (see **The courtship dance**). A mate is an adult of the
      other sex who is free and awake: for a male a female that is ready
      (not resting or carrying young, fit to breed), for a female any male.
      The score is the urge times the species' weight and the individual's
      (85–115%), with no distance discount. A new courtship is a choice
      only once its score is worth more than wandering by more than the
      jitter (9), and one underway keeps a lead of one jitter until its
      score falls to wandering (4), so an urge near the threshold doesn't
      flip a decision every second. It is a choice only when nothing more
      pressing calls: not hungry, no breath due, not tired of open water
      with cover to go to, no rival in the claim and a claim not already
      under pressure (50). The mate is looked for again at every look, so a
      mate that swims off is followed. A creature with a schooling or
      shoaling mate doesn't give the courtship up for company (the mate is
      in it). A snail on a pane, or a creature netted, doesn't court.
    - **The courtship dance.** Within reach a courting creature doesn't
      hover, so a courtship reads with Inspect closed. No random number is
      drawn: its place round the mate is read from where it is, its id and
      the tick, so a replay dances the same.
      - *Swimmers* (surface and mid-water species) circle the mate: they
        keep to a point about 45° (two steps of sixteen) ahead of them on a
        flat ellipse about the mate, two thirds of the reach wide and half as
        tall, at half their cruising pace, so they stay within reach (and
        the urge keeps easing). Where the tank or the zone leaves less room
        (a surface fish near the surface, a mate by the glass) the ellipse
        is cut to it. They turn round after a lap and a half (nine radii at
        that pace), at a phase of the id so a pair is not in step. A point
        in something solid or out of the tank is passed over for a nearer
        one, then for one the other way, and with none they hold; a blocked
        swimmer is given up as ever. The step is the usual steering and fit
        check, so nothing is pushed through a cell, and creatures don't
        block each other.
      - *Walkers and crawlers* (bottom and surface-zone species: corydoras,
        kuhli loaches, axolotls, shrimp, plecos, otocinclus, snails) keep to
        their bed or the face they hold: they pace beside the mate on their
        own side of her or him, along it, between a body's width from the
        mate and half the reach further, a leg at a time (the time to walk
        it, and half as long again), holding at the end of a leg. An end not
        free is passed over for the other. A courtship never leaves the
        bed or face for it.
      - A species' own courtship animation is a later change (#567).
    - **Bounded.** It courts only in a window of 90 s in every 150 s at a
      phase of its own, so a courtship ends after a minute and a half at
      most, and a mate that can't be reached (a wall between them) is tried
      again in the next window, not pressed for ever. A courtship blocked
      outright is given up at once and left alone until the next window.
      An unreachable mate costs no more than a roam does.
    - **Easing the urge.** Courting within reach of the mate eases it a
      point a second, so a courtship that begins with the fullest urge
      lasts about 90 s; it ends of its own when the urge is worth no more
      than wandering. Spawning clears it: a female that conceives (a
      livebearer starts carrying) or lays has none, and the male that
      courted her has none too. Nothing else moves it.
    - **Spawning.** Breeding is still checked once a minute and the rules
      for conceiving are unchanged: an adult, fed, unstressed female that
      has rested, with a male in the tank and room under the cap, with a
      chance of one in four times the share of the cap that is free. A
      female whose courting male is in reach, or who is courting a male
      that is, conceives at one in two times that share instead: no more
      than twice as likely at the check, and no sooner than before (her
      rest, the cap and the clutch limit still bind), and the courting
      male is the sire. A male in reach that is not courting her isn't. So
      the need brings willing adults together and the check spawns them:
      nothing spawns outside the check, so there is no second path to a
      brood and no runaway: a female still begins a brood at most once in
      her rest, and a tank full of breeders still stops at its cap and its
      clutch limit. Time away (catch-up) moves no one, so no one courts and
      every check is at the base odds, but the urge builds with the life
      ticks that passed while a mate is to be had.
    - **Weights.** Breeding is worth at most the species' weight, below
      Hunger, Air, Shelter and Territory: angelfish 40, African dwarf frog
      30, axolotl 25, betta 45, bristlenose pleco 30, cherry shrimp 35,
      common goldfish 35, corydoras 35, fancy goldfish 35, guppy 45,
      harlequin rasbora 30, honey gourami 40, kuhli loach 25, neon tetra
      30, otocinclus 25, pea puffer 30, ramshorn snail 20. Weights track how
      readily the species is kept to breed (livebearers and the betta
      highest, the shy or rarely spawning lowest); each is commented in its
      species file. A hungry (appetite over 50), exposed or rival-pressed
      fish doesn't court at all (it isn't calm), and a meal, a breath, a
      hiding place and a claim each outweigh the weight at any real need.
  - The cheat-only species have needs too (#437), and their specialities
    are untouched. The blinker lives like a goldfish: a lone mutant that
    never breeds, so it weighs Hunger (180) against Space (55, a 110 cm
    range), with no Social, Shelter or Breeding; its night glow is its own
    `[glow]` table and has nothing to do with its needs. The medical crab
    is a scavenger that dances along the bottom and keeps no home, so it
    weighs Hunger (165) against a light Shelter (60, under the amano
    shrimp's 90): a 6-cell crab tucks in under a stem plant when it has
    been out in the open a long while, but spends most of its time out. It
    has no Home (that is the home owning crab's), no Space and no Breeding.
  - **Needs by species (#437).** Every species in `assets/species` has a
    `[needs]` table, checked by a test that fails for a species with none
    (its allow-list of intended omissions is empty) and pins which needs
    each species has. Weights, in the species files with a comment each:

    | Species | Needs (weight) |
    |---|---|
    | Neon tetra | Hunger 180, Social 100, Space 20, Breeding 30 |
    | Harlequin rasbora | Hunger 180, Social 100, Space 20, Breeding 30 |
    | Guppy | Hunger 175, Social 80, Space 35, Breeding 45 |
    | Common goldfish | Hunger 180, Social 90, Space 55, Breeding 35 |
    | Fancy goldfish | Hunger 180, Space 35, Breeding 35 |
    | Corydoras | Hunger 170, Social 95, Breeding 35 |
    | Otocinclus | Hunger 190, Social 85, Breeding 25 |
    | Kuhli loach | Hunger 175, Social 85, Shelter 145, Breeding 25 |
    | Betta | Hunger 125, Territory 170, Air 140, Space 20, Breeding 45 |
    | Angelfish | Hunger 145, Territory 175, Space 35, Breeding 40 |
    | Flowerhorn | Hunger 140, Territory 225, Space 35 |
    | Pea puffer | Hunger 175, Territory 185, Space 25, Breeding 30 |
    | Honey gourami | Hunger 150, Shelter 120, Air 130, Space 25, Breeding 40 |
    | Bristlenose pleco | Hunger 185, Shelter 145, Breeding 30 |
    | Cherry shrimp | Hunger 160, Shelter 155, Breeding 35 |
    | Amano shrimp | Hunger 175, Shelter 90 |
    | Thai micro crab | Hunger 155, Shelter 150 |
    | Nerite | Hunger 175 |
    | Mystery snail | Hunger 165 |
    | Ramshorn snail | Hunger 165, Breeding 20 |
    | African dwarf frog | Hunger 140, Air 150, Breeding 30 |
    | Common frog | Hunger 150, Air 130 |
    | Axolotl | Hunger 180, Shelter 110, Air 100, Breeding 25 |
    | Live bloodworm | Shelter 175 |
    | Live brine shrimp | Shelter 190 |
    | Home owning crab (cheat) | Hunger 150, Home 100 |
    | Medical crab (cheat) | Hunger 165, Shelter 60 |
    | Blinker (cheat) | Hunger 180, Space 55 |

    Left out on purpose: live food has no Hunger (worms burrow and brine
    shrimp flee to cover), corydoras and kuhli loaches have no Space, and
    only schoolers and shoalers have Social (the fancy goldfish is
    peaceful, so it has none).
  - shoaling for shoalers: each wanders on its own and often picks a
    target near a mate of its own stage (young with young, adults with
    adults). A straggler aims near its closest such mate. Surface
    crawlers head towards their mates on short swims when far away. If
    given a Social weight, a shoaler counts company within four adult body
    lengths and can steer towards a mate when farther away, with less pull
    than a schooler's;
  - zone preference;
  - bottom-walking for corydoras and shrimp, with short swims now and
    then for bottom dwellers that can swim, and burrowing into loose
    substrate for kuhli loaches. During the rising half of a swim, a kuhli
    loach blocked by rock swims upward along its face and resumes its
    forward arc once its body clears the lip;
  - face-climbing for hungry shrimp: food out of reach above the bed (a
    film on a rock face, flakes by the glass) sends a shrimp to the face
    that holds it, in that face's band. It takes hold turned like a
    crawler, steps along the face towards the food (only where it gets
    closer, giving the food up where it can't), and grazes as it goes.
    Fed, frightened, asleep or out of food, it lets go and drifts back
    down to the bed;
  - surface-grazing for snails on glass, rock and plants (walls and
    overhangs included), with a collision box turned in quarter turns.
    On sustained slopes, crawlers draw at a whole-degree angle averaged
    from the nearby edge in their band, with the foot against the face;
  - pane-crawling for surface crawlers and bottom shrimp with pane art
    (#371, #619; the nerite, and the cherry and Amano shrimp): they shift
    to the nearer pane's band and take hold from the bed or a top face.
    Shrimp can also move onto the glass from a face they are climbing,
    and set off for the glass only where their footing lets them cross
    into the next band (a stepped bed may not). Surface crawlers have a
    minute in every two and a half for a trip. Shrimp have 20 seconds in
    every 100 (about a quarter of their time on glass, counting the way
    there and back), between other browses. No shrimp sets off in a
    tank's first minute; after it each keeps its own window. Hungry
    shrimp finish a meal they have found, or forage elsewhere if the
    glass is bare and other food is available. The windows are staggered
    by creature. On the pane they wander in
    four headings (quarter turns of the right-facing sprite) and graze
    the glass. When the window ends they head down and step off upright
    onto whatever stops them. A frightened shrimp lets go and drifts
    down. The front pane shows the under view, including the eggs of a
    berried shrimp, and the back pane shows the top view. The body box
    follows the creature's own pane look: a female's pane art (and her
    berried look) can be larger than the male's, and the Amano's pane box
    (9 by 4 cells) is taller than its side box. The net lifts it off, and
    a sleeping creature holds the pane;
  - surfacing for frogs;
  - finding and eating food cells, and grazing algae and detritus (the
    clean-up crew);
  - avoiding the cursor (optional, D8);
  - resting at night (*Night* below);
  - hunting for predators, fleeing to plant cover for their prey, and
    holding a territory for territorial species (*Hunting and
    territory* below).

  Creatures collide with solid cells and with the substrate surface.
  While swimming they ease towards the angle of their velocity in whole
  degrees, up to 4° per tick. They hold the pose within a dead band
  around the heading of this tick and last tick. The band extends 3° beyond
  the two headings, plus 8° for every degree between them, up to 32° in
  all, so a heading that swings back and forth over a few ticks leaves
  the pose alone. Once the pose is outside the band they ease towards the
  heading itself, and their last step lands on it. If
  the previous tick was too slow to have a heading, the pose holds for
  one tick. They keep the last pitch if neither velocity component
  reaches 12/256 of a cell per tick.
  Bottom dwellers that take short swims pitch during those bouts and
  return to their ground pose when they settle. Pitch rotates the sprite
  about its centre after mirroring and leaves its collision box upright.
  Mirroring requires sufficient sideways speed. At a pitch of 68° or
  more in either direction, a fish needs two consecutive ticks of
  sideways motion in its new direction. It eases all the way to vertical
  before mirroring, then eases towards its heading. It re-checks the turn
  each tick and eases back towards its heading if the sideways motion
  falls below the turning threshold. If there is too little room for that
  turn, it eases below 68° before
  mirroring. If the rotated box intersects the bed, hardscape,
  plants in its band or the air, the fish tries shallower angles in 4°
  steps and takes the first that fits, down to level. Sleepers ease level
  by up to 4° per tick where they settle, and on the way if they drift
  too slowly to pitch. Save format v25 stores pitch in degrees. Versions
  18–24 convert their eighth turns at 45° each. Earlier saves start level.

  The tank is 2.5D (D21): it is eight **depth bands** deep, front glass
  to back. Plant cells have a band (a plant's stem keeps one, its leaves
  are up to a band off it, a rosette's blades fan up to two bands either
  way); a creature has a depth that eases between bands and collides with
  a plant cell only within one band of it. Rigid bodies (currently rock
  and driftwood) occupy a contiguous range of bands. A swimmer
  can pass in front of or behind a body wherever its band is free.
  Substrate spans its front band through to the back glass (D31). A
  creature can pass in front of a deeper bed, and a burrower digs and
  backfills only grains that cover its band. Glass and air span every band.
  Food and plant debris can carry one band (D32). A creature can eat from
  any band within its 2D reach ([#633](https://github.com/robhannan/DeskTank/issues/633)).
  Blocked by a banded obstacle, a swimmer can shift band to slip past
  before it turns away. Species may keep to a range of
  bands (`bands`, every band by default). Creatures and corpses are drawn
  back to front by depth; a plant cell in a band nearer the glass than a
  creature hides it where the plant's shape covers the cell (the
  creature shows through the gaps between leaves), and a plant cell
  level with or behind it is drawn under it. Creatures and plant cells
  fade slightly towards the water's blue and darken with depth, up to
  about a fifth at the back band.
- **Life cycle.** Egg, then fry, juvenile, adult and elder. Growth
  depends on feeding.
  - **Breeding** needs mature, well-fed creatures and suitable
    conditions. It slows as the tank gets crowded.
  - **Colour genetics** (D13). Each species has a wildtype colour and
    optional colour morphs.
    - Offspring inherit their parents' morphs.
    - Crossing different morphs, or breeding without selection, drifts
      the line back towards wildtype over generations. Example: mixed
      neocaridina colours revert to brown.
    - Rare mutations can produce a morph.

    The model is a simple per-species allele table in TOML, not real
    genetics.
  - A **population cap** per display (default 60 creatures,
    configurable) protects the budget.
- **Death** (D4) can come from old age, starvation, poor water quality,
  wrong temperature (full mode), predation (larger fish eat fry and
  shrimp whole: no corpse and no recorded cause) or chaos materials.
  - **Easy mode** limits deaths to old age.
  - A dead creature becomes a sinking corpse sprite, which turns into
    detritus cells and disintegrates.
- *T9 part 1 (age, stages, growth, deaths, corpses, cap):*
  - **Life clock.** Species give `lifespan_days` and `maturity_days` in
    real days, from aquarium figures (neon tetra 1825 and 180, cherry
    shrimp 550 and 75, guppy 730 and 90, …); a day of a creature's life
    passes every `LIFE_DAY_SECONDS` = 600 s of world time, so a neon lives
    about 300 hours of world time (which only passes while the tank is
    shown, §2.6) and a cherry shrimp about 90. Each creature's own lifespan
    is within ±10% of its species', picked from its id and the seed.
  - **Hunger and feeding.** A full stomach holds 30 minutes of satiety
    (36,000 life ticks). A bite of ordinary food adds a quarter of that,
    so after a full meal it takes 7½ minutes of life before another bite fits.
    The Inspect Hunger bar shows remaining satiety as a percentage. Satiety
    drains with the life clock while a creature is active, at the tank's
    time ratio. Newly added creatures and hatchlings start with three
    bites' worth, with room to eat straight away. Film, glass algae and
    corpse bites add up to 30 seconds of satiety, and sponge nibbles add
    15 seconds. Once a full bite fits, these small bites let grazers feed
    frequently. A grazer that fills up on ordinary food waits until another
    full bite fits before grazing again. Easy mode uses the same satiety
    rules. Saves from before version 27 keep the same percentage of satiety
    when loaded on the longer timescale.
  - **Energy and growth.** A creature stores up to 8 hours of energy
    (`ENERGY_RESERVE`, in ticks); it burns a tick's worth each tick, each
    bite of food or grazed cell adds 20 minutes, and at zero it starves.
    It grows towards maturity at full rate while the reserve is at least
    half full, at half rate down to an eighth, and not below that.
  - **Stages.** Fry until a quarter of the way to maturity, juvenile until
    maturity, adult, and elder past 80% of its own lifespan. Fry and
    juveniles are drawn and collide at 35% of the adult size at hatching
    rising to 100% at maturity (each side at least a cell, odd when the
    adult's is); elders are drawn a little greyer. A creature added from
    the palette is an adult just mature and well fed; scripts take
    `age_days`.
  - **Water quality** is sampled once a second (`World::water_quality`):
    the §2.3 score from water and pollutant counts per field cell,
    recounted only where cells changed, not a grid scan. Below 0.5 a
    creature builds stress at up to a second a second (in the foulest
    water) and sheds half a second a second above it; it dies at 300 s,
    so foul water kills in 5 minutes at the earliest.
  - **Corpses** lie belly up (the first frame turned twice), sink at a
    cell a second through anything a creature swims in, and from 60 s
    after death release a detritus cell every 2 s into the water they
    cover, losing texels as they go, until a third of their cells have
    become detritus (a neon tetra makes 7). At most 128 corpses.
  - **Settings** (saved with the tank): easy mode (off by default) and
    the population cap (60 by default, 1–128, never below the creatures
    already there). `desktank window --easy-mode[=false]` and
    `--creature-cap N`; the web has an easy-mode setting.
- *T9 part 2 (sexes, breeding, eggs, colour genetics, predation):*
  - **Species data.** `[breeding]` gives `mode` (`livebearer` or `eggs`),
    `days` (carried, or until a clutch hatches), `brood = [fewest, most]`
    (1–16) and `rest_days`; species without it don't breed in fresh water
    (nerite, amano shrimp, Thai micro crab). `prey_cm` makes a predator
    and must be shorter than both sexes' body lengths. `[genetics]` lists
    `[[genetics.morph]]` entries in
    allele order (append only), each recolouring the sprite by key, and
    names the `wildtype` and the `sprite`'s own morph (the one the palette
    adds); without it a species has one morph, `wild`. `[sprite]` may give
    `female_frames` and `female` colours for a species drawn differently
    by sex. Female frames match the male frame count and can have their
    own even width and height, up to 64 texels per side. They set her
    body size in cells. The top-level `female_length_cm` defaults to
    `length_cm` and must fit the female sprite at the same scale. A
    livebearer with a female look (a shrimp carrying her eggs breeds as
    one) can also give `carrying_frames` to draw her while she carries.
    They match the female size and frame count.
    Both frame sets require their corresponding `female_fine_frames` or
    `carrying_fine_frames` at twice the width and height.
    Real figures, broods scaled down for
    a desktop tank: guppy livebearer 28 days, 3–8; cherry shrimp carries
    her eggs 30 days, 3–8; neon tetra and harlequin eggs 1 day, corydoras
    4, betta 2, honey gourami 1, otocinclus 3. Cherry shrimp morphs red
    (palette), wild (brown, the wildtype), blue and yellow; guppy strains
    wild (palette and wildtype), red and blue, and a larger, plainer,
    deeper, short-tailed female; betta morphs wild (red; palette and
    wildtype), royal blue, copper, koi (red and black patches on white),
    marble (blue and red patches), butterfly (white-edged fins), yellow
    and lavender. Cherry shrimp are drawn by sex too: a small, slim, paler
    male, a larger female with a rounder belly and a berried female whose
    yellow-orange eggs (keys no morph recolours) show under her abdomen.
    Predators: betta 2.5 cm (fry, male and young cherry shrimp, crabs: an
    adult female shrimp, at 3 cm, outgrows it), honey gourami
    1.2 cm (fry, shrimplets, crabs) and guppy 1.6 cm (so newborn fry of
    either sex, a female's a third of her 4.5 cm).
  - **Sexes.** Every creature is male or female. One added from the
    palette (or a script or host without a sex) takes whichever sex its
    species has fewer of in the tank, a male on a tie, so adding two makes
    a pair; young are either at even odds.
  - **Breeding** is checked once a world minute. A female conceives when
    she is an adult (mature, not an elder), her energy reserve at least
    half full, unstressed, rested, not in the net, with a mature male of
    her species in the tank and the tank under its cap, with a chance of a
    quarter times the share of the cap still free, so crowding slows it
    and a full tank stops it. A creature added to the tank settles for a
    day of its life first. A livebearer then carries her young for `days`
    and gives birth to a brood of fry around her, cut to the room left
    under the cap; an egg layer lays a clutch at once. Either then rests
    `rest_days`: after the birth, or once a clutch is down (none goes
    down at the clutch limit or with nowhere to lay, and she stays
    ready).
  - **Eggs** are cells of the `egg` material (solid, amber), each holding
    its clutch's id in its state; the clutch (species, both parents'
    alleles, hatch tick, egg cells) is in `World::clutches` (at most 64).
    Eggs go on water cells around the mother that touch glass, rock,
    plants or the bed (not the surface air: no eggs on the waterline), then on whatever lies below her, never under a
    creature. When due, each egg still in place hatches into a fry there,
    or rots into detritus if the tank is at its cap.
  - **Colour genetics** (D13): two morph alleles per creature; it shows a
    morph when both match and the wildtype otherwise. A young takes one
    allele from each parent at random; each mutates into a random
    non-wildtype morph (possibly its own) 5 times in 1000 and reverts to
    the wildtype 10 times in 1000.
    Same-morph lines breed true, two morphs crossed give wildtype young
    (red × blue cherry shrimp give brown), and mixed lines stay mostly
    wildtype, drifting further towards it.
  - **Predation**, once a second, not in easy mode: a hungry adult
    predator whose reach touches a creature no longer than its `prey_cm`
    (its species' length at its size, own young included) eats it with a
    chance of 1 in 4. The prey leaves no corpse (and no death cause); the
    predator is fed (an hour of energy). Neither may be in the net, and
    prey in plant cover is safe. Predators chase their prey and prey flees
    (*Hunting and territory* below).
  - **Drawing.** Each creature and corpse is drawn in its look (morph,
    sex and carrying state), two atlas strips per look: its frames, then its
    recoloured fine frames at four texels per cell. Strips pack side by side
    on shared rows, so the many looks stay inside WebGL2's 2048-texel atlas
    limit.
  - **Save format v3** adds each creature's sex, alleles, pregnancy and
    rest, each corpse's morph and sex, the clutches and every species'
    morph names (checked on load: a species' morphs may only be appended
    to). v2 saves migrate: every creature shows its palette morph, sexes
    alternate within a species in id order, none is carrying, and each
    settles for a day.
  - **Scripts** take `sex`, `morph` and `carrying_days` (a mature female
    livebearer, at most her species' gestation) in `[[creature]]`; `World` has
    `add_creature_with_traits` (age, sex, alleles) and the debug hook
    `skip_breeding_time`.
- **Names** (D4): none by default. In interact mode, click a creature to
  see its card (species, age, health) and give it a name.
- *T9 part 3 (names and the inspect card):* a name is optional and
  user-given; young are born without one. Names are cleaned the same way
  everywhere (`desktank_sim::clean_name`): control characters dropped,
  whitespace runs collapsed to one space, trimmed, at most 24 characters
  (`MAX_NAME_CHARS`); a blank name removes it. Names are saved (format
  version 6, migrating version 5 creatures unnamed) and hashed only when
  set, and never change behaviour. The card (`World::creature_card`) shows
  the name, species, what it is doing right now (`Activity`, from
  `World::creature_activity`, which reads existing state and a transient
  notes of its last bite, bed and steering branch, none saved or
  hashed, and scans nothing),
  stage, sex, age in days of its life, health, energy,
  the morph it shows (for species with more than one) and the days a
  carrying female has to go. Every host shows it in the in-canvas inspect
  card (§2.5, `docs/spec/interaction-and-saves.md`), whose **Name** row
  is where it is named: `N` or a click or tap on the row edits it there
  (owner tab only on the web).
- *Hunting and territory* (`desktank_sim::pursuit`; the strike itself is
  T9 part 2's predation, unchanged):
  - **Sensing.** Every 10 ticks (offset by its id) a creature looks round
    a start-of-tick snapshot of the tank's creatures, built only while the
    tank holds a predator (outside easy mode), a territorial, shy or skittish creature,
    or live food and one of its eaters. The cost is at most n²/10 distance
    checks a tick.
  - **Hunting.** A hungry adult predator, outside easy mode, not in the
    net, not heading for food and rested picks the nearest creature it
    could eat (no longer than its `prey_cm`) within 40 cells (20 cm) that
    isn't in cover and chases it: it stalks halfway between cruising and
    top speed, dashes at top speed within 12 cells and shifts to its
    prey's band. It gives up when the prey is gone, more than 56 cells
    away, in cover, out of reach (its way is blocked), after 12 s or once
    fed, then rests 5 s before another chase.
  - **Fleeing.** A creature that a hungry adult predator within 14 cells
    could eat takes fright for 3 s, renewed while the threat lasts. It
    heads for the nearest cover within 16 cells (the middle of five plant
    cells in a column in one band: a stem or blade), taking the band two
    behind it (or two in front at the back of its range), or else runs 24
    cells straight away; already in cover it holds still. It flees at its
    top speed scaled by its size, at least its cruising speed, so fry are
    slow.
  - **Startle.** A calm schooler within 1.5 of its species' lengths of a
    frightened schoolmate catches the fright, 4 ticks shorter than the
    mate's, and runs the way that mate is heading. Each looks every 3–8
    ticks (its own reaction time), so the fright ripples outward through
    the school, fading as it goes, rather than reaching every fish at once.
    A loose shoal doesn't pass a fright on.
  - **Shyness.** Honey gouramis and kuhli loaches keep to the back bands
    and draw up to three wander targets, taking the first in plant cover
    or the last draw if none is sheltered. A calm, awake shy creature
    startles at an approaching swimmer at least 1.5 times its grown
    length, within three of its own grown lengths (at least 8 cells before
    its boldness is applied). An awake shy creature also startles when
    the keeper pours something it does not eat within 12 cells. It holds
    still if already in cover, seeks cover, or runs away as when hunted.
    It avoids an enabled cursor within five body lengths.
  - **Curiosity.** Pea puffers, bettas and fancy goldfish swim towards an
    enabled cursor within six grown body lengths. They cruise to about
    one and a half lengths away and hover facing it, holding station
    even against the current but still eating what is under its mouth.
    Fleeing, surfacing for air, heading for food and a chase (a betta
    driving off a rival) take priority. Each fish is interested for 20
    world seconds in every 50, at a phase of its own worked out from the
    tick and its id (nothing is saved, so a reloaded tank behaves the
    same). An awake, calm curious fish not in the net or the bed also
    heads toward a pour within 24 cells if it cannot eat the material,
    using its usual wander timer.
  - **Skittishness.** A calm, awake cherry shrimp tail-flips when a
    larger swimmer heads toward it within three of its grown lengths
    (at least 6 cells before its boldness is applied). For 0.5 s it
    moves away and up at twice its top speed, keeping its facing. It
    then sinks to the bed and ignores threats for 2 s. Amano shrimp
    stay bold, and a skittish shrimp ignores a hunter too during
    those 2 s.
  - **Cover.** A creature is in cover with 4 plant cells within 2 bands
    of its own inside 2 cells of its body. A predator neither sees nor
    strikes prey in cover.
  - **Territory.** A species with `temperament = "territorial"` may give
    `territory_cm` (2–50; betta 15 cm, 30 cells). An adult claims a home
    when it first senses (its column, at the nearest row of its zone) and
    wanders near it. It drives out intruders inside its
    territory and within 40 cells of it: surface and mid-water swimmers
    too big to eat, and adults of its own species and sex. If the species
    has a Territory need, a fresh sighting counts as at least 60 points
    of deficit in the choice between driving off the intruder and feeding.
    A fed fish still defends its patch. Hunting prey counts towards Hunger.
    Once committed to a drive, it chases at
    top speed until the intruder is 6 cells past the edge or for 3 s,
    then turns for home and rests 5 s. An intruder chased within 14 cells
    flees straight away. Blocked outside its territory (driven out of
    reach of home, behind a stand of plants say), it settles a new one
    where it is. Territory is kept in easy mode too, as no one is hurt;
    there is no flaring or fin nipping yet.
  - **State.** Each creature's quarry, pursuit counter (chase ticks, or
    rest ticks without a quarry) and fright are saved (format version 9,
    migrating version 8 creatures calm) and hashed only when set; the
    territory is the creature's `home`.

- *Night* (`desktank_sim::night`, #195): creatures rest by the local
  time of day, which the host injects with the tank's lighting
  (`World::set_time_of_day`; noon by default, not saved).
  - **Bedtime.** Each creature settles at a bedtime of its own between
    21:00 and 22:00 and wakes at its own time between 06:00 and 07:00,
    both fixed for life by a hash of the seed and its id, so a tank
    drops off and wakes over an hour rather than as one.
  - **Where.** A species key `rests` says where: `bottom` (it settles on
    the bed below it: goldfish, the African dwarf frog), `plants` (it
    drifts to the nearest stem or leaf cell within 48 cells, or the lower
    part of its zone with none: the default for mid-water fish),
    `surface` (its body's top in the water's top row, where it can
    breathe: the default for surface fish), `in_place` (a walker sinks
    back to the bed, a crawler stops on the face it holds: the default
    for bottom and surfaces zones) or `never` (nocturnal: the kuhli loach
    and bristlenose pleco). Live food never rests. A swimmer drifts to
    its spot at a third of its cruising speed and holds still where it
    arrives or something stops it.
  - **Asleep** it skips steering, eating, habits and hunting, so once
    still it neither moves nor redraws: resting costs less than swimming.
    It burns energy at a quarter of the rate, so a well-fed creature lasts
    the night, and an air-breather's own breath timer counts down at a
    quarter of its waking rate. A surface fish breathes where it rests.
    Other air-breathers wake, go up and settle again after a breath.
  - **Waking.** It wakes at its wake time, or when disturbed: the net
    holds it, it takes fright, the avoided cursor comes within three body
    lengths (five for shy creatures), or the keeper pours something within
    12 cells of it. Pouring food it eats anywhere also wakes it. Woken
    at night it stays up for two minutes, long enough to eat, then settles
    again.
  - **State.** Asleep and the woken counter are saved (format version 15,
    migrating version 14 creatures awake) and hashed only when set, so a
    tank by day hashes as before.

- *Live food* (D25; `desktank_sim::world::creatures::live`): some foods
  are alive. A species with `live_food = "<material>"` is live food: a
  small creature moved by the usual systems, offered from **Food › Live**
  in the palette (a click adds a pinch of `PINCH` = 5, scattered within 3
  cells of the pointer) and never from Fish, Invertebrates or
  Amphibians, `spawn` or `scene::stock`. It never breeds (no `[breeding]`, `[genetics]`,
  `prey_cm`, territory or diet is allowed), and it doesn't count against
  the population cap: a tank holds at most `MAX_LIVE_FOOD` = 32 live
  foods beside the cap (the renderer draws up to cap + 32 + corpses).
  - **Eaters.** A species eats a live food when its diet holds the live
    food's material and it is at least as long, as grown: fish that take
    frozen bloodworms take live ones, with no diet change. A hungry eater
    (any age, in easy mode too, not in the net, not heading for a food
    cell) hunts the nearest one within 80 cells (40 cm, lost past 96) as
    a predator hunts prey, losing sight of live food that reaches plant
    cover. Once a second it can swallow one its reach touches, whole,
    worth two bites of food (`LIVE_FOOD_BITES`).
    `prey_cm` doesn't apply to live food, and predation never takes it.
  - **Behaviour.** Exposure in open water sends live food towards
    reachable plant cover. A live food flees at its own top speed if
    chased, towards cover when it can reach it and away from the chaser
    otherwise. Bloodworms hide among plants they reach by wriggling along
    the bed. Brine shrimp reach cover with kicks and drifts.
  - **Death.** It ages and dies like any creature (old age, foul water
    outside easy mode) but leaves no corpse: it becomes one cell of its
    material in the lowest water cell its body covered, which rots like
    any food.
  - **Live bloodworms** (`live_bloodworm`, id 27, counting as `bloodworm`):
    midge larvae 1.5 cm long, an 8×4-texel (4×2-cell) sprite with a
    four-frame travelling-wave wriggle (16×8 fine frames). Bottom walkers
    that sink at 6 cells a second and crawl the bed at 0.8 (top 2) cells
    a second; 6 life days (about an hour of world time) from arriving
    grown. The frozen material keeps its id (`bloodworm`) and is labelled
    "Frozen bloodworms" on the web.
  - **Live brine shrimp** (`live_brine_shrimp`, id 28, counting as
    `brine_shrimp`): adult *Artemia* 1 cm long, with four poses of the
    tail and swimming limbs (6×4 coarse texels, 12×8 fine). They stay in
    midwater and alternate a half-second kick (top speed 3 cells/s)
    with a slow drift (0.5 cells/s). They live 2 life days and arrive
    at 1 day old. Frozen brine shrimp sinks and rots into detritus after five
    world minutes. Species that take bloodworms also eat brine shrimp.
  - **State.** The two species share the live-food limit. A save holds
    ordinary creature state for each live food and stores its frozen
    material by ID.
