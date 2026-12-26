#![no_main]

use dc_markup_fuzz::{jira, wiki::Wiki};

libfuzzer_sys::fuzz_target!(|wiki: Wiki| {
    jira::settles(&wiki.0);
    jira::files_stay(&wiki.0);
});
