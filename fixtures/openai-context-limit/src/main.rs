fn main() -> Result<(), tack::ServeError> {
    tack::serve(openai_context_limit::definition())
}
