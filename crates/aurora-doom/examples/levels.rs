//! Reads every level of a game file as the model on the table does, and
//! compares the floors with the ground their lines go around:
//! `cargo run --example levels -- <file.wad>`

use aurora_doom::art::Art;
use aurora_doom::level::Level;
use aurora_doom::wad::Wad;

fn main() {
    let path = std::env::args().nth(1).expect("levels <file.wad>");
    let wad = Wad::read(std::fs::read(path).expect("the file")).expect("a game file");
    let art = Art::read(&wad).expect("its pictures");
    let textures = (0..u16::MAX).take_while(|n| art.texture_size(*n).is_some());
    let broken = textures.clone().filter(|n| art.texture(&wad, *n).is_none()).count();
    println!("{} textures, {broken} broken", textures.count());
    let names = (1..=9)
        .flat_map(|e| (1..=9).map(move |m| format!("E{e}M{m}")))
        .chain((1..=32).map(|m| format!("MAP{m:02}")));
    for name in names {
        if wad.find(name.as_bytes()).is_none() {
            continue;
        }
        let Some(level) = Level::read(&wad, &name) else {
            println!("{name}: cannot be read");
            continue;
        };
        let (mut ground, mut cut, mut worst) = (0.0, 0.0, 0.0f32);
        let turn = |a: [f32; 2], b: [f32; 2]| (f64::from(a[0]) * f64::from(b[1]) - f64::from(a[1]) * f64::from(b[0])) / 2.0;
        for (lines, floors) in level.around.iter().zip(&level.floors) {
            let around: f64 = lines
                .iter()
                .map(|&(line, which)| {
                    let line = &level.lines[line];
                    // (the ground is on the right of its sides)
                    if which == 0 {
                        turn(line.to, line.from)
                    } else {
                        turn(line.from, line.to)
                    }
                })
                .sum();
            let shapes: f64 = floors
                .iter()
                .map(|shape| (0..shape.len()).map(|i| turn(shape[i], shape[(i + 1) % shape.len()])).sum::<f64>())
                .sum();
            ground += around;
            cut += shapes;
            worst = worst.max((around - shapes).abs() as f32);
        }
        println!(
            "{name}: {} sectors, {} sides, floors {:.2} % of the ground, the worst one off by {worst:.0} units",
            level.around.len(),
            level.sides.len(),
            cut / ground * 100.0
        );
    }
}
