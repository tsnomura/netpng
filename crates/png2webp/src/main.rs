fn main() -> anyhow::Result<()> {
    png2webp::run(std::env::args_os())
}
