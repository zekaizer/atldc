#![no_main]

use dc_markup_fuzz::{jira, wiki::Wiki};

libfuzzer_sys::fuzz_target!(|wiki: Wiki| jira::is_read(&wiki.0));
