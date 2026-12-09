//! A fingerprint of every New Tank preset on wide and square tanks (#574):
//! everything a preset lays out hashes to a pinned value, so a change meant
//! for tall tanks (taller than wide) can prove wide and square tanks are
//! built exactly as before for a given seed.
//!
//! After a deliberate change to wide or square presets, print the new table
//! with `cargo test -p desktank-sim --test sim preset_fingerprints::print --
//! --ignored --nocapture` and paste it into `EXPECTED`.

use desktank_sim::{NewTankConfig, TankPreset, World, WorldConfig};

/// Wide tanks from a small phone to a large desktop, and a square one.
const SIZES: [(usize, usize); 5] = [(128, 72), (320, 180), (400, 180), (640, 360), (200, 200)];
const SEEDS: [u64; 3] = [1, 7, 42];

/// FNV-1a over little-endian words: stable across platforms and runs.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn num(&mut self, n: usize) {
        self.bytes(&(n as u64).to_le_bytes());
    }
}

/// Everything a preset lays out: cells, substrate bands, bodies, devices and plants.
fn fingerprint(w: &World) -> u64 {
    let mut h = Fnv::new();
    h.num(w.width());
    h.num(w.height());
    for (i, c) in w.cells().iter().enumerate() {
        h.bytes(&[c.material.0, c.variant]);
        h.bytes(&c.state.to_le_bytes());
        h.bytes(&[w.substrate_front_band(i).unwrap_or(255)]);
        match w.covered_substrate(i) {
            Some((g, band)) => h.bytes(&[1, g.material.0, g.variant, band]),
            None => h.bytes(&[0]),
        }
        h.bytes(&[0xff]);
    }
    let mut bodies: Vec<_> = w.bodies().collect();
    bodies.sort_by_key(|b| b.id);
    for b in bodies {
        h.bytes(&b.id.0.to_le_bytes());
        h.bytes(&[b.material.0, u8::from(b.anchored), b.bands.0, b.bands.1]);
        h.bytes(&b.angle.to_le_bytes());
        for n in [b.cells, b.bounds.x0, b.bounds.y0, b.bounds.x1, b.bounds.y1] {
            h.num(n);
        }
    }
    h.bytes(b"devices");
    for d in w.devices() {
        h.bytes(format!("{:?}", d.kind).as_bytes());
        for n in [d.x, d.y, d.height] {
            h.num(n);
        }
        h.bytes(&[u8::from(d.facing_left)]);
    }
    h.bytes(b"plants");
    let mut plants: Vec<_> = w.plants().collect();
    plants.sort_by_key(|p| p.id);
    for p in plants {
        h.bytes(&p.id.0.to_le_bytes());
        h.bytes(&[p.species.0]);
        for n in [
            p.base.0,
            p.base.1,
            p.bounds.x0,
            p.bounds.y0,
            p.bounds.x1,
            p.bounds.y1,
        ] {
            h.num(n);
        }
        for n in p.parts {
            h.bytes(&n.to_le_bytes());
        }
        h.bytes(&p.parent.map_or(0, |id| id.0).to_le_bytes());
        h.bytes(&p.generation.to_le_bytes());
    }
    h.0
}

/// Every case in table order: preset, layered, size, seed.
fn cases() -> Vec<(TankPreset, bool, (usize, usize), u64)> {
    let mut cases = Vec::new();
    for &preset in TankPreset::ALL {
        for layered in [false, true] {
            for size in SIZES {
                for seed in SEEDS {
                    cases.push((preset, layered, size, seed));
                }
            }
        }
    }
    cases
}

fn build(preset: TankPreset, layered: bool, (width, height): (usize, usize), seed: u64) -> World {
    NewTankConfig {
        world: WorldConfig {
            width,
            height,
            seed,
            ..WorldConfig::default()
        },
        preset,
        layered,
        include_devices: true,
        ..NewTankConfig::default()
    }
    .build()
    .unwrap()
}

#[test]
#[ignore = "prints the EXPECTED table"]
fn print() {
    for (preset, layered, size, seed) in cases() {
        let f = fingerprint(&build(preset, layered, size, seed));
        println!(
            "    0x{:04x}_{:04x}_{:04x}_{:04x}, // {} layered={layered} {size:?} seed {seed}",
            f >> 48,
            (f >> 32) & 0xffff,
            (f >> 16) & 0xffff,
            f & 0xffff,
            preset.id()
        );
    }
}

#[test]
fn wide_and_square_presets_are_unchanged() {
    let cases = cases();
    assert_eq!(cases.len(), EXPECTED.len(), "EXPECTED is out of date");
    let mut changed = Vec::new();
    for ((preset, layered, size, seed), &want) in cases.into_iter().zip(EXPECTED.iter()) {
        let got = fingerprint(&build(preset, layered, size, seed));
        if got != want {
            changed.push(format!(
                "{} layered={layered} {size:?} seed {seed}: 0x{got:016x} (was 0x{want:016x})",
                preset.id()
            ));
        }
    }
    assert!(
        changed.is_empty(),
        "presets changed:\n{}",
        changed.join("\n")
    );
}

#[test]
fn fingerprints_tell_presets_seeds_and_layers_apart() {
    let a = fingerprint(&build(TankPreset::Nature, false, (320, 180), 7));
    assert_eq!(
        a,
        fingerprint(&build(TankPreset::Nature, false, (320, 180), 7))
    );
    assert_ne!(
        a,
        fingerprint(&build(TankPreset::Nature, false, (320, 180), 8))
    );
    assert_ne!(
        a,
        fingerprint(&build(TankPreset::Nature, true, (320, 180), 7))
    );
    assert_ne!(
        a,
        fingerprint(&build(TankPreset::Dutch, false, (320, 180), 7))
    );
}

/// Fingerprints in [`cases`] order.
const EXPECTED: &[u64] = &[
    0x737e_64c4_e877_1051, // empty layered=false (128, 72) seed 1
    0xe8db_89b9_4fbe_9751, // empty layered=false (128, 72) seed 7
    0xe77e_d584_851b_555c, // empty layered=false (128, 72) seed 42
    0xcf4d_69ab_7beb_2b55, // empty layered=false (320, 180) seed 1
    0x920c_07ec_1287_d6e8, // empty layered=false (320, 180) seed 7
    0x37f4_577e_fe75_20b4, // empty layered=false (320, 180) seed 42
    0x9b13_7e22_585c_044d, // empty layered=false (400, 180) seed 1
    0x3e0d_0bce_1b2e_86bc, // empty layered=false (400, 180) seed 7
    0x0bc9_8a74_0099_be06, // empty layered=false (400, 180) seed 42
    0x8c10_dcd7_3313_d23a, // empty layered=false (640, 360) seed 1
    0xae4c_1f2f_41a0_c3a2, // empty layered=false (640, 360) seed 7
    0xae30_e534_07b9_fbfc, // empty layered=false (640, 360) seed 42
    0x9a5d_6913_c052_3c62, // empty layered=false (200, 200) seed 1
    0x47dd_14e7_a413_6f69, // empty layered=false (200, 200) seed 7
    0xd183_b26b_1687_134a, // empty layered=false (200, 200) seed 42
    0x737e_64c4_e877_1051, // empty layered=true (128, 72) seed 1
    0xe8db_89b9_4fbe_9751, // empty layered=true (128, 72) seed 7
    0xe77e_d584_851b_555c, // empty layered=true (128, 72) seed 42
    0xcf4d_69ab_7beb_2b55, // empty layered=true (320, 180) seed 1
    0x920c_07ec_1287_d6e8, // empty layered=true (320, 180) seed 7
    0x37f4_577e_fe75_20b4, // empty layered=true (320, 180) seed 42
    0x9b13_7e22_585c_044d, // empty layered=true (400, 180) seed 1
    0x3e0d_0bce_1b2e_86bc, // empty layered=true (400, 180) seed 7
    0x0bc9_8a74_0099_be06, // empty layered=true (400, 180) seed 42
    0x8c10_dcd7_3313_d23a, // empty layered=true (640, 360) seed 1
    0xae4c_1f2f_41a0_c3a2, // empty layered=true (640, 360) seed 7
    0xae30_e534_07b9_fbfc, // empty layered=true (640, 360) seed 42
    0x9a5d_6913_c052_3c62, // empty layered=true (200, 200) seed 1
    0x47dd_14e7_a413_6f69, // empty layered=true (200, 200) seed 7
    0xd183_b26b_1687_134a, // empty layered=true (200, 200) seed 42
    0x829d_a1e7_0655_1cf1, // nature layered=false (128, 72) seed 1
    0xc451_e884_bae7_716d, // nature layered=false (128, 72) seed 7
    0x664e_e6ff_4d35_5e9e, // nature layered=false (128, 72) seed 42
    0xa7e4_7edd_41a0_f64c, // nature layered=false (320, 180) seed 1
    0x28e4_a5b5_cfdb_1df8, // nature layered=false (320, 180) seed 7
    0x0f99_f82f_d0ca_a931, // nature layered=false (320, 180) seed 42
    0x68ea_de22_38a1_c8d8, // nature layered=false (400, 180) seed 1
    0xbc84_9ed8_9d1e_96e8, // nature layered=false (400, 180) seed 7
    0xc9d1_9258_bb9a_104c, // nature layered=false (400, 180) seed 42
    0x9343_5ff3_283e_9861, // nature layered=false (640, 360) seed 1
    0x2840_8c18_2585_833f, // nature layered=false (640, 360) seed 7
    0x7466_eb33_46aa_fe3e, // nature layered=false (640, 360) seed 42
    0xb8dc_b25a_62d0_3a9b, // nature layered=false (200, 200) seed 1
    0x8829_f8fe_746d_70f4, // nature layered=false (200, 200) seed 7
    0x5f74_8dde_b1aa_b530, // nature layered=false (200, 200) seed 42
    0x88a6_df0f_949d_713f, // nature layered=true (128, 72) seed 1
    0xb3c9_4f02_1b79_43e0, // nature layered=true (128, 72) seed 7
    0x7ceb_1e18_5047_8541, // nature layered=true (128, 72) seed 42
    0x201a_c763_f5b1_e126, // nature layered=true (320, 180) seed 1
    0x0cc1_c425_a7ae_1e6d, // nature layered=true (320, 180) seed 7
    0xc01a_c32e_ab97_fbe8, // nature layered=true (320, 180) seed 42
    0xbeec_aab1_97fd_e80e, // nature layered=true (400, 180) seed 1
    0xf62b_9396_c2d9_a39d, // nature layered=true (400, 180) seed 7
    0x9c1c_9606_d10c_88d9, // nature layered=true (400, 180) seed 42
    0x5589_aed1_56d0_a84c, // nature layered=true (640, 360) seed 1
    0xbe55_18aa_c7ff_f40b, // nature layered=true (640, 360) seed 7
    0xa8b3_ca40_4c82_e1fb, // nature layered=true (640, 360) seed 42
    0xb33b_91e1_ff11_5df9, // nature layered=true (200, 200) seed 1
    0x9d90_1f96_5cc6_d2d2, // nature layered=true (200, 200) seed 7
    0xdcb8_3bfe_1828_04eb, // nature layered=true (200, 200) seed 42
    0xb5b2_c147_1d51_103b, // iwagumi layered=false (128, 72) seed 1
    0xa039_b93d_1230_8b37, // iwagumi layered=false (128, 72) seed 7
    0xfecb_ca00_35eb_67fb, // iwagumi layered=false (128, 72) seed 42
    0xccec_d0aa_0000_1546, // iwagumi layered=false (320, 180) seed 1
    0xb271_4cc1_37df_0b8d, // iwagumi layered=false (320, 180) seed 7
    0x052d_793a_321a_29ed, // iwagumi layered=false (320, 180) seed 42
    0xc0f1_fb08_b5e3_5560, // iwagumi layered=false (400, 180) seed 1
    0x1c51_c343_81c7_e49a, // iwagumi layered=false (400, 180) seed 7
    0x6e00_e603_84b6_57df, // iwagumi layered=false (400, 180) seed 42
    0x8223_64d0_4c11_73fa, // iwagumi layered=false (640, 360) seed 1
    0x68be_38f0_5b3d_ccf8, // iwagumi layered=false (640, 360) seed 7
    0x8c4b_2bca_48b9_bdad, // iwagumi layered=false (640, 360) seed 42
    0x534e_3b5e_6ad3_65c7, // iwagumi layered=false (200, 200) seed 1
    0x4656_4edc_ecd3_84f0, // iwagumi layered=false (200, 200) seed 7
    0x3195_e4e1_f945_a95d, // iwagumi layered=false (200, 200) seed 42
    0x8afc_7910_e4ad_bd7e, // iwagumi layered=true (128, 72) seed 1
    0x08eb_8d39_717d_11b0, // iwagumi layered=true (128, 72) seed 7
    0xb71f_58fd_a068_d807, // iwagumi layered=true (128, 72) seed 42
    0xc899_dfeb_7004_f94c, // iwagumi layered=true (320, 180) seed 1
    0xfa9d_b399_b8b4_55a3, // iwagumi layered=true (320, 180) seed 7
    0x4b08_65a6_7f4a_9afc, // iwagumi layered=true (320, 180) seed 42
    0x3a4f_0967_4863_eeab, // iwagumi layered=true (400, 180) seed 1
    0xae2e_9e70_dc15_8b80, // iwagumi layered=true (400, 180) seed 7
    0xa32f_793b_8d0a_202a, // iwagumi layered=true (400, 180) seed 42
    0x881d_4e13_6c75_09f3, // iwagumi layered=true (640, 360) seed 1
    0x6b9f_b86c_2c8c_d3bb, // iwagumi layered=true (640, 360) seed 7
    0x8555_5b96_5bde_1070, // iwagumi layered=true (640, 360) seed 42
    0x355a_0220_3dfa_485f, // iwagumi layered=true (200, 200) seed 1
    0x1b3f_92d8_4089_7f78, // iwagumi layered=true (200, 200) seed 7
    0x6b57_e085_2c3e_a7f3, // iwagumi layered=true (200, 200) seed 42
    0x1d04_442f_d9bd_7e8b, // dutch layered=false (128, 72) seed 1
    0x84d9_a429_5401_c1eb, // dutch layered=false (128, 72) seed 7
    0x5158_c89c_ef83_8a61, // dutch layered=false (128, 72) seed 42
    0x6bcb_29a8_5e12_3fb7, // dutch layered=false (320, 180) seed 1
    0x29db_7961_c9b6_9454, // dutch layered=false (320, 180) seed 7
    0xf0a0_0f1c_248a_a9fe, // dutch layered=false (320, 180) seed 42
    0x9dab_62bc_41d6_fc75, // dutch layered=false (400, 180) seed 1
    0x8ec9_f05c_5d65_65ad, // dutch layered=false (400, 180) seed 7
    0xf2ef_d37e_d82a_7c59, // dutch layered=false (400, 180) seed 42
    0xa9c9_dd60_0d52_a39e, // dutch layered=false (640, 360) seed 1
    0x8db0_e8a5_4600_4b05, // dutch layered=false (640, 360) seed 7
    0xbf47_71d5_9304_fcec, // dutch layered=false (640, 360) seed 42
    0xe1a5_d797_0f7f_85a8, // dutch layered=false (200, 200) seed 1
    0x4340_d556_4ff3_11bb, // dutch layered=false (200, 200) seed 7
    0xa055_0416_30c4_721e, // dutch layered=false (200, 200) seed 42
    0x5bed_cd26_3cfa_4992, // dutch layered=true (128, 72) seed 1
    0x4ba8_0797_0ee1_09b4, // dutch layered=true (128, 72) seed 7
    0x1cb5_f270_b6e7_066d, // dutch layered=true (128, 72) seed 42
    0xb624_1ac5_1b77_0517, // dutch layered=true (320, 180) seed 1
    0xdce8_3233_53a6_3072, // dutch layered=true (320, 180) seed 7
    0x4d83_b925_09bc_7b0b, // dutch layered=true (320, 180) seed 42
    0x5c93_88ef_67a4_e971, // dutch layered=true (400, 180) seed 1
    0xdffd_16de_1f68_5d06, // dutch layered=true (400, 180) seed 7
    0xc592_8650_e566_6ac2, // dutch layered=true (400, 180) seed 42
    0x82b6_f5f3_29b4_0b7b, // dutch layered=true (640, 360) seed 1
    0x037b_1573_8dee_eed8, // dutch layered=true (640, 360) seed 7
    0x6ad1_14a3_bdde_8249, // dutch layered=true (640, 360) seed 42
    0xc078_7443_31f0_54ba, // dutch layered=true (200, 200) seed 1
    0x48c0_689f_992b_b7f9, // dutch layered=true (200, 200) seed 7
    0x31f3_edaa_a875_eb05, // dutch layered=true (200, 200) seed 42
    0x473b_403d_d089_8738, // artificial layered=false (128, 72) seed 1
    0x80d7_62c1_ebd9_f071, // artificial layered=false (128, 72) seed 7
    0x8879_443f_1261_cf35, // artificial layered=false (128, 72) seed 42
    0x2b41_c17f_8fad_c6f2, // artificial layered=false (320, 180) seed 1
    0x956a_680a_d812_a9de, // artificial layered=false (320, 180) seed 7
    0x3dcc_7f21_3bae_4981, // artificial layered=false (320, 180) seed 42
    0x1e64_35f7_7c54_76a6, // artificial layered=false (400, 180) seed 1
    0x8d71_ab19_4875_7906, // artificial layered=false (400, 180) seed 7
    0xc59c_a89d_8e75_0b97, // artificial layered=false (400, 180) seed 42
    0x7ada_ff1c_154f_2705, // artificial layered=false (640, 360) seed 1
    0xa09d_8ef3_71df_0dca, // artificial layered=false (640, 360) seed 7
    0x70d3_9db6_057c_e05c, // artificial layered=false (640, 360) seed 42
    0x68ca_6226_035a_ef98, // artificial layered=false (200, 200) seed 1
    0x5318_087b_4045_ffd0, // artificial layered=false (200, 200) seed 7
    0x2b62_a64a_d44d_2098, // artificial layered=false (200, 200) seed 42
    0x3883_7124_82bb_cbdc, // artificial layered=true (128, 72) seed 1
    0x234c_9a2b_7dad_6bc5, // artificial layered=true (128, 72) seed 7
    0x4189_9416_a875_4b69, // artificial layered=true (128, 72) seed 42
    0xf883_fe25_9bd3_f802, // artificial layered=true (320, 180) seed 1
    0x7e7c_71cf_3a82_2322, // artificial layered=true (320, 180) seed 7
    0x3a1f_de62_7399_53a2, // artificial layered=true (320, 180) seed 42
    0x3015_d3fa_0529_2687, // artificial layered=true (400, 180) seed 1
    0x8556_9d87_d908_c0e7, // artificial layered=true (400, 180) seed 7
    0x1a0b_b549_bb2a_ca47, // artificial layered=true (400, 180) seed 42
    0xa0bd_9c1f_9e02_e105, // artificial layered=true (640, 360) seed 1
    0x7b75_0d2d_047a_0a1a, // artificial layered=true (640, 360) seed 7
    0x84f2_33bc_f9fb_0f78, // artificial layered=true (640, 360) seed 42
    0x04f8_3902_22d1_bd83, // artificial layered=true (200, 200) seed 1
    0x25ee_c445_a023_a1a2, // artificial layered=true (200, 200) seed 7
    0x303e_9114_62bf_37e1, // artificial layered=true (200, 200) seed 42
];
