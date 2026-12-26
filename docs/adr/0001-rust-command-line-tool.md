# 1. A command-line tool of our own, in Rust

Date: 2026-12-26

## Status

Accepted

## Context

A coding agent needs to search, read and write Jira and Confluence Data Center. It has a shell and
runs one process per action. The machines are on an intranet, and a user installs the tool without
root.

Public command-line tools for this exist. Of the two examined on 2026-12-26, putcho01/atlassian-cli
0.2.8 and @sahajamit/atlassian-cli 0.2.1, neither can show a write before sending it, and both fill
in the current page version when the caller leaves it out, which overwrites what someone else changed
since the caller read the page. The second also needs Node.js 22.

## Decision

Write atldc from scratch, as a command-line tool in Rust. It covers Data Center, not Cloud.

## Consequences

- Installing is copying one file. No language runtime is needed.
- The safety of writes is ours to design and to keep.
- Everything the public tools already do has to be written and maintained here.
- Atlassian makes Jira and Confluence Data Center read-only on 2029-03-28, which bounds the life of
  this tool.

## Alternatives rejected

- **Use or fork a public tool.** The missing parts are the reason for this tool.
- **An MCP server.** The agents have a shell, and tool definitions take context in every session.
