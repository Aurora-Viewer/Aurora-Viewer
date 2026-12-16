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

    let tracker = aurora_vtuber::Tracker::start(source, aurora_vtuber::Parts::default(), true);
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
