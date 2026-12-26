#![no_main]

use dc_markup_fuzz::check;

libfuzzer_sys::fuzz_target!(|storage: &str| check::is_read(storage));
