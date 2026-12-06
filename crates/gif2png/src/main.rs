fn main() -> anyhow::Result<()> {
    gif2png::run(std::env::args_os())
}
