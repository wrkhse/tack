fn main() -> Result<(), tack::BuildError> {
    tack::serve(filesystem::definition())
}
