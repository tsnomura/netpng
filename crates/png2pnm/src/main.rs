fn main() -> anyhow::Result<()> {
    png2pnm::run(std::env::args_os())
}
