#![no_main]

use dc_markup_fuzz::{jira, markdown::Markdown};

libfuzzer_sys::fuzz_target!(|markdown: Markdown| jira::is_written(&markdown.0));
