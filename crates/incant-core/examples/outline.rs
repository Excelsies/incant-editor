//! Times the steps of an outline. Usage: outline FILE AMOUNT [COPIES]

use incant_core::navigation::OutlineReader;
use incant_core::syntax::{Highlighter, for_file};
use incant_core::text::Text;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let copies = args.get(3).map_or(1, |n| n.parse().expect("a number"));
    let text = Text::new(&std::fs::read_to_string(&args[1]).expect("a file").repeat(copies));
    let amount: usize = args[2].parse().expect("a number");
    let mut highlighter = Highlighter::new(for_file(&args[1]), &text);
    highlighter.advance(&text, usize::MAX);
    for _ in 0..3 {
        let start = Instant::now();
        let mut steps = Vec::new();
        let mut reader = OutlineReader::new(&text, &highlighter);
        loop {
            let step = Instant::now();
            let done = reader.advance(&text, &highlighter, amount);
            steps.push(step.elapsed().as_secs_f64() * 1e3);
            if done {
                break;
            }
        }
        let symbols = reader.finish().symbols().len();
        let whole = start.elapsed().as_secs_f64() * 1e3;
        if steps.len() < 9 {
            println!("{steps:.2?}");
        }
        steps.sort_by(f64::total_cmp);
        let near = steps[steps.len() * 99 / 100];
        let last = steps[steps.len() - 1];
        println!(
            "{whole:.1} ms, {:.1} per MB, {symbols} symbols, {} steps, 99% within {near:.2} ms, longest {last:.2}",
            whole / (text.len() as f64 / 1e6),
            steps.len()
        );
    }
}
