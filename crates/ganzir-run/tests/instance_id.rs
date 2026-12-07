//! `InstanceId`: the seeded expansion is pinned, and ids are unique where
//! the instance-id contract says they are.
// design-basis:instance-id
#![allow(clippy::expect_used, reason = "tests")]

use ganzir_run::InstanceId;

/// Exact ids for fixed seeds. Replay derives an id from the seed it
/// recorded, so a change here breaks replay of every old recording: change
/// these only together with a migration, never to make a test pass.
///
/// Cross-checked against `rand_core` 0.10's default `seed_from_u64` on
/// `seed ^ 0x696E_7374_616E_6365`, then `uuid`'s `Builder::from_random_bytes`.
#[test]
fn from_seed_is_pinned_by_test_vectors() {
    let vectors = [
        (0, "c4cc7427-d71e-4f0d-8a1e-559508103b08"),
        (1, "da845e5e-d164-4b93-8e00-282dc400fdba"),
        (4, "2da4b00f-183e-4a6e-995f-168adecdcab4"),
        (u64::MAX, "d891c286-6fb7-428e-9e2a-c41795a53776"),
    ];
    for (seed, want) in vectors {
        assert_eq!(InstanceId::from_seed(seed).to_string(), want, "seed {seed}");
    }
}

#[test]
fn from_seed_is_a_version_4_id() {
    for seed in [0, 1, 4, u64::MAX] {
        let uuid = InstanceId::from_seed(seed).as_uuid();
        assert_eq!(uuid.get_version_num(), 4, "seed {seed}");
        assert_eq!(uuid.get_variant(), uuid::Variant::RFC4122, "seed {seed}");
    }
}

#[test]
fn the_same_seed_gives_the_same_id_and_different_seeds_different_ones() {
    assert_eq!(InstanceId::from_seed(9), InstanceId::from_seed(9));
    let ids: Vec<_> = (0..64).map(InstanceId::from_seed).collect();
    for (i, a) in ids.iter().enumerate() {
        for b in ids.iter().skip(i + 1) {
            assert_ne!(a, b);
        }
    }
}

#[test]
fn from_uuid_and_as_uuid_round_trip() {
    let uuid = InstanceId::from_seed(3).as_uuid();
    assert_eq!(InstanceId::from_uuid(uuid).as_uuid(), uuid);
    assert_eq!(InstanceId::from_uuid(uuid), InstanceId::from_seed(3));
}

#[test]
fn display_is_the_lowercase_hyphenated_form() {
    let id = InstanceId::from_seed(0);
    assert_eq!(id.to_string(), id.as_uuid().hyphenated().to_string());
    assert_eq!(id.to_string(), id.to_string().to_lowercase());
}

/// CI runs this with `cargo test -p ganzir-run --features random`.
#[cfg(feature = "random")]
#[test]
fn random_gives_a_different_version_4_id_each_time() {
    let a = InstanceId::random().expect("the OS generator");
    let b = InstanceId::random().expect("the OS generator");
    assert_ne!(a, b);
    assert_eq!(a.as_uuid().get_version_num(), 4);
}
