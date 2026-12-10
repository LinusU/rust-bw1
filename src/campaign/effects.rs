//! Which effect file in `Data/Spells/ZSpellFiles` shows each script effect
//! and miracle. The numbers are the script enums `SPOT_VISUAL_TYPE`,
//! `MAGIC_TYPE` and `SPELL_SEED_TYPE`; the files are matched by name.

/// The effect a `SPOT_VISUAL_TYPE` shows.
pub fn spot_visual(kind: i32) -> Option<&'static str> {
    Some(match kind {
        2 => "SF_GripLandscape",
        3 => "SF_SparklesFromObject",
        4 => "SF_FailedCast",
        5 => "SF_FireWorksNew",
        6..=8 => "SF_FireWorks",
        9 => "SF_MagicObjectCreated",
        10 => "SF_SparklesBurstFromObject",
        11 => "SF_FailedApply",
        12 => "SF_CreatureTarget",
        13 => "SF_SimpleBeamCreatureCast",
        14 => "SF_TeleportVillager",
        15 | 16 => "SF_OnFire",
        17 | 18 => "SF_VolFX",
        19 => "SF_VolFXCitadel",
        20 => "SF_SimpleBeam",
        21 => "SF_SimpleBeamCitadel",
        22 => "SF_Steam",
        23 => "SF_Smoke",
        24 => "SF_FlockGroundDust",
        25 => "SF_Bonfire",
        26 => "SF_EvilSmoke",
        27 | 28 => "SF_MagicObjectCreated2",
        29 => "SF_SmokeExplode",
        30 | 45 => "SF_SingingStonesHeal",
        31 => "SF_PlayerIconFountain",
        32 => "SF_BeamExplosionCitadel",
        33 => "SF_HealChakra",
        34 => "SF_HighlightOnObject",
        35 => "SF_LightningSingleStrike",
        36 => "SF_BeamExplosionFX",
        37 => "SF_Butterflies",
        38 => "SF_ButterfliesOnObject",
        39 => "SF_Flies",
        40 => "SF_FliesOnObject",
        41 => "SF_SimpleBeamCreatureSwap",
        42 => "SF_Flash",
        43 => "SF_TickerTape",
        44 => "SF_ForestCreated",
        47 | 48 => "SF_SeeThisBeam",
        _ => return None,
    })
}

/// The effect a spell of `MAGIC_TYPE` shows where it is cast.
pub fn magic(kind: i32) -> Option<&'static str> {
    Some(match kind {
        1 => "SF_FireBallThrow",
        2 => "SF_FireBallThrowPU",
        3 => "SF_FireBallThrowPU2",
        4 => "SF_LightningBolt",
        5 => "SF_LightningBoltPUOne",
        6 => "SF_LightningBoltPUTwo",
        7 => "SF_BeamExplosionSingle",
        8 => "SF_BeamExplosionMany",
        9 => "SF_BeamExplosionLoads",
        10 => "SF_HealChakra",
        11 => "SF_HealChakraPU",
        12 => "SF_TeleportVortex",
        13 => "SF_Forest",
        14 | 15 => "SF_Food",
        16 => "SF_Water",
        17 => "SF_LightningStorm",
        19 => "SF_DefenseSphere",
        20 => "SF_PhysicalShieldFX",
        21 => "SF_Wood",
        22 => "SF_Water",
        23 => "SF_WaterPU1",
        24 => "SF_FlockFlyingCastGood",
        25 => "SF_FlockGroundDust",
        26 => "SF_CreatureSpellFreeze",
        34 => "SF_CreatureSpellCompassion",
        41 => "SF_CreatureSpellItch",
        27..=43 => "SF_CreatureSpellGeneric",
        _ => return None,
    })
}

/// The effect a one-shot miracle of `SPELL_SEED_TYPE` shows where it lands.
pub fn miracle(kind: i32) -> Option<&'static str> {
    Some(match kind {
        0 => "SF_LightningStorm",
        1 => "SF_Forest",
        2 => "SF_FireBallThrow",
        3 => "SF_Food",
        4 => "SF_DefenseSphere",
        5 => "SF_PhysicalShieldFX",
        6 => "SF_LightningBolt",
        7 => "SF_HealChakra",
        8 => "SF_Wood",
        9 => "SF_Water",
        10 => "SF_FlockFlyingCastGood",
        11 => "SF_FlockGroundDust",
        12 => "SF_CreatureSpellFreeze",
        20 => "SF_CreatureSpellCompassion",
        27 => "SF_CreatureSpellItch",
        13..=31 => "SF_CreatureSpellGeneric",
        _ => return None,
    })
}

/// Whether casting a miracle is a kind deed (1), a cruel one (-1) or neither.
pub fn miracle_goodness(kind: i32) -> f32 {
    match kind {
        // Lightning, fire and the storm.
        0 | 2 | 6 => -1.0,
        // Forests, shields, food, healing, wood and water.
        1 | 3..=5 | 7..=9 => 1.0,
        _ => 0.0,
    }
}

/// The effect a one-shot miracle of `SPELL_SEED_TYPE` shows while the hand
/// holds it.
pub fn miracle_in_hand(kind: i32) -> Option<&'static str> {
    Some(match kind {
        0 => "SF_LightningStormInHand",
        2 => "SF_FireBallInHand",
        3 => "SF_FoodInHand",
        4 => "SF_DefenseSphereInHand",
        6 => "SF_LightningBoltInHand",
        7 => "SF_HealChakraInHand",
        9 => "SF_WaterInHand",
        28 => "SF_TeleportInHand",
        _ => return None,
    })
}

/// The effect file called `name`, as one of the tables above names it.
pub fn file_named(name: &str) -> Option<&'static str> {
    let tables: [fn(i32) -> Option<&'static str>; 4] =
        [spot_visual, magic, miracle, miracle_in_hand];
    tables
        .iter()
        .flat_map(|table| (-1..=256).filter_map(table))
        .find(|file| *file == name)
}
