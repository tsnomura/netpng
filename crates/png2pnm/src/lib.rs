use clap::Parser;
use netpng_core::{parse_color, read_image, write_pnm, PnmFormat};

/// Convert a PNG image to a netpbm image (like pngtopam), for piping into
/// netpbm itself. By default an opaque image becomes binary PPM and one
/// with transparency becomes PAM with alpha (TUPLTYPE RGB_ALPHA).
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
    /// auto: PPM if opaque, else PAM; ppm: always PPM (alpha flattened
    /// onto --background); pam: always PAM with alpha.
    #[arg(long, value_enum, default_value = "auto")]
    format: PnmFormat,
    /// Background color as "R,G,B" to flatten alpha onto for --format ppm.
    #[arg(long, default_value = "255,255,255")]
    background: String,
}

pub fn run<I, T>(args: I) -> anyhow::Result<()>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let args = Args::parse_from(args);
    let img = read_image(args.input.path())?;
    let [r, g, b, _] = parse_color(&args.background)?;
    write_pnm(&args.output, &img, args.format, [r, g, b])
}
