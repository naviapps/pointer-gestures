use super::MacosOverlayStyle;
use pointer_gesture_rendering::{
    Bounds, CornerStyle, OverlayState, OverlayTrace, OverlayUpdate, Path, Point,
};

#[derive(Clone, Default, PartialEq)]
pub(super) struct Input {
    pub(super) trace: Option<OverlayTrace>,
    pub(super) discard: bool,
}

pub(super) struct Paint {
    pub(super) path: Option<Path>,
    pub(super) style: MacosOverlayStyle,
    pub(super) flush: bool,
}

pub(super) struct Presentation {
    viewport: Bounds,
    style: MacosOverlayStyle,
    reducer: OverlayState,
    input: Input,
    pub(super) deadline: Option<u64>,
}

impl Presentation {
    pub(super) fn new(
        viewport: Bounds,
        style: MacosOverlayStyle,
        input: &Input,
        now: u64,
    ) -> (Self, Paint) {
        let input = filtered(input, viewport, style.line_width);
        let presentation = Self {
            viewport,
            style,
            reducer: OverlayState::new(style.timing(), input.trace.clone(), now),
            input,
            deadline: None,
        };
        let paint = presentation.paint(presentation.input.trace.as_ref(), false);
        (presentation, paint)
    }

    pub(super) fn update(&mut self, input: &Input, now: u64) -> Option<Paint> {
        let input = filtered(input, self.viewport, self.style.line_width);
        let update = self.submit(input, now)?;
        self.apply(update, false)
    }

    pub(super) fn configure(
        &mut self,
        style: MacosOverlayStyle,
        input: &Input,
        now: u64,
    ) -> Option<Paint> {
        if self.style == style {
            return None;
        }
        let repaint = self.style.rgba() != style.rgba()
            || self.style.line_width != style.line_width
            || self.style.corner_radius_scale != style.corner_radius_scale;
        self.style = style;
        let configured = self.reducer.reconfigure(style.timing(), now);
        let input = filtered(input, self.viewport, self.style.line_width);
        let update = if let Some(mut update) = self.submit(input, now) {
            update.changed |= configured.changed;
            update
        } else {
            configured
        };
        self.apply(update, repaint)
    }

    pub(super) fn tick(&mut self, now: u64) -> Option<Paint> {
        if !self.deadline.is_some_and(|deadline| deadline <= now) {
            return None;
        }
        let update = self.reducer.tick(now);
        self.apply(update, false)
    }

    fn submit(&mut self, input: Input, now: u64) -> Option<OverlayUpdate> {
        if self.input == input {
            return None;
        }
        self.input = input;
        Some(if self.input.discard {
            self.reducer.clear(now)
        } else {
            self.reducer.update(self.input.trace.clone(), now)
        })
    }

    fn apply(&mut self, update: OverlayUpdate, repaint: bool) -> Option<Paint> {
        self.deadline = update.deadline_ns;
        (update.changed || repaint).then(|| {
            let final_frame = self.input.trace.is_none()
                && update.trace.is_some()
                && update.changed
                && update.deadline_ns.is_some();
            self.paint(update.trace.as_ref(), final_frame)
        })
    }

    fn paint(&self, trace: Option<&OverlayTrace>, flush: bool) -> Paint {
        let style = CornerStyle {
            radius_scale: self.style.corner_radius_scale,
        };
        let origin = Point {
            x: self.viewport.min_x,
            y: self.viewport.min_y,
        };
        Paint {
            path: trace
                .filter(|trace| trace.intersects(self.viewport, self.style.line_width))
                .and_then(|trace| trace.path_relative_to(origin, style).ok()),
            style: self.style,
            flush,
        }
    }
}

fn filtered(input: &Input, viewport: Bounds, line_width: f64) -> Input {
    Input {
        trace: input
            .trace
            .as_ref()
            .filter(|trace| trace.intersects(viewport, line_width))
            .cloned(),
        discard: input.discard,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pointer_gesture_rendering::{Command, Direction};

    fn trace(x: f64, y: f64, end: f64) -> OverlayTrace {
        OverlayTrace::new(
            &[Direction::Right],
            &[Point { x, y }, Point { x: end, y }],
            None,
        )
        .unwrap()
    }

    fn style() -> MacosOverlayStyle {
        MacosOverlayStyle {
            red: 1.0,
            green: 0.0,
            blue: 0.0,
            alpha: 0.5,
            line_width: 4.0,
            corner_radius_scale: 1.0,
            interval_seconds: 0.01,
            maximum_point_lag: 10.0,
        }
    }

    #[test]
    fn display_local_projection_and_style_changes_keep_the_presentation() {
        let viewport = Bounds {
            min_x: -100.0,
            min_y: -50.0,
            max_x: 0.0,
            max_y: 50.0,
        };
        let input = Input {
            trace: Some(trace(-80.0, -45.0, -40.0)),
            discard: false,
        };
        let (mut presentation, first) = Presentation::new(viewport, style(), &input, 0);
        let path = first.path.unwrap();
        assert_eq!(
            path.commands.first(),
            Some(&Command::Move(Point { x: 20.0, y: 5.0 }))
        );
        assert!(presentation.update(&input, 0).is_none());
        let next_style = MacosOverlayStyle {
            green: 1.0,
            ..style()
        };
        let next = presentation.configure(next_style, &input, 0).unwrap();
        assert_eq!(next.style.green, 1.0);
        assert_eq!(next.path, Some(path));
        let outside = Input {
            trace: Some(trace(40.0, 0.0, 60.0)),
            discard: false,
        };
        let paint = presentation.update(&outside, 30_000_000).unwrap();
        assert!(paint.path.is_none());
    }

    #[test]
    fn final_visible_update_flushes_and_discard_cancels_pending_hide() {
        let viewport = Bounds {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 100.0,
            max_y: 100.0,
        };
        let input = Input {
            trace: Some(trace(10.0, 10.0, 30.0)),
            discard: false,
        };
        let (mut presentation, _) = Presentation::new(viewport, style(), &input, 0);
        let latest = Input {
            trace: Some(trace(10.0, 10.0, 35.0)),
            discard: false,
        };
        assert!(presentation.update(&latest, 100).is_none());
        let final_frame = presentation.update(&Input::default(), 200).unwrap();
        assert!(final_frame.flush);
        assert_eq!(
            final_frame.path.unwrap().commands.last(),
            Some(&Command::Line(Point { x: 35.0, y: 10.0 }))
        );
        let deadline = presentation.deadline.unwrap();
        assert!(presentation.tick(deadline - 1).is_none());
        let discard = Input {
            trace: None,
            discard: true,
        };
        let clear = presentation.update(&discard, deadline - 1).unwrap();
        assert!(clear.path.is_none() && !clear.flush);
        assert!(presentation.tick(deadline).is_none());
        assert!(presentation.deadline.is_none());
    }
}
