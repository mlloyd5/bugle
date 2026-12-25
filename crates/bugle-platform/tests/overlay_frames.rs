//! The selection and picker overlays must cover the screen they are made for
//! wherever it is in the arrangement. The windows are made, never shown, so
//! this runs without a second display.

#[cfg(target_os = "macos")]
fn main() {
    use bugle_core::Rect;
    for screen in [
        Rect::new(0.0, 0.0, 1920.0, 1080.0),
        // To the right of the primary, to the left, above and below it.
        Rect::new(1920.0, 300.0, 1440.0, 900.0),
        Rect::new(-1440.0, -120.0, 1440.0, 900.0),
        Rect::new(200.0, 1080.0, 2560.0, 1440.0),
        Rect::new(0.0, -1117.0, 1728.0, 1117.0),
    ] {
        assert_eq!(bugle_platform::fixture_overlay_frame(screen), screen, "the overlay does not cover its screen");
    }
    println!("overlay_frames: ok");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
