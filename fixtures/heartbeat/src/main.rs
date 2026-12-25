fn main() -> Result<(), tack::ServeError> {
    tack::serve(heartbeat::definition())
}
