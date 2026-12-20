//! Allocation and CPU comparison for immutable tail updates and path planning. Run `cargo bench
//! -p pointer-gesture-rendering --bench trace_updates`; this is not a UI latency claim.
use pointer_gesture_rendering::{CornerStyle, Direction, OverlayTrace, Point, live_trace};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
struct CountAlloc;
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for CountAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: CountAlloc = CountAlloc;
fn measure<T>(iterations: usize, mut update: impl FnMut(usize) -> T) -> (u128, usize) {
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    let started = Instant::now();
    for i in 0..iterations {
        black_box(update(black_box(i)));
    }
    (
        started.elapsed().as_nanos() / iterations as u128,
        (ALLOCATIONS.load(Ordering::Relaxed) - before) / iterations,
    )
}
fn main() {
    for count in [4, 64, 4096] {
        let directions: Vec<_> = (0..count)
            .map(|i| {
                if i % 2 == 0 {
                    Direction::Right
                } else {
                    Direction::Down
                }
            })
            .collect();
        let points: Vec<_> = (0..=count)
            .map(|i| Point {
                x: i as f64,
                y: i as f64,
            })
            .collect();
        let original = OverlayTrace::new(&directions, &points, None).unwrap();
        let tail = |i| {
            Some(Point {
                x: i as f64,
                y: i as f64,
            })
        };
        let mut copies = Vec::new();
        let mut shared = Vec::new();
        for _ in 0..3 {
            copies.push(measure(20_000, |i| {
                OverlayTrace::new(black_box(&directions), black_box(&points), tail(i)).unwrap()
            }));
            shared.push(measure(20_000, |i| {
                black_box(&original).with_tail(tail(i)).unwrap()
            }));
        }
        copies.sort();
        shared.sort();
        println!(
            "{{\"directions\":{count},\"iterations\":20000,\"copy_ns\":{},\"shared_ns\":{},\"copy_allocations\":{},\"shared_allocations\":{}}}",
            copies[1].0, shared[1].0, copies[1].1, shared[1].1
        );
        assert_eq!(copies[1].1, 2);
        assert_eq!(shared[1].1, 0);

        let origin = Point { x: 400., y: -300. };
        let style = CornerStyle::default();
        let materialized = measure(1_000, |_| {
            let translated: Vec<_> = black_box(&points)
                .iter()
                .map(|point| Point {
                    x: point.x - origin.x,
                    y: point.y - origin.y,
                })
                .collect();
            live_trace(black_box(&directions), &translated, None, style).unwrap()
        });
        let relative = measure(1_000, |_| {
            black_box(&original)
                .path_relative_to(origin, style)
                .unwrap()
        });
        let unchanged = measure(1_000, |_| black_box(&original).path(style).unwrap());
        println!(
            "{{\"directions\":{count},\"iterations\":1000,\"materialized_path_allocations\":{},\"relative_path_allocations\":{},\"untranslated_path_allocations\":{}}}",
            materialized.1, relative.1, unchanged.1
        );
        assert_eq!(relative.1, unchanged.1);
        assert_eq!(materialized.1, relative.1 + 1);
    }
}
