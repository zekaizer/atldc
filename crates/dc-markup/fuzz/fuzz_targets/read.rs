#![no_main]

use dc_markup_fuzz::check;
use dc_markup_fuzz::storage::{Page, Storage};

#[derive(Debug, arbitrary::Arbitrary)]
enum Input {
    Page(Page),
    Any(Storage),
}

libfuzzer_sys::fuzz_target!(|input: Input| match input {
    Input::Page(Page(storage)) => check::page_stays(&storage),
    Input::Any(Storage(storage)) => {
        check::is_read(&storage);
        check::is_read_with_macros(&storage);
    }
});
