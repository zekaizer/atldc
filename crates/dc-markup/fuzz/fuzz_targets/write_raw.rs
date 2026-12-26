#![no_main]

use dc_markup_fuzz::check;

libfuzzer_sys::fuzz_target!(|markdown: &str| check::written(markdown));
