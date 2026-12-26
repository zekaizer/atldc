#![no_main]

use dc_markup_fuzz::jira;

libfuzzer_sys::fuzz_target!(|wiki: &str| jira::is_read(wiki));
