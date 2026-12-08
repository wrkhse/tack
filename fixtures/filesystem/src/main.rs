fn main() -> Result<(), tack::ServeError> {
    tack::serve(filesystem::definition())
}
