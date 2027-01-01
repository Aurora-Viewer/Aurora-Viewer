//! Media Foundation's reading of a video, as of a webcam, then the tracker
//! on what it reads: AURORA_VTUBER_TEST_VIDEO names a video of a face (the
//! test is skipped without it, as no video ships with the sources).

#[test]
#[cfg(windows)]
fn a_video_reads_upright_and_its_face_is_tracked() {
    let Some(path) = std::env::var_os("AURORA_VTUBER_TEST_VIDEO") else {
        eprintln!("AURORA_VTUBER_TEST_VIDEO not set: skipped");
        return;
    };
    let source = aurora_vtuber::Source::File(path.into());
    let mut reader = aurora_vtuber::capture::Reader::open(&source).expect("open");
    let (frame, _) = reader.read().expect("read").expect("a picture");
    println!("video {}×{}", frame.width, frame.height);
    let mut face = aurora_vtuber::face::Tracker::load().expect("models");
    let found = face.process(&frame).expect("run").expect("a face in the first picture");
    // upright: the forehead above the chin
    let l = &found.landmarks;
    assert!(l[aurora_vtuber::face::point::FOREHEAD].y < l[aurora_vtuber::face::point::CHIN].y);

    let tracker = aurora_vtuber::Tracker::start(source, aurora_vtuber::Parts::default(), true, false);
    let start = std::time::Instant::now();
    let mut tracked = tracker.latest();
    while start.elapsed() < std::time::Duration::from_secs(8) && (tracked.face.is_none() || tracked.body.is_none()) {
        std::thread::sleep(std::time::Duration::from_millis(100));
        tracked = tracker.latest();
    }
    println!("status {:?}, rates {:?}", tracker.status(), tracked.rates);
    assert!(tracked.face.is_some(), "the running tracker found no face");
    assert!(tracked.body.is_some(), "the running tracker found no body");
}

/// The rate the first webcam really gives, no picture kept:
/// AURORA_VTUBER_TEST_CAMERA=1 turns it on for about 5 seconds (the test is
/// skipped without it).
#[test]
#[cfg(windows)]
fn a_webcam_gives_its_pictures_at_a_steady_rate() {
    if std::env::var_os("AURORA_VTUBER_TEST_CAMERA").is_none() {
        eprintln!("AURORA_VTUBER_TEST_CAMERA not set: skipped");
        return;
    }
    let source = aurora_vtuber::Source::Camera(String::new());
    let mut reader = aurora_vtuber::capture::Reader::open(&source).expect("open");
    // (the exposure settles first)
    for _ in 0..15 {
        reader.read().expect("read");
    }
    let start = std::time::Instant::now();
    let (mut pictures, mut light) = (0u32, 0.0);
    while start.elapsed() < std::time::Duration::from_secs(4) {
        let (frame, _) = reader.read().expect("read").expect("a picture");
        pictures += 1;
        light = frame.rgb.iter().step_by(997).map(|&v| f64::from(v)).sum::<f64>() / frame.rgb.len().div_ceil(997) as f64;
    }
    let rate = f64::from(pictures) / start.elapsed().as_secs_f64();
    println!("{:?}: {rate:.1} pictures a second, mean light {light:.0} of 255", reader.size());
    assert!(rate > 4.0);
}

/// How many results a second each part gives on this PC:
/// AURORA_VTUBER_TEST_VIDEO as above.
#[test]
#[cfg(windows)]
fn each_part_keeps_up_with_the_pictures() {
    let Some(path) = std::env::var_os("AURORA_VTUBER_TEST_VIDEO") else {
        eprintln!("AURORA_VTUBER_TEST_VIDEO not set: skipped");
        return;
    };
    let tracker = aurora_vtuber::Tracker::start(
        aurora_vtuber::Source::File(path.into()),
        aurora_vtuber::Parts::default(),
        true,
        false,
    );
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_secs(3));
        println!("camera, face, body, hands: {:.1?}", tracker.latest().rates);
    }
    assert!(tracker.latest().rates.iter().all(|r| *r > 0.0));
}
