use super::*;

const NOW: i64 = 1_800_000_000_000;
const AGE: i64 = 30 * 24 * 60 * 60 * 1000;
const LIMIT: i64 = 20 * 1024 * 1024 - 4096;

#[test]
fn todo_field_and_detail_masks_preserve_actor_and_delete_precedence() {
    let mut data = [
        5,
        1,
        4,
        0,
        2,
        11,
        10,
        18,
        19,
        80,
        80,
        1 | 4,
        0,
        1 | 8,
        0,
        0,
        0,
        8,
        0,
    ];
    assert_eq!(todo_merge(&mut data), 5);
    assert_eq!(
        &data[..5],
        &[0b0101, TODO_DELETE, TODO_DELETE, TODO_INSERT, TODO_INSERT]
    );
    let mut conflict = [2, 1, 1, 2, 3, 3, 0];
    let before = conflict;
    assert_eq!(todo_merge(&mut conflict), TODO_KIND);
    assert_eq!(conflict, before);
}

#[test]
fn invalid_todo_metadata_does_not_partially_mutate_input() {
    for mut bad in [
        vec![],
        vec![-1],
        vec![2, 1, 0],
        vec![0, 0],
        vec![1, 1, 15],
        vec![1, 1, 1, 0, 1],
        vec![1, 1, 1, 1, 2],
        vec![1, 16, 0],
        vec![1, 1, 1, 0, i64::MAX],
    ] {
        let before = bad.clone();
        assert_eq!(todo_merge(&mut bad), INVALID);
        assert_eq!(bad, before)
    }
}

#[test]
fn todo_thousands_of_mixed_registers_match_ordered_pairs() {
    let mut data = vec![1024];
    let mut expected = vec![];
    for n in 0..1024 {
        data.extend([1, 14]);
        let mut mask = 0;
        for i in 0..14 {
            let left = (1 + (n + 11 * i) % 5, (n + i) % 2);
            let right = (1 + (3 * n + 7 * i) % 5, (n + 3 * i + 1) % 2);
            data.extend([2 * left.0 + left.1, 2 * right.0 + right.1]);
            if right > left {
                mask |= 1 << i
            }
        }
        expected.push(mask)
    }
    assert_eq!(todo_merge(&mut data), 1024);
    assert_eq!(&data[..1024], &expected);
}

fn head(x: i64, y: i64) -> [i64; 10] {
    [x, y, 0, 0, 0, 0, 0, 0, 1, 0]
}

#[test]
fn clipboard_delete_clear_and_concurrent_secret_rules() {
    let mut data = head(4, 6).to_vec();
    data.extend(head(4, 7));
    // The remote has observed the local dot then deleted it.
    data.extend([4, 0, NOW, 0, 0, 100, 0, 0, 0, 0, 0, 0]);
    // A protected local copy does not leak or take the peer's metadata.
    data.extend([2, 3, NOW, 0, 1, 100, 2, 7, NOW, 1, 0, 100]);
    assert_eq!(clipboard_merge(&mut data, NOW), 1);
    assert_eq!(&data[..10], &head(4, 7));
    assert_eq!(&data[10..15], &[1, 0, 2, 3, 1]);

    let mut cleared = head(7, 2).to_vec();
    cleared[2] = 7;
    cleared[3] = 1;
    cleared.extend(head(20, 1));
    // Local clear covered only [7,2]. The remote phone independently
    // created dot 13 before receiving the clear. Dot 6 was already observed.
    cleared.extend([0, 0, 0, 0, 0, 0, 6, 0, NOW, 0, 0, 130]);
    cleared.extend([0, 0, 0, 0, 0, 0, 13, 1, NOW, 0, 0, 130]);
    cleared.extend([0, 0, 0, 0, 0, 0, 14, 0, NOW, 0, 1, 130]);
    assert_eq!(clipboard_merge(&mut cleared, NOW), 1);
    assert_eq!(&cleared[10..15], &[1, 1, 13, 0, 0]);
    assert_eq!(&cleared[..4], &[20, 2, 7, 1]);
}

#[test]
fn clipboard_recording_and_sensitive_switches_are_local() {
    let mut both = head(1, 1).to_vec();
    both[8] = 0;
    both[9] = 0;
    both.extend([3, 5, 0, 0, 4, 1, 5, 1, 1, 1]);
    assert_eq!(clipboard_merge(&mut both, NOW), 0);
    assert_eq!(&both[..10], &[3, 5, 0, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn prune_honors_strict_age_boundary_byte_prefix_and_ordinal_ties() {
    let mut age = [NOW - AGE, 2, NOW - AGE + 1, 2, NOW, 2, NOW, 2];
    assert_eq!(clipboard_prune(&mut age, NOW), 3);
    assert_eq!(&age[..3], &[2, 3, 1]);
    let mut bytes = [NOW - 2, 1, NOW, 100, NOW - 1, LIMIT - 99];
    assert_eq!(clipboard_prune(&mut bytes, NOW), 1);
    assert_eq!(bytes[0], 1);
    let mut max = vec![];
    for i in 0..1001 {
        max.extend([NOW + i, 1024])
    }
    assert_eq!(clipboard_prune(&mut max, NOW + 1000), 1000);
    assert_eq!(max[0], 1000);
    assert_eq!(max[999], 1);
}

#[test]
fn invalid_clipboard_metadata_does_not_overwrite_existing_state() {
    let mut header = head(4, 8).to_vec();
    header.extend(head(4, 8));
    for suffix in [
        vec![0],
        vec![0; 12],
        vec![5, 6, NOW, 1, 0, 100, 0, 0, 0, 0, 0, 0],
        vec![4, 1, NOW, 1, 7, 100, 0, 0, 0, 0, 0, 0],
        vec![4, 1, NOW, 1, 1, 0, 0, 0, 0, 0, 0, 0],
    ] {
        let mut data = header.clone();
        data.extend(suffix);
        let before = data.clone();
        assert_eq!(clipboard_merge(&mut data, NOW), INVALID);
        assert_eq!(data, before)
    }
    let mut invalid = vec![i64::MAX, 10, NOW, -1];
    let before = invalid.clone();
    assert_eq!(clipboard_prune(&mut invalid, NOW), INVALID);
    assert_eq!(invalid, before);
}

#[test]
fn clipboard_both_owners_can_contribute_their_full_capacity() {
    let mut bytes = head(1000, 0).to_vec();
    bytes.extend(head(0, 1000));
    for n in 1..=1000 {
        bytes.extend([n, 0, NOW + n, 0, 0, 100, 0, 0, 0, 0, 0, 0]);
        bytes.extend([0, 0, 0, 0, 0, 0, 0, n, NOW + n + 1000, 1, 0, 100]);
    }
    assert_eq!(bytes.len(), MAX_CLIPBOARD_WORDS);
    assert_eq!(clipboard_merge(&mut bytes, NOW + 2000), 1000);
    for n in 0..1000 {
        let pos = 10 + n * 5;
        assert_eq!(
            &bytes[pos..pos + 5],
            &[1999 - 2 * n as i64, 1, 0, 1000 - n as i64, 0]
        );
    }
}
