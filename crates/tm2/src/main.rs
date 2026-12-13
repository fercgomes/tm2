use std::io::Read;
use tm2_core::{Run, Store};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() {
    if let Err(error) = start() {
        eprintln!("tm2: {error}");
        std::process::exit(1);
    }
}

fn start() -> Res<()> {
    let started = std::time::Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => Ok(tm2_ui::run(started)?),
        Some("daemon") => tm2_daemon::run().map_err(|e| e as _),
        Some("run") if args.len() > 1 => run(&args[1], &args[2..]),
        Some("usage") => usage(),
        Some("feed") if args.len() == 2 => feed(&args[1]),
        Some(_) => {
            eprintln!("usage: tm2 [daemon | run <profile> [prompt] | usage | feed <name>]");
            std::process::exit(2);
        }
    }
}

/// Runs one feed now, whether or not it is enabled or due.
fn feed(name: &str) -> Res<()> {
    let store = Store::open_default()?;
    let config = tm2_runners::Config::load().map_err(|e| e as Box<dyn std::error::Error>)?;
    let feeds = tm2_runners::Feed::all();
    let (stem, feed) = feeds
        .iter()
        .find(|(stem, _)| stem == name)
        .ok_or(format!("No feed file is called {name}.toml."))?;
    tm2_daemon::run_feed(&store, &config, stem, feed);
    Ok(())
}

/// Runs one prompt through a profile and prints the answer. With no prompt, reads standard input.
fn run(profile: &str, words: &[String]) -> Res<()> {
    let mut prompt = words.join(" ");
    if prompt.is_empty() {
        std::io::stdin().read_to_string(&mut prompt)?;
    }
    let store = Store::open_default()?;
    let config = tm2_runners::Config::load().map_err(|e| e as Box<dyn std::error::Error>)?;
    let cwd = std::env::current_dir()?;
    let request = tm2_runners::Request {
        profile,
        prompt: &prompt,
        cwd: Some(&cwd),
        tags: &[("feature", "cli")],
        sandboxed: false,
        resume: None,
        autonomous: false,
        tools: &[],
        progress: None,
    };
    let text =
        tm2_runners::run(&store, &config, &request).map_err(|e| e as Box<dyn std::error::Error>)?;
    println!("{}", text.text);
    Ok(())
}

/// Prints recorded usage, totalled per profile and model.
fn usage() -> Res<()> {
    println!(
        "{:<12} {:<22} {:>5} {:>6} {:>10} {:>10} {:>9} {:>9}  note",
        "profile", "model", "runs", "failed", "input", "cached", "output", "cost"
    );
    for t in tm2_core::usage(Store::open_default()?.load::<Run>("run")?) {
        let note = match t.unpriced {
            0 => String::new(),
            n => format!("{n} runs have no price"),
        };
        println!(
            "{:<12} {:<22} {:>5} {:>6} {:>10} {:>10} {:>9} {:>8.4}$  {note}",
            t.profile, t.model, t.runs, t.failed, t.input, t.cached, t.output, t.cost
        );
    }
    Ok(())
}
