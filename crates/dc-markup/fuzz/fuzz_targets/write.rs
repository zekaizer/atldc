#![no_main]

use dc_markup_fuzz::{check, markdown::Markdown};

libfuzzer_sys::fuzz_target!(|markdown: Markdown| check::written(&markdown.0));
