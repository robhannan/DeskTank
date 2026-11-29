# D31: Substrate depth bands

Each substrate grain occupies the bands from its front band through to
the back glass. The grain's cell state stores the front band where
available. When a substrate uses its state for another purpose, such as
aquasoil's nutrient charge, nonzero front bands are kept in a sparse
table. A pour with a chosen building band uses that band. A pour without a choice
and grains loaded from older saves start at band 0, spanning the whole
tank depth.

Front grains settle beneath back grains. The front band index can
only stay the same or increase going up a settled column, so the bed
can slope from a low front to a high back. Each band can settle at its own angle of
repose. The primary grid still holds one material per cell.

Creatures collide in occupied bands. Burrowers dig and backfill grains
that cover the creature's band, moving each grain with its front band
intact. Plants root and extend roots and runners into suitable grains
that cover the plant's base band. Stems and leaves of rooted plants
can occupy the same cell as grains strictly behind the plant's base
band. The primary grid holds the plant and a sparse table holds the
grain's material, variant, state and front band. When the plant leaves
the cell or is removed, the original grain returns to the primary grid.
Save format 23 stores this table. Earlier saves load without covered grains.

The per-cell depth texture carries substrate fronts for sprite
occlusion and the depth cue. Advanced building uses the front band to
ghost or hide substrate in front of the active band. Both grid render
paths use the rear grain as the background when plant art sways away
or fades under advanced building.

Extends [D21](0021-depth-bands-and-occlusion.md). See [#530](https://github.com/robhannan/DeskTank/issues/530).
