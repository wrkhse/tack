fn main() -> Result<(), tack::ServeError> {
    tack::serve(todos::definition())
}
