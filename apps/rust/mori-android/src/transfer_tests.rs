use crate::transfer::{
    Flow, Selection, BAD_RECEIPT, INVALID, NO_PROGRESS, PEER_CHANGED, PREFIX, READY, RESTART,
};

fn attempt(size: i64) -> Flow {
    Flow::from_words([size, 0, 0, 0, 0, 0]).unwrap()
}

#[test]
fn progress_is_monotone_through_the_one_gib_limit() {
    let size = crate::transfer::MAX_SIZE;
    let mut live = attempt(size);
    assert_eq!(live.upload_ready(true, 1), PREFIX);
    assert_eq!(live.prefix(true), READY);
    let mut clock = 0;
    let mut previous = 0;
    while live.words()[3] < size {
        let count = (size - live.words()[3]).min(65536) as i32;
        clock += 1;
        let percent = live.add(count, clock);
        if percent != NO_PROGRESS {
            assert!(percent >= previous && percent <= 100);
            previous = percent;
        }
    }
    assert_eq!(live.progress(), 100);
    assert_eq!(live.flushed(), READY);
    assert_eq!(live.receipt(true, true, size - 1), BAD_RECEIPT);
    assert_eq!(live.receipt(true, true, size), INVALID);
}

#[test]
fn explicit_restart_does_not_claim_legacy_resumability() {
    let mut live = attempt(40);
    assert_eq!(live.upload_ready(true, 39), PREFIX);
    assert_eq!(live.prefix(false), RESTART);
    assert_eq!(live.upload_ready(false, 39), READY);
    assert_eq!(live.progress(), 0);
    assert!(live.uncertain_legacy());
    assert_eq!(live.add(40, 300), 100);
    assert_eq!(live.flushed(), READY);
    assert_eq!(live.receipt(true, true, 40), READY);
    assert!(live.uncertain_legacy());
}

#[test]
fn a_verified_digest_does_not_override_an_owner_change() {
    let mut live = attempt(12);
    assert_eq!(live.fetch(true, 12), READY);
    assert_eq!(live.download_ready(false, true, 12), READY);
    assert_eq!(live.flushed(), READY);
    assert_eq!(live.verified(true, false), PEER_CHANGED);
    assert_eq!(live.verified(true, true), INVALID);
}

#[test]
fn deadlines_and_ties_survive_more_than_one_read_batch() {
    let mut state = Selection::default();
    for i in 0..130 {
        state.add(
            i,
            if i == 60 || i == 128 { 1 } else { 2 },
            99,
            100,
            100,
            100,
        );
    }
    let answer = state.result(100);
    assert_eq!(answer as u32, crate::transfer::TIED | 61);
    assert_eq!(answer >> 32, 1);
}
