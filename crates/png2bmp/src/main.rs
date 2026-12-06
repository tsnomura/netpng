fn main() -> anyhow::Result<()> {
    png2bmp::run(std::env::args_os())
}
