mod export;

use std::{env, error::Error, ffi::OsString, ops::Range, path::PathBuf, process::ExitCode};

use xyn_media::WavEncoding;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Options {
    plan: PathBuf,
    output: PathBuf,
    encoding: WavEncoding,
    rate: Option<u32>,
    allow_clip: bool,
    selection: ExportSelection,
}

#[derive(Default)]
struct ExportSelection {
    range: Option<Range<usize>>,
    tail: bool,
    tail_threshold_db: Option<f32>,
    tail_hold: Option<usize>,
    tail_max: Option<usize>,
    stems: Vec<String>,
}

const USAGE: &str = "Usage: xyn-render plan.json out.wav [--format 16|24|32] [--rate HZ] [--allow-clip]\n\
    [--range START:END] [--tail cut|until-silent] [--tail-threshold-db DB]\n\
    [--tail-hold-frames N] [--tail-max-frames N] [--stems ID,ID,...] [--stem ID]\n\
    With --stems, use a bundle directory as the output.";

fn argument(value: Option<OsString>) -> Result<String> {
    value
        .and_then(|value| value.into_string().ok())
        .ok_or_else(|| "expected a text option value".into())
}

fn options(mut args: impl Iterator<Item = OsString>) -> Result<Options> {
    let plan = args.next().ok_or(USAGE)?.into();
    let output = args.next().ok_or(USAGE)?.into();
    let mut options = Options {
        plan,
        output,
        encoding: WavEncoding::Int24,
        rate: None,
        allow_clip: false,
        selection: ExportSelection::default(),
    };
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--format") => {
                options.encoding = match argument(args.next())?.as_str() {
                    "16" => WavEncoding::Int16,
                    "24" => WavEncoding::Int24,
                    "32" => WavEncoding::Float32,
                    _ => return Err("WAV format must be 16, 24 or 32 (float)".into()),
                }
            }
            Some("--rate") => options.rate = Some(argument(args.next())?.parse()?),
            Some("--allow-clip") => options.allow_clip = true,
            Some("--range") => {
                let span = argument(args.next())?;
                let (start, end) = span.split_once(':').ok_or("range must be START:END")?;
                options.selection.range = Some(start.parse()?..end.parse()?);
            }
            Some("--tail") => {
                options.selection.tail = match argument(args.next())?.as_str() {
                    "cut" => false,
                    "until-silent" => true,
                    _ => return Err("tail must be cut or until-silent".into()),
                };
            }
            Some("--tail-threshold-db") => {
                options.selection.tail_threshold_db = Some(argument(args.next())?.parse()?)
            }
            Some("--tail-hold-frames") => {
                options.selection.tail_hold = Some(argument(args.next())?.parse()?)
            }
            Some("--tail-max-frames") => {
                options.selection.tail_max = Some(argument(args.next())?.parse()?)
            }
            Some("--stem") => options.selection.stems.push(argument(args.next())?),
            Some("--stems") => {
                let list = argument(args.next())?;
                if list.split(',').any(str::is_empty) {
                    return Err("stems must list nonempty track or bus IDs".into());
                }
                options
                    .selection
                    .stems
                    .extend(list.split(',').map(str::to_owned));
            }
            _ => return Err(format!("unknown option {flag:?}").into()),
        }
    }
    Ok(options)
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1).peekable();
    if args
        .peek()
        .is_some_and(|arg| arg == "--help" || arg == "-h")
    {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match options(args).and_then(export::run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xyn-render: {error}");
            ExitCode::FAILURE
        }
    }
}
