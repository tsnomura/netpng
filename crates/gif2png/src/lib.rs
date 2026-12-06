use clap::Parser;
use netpng_core::{read_gif, write_image, CompressionLevel};

/// Convert a GIF image to PNG (like giftopnm). Only the first frame of an
/// animated GIF is converted.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Input path (GIF), "-" or omitted for stdin.
    #[arg(value_name = "INPUT", conflicts_with = "input_flag")]
    input: Option<String>,
    /// Same as INPUT, as a flag (give one or the other, not both).
    #[arg(short = 'i', long = "input", value_name = "INPUT")]
    input_flag: Option<String>,
    /// Output path, "-" for stdout, or "clipboard".
    #[arg(short = 'o', long, default_value = "-")]
    output: String,
    #[command(flatten)]
    common: netpng_core::CommonArgs,
    #[arg(long, value_enum, default_value = "fast")]
    compression: CompressionLevel,
}

pub fn run<I, T>(args: I) -> anyhow::Result<()>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let args = Args::parse_from(args);
    let input = args
        .input_flag
        .as_deref()
        .or(args.input.as_deref())
        .unwrap_or("-");
    let gif = read_gif(input)?;
    if gif.count > 1 && !args.common.quiet {
        eprintln!(
            "gif2png: input is animated ({} frames); converting only the first",
            gif.count
        );
    }
    write_image(&args.output, &gif.image, args.compression)
}
