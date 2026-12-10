use xyn_midi_file::{Error, MAX_EVENTS, MAX_TRACKS, Meter, Note, Tempo, Track, read, write};

fn fixture(format: u16, ppq: u16, tracks: &[&[u8]]) -> Vec<u8> {
    let mut bytes = b"MThd\x00\x00\x00\x06".to_vec();
    bytes.extend(format.to_be_bytes());
    bytes.extend((tracks.len() as u16).to_be_bytes());
    bytes.extend(ppq.to_be_bytes());
    for &track in tracks {
        bytes.extend(b"MTrk");
        bytes.extend((track.len() as u32).to_be_bytes());
        bytes.extend(track);
    }
    bytes
}

const END: &[u8] = &[0, 0xff, 0x2f, 0];

#[test]
fn type_zero_rescales_endpoints_and_pairs_overlaps_fifo() {
    let track = [
        1, 0x92, 60, 90, // tick 1, rounds 0.5 up to 1
        1, 60, 50, // running status at tick 2, also rounds to 1
        1, 0x82, 60, 32, // tick 3 rounds to 2, closes the first note
        2, 0x92, 60, 0, // tick 5 rounds to 3, zero velocity closes the second
        0, 0xff, 0x2f, 0,
    ];
    let result = read(&fixture(0, 1920, &[&track])).unwrap();
    assert_eq!(
        result[0].notes,
        [
            Note {
                start: 1,
                length: 1,
                channel: 2,
                pitch: 60,
                velocity: 90
            },
            Note {
                start: 1,
                length: 2,
                channel: 2,
                pitch: 60,
                velocity: 50
            },
        ]
    );
}

#[test]
fn type_one_imports_and_exports_note_tempo_and_meter_tracks() {
    let conductor = [
        0, 0xff, 0x51, 3, 0x07, 0xa1, 0x20, // 500000 us/qn
        96, 0xff, 0x58, 4, 7, 3, 24, 8, // 7/8
        0, 0xff, 0x2f, 0,
    ];
    let instruments = [
        48, 0x90, 60, 120, 0, 0x91, 60, 80, // same pitch, separate channel
        48, 0x81, 60, 0, 48, 0x80, 60, 64, 0, 0x90, 62, 64, 0, 0x80, 62,
        64, // zero-length note
        0, 0xff, 0x2f, 0,
    ];
    let tracks = read(&fixture(1, 96, &[&conductor, &instruments])).unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(
        tracks[0].tempos,
        [Tempo {
            tick: 0,
            micros_per_quarter: 500_000
        }]
    );
    assert_eq!(
        tracks[0].meters,
        [Meter {
            tick: 960,
            numerator: 7,
            denominator_power: 3,
            clocks_per_click: 24,
            thirty_seconds_per_quarter: 8,
        }]
    );
    assert_eq!(
        tracks[1].notes,
        [
            Note {
                start: 480,
                length: 480,
                channel: 1,
                pitch: 60,
                velocity: 80
            },
            Note {
                start: 480,
                length: 960,
                channel: 0,
                pitch: 60,
                velocity: 120
            },
            Note {
                start: 1440,
                length: 0,
                channel: 0,
                pitch: 62,
                velocity: 64
            },
        ]
    );
    let output = write(&tracks).unwrap();
    assert_eq!(&output[8..14], &[0, 1, 0, 2, 3, 192]);
    assert_eq!(read(&output).unwrap(), tracks);
}

#[test]
fn rejects_bad_status_overlong_delta_truncation_and_bad_headers() {
    for raw in [
        fixture(0, 960, &[&[0, 60, 90, 0, 0xff, 0x2f, 0]]), // no initial status
        fixture(0, 960, &[&[0x80, 0x80, 0x80, 0x80, 0, 0xff, 0x2f, 0]]),
        fixture(
            0,
            960,
            &[&[0, 0x90, 60, 33, 0, 0xff, 1, 0, 0, 60, 0, 0, 0xff, 0x2f, 0]],
        ), // status cleared by meta
    ] {
        assert!(matches!(read(&raw), Err(Error::Syntax(_))));
    }
    let mut raw = fixture(0, 960, &[END]);
    raw.pop();
    assert!(matches!(read(&raw), Err(Error::Truncated(_))));
    assert!(matches!(
        read(&fixture(0, 960, &[&[0, 0x90, 60, 40]])),
        Err(Error::Truncated(_))
    ));
    assert!(matches!(
        read(&fixture(0, 0, &[END])),
        Err(Error::Malformed(_))
    ));
    assert!(matches!(
        read(&fixture(2, 960, &[END])),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        read(&fixture(1, 0xe728, &[END])),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        read(&fixture(1, 960, &vec![END; MAX_TRACKS + 1])),
        Err(Error::Limit(_))
    ));
}

#[test]
fn caps_even_valid_running_status_and_rejects_unrepresentable_export() {
    let mut data = vec![0, 0x90, 60, 0];
    for _ in 0..MAX_EVENTS {
        data.extend([0, 60, 0]);
    }
    data.extend(END);
    assert!(matches!(
        read(&fixture(0, 960, &[&data])),
        Err(Error::Limit("event count"))
    ));

    let note = Note {
        start: 0,
        length: 100,
        channel: 0,
        pitch: 60,
        velocity: 100,
    };
    let unsupported = Track {
        notes: vec![
            note,
            Note {
                start: 10,
                length: 10,
                ..note
            },
        ],
        ..Track::default()
    };
    assert!(matches!(
        write(&[unsupported]),
        Err(Error::UnrepresentableOverlap)
    ));
    let supported = Track {
        end_tick: Some(110),
        notes: vec![
            note,
            Note {
                start: 10,
                length: 100,
                ..note
            },
        ],
        ..Track::default()
    };
    assert_eq!(
        read(&write(std::slice::from_ref(&supported)).unwrap()).unwrap(),
        [supported]
    );
}

#[test]
fn end_of_track_preserves_trailing_rest_and_silent_tracks() {
    let music = [
        0, 0x90, 60, 100, 0x96, 0x40, 0x80, 60, 0, 0x87, 0x40, 0xff, 0x2f, 0,
    ];
    let silence = [0x9e, 0x00, 0xff, 0x2f, 0];
    let encoded = write(&read(&fixture(1, 960, &[&music, &silence])).unwrap()).unwrap();
    assert!(encoded.windows(5).any(|bytes| bytes == &music[9..]));
    assert!(encoded.ends_with(&silence));
}

#[test]
fn rejects_invalid_explicit_track_end() {
    let note = Note {
        start: 0,
        length: 5,
        channel: 0,
        pitch: 60,
        velocity: 100,
    };
    let early = Track {
        notes: vec![note],
        end_tick: Some(4),
        ..Track::default()
    };
    assert!(matches!(write(&[early]), Err(Error::Malformed(_))));
    let late = Track {
        end_tick: Some(1 << 28),
        ..Track::default()
    };
    assert!(matches!(write(&[late]), Err(Error::Limit(_))));
}

#[test]
fn truncated_tempo_and_meter_payloads_are_malformed() {
    for track in [
        &[0, 0xff, 0x51, 2, 1, 2, 0, 0xff, 0x2f, 0][..],
        &[0, 0xff, 0x58, 3, 4, 2, 24, 0, 0xff, 0x2f, 0][..],
    ] {
        assert!(matches!(
            read(&fixture(0, 960, &[track])),
            Err(Error::Malformed(_))
        ));
    }
}
