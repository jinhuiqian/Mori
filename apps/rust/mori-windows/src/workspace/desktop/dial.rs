//! Shared 24-hour clock geometry. Both task editors use the outer ring
//! for 1–12 and the inner ring for midnight and 13–23.
#[derive(Clone, Copy, Default)]
pub(super) struct Dial {
    pub center: (f32, f32),
    pub radius: f32,
    pub inner: f32,
    pub outer: f32,
    pub outer_midnight: bool,
}
impl Dial {
    pub fn point(self, value: i32, minutes: bool) -> (f32, f32) {
        let inner = !minutes && (value > 12 || value == if self.outer_midnight { 12 } else { 0 });
        let angle = value as f32 * std::f32::consts::TAU / if minutes { 60. } else { 12. };
        let distance = if inner { self.inner } else { self.outer };
        (
            self.center.0 + angle.sin() * distance,
            self.center.1 - angle.cos() * distance,
        )
    }
    pub fn draw_hand(
        self,
        canvas: &mut crate::graphics::Canvas,
        hand: (f32, f32),
        minutes: bool,
        ink: u32,
    ) {
        let (x, y) = self.center;
        let (dx, dy) = (hand.0 - x, hand.1 - y);
        let d = dx.hypot(dy);
        if !minutes && d > self.inner + 6. {
            // Leave a break in the hand behind the other hour on this ray.
            // Both 9 and 21 must be legible on short screens.
            let at = |r: f32| (x + dx * r / d, y + dy * r / d);
            let margin = (self.radius * 0.108).clamp(8., 12.);
            canvas.stroke(self.center, at(self.inner - margin), 1.8, ink);
            if d > self.inner + margin {
                canvas.stroke(at(self.inner + margin), hand, 1.8, ink);
            }
        } else {
            canvas.stroke(self.center, hand, 1.8, ink);
        }
    }
    pub fn select(self, point: (f32, f32), minutes: bool, tracking: bool) -> Option<i32> {
        let (dx, dy) = (point.0 - self.center.0, point.1 - self.center.1);
        let distance = dx.hypot(dy);
        if self.radius <= 0. || distance < 5. || (!tracking && distance > self.radius + 5.) {
            return None;
        }
        let turn = dx.atan2(-dy) / std::f32::consts::TAU;
        if minutes {
            return Some(((turn * 60.).round() as i32).rem_euclid(60));
        }
        let hour = ((turn * 12.).round() as i32).rem_euclid(12);
        let inner = distance < (self.inner + self.outer) * 0.5;
        Some(if hour == 0 {
            if inner == self.outer_midnight {
                12
            } else {
                0
            }
        } else if inner {
            hour + 12
        } else {
            hour
        })
    }
}

#[test]
fn clock_hands_match_all_labels_and_minutes_on_both_faces() {
    for outer_midnight in [true, false] {
        let dial = Dial {
            center: (144., 202.),
            radius: 122.,
            outer: 94.,
            inner: 66.,
            outer_midnight,
        };
        for minutes in [false, true] {
            for tick in 0..if minutes { 60 } else { 24 } {
                assert_eq!(
                    dial.select(dial.point(tick, minutes), minutes, false),
                    Some(tick)
                );
            }
        }
        assert_eq!(dial.select(dial.center, false, false), None);
        assert_eq!(dial.select((144., 15.), false, false), None);
        assert_eq!(dial.select((144., 15.), true, true), Some(0));
    }
}
