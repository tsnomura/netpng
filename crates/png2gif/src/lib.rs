use clap::Parser;
use netpng_core::{read_image, write_gif};

/// Convert a PNG image to a single-frame GIF (like ppmtogif). GIF holds at
/// most 256 colors and on/off transparency: pixels with alpha below 128
/// become transparent and the rest opaque, then colors are reduced to 256
/// by median cut, the same as pngreduce (an image with 256 colors or fewer
/// keeps them exactly). For smooth edges, flatten onto the page's
/// background first (pngflatten).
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
    write_gif(&args.output, &img)
}
