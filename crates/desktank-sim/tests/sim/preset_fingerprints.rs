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
    0x42cf_1b15_756f_f1f8, // nature layered=false (128, 72) seed 1
    0xc702_8560_e279_cf76, // nature layered=false (128, 72) seed 7
    0xad98_e752_b267_b4c4, // nature layered=false (128, 72) seed 42
    0x460c_22b8_890c_b142, // nature layered=false (320, 180) seed 1
    0x415f_9301_82c0_cdfe, // nature layered=false (320, 180) seed 7
    0x83ca_a4ef_e97d_e117, // nature layered=false (320, 180) seed 42
    0x77f3_6b73_6aa4_1fd6, // nature layered=false (400, 180) seed 1
    0x4704_9255_2e90_7a9e, // nature layered=false (400, 180) seed 7
    0x50fd_258b_c4e0_4266, // nature layered=false (400, 180) seed 42
    0x5974_4d29_7ee4_44c3, // nature layered=false (640, 360) seed 1
    0x932a_6b8e_2bc8_f225, // nature layered=false (640, 360) seed 7
    0x7996_7bb3_d10a_399c, // nature layered=false (640, 360) seed 42
    0x2675_e3b5_eaf4_e145, // nature layered=false (200, 200) seed 1
    0x7ac1_18bb_27c6_c202, // nature layered=false (200, 200) seed 7
    0x59e5_80ea_0244_100a, // nature layered=false (200, 200) seed 42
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
    0x802b_be7a_3c07_bbbd, // iwagumi layered=false (128, 72) seed 7
    0xfecb_ca00_35eb_67fb, // iwagumi layered=false (128, 72) seed 42
    0x917a_b376_9383_d9f6, // iwagumi layered=false (320, 180) seed 1
    0x7f05_6a7a_3040_cc1e, // iwagumi layered=false (320, 180) seed 7
    0xfd6d_c226_dded_2cb5, // iwagumi layered=false (320, 180) seed 42
    0xfcfd_cc04_7de7_cbf8, // iwagumi layered=false (400, 180) seed 1
    0x58a6_96c5_1c3a_048b, // iwagumi layered=false (400, 180) seed 7
    0xa718_044d_1bc9_bafb, // iwagumi layered=false (400, 180) seed 42
    0xd6fe_c528_e8d4_f1a2, // iwagumi layered=false (640, 360) seed 1
    0x1cb7_6683_7a52_3d7a, // iwagumi layered=false (640, 360) seed 7
    0x5fa7_daa7_8b22_687d, // iwagumi layered=false (640, 360) seed 42
    0xd0fc_cad1_0c7f_1cd3, // iwagumi layered=false (200, 200) seed 1
    0x777e_9f5b_9f0a_c958, // iwagumi layered=false (200, 200) seed 7
    0x4244_952f_e2f2_5409, // iwagumi layered=false (200, 200) seed 42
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
    0x7117_d374_5916_ec46, // artificial layered=false (128, 72) seed 1
    0x7b44_6402_9398_1d4f, // artificial layered=false (128, 72) seed 7
    0xb4f6_98f1_7734_57a2, // artificial layered=false (128, 72) seed 42
    0x68c6_d990_d155_59d8, // artificial layered=false (320, 180) seed 1
    0xa7be_ab5c_5694_c3d8, // artificial layered=false (320, 180) seed 7
    0x1e3d_fa5c_4e13_a79a, // artificial layered=false (320, 180) seed 42
    0x7218_f000_9650_5d7c, // artificial layered=false (400, 180) seed 1
    0x05c7_39ad_9f93_c180, // artificial layered=false (400, 180) seed 7
    0x9b56_c489_fb47_f684, // artificial layered=false (400, 180) seed 42
    0x3811_dddb_46c1_30f7, // artificial layered=false (640, 360) seed 1
    0xda71_bb65_5acc_853c, // artificial layered=false (640, 360) seed 7
    0xd9dd_6781_2f87_ee6c, // artificial layered=false (640, 360) seed 42
    0x19ec_9b70_df0a_668a, // artificial layered=false (200, 200) seed 1
    0xc293_78d6_5407_0a6a, // artificial layered=false (200, 200) seed 7
    0x58f3_f43b_6474_50df, // artificial layered=false (200, 200) seed 42
    0xe4b8_0846_203c_9016, // artificial layered=true (128, 72) seed 1
    0x4cbd_8f11_265e_5937, // artificial layered=true (128, 72) seed 7
    0xda41_5d86_26b1_f8b6, // artificial layered=true (128, 72) seed 42
    0x5430_a900_9fd5_0ea8, // artificial layered=true (320, 180) seed 1
    0xf3cf_3979_df5e_421c, // artificial layered=true (320, 180) seed 7
    0xd494_7e63_2f99_6efd, // artificial layered=true (320, 180) seed 42
    0x9ac0_092e_f9ec_0d01, // artificial layered=true (400, 180) seed 1
    0xb6e8_802f_5f70_f2dd, // artificial layered=true (400, 180) seed 7
    0x131f_8108_1443_11b8, // artificial layered=true (400, 180) seed 42
    0xd8a8_5a6f_f25e_1f2b, // artificial layered=true (640, 360) seed 1
    0x6d02_bcae_f4b6_0884, // artificial layered=true (640, 360) seed 7
    0x7131_f63e_9078_fe73, // artificial layered=true (640, 360) seed 42
    0x67fe_834c_4408_8b95, // artificial layered=true (200, 200) seed 1
    0x1ba0_3e4e_a56f_876c, // artificial layered=true (200, 200) seed 7
    0xf36a_dfc9_93d8_e74a, // artificial layered=true (200, 200) seed 42
];
