use std::{
    collections::BTreeSet,
    fmt::Write as _,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
};

use xyn_render::Renderer;

use crate::{Options, Result};

use super::{Encoder, Ownership, PcmSink, plan, publication, range::Selection};

fn names(ids: &[String]) -> Result<Vec<String>> {
    let mut chosen = BTreeSet::from(["mix.wav".to_string()]);
    let mut names = vec!["mix.wav".to_string()];
    for id in ids {
        let mut stem = String::new();
        for byte in id.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-') {
                stem.push(char::from(byte));
            } else {
                write!(stem, "%{byte:02X}")?;
            }
        }
        stem.push_str(".wav");
        if stem.len() + ".json".len() > 255 {
            return Err("stem file name exceeds 255 bytes".into());
        }
        if !chosen.insert(stem.clone()) {
            return Err(format!("stem filename path conflict: {stem}").into());
        }
        names.push(stem);
    }
    Ok(names)
}

/// Render once. Spool pre-quantization PCM on disk so resampling and
/// metering use bounded buffers per output. Work and disk space are
/// linear in the number of emitted frames times the number of outputs.
pub(super) fn run(
    options: &Options,
    inputs: &[PathBuf],
    encoder: &Encoder,
    renderer: &mut Renderer,
    selection: &mut Selection,
) -> Result<()> {
    let names = names(&options.selection.stems)?;
    let parent = plan::directory(&options.output);
    let check = || -> Result<bool> {
        publication::check_inputs(parent, &[&options.output], inputs)?;
        publication::bundle_exists(&options.output, inputs)
    };
    {
        let _directory = publication::lock(parent)?;
        check()?;
    }

    let temp = tempfile::tempdir_in(parent)?;
    let bundle = temp.path().join("bundle");
    fs::create_dir(&bundle)?;
    let mut spools: Vec<_> = names
        .iter()
        .map(|_| tempfile::tempfile_in(temp.path()).map(BufWriter::new))
        .collect::<io::Result<_>>()?;
    selection.stream(renderer, |renderer, region| {
        for (i, writer) in spools.iter_mut().enumerate() {
            let block = if i == 0 {
                renderer.current_block()
            } else {
                renderer.stem_block(i - 1).expect("prepared stem")
            };
            for &sample in block[region.clone()].as_flattened() {
                writer.write_all(&sample.to_le_bytes())?;
            }
        }
        Ok(())
    })?;
    for (name, spool) in names.iter().zip(spools) {
        let path = bundle.join(name);
        let mut file = spool.into_inner().map_err(|error| error.into_error())?;
        file.rewind()?;
        let mut report = encoder.encode(&path, selection.written() != 0, |submit| {
            stream_spool(file, selection.written(), submit)
        })?;
        if report.clipped && !options.allow_clip {
            return Err(format!(
                "render clipped in {name} ({} full-scale samples, true peak {:.6})",
                report.clipped_samples, report.true_peak
            )
            .into());
        }
        encoder.set_tail(&mut report, selection);
        report.ownership = Some(Ownership::for_stem(&path)?);
        write_report(&bundle, &path, &report)?;
    }

    let directory = publication::lock(parent)?;
    let existed = check()?;
    publication::publish_bundle(&bundle, &options.output, &directory, existed)
}

fn write_report(bundle: &Path, path: &Path, report: &super::Report) -> Result<()> {
    publication::write_report(bundle, report)?
        .persist_noclobber(publication::append(path, ".json"))?;
    Ok(())
}

fn stream_spool(file: File, frames: usize, submit: &mut PcmSink<'_>) -> io::Result<()> {
    let mut reader = BufReader::new(file);
    let mut encoded = [0_u8; 8192];
    let mut samples = [0_f32; 2048];
    let mut left = frames;
    while left != 0 {
        let frames = left.min(samples.len() / 2);
        let count = frames * 2;
        let bytes = &mut encoded[..count * 4];
        reader.read_exact(bytes)?;
        for (sample, &bytes) in samples.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *sample = f32::from_le_bytes(bytes);
        }
        submit(&samples[..count])?;
        left -= frames;
    }
    Ok(())
}
