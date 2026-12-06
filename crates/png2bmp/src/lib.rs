use clap::Parser;
use netpng_core::{read_image, write_bmp};

/// Convert a PNG image to BMP (like ppmtobmp). Lossless: an opaque image
/// is written as 24-bit BMP, anything with transparency as 32-bit BMP
/// with alpha.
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
    write_bmp(&args.output, &img)
}
