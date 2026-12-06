fn main() -> anyhow::Result<()> {
    bmp2png::run(std::env::args_os())
}
