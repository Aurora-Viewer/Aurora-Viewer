//! Plays a game file without the viewer and saves pictures of it, to check
//! the engine alone:
//! `cargo run --example frames -- <folder> <file.wad> <out>`

use aurora_doom::{Command, Game, HEIGHT, WIDTH, key};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

fn main() {
    if aurora_doom::run_if_asked() {
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, file, out] = args.as_slice() else {
        eprintln!("frames <folder> <file.wad> <out folder>");
        std::process::exit(2);
    };
    let (changed, wait) = mpsc::channel();
    let peak = Arc::new(AtomicU32::new(0));
    let loudest = peak.clone();
    let game = Game::start(
        &std::env::current_exe().expect("this program"),
        folder.as_ref(),
        file,
        move |samples| {
            let p = samples.iter().fold(0.0f32, |p, s| p.max(s.abs()));
            loudest.fetch_max((p * 1000.0) as u32, Ordering::Relaxed);
        },
        move || {
            let _ = changed.send(());
        },
    )
    .expect("the game starts");
    let press = |code, down| {
        game.send(Command::Key { code, character: 0, down });
    };
    // asked while the game is paused and has not run yet, as the viewer does
    game.send(Command::Pause(true));
    game.send(Command::NewGame {
        skill: 2,
        episode: 1,
        map: 1,
    });
    game.send(Command::Pause(false));
    let started = Instant::now();
    game.send(Command::Table(true));
    let mut things = 0;
    let (mut pictures, mut step) = (0, 0);
    while wait.recv_timeout(Duration::from_secs(10)).is_ok() {
        if let Some(end) = game.end() {
            println!("ended: {end:?}");
            break;
        }
        if let Some(Some(moving)) = game.take_moving() {
            things = things.max(moving.things.len());
        }
        let Some(picture) = game.take_picture() else { continue };
        pictures += 1;
        let at = started.elapsed().as_secs_f32();
        let due = [1.0, 3.0, 5.0, 7.0, 9.0].get(step).is_some_and(|t| at >= *t);
        if due {
            let path = format!("{out}/frame-{step}.png");
            image::save_buffer(&path, &picture.rgba(), WIDTH as u32, HEIGHT as u32, image::ColorType::Rgba8).expect("the picture is saved");
            println!("{at:.1} s, {pictures} pictures, {:?}", picture.status);
            match step {
                0 | 1 => {
                    press(key::UP, true);
                    press(key::FIRE, true);
                }
                2 => {
                    press(key::UP, false);
                    press(key::FIRE, false);
                    game.send(Command::Mouse { buttons: 0, right: 400 });
                }
                3 => game.send(Command::Save {
                    slot: 0,
                    name: "Test".into(),
                }),
                _ => game.send(Command::Quit),
            }
            step += 1;
        }
    }
    println!(
        "{pictures} pictures, loudest sound {:.2}, {things} things in the level",
        peak.load(Ordering::Relaxed) as f32 / 1000.0
    );
}
