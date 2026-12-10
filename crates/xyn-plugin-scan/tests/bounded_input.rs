use proptest::prelude::*;
use xyn_plugin_scan::{
    discovery::{ModuleInfoError, decode_moduleinfo},
    state::{Invalid, MAX_STATE_BYTES, Snapshot},
};

fn cases() -> ProptestConfig {
    let mut config = ProptestConfig::with_source_file(file!());
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = 32;
    }
    config
}

proptest! {
    #![proptest_config(cases())]
    #[test]
    fn state_is_bounded_and_bad_data_is_typed(bytes in prop::collection::vec(any::<u8>(), 0..2048),
        version in 0u32..8, count in 0usize..16,
    ) {
        let generated = serde_json::to_vec(&serde_json::json!({"version":version,"entries":vec![0;count]})).unwrap();
        for bytes in [&bytes,&generated] {
            let usage = allocation_counter::measure(|| match Snapshot::decode(bytes) {
                Ok(snapshot) => assert!(snapshot.entries.len() <= bytes.len()),
                Err(Invalid::Malformed | Invalid::Version(_) | Invalid::InvalidEntry) => {}
                Err(Invalid::TooLarge) => panic!("short state rejected as oversized"),
            });
            prop_assert!(usage.bytes_max < 4 * 1024 * 1024);
        }
    }

    #[test]
    fn moduleinfo_is_bounded_and_bad_data_is_typed(bytes in prop::collection::vec(any::<u8>(), 0..2048),
        limit in 0u64..2048,
    ) {
        let usage = allocation_counter::measure(|| match decode_moduleinfo(&bytes,limit) {
            Ok(parsed) => assert!(parsed.is_object() && bytes.len() as u64 <= limit),
            Err(ModuleInfoError::TooLarge) => assert!(bytes.len() as u64 > limit),
            Err(ModuleInfoError::Invalid) => assert!(bytes.len() as u64 <= limit),
        });
        prop_assert!(usage.bytes_max < 4 * 1024 * 1024);
    }
}

#[test]
fn oversized_scanner_inputs_fail_before_allocating() {
    let bytes = vec![b' '; MAX_STATE_BYTES + 1];
    let usage = allocation_counter::measure(|| {
        assert_eq!(Snapshot::decode(&bytes), Err(Invalid::TooLarge));
        assert_eq!(
            decode_moduleinfo(&bytes, MAX_STATE_BYTES as u64),
            Err(ModuleInfoError::TooLarge)
        );
    });
    assert_eq!(usage.count_total, 0);
}
