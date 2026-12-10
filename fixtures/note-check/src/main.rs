fn main() -> Result<(), tack::ServeError> {
    tack::serve(note_check::definition())
}
