#![no_main]

use dc_markup_fuzz::check;

libfuzzer_sys::fuzz_target!(|text: &str| {
    check::written_stays(text);
    check::settles(text);
    check::files_stay(text);
});
