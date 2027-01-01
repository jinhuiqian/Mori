use super::{
    video_queue::{Queue, BACKLOG, DROP, FENCE},
    video_timing::{self as video, RateControl},
};

#[test]
fn suspension_is_an_ordering_barrier_even_with_a_full_control_backlog() {
    let mut q = Queue::new(6, 1 << 20, 65_000);
    for n in 0..64 {
        assert_eq!(q.offer(7, n, 4, false, n) as u8, n as u8);
    }
    assert_eq!(q.offer(7, 64, 4, false, 64) as u8, BACKLOG);
    assert_eq!(q.suspend(65) as u8, FENCE);
    assert_eq!(q.suspend(66) as u8, FENCE);
    assert_eq!(q.retired(), 0);
    for n in 0..64 {
        assert_eq!(q.pop(), n);
    }
    assert_eq!(q.pop(), i32::from(FENCE));
    assert_eq!(q.pop(), -1);
    assert_eq!(q.offer(3, 68, 8, false, 68) as u8, DROP);
}

#[test]
fn suspension_retires_frames_and_editor_state_but_allows_telemetry() {
    let mut q = Queue::new(6, 1 << 20, 65_000);
    for (i, kind) in [0, 1, 2, 4, 3, 5, 6, 7].into_iter().enumerate() {
        assert_eq!(q.offer(kind, i as i64, 8, false, i as i64) as u8, i as u8);
    }
    let result = q.suspend(10);
    assert_eq!(result >> 32, 2);
    assert_eq!(q.retired(), 0b01111110);
    assert_eq!(
        [q.pop(), q.pop(), q.pop(), q.pop()],
        [0, 7, i32::from(FENCE), -1]
    );
}

#[test]
fn adaptive_rate_preserves_feedback_thresholds_and_bitrate_ceiling() {
    let mut control = RateControl::default();
    assert_eq!(control.feedback(180, 60.), 0);
    assert_eq!(control.feedback(181, 4.99), 0);
    for _ in 0..3 {
        assert_eq!(control.feedback(181, 5.), 0);
    }
    assert_eq!(control.feedback(181, 5.), 12_000_000);
    let nominal = 24_000_000;
    assert_eq!(control.evaluate(true, 31, 0, nominal, nominal), 0);
    assert_eq!(control.evaluate(true, 30, 1, nominal, nominal), 18_000_000);
    for _ in 0..14 {
        assert_eq!(control.evaluate(true, 7, 1, 23_000_000, nominal), 0);
    }
    assert_eq!(control.evaluate(true, 7, 1, 23_000_000, nominal), nominal);
    for _ in 0..3 {
        assert_eq!(control.evaluate(false, 31, 1, nominal, nominal), 0);
    }
    assert_eq!(control.evaluate(true, 31, 1, 9_000_000, nominal), 8_000_000);
}

#[test]
fn candidates_stay_aligned_and_frame_budget_matches_android_codec_bounds() {
    let unpack = |value: i64| (value >> 32, value as i32);
    assert_eq!(
        unpack(video::candidate(2, 0, 1440, 3200, 16, 16)),
        (864, 1920)
    );
    assert_eq!(
        unpack(video::candidate(2, 1, 1440, 3200, 16, 16)),
        (576, 1280)
    );
    assert_eq!(video::candidate(2, 2, 1440, 3200, 16, 16), 0);
    assert_eq!(
        unpack(video::rate(2, 864, 1920, 120, 120., 500_000, 30_000_000)),
        (120, 24_000_000)
    );
    assert_eq!(
        unpack(video::rate(1, 1440, 3200, 120, 120., 500_000, 30_000_000)),
        (45, 30_000_000)
    );
    assert_eq!(
        unpack(video::rate(3, 1080, 1920, 60, 29.5, 1, 40_000_000)),
        (30, 24_000_000)
    );
    assert_eq!(video::rate(1, 1440, 3200, 120, f64::NAN, 5_000, 25_000), 0);
}
