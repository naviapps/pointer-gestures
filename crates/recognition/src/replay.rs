//! Bounded replay sampling shared by native input adapters.
use crate::Point;

const MAX_REPLAY_POINTS: usize = 64;

/// Maximum number of replay steps, including the release of a complete gesture.
pub const MAX_REPLAY_STEPS: usize = MAX_REPLAY_POINTS + 1;

/// Button ownership requested for a replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayMode {
    /// Restore a press and its movement while leaving the button held.
    Open,
    /// Restore a complete press, movement and release.
    Complete,
    /// Release a previously restored press at one point.
    Release,
}

/// Pointer action to perform at a replay step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ReplayPhase {
    /// Restore the original button press.
    Down = 1,
    /// Replay movement while the button is held.
    Move = 2,
    /// Release the button.
    Up = 3,
}

/// One pointer action and its location before native event conversion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplayStep {
    /// Location in the input coordinate space.
    pub point: Point,
    /// Pointer action at the supplied location.
    pub phase: ReplayPhase,
}

/// Number of sampled replay points. Preserve both endpoints even for limits below two.
pub fn replay_point_count(count: usize, maximum: usize) -> usize {
    count.min(maximum.max(2))
}

/// Sample a retained path at evenly spaced indices, preserving origin and final
/// point. Integer arithmetic keeps indices exact even for very large input counts.
pub fn replay_samples(
    points: &[Point],
    maximum: usize,
) -> impl ExactSizeIterator<Item = Point> + Clone + '_ {
    let count = replay_point_count(points.len(), maximum);
    (0..count).map(move |index| {
        let source = if count == points.len() {
            index
        } else {
            (index as u128 * (points.len() - 1) as u128 / (count - 1) as u128) as usize
        };
        points[source]
    })
}

/// Collect the evenly spaced replay samples into an owned path.
pub fn replay_points(points: &[Point], maximum: usize) -> Vec<Point> {
    replay_samples(points, maximum).collect()
}

/// Plan a replay in native delivery order, with at most 64 coordinate samples.
/// A complete replay retains the final move before releasing at that location.
/// Empty input, a release without exactly one point, or nonfinite selected
/// coordinates produce no plan. A one-point complete replay is a click.
pub fn replay_plan(
    points: &[Point],
    mode: ReplayMode,
) -> Option<impl ExactSizeIterator<Item = ReplayStep> + '_> {
    let last = *points.last()?;
    if mode == ReplayMode::Release && points.len() != 1 {
        return None;
    }
    let mut samples = replay_samples(points, MAX_REPLAY_POINTS);
    if !samples.clone().all(Point::is_finite) {
        return None;
    }
    let sample_count = samples.len();
    let step_count = sample_count + usize::from(mode == ReplayMode::Complete);
    Some((0..step_count).map(move |index| {
        if mode == ReplayMode::Release || index == sample_count {
            ReplayStep {
                point: last,
                phase: ReplayPhase::Up,
            }
        } else {
            ReplayStep {
                point: samples.next().expect("one point per sampled step"),
                phase: if index == 0 {
                    ReplayPhase::Down
                } else {
                    ReplayPhase::Move
                },
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_sampling_keeps_endpoints_and_exact_spacing() {
        let path: Vec<_> = (0..100)
            .map(|x| Point {
                x: f64::from(x),
                y: 0.,
            })
            .collect();
        let sample = replay_points(&path, 4);
        assert_eq!(
            sample.iter().map(|p| p.x).collect::<Vec<_>>(),
            [0., 33., 66., 99.]
        );
        assert_eq!(replay_points(&path, 0), [path[0], path[99]]);
        assert_eq!(replay_points(&path[..1], 0), path[..1]);
        assert!(replay_points(&[], 64).is_empty());
        assert_eq!(replay_point_count(usize::MAX, usize::MAX), usize::MAX);
    }

    #[test]
    fn replay_modes_have_distinct_button_phases() {
        use ReplayMode::{Complete, Open, Release};
        use ReplayPhase::{Down, Move, Up};

        let first = Point { x: 2., y: 3. };
        let last = Point { x: 5., y: 7. };
        for (points, mode, expected) in [
            ([first].as_slice(), Open, [(Down, first)].as_slice()),
            (
                [first].as_slice(),
                Complete,
                [(Down, first), (Up, first)].as_slice(),
            ),
            ([first].as_slice(), Release, [(Up, first)].as_slice()),
            (
                [first, last].as_slice(),
                Open,
                [(Down, first), (Move, last)].as_slice(),
            ),
            (
                [first, last].as_slice(),
                Complete,
                [(Down, first), (Move, last), (Up, last)].as_slice(),
            ),
        ] {
            let plan = replay_plan(points, mode).unwrap();
            assert_eq!(plan.len(), expected.len());
            assert_eq!(
                plan.map(|step| (step.phase, step.point))
                    .collect::<Vec<_>>(),
                expected
            );
        }
        for mode in [Open, Complete, Release] {
            assert!(replay_plan(&[], mode).is_none());
        }
        assert!(replay_plan(&[first, last], Release).is_none());
    }

    #[test]
    fn replay_plan_bounds_samples_and_keeps_the_final_move_before_release() {
        let path: Vec<_> = (0..127)
            .map(|x| Point {
                x: f64::from(x),
                y: 0.,
            })
            .collect();
        let plan = replay_plan(&path, ReplayMode::Complete).unwrap();
        assert_eq!(plan.len(), MAX_REPLAY_STEPS);
        let steps: Vec<_> = plan.collect();
        assert_eq!(steps[0].phase, ReplayPhase::Down);
        for (index, step) in steps[1..64].iter().enumerate() {
            assert_eq!(step.phase, ReplayPhase::Move);
            assert_eq!(step.point, path[(index + 1) * 2]);
        }
        assert_eq!(steps[64].phase, ReplayPhase::Up);
        assert_eq!(steps[64].point, path[126]);
    }

    #[test]
    fn replay_plan_rejects_nonfinite_selected_points_before_exposing_steps() {
        let mut path = vec![Point::default(); 127];
        path[1].x = f64::NAN;
        assert!(replay_plan(&path, ReplayMode::Open).is_some());
        path[126].y = f64::INFINITY;
        assert!(replay_plan(&path, ReplayMode::Complete).is_none());
        assert!(replay_plan(&path[126..], ReplayMode::Release).is_none());
    }
}
