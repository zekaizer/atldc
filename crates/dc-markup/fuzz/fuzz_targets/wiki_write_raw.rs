#![no_main]

use dc_markup_fuzz::jira;

libfuzzer_sys::fuzz_target!(|markdown: &str| {
    jira::is_written(markdown);
    jira::diagrams_of_an_issue_stay(markdown);
});
