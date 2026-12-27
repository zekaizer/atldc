#![no_main]

use dc_markup_fuzz::{check, markdown::Markdown, storage::Storage};

#[derive(Debug, arbitrary::Arbitrary)]
enum Input {
    Markdown(Markdown),
    Storage(Storage),
}

libfuzzer_sys::fuzz_target!(|input: Input| match input {
    Input::Markdown(Markdown(markdown)) => {
        check::written_stays(&markdown);
        check::diagrams_of_a_page_stay(&markdown);
        check::macros_stay(&markdown);
    }
    Input::Storage(Storage(storage)) => {
        check::settles(&storage);
        check::files_stay(&storage);
    }
});
