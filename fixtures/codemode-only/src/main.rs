fn main() -> Result<(), tack::ServeError> {
    tack::serve(codemode_only::definition())
}
