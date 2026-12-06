use clap::Parser;
use netpng_core::{read_image, write_tiff, TiffCompression};

/// Convert a PNG image to a single-page TIFF (like pamtotiff). Lossless:
/// an opaque image is written as 8-bit RGB, anything with transparency as
/// 8-bit RGBA with straight (unassociated) alpha.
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
    /// TIFF compression. LZW is the most widely readable; Deflate is
    /// usually smaller.
    #[arg(long, value_enum, default_value = "lzw")]
    compression: TiffCompression,
}

pub fn run<I, T>(args: I) -> anyhow::Result<()>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let args = Args::parse_from(args);
    let img = read_image(args.input.path())?;
    write_tiff(&args.output, &img, args.compression)
}
