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
repose. The grid still holds one material per cell.

Creatures collide in occupied bands. Burrowers dig and backfill grains
that cover the creature's band, moving each grain with its front band
intact. Plants root and extend roots and runners into suitable grains
that cover the plant's base band.

The per-cell depth texture carries substrate fronts for sprite
occlusion and the depth cue. Advanced building uses the front band to
ghost or hide substrate beyond the active band. Ordinary rendering
uses the existing grid and sprite passes.

Extends [D21](0021-depth-bands-and-occlusion.md). See [#530](https://github.com/robhannan/DeskTank/issues/530).
