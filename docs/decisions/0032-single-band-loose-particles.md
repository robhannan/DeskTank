# D32: Single-band loose particles

The primary grid still holds one material per cell. A sparse table gives
non-substrate powders and floating particles one depth band. A cell
without an entry uses the original movement rules. Dying plant cells
leave debris in their own bands. Prepared food uses the active building
band or a deterministic band from the seed, tick and cell. Food flakes
keep that band when they sink. Decay into another eligible material
keeps the band. Dissolving into water drops it.

A banded particle can fall below substrate or another particle that
starts farther back. It can pass through up to eight plant cells in
other bands if it can land in liquid. A covered grain can still block
the particle in its band. When falling and sliding are blocked in the
current band, the particle can hop one band forward or backward if it
can fall straight down there. The chunk's random stream breaks ties.
Each hop lowers the particle, so it settles at a low point.

The bed's top layer and depth for plant growth count loose particles
only in their own bands or when unbanded. The light field remains 2D.
Creatures still eat food in any band within their 2D reach
([#633](https://github.com/robhannan/DeskTank/issues/633)).
Save format 26 stores the band table. Earlier saves load with an empty
table.

Extends [D31](0031-substrate-depth-bands.md) and
[D21](0021-depth-bands-and-occlusion.md). See
[#613](https://github.com/robhannan/DeskTank/issues/613).
