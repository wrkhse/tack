fn main() -> Result<(), tack::ServeError> {
    tack::serve(pdf_ocr::definition())
}
