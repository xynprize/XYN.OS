use std::{env, fs::File, io::BufReader, path::Path, process::ExitCode};
use xyn_test_signals::{generate, manifest_path, regenerate};

const USAGE: &str = "Usage: xyn-signal [--regenerate] recipe.json output.wav|output.mid";

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1).peekable();
    if args
        .peek()
        .is_some_and(|arg| arg == "--help" || arg == "-h")
    {
        println!("{USAGE}");
        return Ok(());
    }
    let replay = args.peek().is_some_and(|arg| arg == "--regenerate");
    if replay {
        args.next();
    }
    let recipe = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let output = Path::new(&output);
    let recipe_path = Path::new(&recipe);
    let recipe = File::open(recipe_path)?;
    let canonical = recipe_path.canonicalize();
    // Anonymous pipes have an open handle but no canonical filesystem path.
    // A regular recipe still needs a verified path for the collision checks.
    if canonical.is_ok() || recipe.metadata()?.is_file() {
        let canonical = canonical?;
        check_destination(&canonical, output)?;
        if !replay {
            check_destination(&canonical, &manifest_path(output))?;
        }
    }
    let input = BufReader::new(recipe);
    if replay {
        regenerate(output, &serde_json::from_reader(input)?)?;
    } else {
        generate(output, &serde_json::from_reader(input)?)?;
    }
    Ok(())
}

fn check_destination(recipe: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let name = output.file_name().ok_or("output must name a file")?;
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let path = parent.canonicalize()?.join(name);
    if path == recipe || path.canonicalize().is_ok_and(|target| target == recipe) {
        return Err(format!("destination collides with recipe: {}", output.display()).into());
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xyn-signal: {error}");
            ExitCode::FAILURE
        }
    }
}
