use pointer_gesture_rendering::{Direction, pattern};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let preview = pattern(
        &[Direction::Down, Direction::Right],
        96.0,
        64.0,
        8.0,
        3.0,
        true,
        1.0,
    )?;
    assert!(preview.path.is_finite());
    assert!(preview.arrowhead.is_some());
    println!("PointerGestures rendering-only Rust Git consumer passed");
    Ok(())
}
