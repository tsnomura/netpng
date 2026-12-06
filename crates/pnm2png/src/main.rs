fn main() -> anyhow::Result<()> {
    pnm2png::run(std::env::args_os())
}
