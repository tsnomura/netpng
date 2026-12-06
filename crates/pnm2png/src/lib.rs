use clap::Parser;
use netpng_core::{read_pnm, write_image, CompressionLevel};

/// Convert a netpbm image (PBM, PGM, PPM or PAM; binary or ASCII) to PNG
/// (like pnmtopng). PAM alpha (RGB_ALPHA, GRAYSCALE_ALPHA) is kept.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Input path (PNM/PAM), "-" or omitted for stdin.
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
    let img = read_pnm(input)?;
    write_image(&args.output, &img, args.compression)
}
