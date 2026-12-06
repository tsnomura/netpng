fn main() -> anyhow::Result<()> {
    webp2png::run(std::env::args_os())
}
