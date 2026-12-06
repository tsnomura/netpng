fn main() -> anyhow::Result<()> {
    png2tif::run(std::env::args_os())
}
