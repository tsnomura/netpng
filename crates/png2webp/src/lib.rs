use clap::Parser;
use netpng_core::{read_image, write_webp};

/// Convert a PNG image to lossless WebP, alpha included. (Lossy WebP is
/// not available: the underlying encoder only writes lossless.)
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(flatten)]
    input: netpng_core::InputArgs,
    /// Output path, "-" for stdout.
    #[arg(short = 'o', long, default_value = "-")]
    output: String,
    #[command(flatten)]
    common: netpng_core::CommonArgs,
}

pub fn run<I, T>(args: I) -> anyhow::Result<()>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let args = Args::parse_from(args);
    let img = read_image(args.input.path())?;
    write_webp(&args.output, &img)
}
