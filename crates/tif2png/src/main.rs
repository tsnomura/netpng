fn main() -> anyhow::Result<()> {
    tif2png::run(std::env::args_os())
}
