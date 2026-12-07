//! Integer trigonometry for swim poses. The table test regenerates every entry.

const TAN_SCALE: i32 = 1 << 24;

/// Tangents at the half-degree boundaries from 0.5° to 89.5°, rounded
/// to the nearest multiple of `1 / TAN_SCALE`.
const TAN_BOUNDARIES: [i32; 90] = [
    146_413,
    439_327,
    732_509,
    1_026_138,
    1_320_396,
    1_615_462,
    1_911_522,
    2_208_762,
    2_507_372,
    2_807_543,
    3_109_473,
    3_413_363,
    3_719_419,
    4_027_853,
    4_338_883,
    4_652_734,
    4_969_638,
    5_289_836,
    5_613_578,
    5_941_124,
    6_272_744,
    6_608_721,
    6_949_350,
    7_294_941,
    7_645_818,
    8_002_322,
    8_364_811,
    8_733_666,
    9_109_285,
    9_492_092,
    9_882_535,
    10_281_091,
    10_688_265,
    11_104_597,
    11_530_661,
    11_967_072,
    12_414_487,
    12_873_611,
    13_345_200,
    13_830_070,
    14_329_096,
    14_843_227,
    15_373_486,
    15_920_984,
    16_486_924,
    17_072_619,
    17_679_497,
    18_309_118,
    18_963_193,
    19_643_596,
    20_352_390,
    21_091_851,
    21_864_494,
    22_673_106,
    23_520_789,
    24_411_001,
    25_347_608,
    26_334_954,
    27_377_928,
    28_482_061,
    29_653_629,
    30_899_788,
    32_228_732,
    33_649_889,
    35_174_165,
    36_814_241,
    38_584_955,
    40_503_782,
    42_591_444,
    44_872_703,
    47_377_396,
    50_141_813,
    53_210_531,
    56_638_932,
    60_496_686,
    64_872_681,
    69_882_134,
    75_677_131,
    82_462_651,
    90_521_757,
    100_256_690,
    112_258_973,
    127_435_607,
    147_251_735,
    174_238_050,
    213_174_741,
    274_305_057,
    384_261_422,
    640_696_030,
    1_922_478_534,
];

/// Sines at whole degrees from 0° to 90°, rounded up in units of `1 / ONE`.
/// Cosine uses the sine of the complementary angle.
const SIN: [i32; 91] = [
    0, 5, 9, 14, 18, 23, 27, 32, 36, 41, 45, 49, 54, 58, 62, 67, 71, 75, 80, 84, 88, 92, 96, 101,
    105, 109, 113, 117, 121, 125, 128, 132, 136, 140, 144, 147, 151, 155, 158, 162, 165, 168, 172,
    175, 178, 182, 185, 188, 191, 194, 197, 199, 202, 205, 208, 210, 213, 215, 218, 220, 222, 224,
    227, 229, 231, 233, 234, 236, 238, 239, 241, 243, 244, 245, 247, 248, 249, 250, 251, 252, 253,
    253, 254, 255, 255, 256, 256, 256, 256, 256, 256,
];

/// The angle from horizontal in whole degrees, for absolute velocity components.
pub(super) fn heading_degrees(x: u32, y: u32) -> i8 {
    let rise = i64::from(y) * i64::from(TAN_SCALE);
    let run = i64::from(x);
    let degrees = TAN_BOUNDARIES.partition_point(|&t| run * i64::from(t) < rise);
    i8::try_from(degrees).unwrap_or(90)
}

/// The fixed-point cosine and sine magnitudes for a valid pitch.
pub(super) fn factors(degrees: i8) -> (i32, i32) {
    let angle = usize::from(degrees.unsigned_abs());
    (SIN[90 - angle], SIN[angle])
}

#[cfg(test)]
mod tests {
    use super::super::ONE;
    use super::*;

    #[test]
    fn tables_match_their_formulas() {
        for (degrees, entry) in (0..).zip(TAN_BOUNDARIES) {
            let angle = (f64::from(degrees) + 0.5).to_radians();
            let expected = (angle.tan() * f64::from(TAN_SCALE)).round();
            assert_eq!(f64::from(entry).to_bits(), expected.to_bits());
        }
        for (degrees, entry) in (0..).zip(SIN) {
            let angle = f64::from(degrees).to_radians();
            let expected = (angle.sin() * f64::from(ONE)).ceil();
            assert_eq!(f64::from(entry).to_bits(), expected.to_bits());
        }
    }
}
