fn main() -> anyhow::Result<()> {
    png2gif::run(std::env::args_os())
}
